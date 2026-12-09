# Fascon 1.0 — quantum programming (qpu_arena, move-only Qubit and QReg, QPU offload with automatic batching)

The version stays **Fascon 1.0 (1.0.0)**. This document extends the mechanisms of `gpu_arena` (`SPEC-1.0-HPC.md` §3) and of the move-only types (`own`, `Dma`, `GpuBuf`) to qubits: an extension that **enforces the no-cloning theorem at compile time** while supporting algorithms on many qubits (registers and for loops), large simulations (loading an external engine) and execution with few round trips to the device (automatic batching of commands). The Japanese version is `SPEC-1.0-QPU.ja.md`.

| Addition | In the source | Section |
| --- | --- | --- |
| A table of qubits and its types | `qpu_arena @q: Qubit[N];`, `Qubit<@q>`, `QReg<@q, N>`, `QpuFence<@q>` | §1 |
| Gates and measurement on single qubits (the no-cloning theorem enforced) | `@q.h(&mut a)`, `@q.cx(&mut a, &mut b)`, `@q.measure(a)`, `@q.reset(a)` | §2 |
| Quantum registers (indexed gates and for loops) | `@q.alloc_reg(N)`, `@q.h_at(&mut r, i)`, `@q.cx_at(&mut r, i, j)`, `@q.measure_reg(r)`, `@q.reset_reg(r)` | §3 |
| The automatic reset at scope exits, and its warning | F2714 | §4 |
| Batch circuit runs (asynchronous offload to a QPU) | `@q.dispatch(circuit, shots)`, `@q.reclaim(f)`, `@q.reclaim_wait(f)` | §5 |
| The command queue (automatic batching) and the platform API | `f20_qpu_cmd_t`, the six `fascon_plat_qpu_*` hooks | §6, §7 |
| The state-vector simulator on the PC and external engines | `bsp/host`, `FASCON_QPU_SEED`, `FASCON_QPU_LIB` | §8 |
| The stub | `--qpu=off` (F2713), `#[allow(qpu_stub)]` | §9 |

## 0. Invariants (quality gates)

| Gate | How it is checked |
| --- | --- |
| The generated C of existing programs that do not use qpu_arena does not change by a single byte (comments and whitespace aside) | `python3 tools/compare_c.py` (against `tests/golden_c.json`). In addition, the 266 programs of `examples/`, `tests/`, `bench/`, `lib/` and `boards/` were compiled with the compiler from before this addition in 15 modes (default, `--columns mirrored / off`, `--nontemporal on`, `--fast-math`, `--gpu=off`, `--gc=off`, `--qpu=off`, `--target rtos / generic-os / hpc / i686 / armv7m / x86_64 / aarch64`): generated C, error and warning codes and the strict form are all the same |
| No lifetimes, generics, raw pointers, `unsafe` or 0.1-only syntax are added; the new keywords are contextual | `qpu_arena` only at the start of an item, in the form `qpu_arena name:`. `Qubit`, `QReg` and `QpuFence` yield to a struct of the same name. The `<@q>` of `Qubit<@q>` is an arena argument like that of `Id<@a>`, and the `8` of `QReg<@q, 8>` is a compile-time integer like the length of an array (`[T; 8]`); neither is a type argument. The attribute is an ordinary `#[..]` (`#[allow(qpu_stub)]`) |
| Zero external crates | `Cargo.toml` still has no dependencies. Large simulators are reached by loading a shared library at run time, `FASCON_QPU_LIB` (§8) |
| The generated C calls platform hooks only | The generated C contains no quantum SDK, thread API or inline assembly. The way to the device is `f20_qpu_*` of the runtime and then the six `fascon_plat_qpu_*` hooks only (§7). `tests/run_tests.py` checks the generated C and the QPU section of the runtime |
| New codes go into the dictionary, rules and fixes | F2710–F2715 in `data/dictionary.json` (Japanese and English), `data/rules.json` and `data/fixes.json`; the reused F0382 and F0499 got the qubit and register cases in their text. `python3 tools/sync_dictionary.py && python3 tools/check_dictionary.py` |
| Package safety label | `scan_text` of `src/pkg.rs` classifies `qpu_arena`, `Qubit`, `QReg` and `QpuFence` as "Quantum / QPU offload" |
| Strict form round trip | `--emit-strict-fascon` keeps `qpu_arena name: Qubit[N];`, `#[allow(qpu_stub)]`, `Qubit<..>`, `QReg<.., N>`, `QpuFence<..>` and the `&mut` of gates, and compiling the strict form again gives the same C |
| Opt-out | `--qpu=off` (FASCON_QPU=off): a stub that uses neither the simulator nor an external library (§9) |

## 1. Declarations and types

### 1.1 `qpu_arena`

```fascon
qpu_arena @qpu:;             // without a capacity it manages the maximum, 4096 qubits
qpu_arena @lab: Qubit[64];   // a table of 64 logical qubits (the capacity is 1 to 4096: F2710)
qpu_arena @aux: [8];         // the element name may be left out
```

- The capacity is the **number of logical qubits**: a single qubit counts 1 and a register `QReg<@q, N>` counts N, and an allocation that would exceed the capacity in total gives None. The device (16 qubits for the PC simulator) need not have that many; when the device has no room, the allocation gives None too.
- A slot holds the **device qubit number and count** the platform layer assigned (a u64 `[count 32 | number 32]`). There is no way for the CPU to read or write a slot (`@q[h]` and `for id in @q` are F2711): a qubit state becomes a classical value only through measurement.
- The table is a generational table like an ordinary arena (`.bss.fascon_arena`) with one instance for all cores (as with gpu_arena and dma_arena on multicore; touching it from two roots needs `critical`: F2601). It is never turned into columns (full SoA or mirrored columns).
- It cannot be written in an EL0 user program (F2803).

### 1.2 `Qubit<@q>` and `QReg<@q, N>`: move-only qubits

```fascon
let q0: Qubit<@qpu> = @qpu.alloc().unwrap();         // a single qubit (|0>)
let q1: Qubit<@qpu> = @qpu.alloc().unwrap();
let reg: QReg<@qpu, 8> = @qpu.alloc_reg(8).unwrap();  // a register of 8 contiguous qubits (|00000000>)
```

- `@q.alloc()` returns `Option<Qubit<@q>>` and `@q.alloc_reg(N)` returns `Option<QReg<@q, N>>`. N is a compile-time integer (a literal or an integer static) from 1 to 4096 and at most the table capacity (F2710; a register larger than the capacity could never be allocated, so this stops at compile time).
- Both are **affine types** (move-only, released automatically at scope exits). They **cannot be copied and have no `.clone()`** (F0599: the no-cloning theorem). Passing by value, `let b = a;`, measurement and reset move them, and use after a move is F0382.
- They **cannot be stored** (F2712): they may live only in locals, parameters, return values and Options / arrays of them. In a struct field (`#[wire]` and `#[stable_abi]` included), an arena element (shared arena and gc_arena included), an own, a channel or a static, a wire format, an ABI, a shared table or the GC would let two places reach the same qubit. They cannot cross an `extern "C"` boundary either (F3601).
- Gates borrow the qubit (register) with `&mut`. A gate changes the state on the device, not the value of the handle, so `let q` (without mut) is fine (as with a `bind_mmio` handle). The `&mut` marks exclusivity.
- Qubits and registers that leave their scope without measure or reset are reset to |0> and returned (§4; warning F2714).
- `q.index()` returns the slot index (u32) and does not read the state.

### 1.3 `QpuFence<@q>`: a ticket for a circuit run

A copyable 64-bit value `[number 32 | index 32]` (the running number of the dispatch and the position in the job table). Only dispatch makes one; there is no way to make one from an integer (F2711).

## 2. Gates and measurement on single qubits

```fascon
@qpu.h(&mut q0);                                // Hadamard
@qpu.x(&mut q0);                                // Pauli X
@qpu.rz(&mut q0, 1.5707963);                    // rotation (the angle is f64)
@qpu.cx(&mut q0, &mut q1);                      // controlled NOT (q0 = control, q1 = target): entanglement
let m0: u8 = @qpu.measure(q0);                  // q0 ends here and becomes a classical bit 0 / 1
let m1: u8 = @qpu.measure(q1);
// @qpu.x(&mut q0);                             // F0382: a measured qubit is gone
// @qpu.cx(&mut q1, &mut q1);                   // F0499: a controlled gate on itself amounts to cloning
```

| Method | Arguments | Meaning (matrices in the computational basis \|0>, \|1>) |
| --- | --- | --- |
| `h` `x` `y` `z` | `&mut q` | H = [[1, 1], [1, -1]] / √2, Pauli X, Y, Z |
| `s` `sdg` `t` `tdg` | `&mut q` | S = diag(1, i), S†, T = diag(1, e^(iπ/4)), T† |
| `rx` `ry` `rz` | `&mut q, θ: f64` | RX(θ) = [[c, -is], [-is, c]], RY(θ) = [[c, -s], [s, c]] (c = cos θ/2, s = sin θ/2), RZ(θ) = diag(e^(-iθ/2), e^(iθ/2)) |
| `p` | `&mut q, θ: f64` | phase P(θ) = diag(1, e^(iθ)) |
| `cx` `cy` `cz` | `&mut control, &mut target` | controlled X, Y, Z |
| `swap` | `&mut a, &mut b` | swap |
| `cp` `crz` | `&mut control, &mut target, θ: f64` | controlled P(θ) and RZ(θ) |
| `measure` | `q` (by value) | measure in the computational basis for a u8 0 / 1; the state collapses to the result, and the qubit returns to \|0> and goes back (q ends) |
| `reset` | `q` (by value) | return to \|0> without reading and give it up (q ends) |
| `alloc` | none | `Option<Qubit<@q>>` (\|0>) |
| `len` / `capacity` | none | the number of qubits held (a register counts N) / the capacity (usize) |

Other names (`cnot`, `hadamard`, `free`, ...) are F2710 (quick fixes offer `cx`, `h` and `reset`).

### 2.1 Where the no-cloning theorem is enforced

| Code | Result | Why |
| --- | --- | --- |
| `@q.measure(a); @q.x(&mut a);` | F0382 | measurement (and reset and hand-off) moves the qubit away |
| `@q.cx(&mut a, &mut a)`, `@q.swap(r, r)` with a `&mut` parameter `r` | F0499 | one call borrows the same qubit `&mut` twice (a controlled gate on itself = cloning) |
| `@q.cx_at(&mut r, i, i)`, `@q.cz_at(&mut r, 2, 2)` | F2715 | control and target are one qubit inside a register (§3); equal at run time: panic 0x0014 |
| `let b = a.clone();` | F0599 | qubits and registers have no clone |
| `fn f(r: &mut Qubit<@q>) { @q.measure(r) }` | F0507 | a borrowed qubit belongs to its owner; take it by value to consume it (measure_reg of a register likewise) |
| `fn f(a: &Qubit<@q>, b: &Qubit<@q>) { @q.cx(a, b) }` | F0596 | two shared references may point at one qubit, so gates take `&mut` only |
| storing in a struct, an arena, an own, a channel or a static | F2712 | the qubit would go where the move checker cannot follow |
| mixing qubits of different qpu_arenas, `Qubit<an ordinary table>`, `for`, `@q[h]` | F2711 | a qubit is typed by its table; reading a slot would be an observation |

With an Option **place** as the scrutinee, as in `if let Some(q) = slot`, `q` is bound as a reference to the place; to measure it, take it out first with `if let Some(q) = slot.take()` (as with own; passing it on by value from the reference is F0507 / F0515). At run time, stale handles (which should never arrive) and two-qubit gates on one qubit also stop with `FASCON PANIC 0x0015` (defense in depth).

## 3. Quantum registers `QReg<@q, N>` (indexed gates and for loops)

Array elements cannot be taken out by value (F0507), so looping over an array of qubits is awkward. A register groups N contiguous qubits under one handle: **the whole register is borrowed `&mut` while gates pick qubits by index**. Algorithms on many qubits, such as the quantum Fourier transform, become ordinary for loops.

```fascon
let reg: QReg<@qpu, 8> = @qpu.alloc_reg(8).unwrap();
for i in 0..8 {
    @qpu.h_at(&mut reg, i);                   // H on qubit i of the register (the range is checked at run time)
}
@qpu.cx_at(&mut reg, 0, 1);                   // control 0, target 1
@qpu.cp_at(&mut reg, 3, 0, 0.785398);         // gates with an angle take it after the indices
let bits: u64 = @qpu.measure_reg(reg);        // measure the whole register and consume it: the result of qubit i in bit i
// or @qpu.reset_reg(reg); to give it up without reading
```

| Method | Arguments | Meaning |
| --- | --- | --- |
| `alloc_reg` | `N` (a compile-time integer) | `Option<QReg<@q, N>>`: N contiguous qubits in \|0..0>; N is 1 to 4096 and at most the capacity (F2710) |
| `<gate>_at` (`h_at` `x_at` ... `rz_at` `p_at`) | `&mut r, i [, θ]` | a one-qubit gate on qubit i of the register |
| `cx_at` `cy_at` `cz_at` `swap_at` `cp_at` `crz_at` | `&mut r, control, target [, θ]` | a two-qubit gate on two qubits of the register |
| `measure_reg` | `r` (by value) | measure the whole register for a u64 (qubit i → bit i); at most 64 qubits (larger registers are F2710); r ends |
| `reset_reg` | `r` (by value) | return all of it to \|0..0> without reading and give it up; r ends |

- An index is an integer expression of any integer type (a for-loop variable can be passed as is). Its range (0 to N-1) is checked at run time, with `FASCON PANIC 0x000C` outside (as for arrays); a constant out of range is F0608 at compile time.
- **Control and target of a two-qubit gate**: the same constant, or the same variable (`cx_at(&mut r, i, i)`), is F2715. When indices computed at run time happen to be equal, the run stops with `FASCON PANIC 0x0014` before anything reaches the device (the same number as gpu_arena device failures). This is the check of F0499 for single qubits, done on the indices inside a register.
- Mixing up a register and a single qubit is F2711 (`@q.measure(reg)` says to use measure_reg, `@q.h(&mut reg)` says to use h_at).
- Lend a register to a function as `r: &mut QReg<@q, 4>` and hand it over for good as `r: QReg<@q, 4>`; N is part of the type (a different N does not match).

## 4. The automatic reset at scope exits and warning F2714

When a local or parameter holding a Qubit or QReg leaves its scope without measure, reset or a hand-off, the destructor (the clean-up at the scope exit, the same mechanism as for own, Dma and GpuBuf) resets the qubits to |0> and gives the slot and the device qubits back. **The same holds on paths that leave through an early return, `?`, break or continue**, so qubits never leak.

```fascon
fn maybe_measure(early: bool) -> u64 {
    let r = @qpu.alloc_reg(4).unwrap();      // F2714 (warning): r leaves unmeasured on the early path
    @qpu.h_at(&mut r, 0);
    if early {
        return 99;                           // r is reset_reg-ed automatically here
    }
    @qpu.measure_reg(r)
}
```

The unmeasured state is lost, though (an entangled partner collapses then), and this is often an unintended leftover, so the compiler issues **warning F2714**.

- The warning is reported at the declaration, with the exit (`}`, return, `?`, break, the end of an arm) in a note. It is issued when the qubits may still be held on some path (a forward dataflow tracks "may hold", and joins take the union).
- Covered: the end of a function or block, early returns, the error return of `?`, break, continue, the end of an `if let` / `match` arm (qubits bound by value), an assignment to a variable that holds qubits (the previous ones), and a statement value thrown away, `@q.alloc().unwrap();`.
- Not covered: `Option<Qubit<..>>` places (they may be None at run time), unreachable code, and qubits already measured, reset or handed off.
- When the result is not needed, writing `@q.reset(q)` (`@q.reset_reg(r)` for a register) before leaving makes the intent explicit and the warning goes away. A quick fix inserts that line before the exit (the language server, and `fascon explain file --line N --code F2714`).

## 5. Batch circuit runs (asynchronous offload to a QPU)

```fascon
qpu_arena @qpu: Qubit[64];
extern "C" fn bell_count(k: u32) -> u32;   // results counted by the circuit file
static BELL: u32 = 1;

fn main() {
    let f: QpuFence<@qpu> = @qpu.dispatch(BELL, 1000);   // 1000 shots to the QPU (no waiting)
    while !@qpu.reclaim(f) {                              // a non-blocking check: true once done
        // classical work goes on
    }
    @qpu.reclaim_wait(f);                                 // wait until done (the Sleep effect)
    print_int(bell_count(0) as i64);
}
```

- `dispatch(circuit: u32, shots: u32) -> QpuFence<@q>`, `reclaim(f) -> bool` (no waiting) and `reclaim_wait(f)` (waits; the Sleep effect: F2603 inside `critical`, a parallel scan or a function reachable from an interrupt handler, F3203 inside `rcu_read` or `#[trap]`; the body of `atomic { }` is a single assignment, so writing it there is the existing F3201). They take no qubit handle, so they are independent of the interactive qubits. `reclaim_wait` sends the command queue (§6) before it waits.
- The job table has 64 entries per qpu_arena, and the n-th dispatch uses entry (n - 1) % 64. The previous job there is waited for before reuse, so a ticket whose entry was reused is always finished (reclaim on it gives true). reclaim gives the same answer however often it is asked.
- Circuits are written in C in `<name>.qpu.c` next to the source and registered with `FASCON_QPU_CIRCUIT(id)` (`fascon run` builds it along: precompiled circuits). A circuit is called once per shot, and the register starts from |0..0> on every shot. Qubits are numbered 0 to 15 and driven with `fascon_qpu_job_gate1 / gate2 / measure`, or with `fascon_qpu_job_batch`, which runs an array of commands at once. Results are counted in variables of the circuit file and handed to Fascon by an `extern "C"` function (the worker publishes its progress with release and reclaim reads it with acquire, so they are visible after true).

```c
#include "fascon2_rt.h"
static uint32_t counts[4];
FASCON_QPU_CIRCUIT(1) {
    fascon_qpu_job_gate1(job, FASCON_QPU_H, 0u, 0.0);
    fascon_qpu_job_gate2(job, FASCON_QPU_CX, 0u, 1u, 0.0);
    const uint8_t a = fascon_qpu_job_measure(job, 0u), b = fascon_qpu_job_measure(job, 1u);
    counts[(a << 1) | b]++;
}
uint32_t bell_count(uint32_t k) { return counts[k & 3u]; }
```

## 6. Automatic batching with a command queue

On a real QPU, sending gates one by one makes the round trips take longer than the computation. So the runtime (`runtime/fascon2_rt.h`) keeps a **command queue** per qpu_arena (`F20QpuQueue`, `FASCON2_QPU_QUEUE` = 256 entries; a ring that restarts at each send), and gates go into the queue instead of reaching the device at once.

- **When it is sent**: when `measure`, `measure_reg` or `reclaim_wait` is called, and when the queue is full. `fascon_plat_qpu_flush_batch` is then called once and the device runs all queued commands. To keep the order it is also sent before a register reset (`reset_reg` and scope exits) and when an alloc finds no room while qubits given back by queued RESETs are waiting.
- **Feed-forward written with if**: the result of a measurement comes back right after the send, so classical branches such as `if @q.measure(a) == 1 { @q.x(&mut b); }` stay plain code; the gates after the branch join the next batch.
- Measuring a single qubit is "queue MEASURE, send, read the result, queue the RESET that gives the qubit back", and the RESET rides the next batch. Resetting a single qubit (`reset` and scope exits) only queues a RESET. `measure_reg` puts N MEASUREs into one batch (the queue holds at least 64 so that they fit) and then gives the register back with `fascon_plat_qpu_reset_range`.
- Like the one table for all cores, the queue of a qpu_arena is protected by the rules of F2601 (`critical`). On the stub (§9) the queue keeps no commands.

Example (`tests/qpu/plugin.fsc` run on the sample engine for `FASCON_QPU_LIB`): 40 gates on a 40-qubit register, X, CX and SWAP on two qubits with two measurements, and 10 X gates plus measure_reg on a 20-qubit register become **4 sends (77 commands)** and 2 reset_range calls.

## 7. The platform API

The generated C calls `f20_qpu_*` of the runtime, which calls only these six hooks (declared only under `FASCON2_QPU`):

```c
typedef struct {
    uint16_t op;      /* the kind (upper 8 bits) | the gate number (lower 8 bits) */
    uint16_t q0;      /* a device qubit (the control of a two-qubit gate) */
    uint16_t q1;      /* the target of a two-qubit gate */
    double   param;   /* the angle (0.0 for gates without one) */
} f20_qpu_cmd_t;

uint32_t fascon_plat_qpu_alloc(uint32_t qpu_id, uint32_t count);   /* count = 1 (Qubit) or N (QReg); the first of count contiguous qubits, FASCON_QPU_NONE when there is no room */
void     fascon_plat_qpu_flush_batch(uint32_t qpu_id, const f20_qpu_cmd_t *cmds, uint32_t len, uint8_t *out_meas);
void     fascon_plat_qpu_reset_range(uint32_t qpu_id, uint32_t base_idx, uint32_t count);   /* back to |0> and back to the device */
int      fascon_plat_qpu_dispatch(uint32_t qpu_id, uint32_t circuit_id, uint32_t shots, uint64_t *out_fence);  /* 0 = queued */
int      fascon_plat_qpu_poll(uint64_t fence);                                              /* nonzero once done */
void     fascon_plat_qpu_wait(uint64_t fence);
```

| Kind of `op` | Meaning |
| --- | --- |
| `FASCON_QPU_OP_GATE1` (0x0100) \| gate | a one-qubit gate on q0 (`FASCON_QPU_H`(1) to `FASCON_QPU_P`(12)) |
| `FASCON_QPU_OP_GATE2` (0x0200) \| gate | a two-qubit gate with q0 = control and q1 = target (`FASCON_QPU_CX`(32) to `FASCON_QPU_CRZ`(37); SWAP is symmetric) |
| `FASCON_QPU_OP_MEASURE` (0x0300) | measure q0 in the computational basis and store the result (0 / 1) in `out_meas[k]` at the same position; the state collapses to it |
| `FASCON_QPU_OP_RESET` (0x0400) | return q0 to \|0> and give it back to the device (the next alloc may use it) |

- `qpu_id` is the qpu_arena number (`ARENA_<name>_QPU_ID`, from 0 in declaration order). Commands hold device numbers in 16 bits, so the runtime never uses numbers past 65536.
- A board package (which defines `FASCON2_BOARD_QPU`) or another backend can replace these six without changing the compiler. On bare metal without a QPU layer (`FASCON2_QPU_STUB`) the runtime becomes the stub (the behaviour of §9) and calls no hook.

## 8. The PC simulator and external engines (`bsp/host/fascon2_plat_host.c`)

### 8.1 The built-in state-vector simulator (16 qubits, no dependencies)

- At most **16 qubits**. The state is 2^16 = 65,536 complex amplitudes (arrays of doubles for the real and imaginary parts, about 1 MiB together), **allocated at the first alloc** (a qpu_arena that is declared but never used takes no memory; the register of batch circuit runs is allocated at the first dispatch). No external library is used (not even the math functions of the C library).
- Speed: nq = the largest assigned qubit number + 1, and only the amplitudes in [0, 2^nq) are processed (the qubits above are |0>). Contiguous free qubits are assigned from the lowest numbers, and nq shrinks as the top ones are freed.
- The qubits of every qpu_arena share one register (qubits of different tables are never joined by a gate, so they stay in a product state), and the hooks run one at a time under a lock (safe when different tables are used from different cores at once). Allocations past 16 qubits give None.
- Measurement picks 0 / 1 with p1 = Σ |amplitude|^2, zeroes the amplitudes that disagree and renormalizes by 1 / √p. A reset (returning a qubit) measures it and applies X when it was 1.
- **The seed**: splitmix64. With the environment variable `FASCON_QPU_SEED` (decimal or 0x hex) every run gives the same sequence of measurements. sin / cos / sqrt are computed without the C library, so the **bits agree across operating systems and CPUs** (checked on x86-64, i686 and armv7). Without it the seed comes from the OS (/dev/urandom) and the clock.
- Batch circuit runs: dispatch queues the job in a FIFO (256 entries), and one worker thread runs it on a register of its own. A fence is a number counting from 1; the count of finished jobs is stored with release and poll loads it with acquire. At exit (exit or panic) the queued work is finished first.
- It is an ideal simulation without noise (no decoherence, no gate errors).

### 8.2 External engines (`FASCON_QPU_LIB`)

Larger computations of 17 qubits or more, simulators on a GPU and drivers for cloud devices are **loaded as a shared library at run time**. Nothing is added on the Fascon side (Cargo.toml, generated C).

```sh
FASCON_QPU_LIB=/path/to/libqpu_backend.so fascon run main.fsc     # Linux (.dylib on macOS)
set FASCON_QPU_LIB=C:\path\to\qpu_backend.dll                      # Windows (LoadLibrary)
```

- The library exports functions with **the same names and shapes** as §7: `fascon_plat_qpu_alloc`, `fascon_plat_qpu_flush_batch` and `fascon_plat_qpu_reset_range` are required; `fascon_plat_qpu_dispatch`, `_poll` and `_wait` are optional as a set of three (without them batch circuit runs stay on the built-in worker and simulator). Only the layout of `f20_qpu_cmd_t` and the values of `op` are the contract; the library need not even read the header (`tests/qpu/plugin_backend.c` is a sample).
- At the first alloc (or dispatch) it is loaded with `dlopen` on Linux / macOS and `LoadLibraryA` on Windows, and one line `[host] qpu: FASCON_QPU_LIB=...` goes to stderr. When it cannot be loaded or lacks functions, the run stops with the reason and `FASCON PANIC 0x0015` (falling back to the built-in simulator silently would change the number of usable qubits and more).
- Calls into the loaded library also run one at a time under the same lock as the built-in simulator.
- On Linux with glibc older than 2.34, `fascon run` retries the link with `-ldl` (dlopen lives in a separate library there).

## 9. `--qpu=off` and `#[allow(qpu_stub)]`

`--qpu=off` (FASCON_QPU=off) defines `FASCON2_QPU_OFF`. The runtime becomes a stub, calls no `fascon_plat_qpu_*` hook, and neither the simulator nor the loading of external libraries is linked (no overhead).

| Operation | Stub |
| --- | --- |
| alloc / alloc_reg | the slot number doubles as the device number (allocations succeed up to the capacity) |
| gates | do nothing (nothing is queued either) |
| measure / measure_reg | always 0 |
| dispatch | runs the registered circuit `shots` times in place on the calling core, on a stub register (gates do nothing, measurements give 0), and completes at once |

The compiler warns once per qpu_arena (F2713). If running on the stub is intended (in CI, say), `#[allow(qpu_stub)]` on that qpu_arena lifts the warning (the quick fix inserts it).

## 10. Errors and warnings

| Code | Severity | When |
| --- | --- | --- |
| F2710 | error | a qpu_arena capacity or the N of a `QReg` outside 1 to 4096, a register larger than the table capacity, measure_reg of a register of more than 64 qubits, or a quantum gate or operation that does not exist |
| F2711 | error | a `Qubit` / `QReg` / `QpuFence` of another qpu_arena mixed in, a single qubit and a register mixed up, an integer or another value passed instead of a ticket, `Qubit<@a>` for a table that is not a qpu_arena, `for id in @q`, `@q[h]` |
| F2712 | error | a `Qubit` / `QReg` stored in a struct (`#[wire]` and `#[stable_abi]` included), an arena element (shared arena and gc_arena included), an own, a channel or a static |
| F2713 | warning | a program with a qpu_arena compiled with `--qpu=off` (lifted by `#[allow(qpu_stub)]`) |
| F2714 | warning | a `Qubit` / `QReg` left its scope without being consumed by measure / reset and was reset automatically (§4) |
| F2715 | error | a two-qubit gate on a register whose control and target are the same constant or the same variable (equal at run time: panic 0x0014) |
| F0382 | error (reused) | a qubit or register used after measure / measure_reg, reset / reset_reg or a hand-off |
| F0499 | error (reused) | the same qubit passed `&mut` twice to a two-qubit gate |
| F0608 | error (reused) | a constant index of an `_at` gate outside the register |
| F2603 / F3203 | error (reused) | `reclaim_wait` (the Sleep effect) called inside `critical`, a parallel scan or a function reachable from an interrupt handler (F2603), or inside `rcu_read` or `#[trap]` (F3203) |

| Panic | When |
| --- | --- |
| `FASCON PANIC 0x0014` | a two-qubit gate on a register whose control and target indices are equal at run time |
| `FASCON PANIC 0x000C` | an index of an `_at` gate outside the register (as for arrays) |
| `FASCON PANIC 0x0015` | a stale qubit handle, a two-qubit gate on one qubit (normally stopped by F0499 first), a batch circuit run that cannot be queued, or a `FASCON_QPU_LIB` that cannot be loaded |

## 11. Reports and tools

- `fascon regions`: the line `arena qpu  Qubit[64]` shows what a slot holds (the device number and count), when the command queue is sent, the hooks used (`fascon_plat_qpu_alloc / flush_batch / reset_range / dispatch / poll / wait`) and the move-only promise.
- Package safety label: `qpu_arena`, `Qubit`, `QReg` and `QpuFence` are "Quantum / QPU offload".
- Generated C: qubits and registers are represented like ordinary Ids (0 = None) and tickets as uint64_t. Gates become readable calls such as `arena_<name>_gate1(FASCON_QPU_H, q0, 0.0)` and `arena_<name>_gate2_at(FASCON_QPU_CX, r, 8u, i, j, 0.0)`, and the latch is checked before anything goes to the device (commit points).
- The language server and `fascon fix`: the quick fixes of §12. `fascon explain` gives the mathematical explanations of F2710–F2715 (`data/rules.json`); warnings (F2713, F2714) are explained too when picked with `--line` or `--code`.
- VS Code extension: highlighting of `qpu_arena`, `Qubit`, `QReg` and `QpuFence`, and the snippets `qpu_arena`, `bell`, `qreg`, `qdispatch` and `FASCON_QPU_CIRCUIT`.

## 12. Quick fixes (`data/fixes.json`)

| Code | Fix |
| --- | --- |
| F2710 | set the capacity to 64 (`Qubit[N]` → `Qubit[64]`); `cnot` → `cx`, `hadamard` → `h`, `phase` → `p`, `cphase` → `cp`, `free` → `reset` |
| F2711 | for the handle of an ordinary table, `Qubit<a>` → `Id<a>` |
| F2712 | store the measured classical bit instead of the qubit (`Qubit<..>` → `u8`) |
| F2713 | insert `#[allow(qpu_stub)]` before the qpu_arena |
| F2714 | insert `@q.reset(q);` (`@q.reset_reg(r);` for a register) before the scope exit (`}`, return, the end of an arm); a qubit thrown away as a statement value becomes `@q.reset(@q.alloc().unwrap())` |
| F2715 | target the next qubit (`i, i` → `i, i + 1`) |

Fixes are verified by recompiling.

## 13. Tests

- `tests/ok/qpu_bell_state.fsc` (+ `qpu_bell_state.qpu.c`): 256 Bell-pair correlations, a GHZ state, gate identities (HZH = X, T^4 = Z, RX(π), controlled gates and more), lending to and handing over to functions, Option places and take, the reset at the end of a scope, the 16-qubit limit, and batch circuit runs (non-blocking reclaim, reclaim_wait, more than one round of the job table). The output does not depend on the seed. The output with `--qpu=off` is `qpu_bell_state.off.expected`.
- `tests/ok/qpu_qft_reg.fsc`: the quantum Fourier transform and its inverse on `QReg<@qpu, 4>` (all 16 values of x always come back), a GHZ state on an 8-qubit register through for-loop indices, and the automatic release of a register left unmeasured by an early return (100 rounds leak nothing; F2714 is issued).
- `tests/qpu/seed.fsc`: the same `FASCON_QPU_SEED` gives the same sequence (the same bits on x86-64, i686 and armv7) and another seed another one.
- `tests/qpu/drop_warn.fsc`: the four lines of F2714 (early return, end of main, if-let arm, statement value), and no warning after measurement, reset_reg or a hand-off.
- `tests/qpu/self_index.fsc`: control and target indices equal at run time give `FASCON PANIC 0x0014`.
- `tests/qpu/plugin.fsc` + `plugin_backend.c`: with `FASCON_QPU_LIB` a shared library takes over (a 40-qubit register, 4 sends of 77 commands); a library that cannot be loaded gives panic 0x0015.
- The qpu_arena section of `tests/run_tests.py`: the generated C and the runtime use only the six `fascon_plat_qpu_*` hooks and gates are only queued, ASan + UBSan and TSan (Bell pairs and registers), `-Werror` with gcc / clang (simulator and stub), `--qpu=off` (F2713, no simulator linked), `#[allow(qpu_stub)]`, regions and the package label.
- `tests/err/`: `f0382_qpu_use_after_measure.fsc`, `f0382_qpu_use_after_reset.fsc`, `f0382_qpu_reg_use_after_measure.fsc`, `f0499_qpu_self_cnot.fsc`, `f0499_qpu_self_swap_reborrow.fsc`, `f0507_qpu_measure_borrowed.fsc`, `f0507_qpu_reg_measure_borrowed.fsc`, `f0596_qpu_gate_shared_ref.fsc`, `f0599_qpu_clone.fsc`, `f0608_qpu_reg_index_const.fsc`, `f2603_qpu_wait_in_critical.fsc`, `f2603_qpu_wait_in_irq.fsc`, `f2710_qpu_capacity.fsc`, `f2710_qpu_unknown_gate.fsc`, `f2710_qpu_reg_size.fsc`, `f2710_qpu_reg_measure_wide.fsc`, `f2711_qpu_*.fsc` (6 files), `f2712_qpu_*.fsc` (6 files), `f2715_qpu_reg_self_cnot.fsc`, `f2715_qpu_reg_const_same.fsc`, `f3203_qpu_wait_in_rcu.fsc`.
- The strict form round trip is checked like for the other files of `tests/ok`. On Windows (under Wine), the register program and `FASCON_QPU_LIB` (a DLL loaded with LoadLibrary) gave the same output.

## 14. Scope of the guarantees and limits

- Only the PC state-vector simulator, the stub and the sample engine (`plugin_backend.c`) were exercised; nothing ran on a real QPU or a vendor SDK. The QPU layer of a board is added by the user through the hooks of §7.
- The built-in simulator is an ideal computation without noise, with up to 16 qubits at a time. The table capacity (up to 4096) is the number of logical qubits, and a device need not have that many (alloc gives None when it runs short).
- The move and borrow checks of qubits follow local bindings, as for the other move-only types; that is why storing them is forbidden (F2712). Multicore and interrupt safety follow the same rules as the other tables shared by all cores (F2601, F2603).
- F2714 reports qubits that may be held when leaving on some path; no qubit leaks even without the warning (the destructor always gives them back).
