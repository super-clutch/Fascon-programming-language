# Fascon 1.0 — `seq`: sequences of compile-time steps

The version stays **Fascon 1.0 (1.0.0)**. `seq` (December 2026) writes an ordered sequence of work as numbered steps: each call runs the current step once and either stays in it, moves to another step (`next(K)`) or finishes (`done()`). It is the deterministic, zero-overhead alternative to async / await: no heap, no lifetime annotations, no generics, no closures, no hidden state machine generated behind the programmer's back. The state is an ordinary integer the programmer can see, store, scan and reset. The Japanese version is `SPEC-1.0-SEQ.ja.md`.

| What | In the source | Section |
| --- | --- | --- |
| A sequence of steps | `seq name(state, ..) -> bool { 0 => { .. } 1 => { .. } }` | §1 |
| Moving on / finishing | `next(K)` (state = K, return false), `done()` (state = done, return true) | §2 |
| Checks | F2910 (shape), F2911 (the same number twice), F2912 (next without a target), F2913 (unreachable step, warning), F2914 (never done) | §3 |
| Effects, references, stack | the union of all steps (F2603), F0515, `fascon stack` | §4 |
| C | a `switch (state)` jump table; default → panic 0x0017 | §5 |
| Tables of states | `Id<table>` state: filter bit columns and True-SoA columns | §6 |
| Tools | `fascon regions`, `--emit-strict-fascon`, `fascon explain` / `fix` | §7 |

## 0. Invariants

- Existing programs (which contain no `seq`) generate the same C, byte for byte (`python3 tools/compare_c.py`, 11 modes). `seq` is a contextual keyword only at the start of an item in the form `seq name(`; `next` and `done` are special only inside the steps of a seq.
- No new runtime machinery: a seq is desugared at the end of parsing into an ordinary function whose body is a `match` on the state. Every existing rule (types, moves, clean-up at exits, the latch and commit points, effects, contexts, second-class references, the stack proof, the strict form) applies to it unchanged.
- The generated C has no heap, no threads and no recursion of its own: one `switch` per seq, whose cases are the steps.

## 1. Syntax: the state is the first parameter

```fascon
struct Job {
    step: u8,                       // the state (0 = start)
    buf: Option<Dma<@net>>,
    slot: u32,
}

seq drive_job(j: &mut Job) -> bool {
    0 => {
        if let Some(b) = j.buf.take() {
            j.slot = b.index();
            @net.lend(b);
            next(1);                // j.step = 1; return false (not done yet)
        }
    }                               // reaching the end: stay in step 0, return false
    1 => {
        if let Some(b) = @net.reclaim(j.slot) {
            j.buf = Some(b);
            next(2);
        }
    }
    2 => {
        if let Some(b) = j.buf.take() {
            @net.free(b);
        }
        done();                     // j.step = 255 (done); return true
    }
}
```

The first parameter holds the state, in one of three forms:

| First parameter | The state | Use |
| --- | --- | --- |
| `st: &mut u8` (or `u16`, `u32`) | `*st` | an explicit state variable owned by the caller: `seq blink(st: &mut u16, count: &mut u32) -> bool` |
| `j: &mut S` for a struct `S` | the field named by `#[seq_state(field)]` on the seq, else the field `step`, else the first field | a job object that carries its own state and data |
| `id: Id<table>` for `arena table: S[N]` | `table[id].step` (same field rule) | many jobs in a table, driven by Id; the state becomes a scannable column (§6) |

The state field must be `u8`, `u16` or `u32`. The result type is `bool` and may be left out. Further parameters are ordinary parameters (values or second-class references).

- A **step number** is a compile-time non-negative integer: a literal (`0`, `1u8`) or an integer `static` (`static FINISH: u8 = 2;` then `FINISH => { .. }`). It must be smaller than the done value, the largest value of the state type (255 for `u8`, 65,535 for `u16`, 4,294,967,295 for `u32`). Step 0 is required: the state starts at 0. The order of the arms does not matter.
- **`next(K)`** takes one step number as a compile-time constant. To choose at run time, branch: `if ok { next(2); } else { next(5); }`. Transitions therefore stay visible to the compiler (§3).
- **`done()`** takes no argument.

## 2. Semantics

Each call of a seq evaluates the state once and runs the body of that step:

- `next(K)` sets the state to K and returns `false` immediately (the rest of the step is skipped).
- `done()` sets the state to the done value and returns `true` immediately.
- Reaching the end of a step without either keeps the state and returns `false`: the step is polled again at the next call (waiting for DMA, a GPU fence, a flag).
- Calling a finished seq returns `true` again without running any step. Setting the state back to 0 (`j.step = 0;`) starts the sequence over.
- A state that is neither a step nor the done value (a flipped bit, a missing initialization, a value written by hand) stops the program on the spot with panic 0x0017 (§5).

A typical driver loop: `while !drive_job(&mut j) { /* other work */ }`, or one call per tick of a scheduler, an idle loop or a timer interrupt.

## 3. Checks

| Code | Meaning |
| --- | --- |
| F2910 | The shape: the first parameter cannot hold the state (by value, an unsuitable type, a struct without a usable `u8` / `u16` / `u32` field, an `Id` of a table that does not hold structs); the result is not `bool`; a step number that is not a compile-time non-negative integer, does not fit the state type or equals the done value; no step 0; no steps; `done()` with arguments. Quick fix: take the state by `&mut` |
| F2911 | Two steps with the same number (the jump target would be ambiguous) |
| F2912 | `next(K)` whose K is not an existing step or not a compile-time number (with the list of steps) |
| F2913 (warning) | A step not reached from step 0: a breadth-first walk of the `next` transitions from step 0 never gets there (a leftover or a missing transition) |
| F2914 | No step reachable from step 0 calls `done()` (including a seq with no `done()` at all): no call can ever return `true`, so whoever waits for completion loops forever. Steps that cannot reach `done()` but are not on every path (error states, for example) are allowed |

When a step number or target is wrong, F2913 and F2914 are not reported for that seq (the transition graph is incomplete), and a `next` without a usable target does not also produce "function not found".

## 4. One ordinary function: effects, references, the stack

At the end of parsing,

```text
seq f(s, ..) -> bool { K₁ => B₁ .. Kₙ => Bₙ }
```

becomes

```text
fn f(s, ..) -> bool { match S { K₁ => { B₁; false } .. Kₙ => { Bₙ; false }, DONE => true, _ => false /* panic 0x0017 in C */ } }
```

with `next(K)` = `{ S = K; return false; }` and `done()` = `{ S = DONE; return true; }`. As a consequence:

- **Effects**: the effect of a seq is the union of the effects of all its steps. A step with the Sleep effect (`reclaim_wait` of a GPU, SPE, QPU or accelerator table, `sleep`) makes every call from `irq` or `critical` error F2603, exactly as for any function (`tests/err/f2603_seq_sleep_in_irq.fsc`). Under `--target hpc`, I/O in a step reached from a compute core is F3901, and so on.
- **References**: locals of a step do not survive to the next call; only the state (and whatever the parameters point to) does. Carrying a reference from one step to the next would need a reference stored in the state struct, which second-class references forbid (F0515, `tests/err/f0515_seq_reference_across_steps.fsc`). Carry values or Ids instead.
- **Move-only handles** (`Dma`, `GpuBuf`, `Qubit`, `OptMode`, ...) follow their usual rules: a handle moved in one step must be stored (for example in an `Option` field of the state struct) to be used by a later step, and handles left in locals at a `next` / `done` are cleaned up at that exit like at any `return`.
- **The stack**: a seq is a function containing one `switch` and never calls itself, so `fascon stack` proves its maximum stack like any other function (`tests/seq/stack.fsc` under `--target rtos`, with the 64-bit and 32-bit ABIs).

## 5. The generated C

```c
static bool fsc_advance(fsc_Id_tasks id) {
    uint32_t _flt = 0u; /* the latch */
    bool _rv1;
    switch (arena_tasks_at_r(id, &_flt)->step) { /* seq advance: the jump table on the state tasks[id].step ... */
    case 0u: { /* step 0 */
        ...
        if (arena_tasks_at_r(id, &_flt)->n >= 3u) {
            {
                fsc_Task *_w3;
                (_w3 = arena_tasks_at(id, &_flt))->step = 1u;   /* next(1) */
                arena_tasks_mirror_p(_w3);
                F20_COMMIT(_flt, "seq_basic.fsc:114:13");
                return false;
            }
        }
        _rv1 = false;
        break;
    }
    ...
    case 255u: { /* done: calling again gives true */
        _rv1 = true;
        break;
    }
    default: { /* a state that is neither a step nor done: stop here */
        F20_COMMIT(_flt, "seq_basic.fsc:110:1");
        fascon_panic(FASCON_PANIC_SEQ, "seq advance: the state tasks[id].step is not one of its steps", "seq_basic.fsc:110:1");
        ...
    }
    }
    F20_COMMIT(_flt, "seq_basic.fsc:127:1");
    return _rv1;
}
```

- The state is read once into `switch`; C compilers turn dense step numbers into a jump table.
- `next` and `done` write the state and return through the same exit as any `return`: clean-up of the scopes being left, then the commit point (`F20_COMMIT`) that reports a latched fault (a stale Id, a bounds fault) before anything leaves the function.
- `default` commits the latch first (a latched fault is reported as itself), then stops with `FASCON_PANIC_SEQ` (0x0017) and the name of the seq and its state.
- A `static` used only as a step number is emitted with `FASCON_MAYBE_UNUSED`, so `-Wall -Wextra -Werror` stays clean.

## 6. States in tables: bitmap scans and True-SoA

With the `Id<table>` form the state is an ordinary field read and written by Id, so the existing column machinery applies:

```fascon
struct Task { step: u8, n: u32 }
arena @tasks: Task[64];

seq advance(id: Id<@tasks>) -> bool { .. }

for id in @tasks {
    if @tasks[id].step == 1 {      // a filter on the state
        at1 += 1;
    }
}
```

- A filter such as `@tasks[id].step == 1` or `!= 255` in a `for id in @tasks` loop gets a filter bit column (Mirrored-SoA, one bit per slot, kept in step by every write of the state), so scanning "which jobs are in step 1" reads bits, not whole elements. `fascon regions` shows it (`tasks.fb0 ... filter bit column 1 bit/slot`).
- A `u32` state (or any `u32` field the steps update) that a loop sums or picks can become a True-SoA column under the usual rules of `codegen_tsoa.rs`.
- The `&mut S` form passes a reference to a whole element; whether that table still gets columns follows the usual rules for elements passed by reference (`fascon regions` shows the decision).

## 7. Tools

- `fascon regions` lists every seq: the state and its type, the done value, the steps with their lines, the transitions (`0 → 1, 1 → 2, 2 → done`), whether every step is reached from step 0, and the C shape.
- `--emit-strict-fascon` keeps the seq form, with typed step numbers and targets (`0u8 => { .. }`, `next(1u8);`, `done();`; a `static` step number or target keeps its name) and a comment summarizing state, steps and transitions. Compiling the strict form again gives the same C.
- `fascon dict seq`, `fascon explain` (F2910–F2914 with their rules) and `fascon fix` (F2910: take the state by `&mut`). VS Code highlights `seq` and offers the snippet `seq`.
- The automatic engine selection sends files containing `seq name(` to the 1.0 engine even when the 0.1 engine (`fascon-core`) is installed.

## 8. Tests

- `tests/ok/seq_basic.fsc` (with `seq_basic.gpu.c`): DMA lend / reclaim, a GPU dispatch polled with a non-blocking reclaim, an explicit `&mut u16` state, a table of 48 states driven by Id with filter scans, a `static` step number, calling after done and restarting. Also checked: the C (a switch per seq, the done case, default → panic 0x0017, no malloc / threads / self calls), `-Wall -Wextra -Werror` with gcc and clang, ASan + UBSan, `--gpu=off`, regions, the strict form and its round trip, and the run on `--target i686`.
- `tests/err`: F2910 (state by value, no step 0, a step equal to the done value, a result that is not bool), F2911, F2912 (missing step, run-time value), F2913 (warning), F2914 (no done, done unreachable), F0515 (a reference carried across steps), F2603 (a Sleep step called from an interrupt).
- `tests/seq/corrupt.fsc` (a corrupted state: panic 0x0017, exit code 70) and `tests/seq/stack.fsc` (`fascon stack --target rtos`).

## 9. Limits

- Step numbers and `next` targets are compile-time constants; run-time choice is written with branches.
- A seq is a top-level item (not an expression); steps cannot be nested seqs, but a step may call other seqs.
- Inside a step, `next(..)` and `done()` always mean the transitions; a function of the program named `next` or `done` cannot be called there.
- A plain `return true;` / `return false;` inside a step returns without changing the state (it is allowed, but `done()` is what marks completion).
- The number of steps is bounded by the state type (at most 254 for `u8`).
