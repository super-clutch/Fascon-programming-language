# Fascon 1.0 — Local recovery with `catch_fault` (bump rewind, frame rewind, drops on the error path, monitoring hook)

The version stays **Fascon 1.0 (1.0.0)**. This document extends `catch_fault` (`SPEC-1.0-UNIVERSAL.md`) without any new syntax: no keyword, attribute or AST node was added (`src/lexer.rs`, `src/parser.rs` and `src/ast.rs` are unchanged), and `--emit-strict-fascon` writes the same source as before. What changed is the back end and the runtime hooks behind the existing expression (December 2026). The Japanese version is `SPEC-1.0-RECOVERY.ja.md`.

```fascon
let r: Result<u64, FaultError> = catch_fault {
    let a = scratch.alloc(Node { v: 1 }).unwrap();   // a bump_arena slot
    let f = own_alloc([u64; 32]);                    // an own in the frame region
    let h = own_alloc([u8; 64]);                     // an own on the own heap
    scratch[a].v + f[0] + h[0] as u64 + pool[p].len as u64   // p is stale: the latch is set here
};
// r == Err(FaultError) with code 116 (ESTALE). The process keeps running,
// scratch.len() is what it was before the section, and nothing leaked.
```

| What a section with the error path puts back | How | Cost |
| --- | --- | --- |
| The top of every `bump_arena` the section allocates from, **including allocations made by functions it calls** | `const uint32_t _fcN_bm_<arena> = arena_<arena>.st.top;` at the entry, `f20_bump_rollback(&arena_<arena>.st.top, mark)` at the fault exit | one load at the entry, one compare and one store at the exit |
| The top of the frame region, when the section places an `own` there | `fascon_frame_mark()` at the entry, `fascon_frame_release(mark)` at the fault exit | one pointer at the entry, one store at the exit |
| `own` values and move-only handles (`Dma`, `SpeBuf`, `GpuBuf`, `Qubit`, `QReg`, `OptMode`, `OptBus`, ...) made in the section | the drop glue of scope exits, also on the error path; temporaries already moved out of a local but not yet handed to a call are dropped too | only on the error path |
| The latch | as before: the section takes the latch in, turns it into `Err(FaultError)` and restores the caller's latch | unchanged |

There are no exception tables, no unwinding search, no `setjmp` / `longjmp` and no allocation: the exit is the same local `goto` that `catch_fault` used in 1.0.0, followed by a fixed sequence of stores. Sections with nothing to roll back (no bump allocation, no frame own, no droppable value) compile to exactly the C of 1.0.0.

## 1. Where the marks come from

- **Bump arenas.** The compiler takes the allocation effects of the section from the flow analysis (`flow::block_effects`): the section's own `alloc` calls on a `bump_arena` plus the transitive effects of every function it calls. Each affected arena gets one mark. A function called from the section that allocates from a bump arena and returns the Id (a "promoted" slot) is covered: the rollback moves the top below that slot as well.
- **The frame region.** When the section binds an `own` / `own_alloc` value that is placed in the frame region and not moved out, the section takes `fascon_frame_mark()` at the entry. Callees release their own frame blocks when they return, so only the section's own frame use needs a mark.
- **Values to drop.** Every local declared in the section whose type needs drop glue is registered; temporaries moved out of a local for a call (`_mvN`) are registered until the call takes them. On the error path they are dropped exactly once.

Rollback is O(1) per arena: a bump arena never frees single slots, so setting the top back is the whole operation. The number of slots given back is passed to the monitoring hook (§3).

An Id of a rolled-back slot that escaped the section (stored into an outer variable before the fault) does not become a dangling reference: a bump Id carries the generation of its slot, lookups check `index < top` and the generation, and the next allocation of that slot bumps the generation. Such an Id gives `None` from `get` and latches ESTALE on `@a[id]`, exactly like an Id rewound at the exit of a call region.

### Fixed alongside (see `ERRATA-1.0.md` §8)

In 1.0.0, a section-scope `own` that could be moved on some path was dropped at the end of the section scope and again at the fault branch of the last commit point (`FASCON PANIC 0x000f own region header corrupted or freed twice`), and an `own` moved into a temporary for a call leaked when the commit point before that call found the latch already set. Both are fixed: the section scope is closed before the final commit point, and pending temporaries are dropped on the error path. No existing program in `examples/` or `tests/` hit either case, and their generated C is unchanged.

## 2. Where local recovery is refused: F3107

Local recovery only puts back state that belongs to the running core. It is refused at compile time where it would cross a shared boundary, and the program then keeps the 1.0.0 behaviour (a fault stops the whole system safely):

| F3107 when | Why |
| --- | --- |
| `catch_fault` lexically inside `critical { .. }` | the critical section may have written shared data half way; leaving it through the error path would publish a torn state |
| `catch_fault` in a function that may be called from inside `critical` (through any chain of calls) | the same, one call away (the note points at the call inside critical) |
| a section that writes to a `shared` arena: stores, `alloc`, `free`, also in functions it calls | other cores may already see those writes; they cannot be taken back |

The check lives in `src/universal.rs` (`catch_bounds`, `critical_reach`). Remedy: move `catch_fault` out of `critical` (to a caller), and write to the shared arena after the section returned `Ok`.

## 3. The monitoring hook `fascon_plat_fault_recovered`

```c
#include "fascon_fault_hook.h"          /* or fascon2_rt.h with FASCON2_FAULT_RECOVERY */

typedef struct fascon_fault_recovery {
    uint32_t size;        /* sizeof(fascon_fault_recovery_t); the struct only grows at the end */
    uint32_t flags;       /* FASCON_RECOVER_BUMP (1) | FASCON_RECOVER_FRAME (2) | FASCON_RECOVER_DROPS (4) */
    int64_t err;          /* the FaultError code (ESTALE 116, EOVERFLOW 75, EFAULT 14, EIO 5, ...) */
    const char *site;     /* "file.fsc:line:column" of the catch_fault */
    uint32_t flt;         /* the latch bits */
    uint32_t bump_slots;  /* bump slots given back by this recovery */
} fascon_fault_recovery_t;

void fascon_plat_fault_recovered(const fascon_fault_recovery_t *info);
```

- It is called once per recovery, after the rollback and the drops, only by sections that emitted a rollback. The pointer is valid during the call only.
- The default is a **weak symbol** in the runtime implementation that does nothing; with no definition elsewhere the call costs one direct call to an empty function on the error path and nothing on the success path.
- A board support package (the `fascon_plat_*` layer) or the application overrides it with a strong definition: error counting, telemetry, a watchdog policy. `fascon run` builds `<name>.fault.c` next to the source along with the program (like `<name>.accel.c`), and `fascon pkg` labels such a file "native C: catch_fault recovery hook".
- Rules: one strong definition only (not in both the BSP and the app); do not fault inside the hook.

The marker `#define FASCON2_FAULT_RECOVERY 1` appears in the generated C only when some section emits a rollback; the hook, its struct and `f20_bump_rollback` / `f20_fault_recovered` exist only under it.

## 4. Transparency

`fascon regions` prints one line per `catch_fault` section:

```
  catch_fault  fn main  line 51  → bump_arena `scratch` top back to its entry mark (one store); the frame-region top back to its entry mark;
                                    dropped on the error path too: f: own [u64; 32], h: own [u8; 64]; 1 temporary not yet handed to a call
                                    dropped too; monitoring hook fascon_plat_fault_recovered (weak symbol; a no-op unless defined)
  catch_fault  fn main  line 28  → nothing to roll back (the latch is put back and Err(FaultError) returned; callees put back their own state before returning)
```

## 5. Quality gates

| Gate | Check |
| --- | --- |
| No new syntax | `src/lexer.rs`, `src/parser.rs`, `src/ast.rs` unchanged; the strict form round trip of every `tests/ok` and `examples` file |
| Existing C unchanged | `python3 tools/compare_c.py` (11 modes) and a byte-for-byte comparison of all 347 existing programs against the 1.0.0 compiler |
| No leaks, no top drift | `tests/ok/catch_recover.fsc`: stale Id after bump + frame + heap allocations, a latched overflow in a callee, a callee fault, 1,000 recoveries in a loop, the success case; it prints the top shift and the heap blocks left (all 0); run under ASan + UBSan + LeakSanitizer with gcc and clang |
| Hook | `tests/ok/catch_hook.fsc` + `catch_hook.fault.c` (5 recoveries, 10 slots, flags 7); the weak default without the file; `include/fascon_fault_hook.h` agrees with the runtime in both include orders, C11 and C++17 |
| Refusals | `tests/err/f3107_catch_in_critical.fsc`, `f3107_catch_called_from_critical.fsc`, `f3107_catch_shared_write.fsc` |
| Forms | `--columns on / mirrored / off`, `--emit-cpp`, gcc / clang `-Wall -Wextra -Werror` |
