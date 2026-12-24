# Fascon 1.0

**English** | [日本語](#日本語)

Fascon is a Rust-like language with **no lifetime annotations**. Its memory safety is checked at compile time, and it compiles to readable C that GCC and Clang optimize well. Version 1.0 adds arenas with generation-tagged Ids, `own T` trees and fixed-address MMIO regions, and boots a small GUI kernel on AArch64 with no BIOS.

![A window with two buttons, drawn by a Fascon kernel on BIOS-less QEMU](docs/images/gui-frame1.png)

```rust
type ProcessId<@a: Process> = Id<@a>;          // an Id coloured by its arena: 32 bits, the split is the compiler's job

struct Process {
    pid: u32,
    parent: Option<ProcessId<@process>>,        // cycles are Ids, never references
    first_child: Option<ProcessId<@process>>,
    next_sibling: Option<ProcessId<@process>>,
}
arena @process: Process[64];                    // a static table in .bss

#[framebuffer]
mmio @fb: [[u32; 800]; 600] at 0x4800_0000;     // VRAM: the shape is the type, no raw pointers, no unsafe

struct Window { title: Str, ok: own Button, cancel: own Button }   // one allocation, freed in one go
```

## Extensions (same version 1.0): one language for BIOS, OS, GUI and applications on x86_64 and AArch64

```rust
fn main() {
    let task = create_process(100);              // no type annotations: inferred as Id<pcb_table>
    pcb_table[task].state = 1;                   // no `@`: the generation-verified .get_mut(task)
    com1 = b;                                    // port_io: x86_64 `out dx, al`, AArch64 → PL011 MMIO
    let data = own_alloc(Block);                 // zero-filled own Block, freed at the end of the scope
}
fn create_process(pid: u32) -> Id<pcb_table> { pcb_table.alloc(Pcb { pid: pid, state: 0 }).unwrap() }
struct Pcb { pid: u32, state: u8 }               // declarations in any order (two-pass analysis)
arena pcb_table: Pcb[64];
bump_arena scratch: Node[256];                   // O(1) bulk release when the allocating function returns
port_io com1 at_port 0x3f8;
```

- **Type inference** without annotations (F0282 eradicated), **names without `@`**, **free declaration order** (F2104 only for names declared nowhere).
- **bump_arena**: allocation advances a top; every exit of the allocating function rewinds it with one store. Ids are 64-bit generation-tagged, so a stale Id is still caught.
- **port_io**: the x86 I/O port space, separate from MMIO. `--target x86_64` emits `in` / `out`; `--target aarch64` remaps to MMIO (COM1 → the PL011).
- **own_alloc(T)**: dynamic allocation by type name, no generics; own children are zero-filled and packed into the same block.
- **Automatic reframing** (`#![reframing(rust)]` or `--reframing=rust`): ordinary Rust syntax (`static mut` + `#[link_section]`, `arena!` / `bump_arena!` / `port_io!` / `own_alloc!`, `println!` formatting, `unsafe`, `pub`, char literals, lifetimes, `while let`) is rewritten into Fascon and checked by Fascon's rules. `--emit-strict-fascon` writes the fully typed, desugared "functional-safety review" form, which compiles back to the same C.
- **Virtual BIOS**: `fascon bios app.fsc` builds a QEMU `-bios` image for x86_64 (reset vector → long mode → kernel) and for AArch64 (flash → RAM) from one source; `fascon qemu app.fsc --target x86_64` boots it.
- **Speed unchanged**: existing programs compile to the same C as 1.0.0 (`tools/compare_c.py`).
- **32-bit targets** (December 2026): `--target i686 | armv7 | armv7m | armv6m | riscv32` makes C for ILP32 CPUs (4-byte pointers, the same 32-bit Ids with up to 2^20 slots per arena, SSE2 / NEON or SWAR scan functions); filtered column updates pick a dense or sparse path per 64-slot word. See "32-bit targets" in [docs/SPEC-1.0.md](docs/SPEC-1.0.md).
- **Constant-time and post-quantum cryptography** (December 2026): `import crypto::ml_kem;` and friends bring SHA-3 / SHAKE, AES-256-GCM, ChaCha20-Poly1305, X25519, ML-KEM-768 / 1024 (FIPS 203), ML-DSA-65 (FIPS 204), the TLS 1.3 hybrid X25519MLKEM768 and a `#[stable_abi]` bridge to BearSSL / mbedTLS, all in pure Fascon (no heap, no recursion). Importing them turns on crypto mode: `#[secret]` values are tracked through ordinary code, `==` on secrets is constant-time, secret branches / indices / division / undeclared releases are errors (F3302, F3305–F3307), `select` and `declassify` are builtins, `random_bytes` reads the platform CSPRNG, and secrets are zeroed on every exit. Example: `examples/crypto_pqc.fsc` (a small TLS 1.3-style handshake with X25519MLKEM768 and ML-DSA-65). See "Constant-time cryptography" in [docs/SPEC-1.0.md](docs/SPEC-1.0.md).
- **Quantum programming** (December 2026): `qpu_arena @qpu:;` declares a table of up to 4096 logical qubits, handed out as move-only handles: single qubits (`Qubit<@qpu>`) and registers of N contiguous qubits (`QReg<@qpu, N>`), so the no-cloning theorem is checked at compile time: a qubit or register that was measured or reset cannot be used again (F0382), a controlled gate from a qubit to itself is F0499 (F2735 for the same index inside a register, panic 0x0014 when indices meet at run time), there is no `.clone()`, and qubits cannot be stored in a struct, an arena element, an own, a channel or a static (F2732). Registers take gates by index (`h_at(&mut reg, i)`, `cx_at(&mut reg, c, t)`) inside ordinary for loops and are measured at once (`measure_reg` gives a u64). Qubits left unmeasured are reset automatically at every scope exit, early returns included, with warning F2734. Gates are queued and sent in batches at measurements through the platform hooks `fascon_plat_qpu_*` (six of them); `fascon run` uses a built-in 16-qubit state-vector simulator (`FASCON_QPU_SEED` fixes its random numbers), `FASCON_QPU_LIB` loads a larger engine from a shared library at run time, and `--qpu=off` builds a stub (F2733). Examples: `examples/quantum_bell.fsc` (Bell and GHZ states and teleportation) and `tests/ok/qpu_qft_reg.fsc` (the quantum Fourier transform on a register). See [docs/SPEC-1.0-QPU.md](docs/SPEC-1.0-QPU.md).
- **Cell theory, photonic and quantum offload** (December 2026): `#[local_store(262144)] spe_arena @spe: Chunk[N];` reproduces the PPE / SPE model of the Cell Broadband Engine at the language level: chunks sized to a per-target local store (1 KiB to 16 MiB, checked at compile time, F2710), move-only `SpeBuf` / `SpeFence` handles, and `#[spe_kernel]` functions checked as pure computations over their chunk (F2712) that the generated C runs through static, 128-byte-aligned local-store lanes (no malloc, no threads). `photonic_arena` adds move-only optical modes and buses (`OptMode`, `OptBus<@o, N>`) consumed by photon detection, homodyne or quench (F2724 for the automatic quench, flow-sensitive), and `quantum_arena` puts the gates of `qpu_arena` plus `gate1` / `gate2`, `cnot` and `u3` behind one common plugin ABI, `include/fascon_accel_abi.h` (32-byte commands, nine hooks). `@q.bind_spe(@spe)` tiles quantum and photonic work to the local store: gate fusion and chunk parallelism, light-cone-overlapped mesh blocks and WDM chunks on virtual SPEs. `fascon run` brings a PC engine (dynamic cell partitioning for 64 qubits with local entanglement, a coherent / Fock photonic engine, seeds), plugins load at run time (`FASCON_PHOTONIC_LIB`, `FASCON_QPU_LIB`, `FASCON_SPE_LIB`; template `examples/accel_plugin_stub.c`), and `--spe=off`, `--photonic=off`, `--quantum=off` build stubs that also run without a C library on Cortex-M and RV32. Libraries: `quantum::bell_qft`, `quantum::cell_statevec`, `photonic::mesh`, `photonic::cell_mesh`. The qpu_arena codes moved to F2730–F2735. See [docs/SPEC-1.0-ACCEL.md](docs/SPEC-1.0-ACCEL.md) and the extension guide [docs/CONTRIBUTING.md](docs/CONTRIBUTING.md).
- **`seq`: sequences of compile-time steps** (December 2026): a deterministic, zero-overhead alternative to async / await with no heap, lifetimes, generics or closures. `seq drive_job(j: &mut Job) -> bool { 0 => { ..; next(1); } 1 => { ..; done(); } }` keeps its state in an ordinary integer (`&mut u8 / u16 / u32`, the `step` field of a struct, or `table[id].step` through `Id<table>`); each call runs the current step once, `next(K)` moves on and returns false, `done()` finishes and returns true. The compiler checks step numbers and targets (F2910–F2912), warns about steps unreachable from step 0 (F2913, breadth-first search) and rejects a seq that can never reach `done()` (F2914). It is one ordinary function: its effect is the union of its steps (a Sleep step called from an interrupt is F2603), no reference survives between steps (F0515), `fascon stack` proves its stack, and the C is a `switch (state)` jump table whose default stops with panic 0x0017 on a corrupted state. Filters on a state in a table scan a one-bit column. See [docs/SPEC-1.0-SEQ.md](docs/SPEC-1.0-SEQ.md).
- **C++ interop without becoming Carbon** (December 2026): C++ is not folded into the language. `fascon build --emit-cpp`
  (or `// fascon-emit: cpp`) writes the generated C as `<name>.fascon.cpp`, which g++ / clang++ compile with `-std=c++17` /
  `c++20 -Wall -Wextra -Werror` and which C++ projects can `#include` to call arena and seq functions inline from RAII
  wrappers; it differs from the C output by nine documented rewrites, and without the flag the C does not change by a byte.
  `tools/cpp_bridge.py` (Python standard library only, independent of the compiler) reads C++ headers and a JSON / TOML
  definition and makes the C++ glue and a Fascon module: C++ objects live in fixed slot tables built with placement new,
  Fascon holds only generation-tagged `Id<@cpp_Class>` (a stale Id stops with 0x000D before C++ is reached), POD structs
  cross as `#[stable_abi]` with `static_assert`ed layouts, `std::span` / pointer + length become zero-copy views, and C++
  exceptions become `Result<T, FaultError>`. `extern "C"` imports now take call-scoped views and `f32` / `f64`. Example:
  `examples/cpp_interop/`. See [docs/CPP-INTEROP.md](docs/CPP-INTEROP.md).
- **Local recovery with `catch_fault`** (December 2026, no new syntax): a `catch_fault` section that allocates from a
  `bump_arena` (also through the functions it calls), places an `own` in the frame region or makes owns and move-only
  handles now rewinds all of it in O(1) when it returns `Err(FaultError)`: the bump tops and the frame top go back to the
  marks taken at the entry, and the values are dropped on the error path by the ordinary drop glue (no exception tables, no
  unwinding, no setjmp). The process keeps running with no leak and no top drift. Recovery is refused at compile time
  inside `critical`, in functions called from it and in sections that write `shared` arenas (F3107), where a fault still
  stops the whole system safely. Every recovery calls the weak hook `fascon_plat_fault_recovered`
  (`include/fascon_fault_hook.h`; `fascon run` links `<name>.fault.c`) for counting and telemetry, and `fascon regions`
  lists what each section rolls back. See [docs/SPEC-1.0-RECOVERY.md](docs/SPEC-1.0-RECOVERY.md).
- **Distributed tiling with `--target cluster`** (December 2026, no new syntax): the same source sends its `spe_arena`
  chunks and `bind_spe` tiles (the `#[local_store(N)]` size; `#[wire]` bytes or contiguous True-SoA slices, double
  buffered) to compute nodes. The generated C adds only `FASCON2_SPE_CLUSTER` and a kernel table, so kernels travel as
  numbers, never as pointers, and no socket, RDMA or MPI call appears in it. On the PC the program runs as several node
  processes (`FASCON_CLUSTER_NODES`, threads with `FASCON_CLUSTER_MODE=threads`); `FASCON_SPE_LIB` swaps in your own
  transport without rebuilding anything (template `examples/spe_cluster_plugin.c`: TCP, local nodes or
  `FASCON_CLUSTER_PEERS`). The results match local runs bit for bit. Also `--target hpc+cluster`, `// fascon-target:
  cluster` and `[spe] transport = "cluster"` in `board.toml`. See [docs/SPEC-1.0-CLUSTER.md](docs/SPEC-1.0-CLUSTER.md).

See [docs/SPEC-1.0-EXT.md](docs/SPEC-1.0-EXT.md) and the examples `gui_dual.fsc`, `bios_dual.fsc`, `rust_style.rs`, `app_wordfreq.fsc`, `own_callbacks.fsc`.

## How it stays safe without lifetimes

1. **References are second-class.** They appear only as parameters and `if let` / `match` bindings and can never be stored, so they die inside the block that made them (F0515).
2. **Ids are coloured by their arena.** An `Id<@file>` cannot be used with `@process` (F2101); `type FileId<@a: File>` checks the element type (F2102).
3. **Generation tags.** An Id is [generation 32−K | index K], with K chosen from the arena's capacity (65,536 slots → 16 | 16; 64 slots → 26 | 6), so every arena lasts for about 2.1–4.3 billion allocations. Freeing a slot bumps its generation, so a stale Id gives `None` instead of someone else's data (no ABA). Exhausted slots retire instead of wrapping.
4. **No branch on an unproven Id.** The index is masked into a table of 2^K + 1 slots, so no Id can address outside it. A read through an unproven Id only sets a latch, a write lands on a sentinel slot, and the program stops at the next commit point (before a call, output or return) with memory intact.

Checks that can be proven at compile time disappear from the C, and the rest do not branch: in the example kernel 9 of 50 generation checks are proven away, 34 are branch-free and the remaining 7 are the `Option` lookups the source branches on itself. `for id in @task { total += @task[id].vruntime; }` becomes one straight, unrolled scan of the table (`examples/vruntime_scan.fsc`), and the VRAM wallpaper loop compiles to the same NEON code as a hand-written raw-pointer loop.

**November 2026 update (version unchanged).** Table scans no longer branch per slot. A general `for id in @a` reads a live bitmap one 64-slot word at a time and finds the next live slot with ctz (TZCNT on x86-64, RBIT + CLZ on AArch64). Filtered counts, filtered sums and min / max with their Id become branch-free masked scans, and commit points move out of fixed-trip loops. Each arena table keeps its bookkeeping in a 128-byte block of its own, and `#[repr(align(N))]` aligns structs. Arenas sit in a 2 MiB-aligned section: on the BSP that is one 1 GiB block or 2 MiB blocks with the contiguous hint, and on Linux PCs `madvise(MADV_HUGEPAGE)`. An `own` value that never leaves its function goes to a stack-like frame region. On the benchmark the plain scan went from 0.74 / 0.71 to 0.63 / 0.57 ns per task (GCC / clang, 2.1 GHz). See [docs/PERF-1.0.md](docs/PERF-1.0.md).

**Columns (same version).** Every `for id in @a` reduction now reads a column holding just the values it reads, instead of the 32-byte slots: 8 or 4 bytes per task for sums and filtered sums, 1 bit for filtered counts, an 8-byte key for min / max picks. The compiler adds the columns, keeps them in step at every write (alloc, free, writes by Id, the end of a `get_mut` borrow or of a `match` / `if let` binding of a place in the slot, calls given `&mut`), and `@a.get(id)` still returns a pointer into the slot. On the benchmark the plain sum went from 0.45–0.54 to 0.10–0.21 ns per task and pick_next from 0.49–0.63 to 0.07–0.21 ns: under one cycle per task in every build (3.85 GHz). Loops that write a field a column reads pay for it; `--columns off` gives the earlier tables. See phase 4 of [docs/PERF-1.0.md](docs/PERF-1.0.md).

**True SoA (same version).** Fields that qualify now leave the slot and their column becomes the only copy, so a write to them is one store (`--columns mirrored` keeps the earlier mirrored columns). Against hand-written C (AoS) on one KVM host: bulk updates and overwrites of every task take 0.44–0.86× the C time with 60,000 tasks and 0.10–0.24× with 4 million (3.1–3.5× and 1.4–2.3× before); a write to runnable tasks only takes 0.97–1.11× with GCC and 1.22–1.90× with clang; reads stay under one cycle per task with 60,000 tasks and stream at the memory bandwidth limit with 4 million. Large bulk overwrites use non-temporal stores (`--nontemporal auto|on|off`). See phase 5 of [docs/PERF-1.0.md](docs/PERF-1.0.md).

**Fix (same version).** `match` / `if let` binding the whole value of a place that cannot be copied — a struct (`match @w[id].p { q => .. }`, a whole element, a local, a field behind a reference, a static), an array, or the whole of an `Option<own T>` — passed the check but generated broken C (it did not compile, or with `Option<own T>` corrupted the heap). Such a binding is now a reference to the place, as the specification says, and arrays used as whole values through a reference (`let h = a;`, `*a = b` with `a: &[T; N]`) copy the whole array. Replacing an `own` through a binding of its place is now error F0507 (assign the place instead). Other programs compile to the same C as before. See [vscode-extension/CHANGELOG.md](vscode-extension/CHANGELOG.md).

**Own fields and callbacks (same version).** Struct fields can be owning pointers of any value type, and functions can take function pointers:

```rust
struct MyContext { buffer: own i32, size: i32 }   // int32_t * in C, freed together with the struct
fn grow(c: &mut MyContext) { *c.buffer += c.size; } // `*` reaches the contents of a non-struct own
fn for_each(a: &mut [i32; 4], f: fn(&mut i32)) { for i in 0..4 { f(&mut a[i]); } }
```

A struct with own fields is move-only: moves, scope ends, overwrites, `drop` and arena frees free the owns inside (`fsc_drop_MyContext` → `fascon_own_free`), and F0382 / F0507 make use after move and double free unwritable. A callback that receives a reference must be *stack_only*: it may read and write through it and pass it on, but storing it in an arena, a static, the caller's places or an own, moving it into a by-value parameter or returning it is **F0520 — reference escape constraint violated**, reported with a root-cause timeline from the higher-order call to the escape. Calls through function pointers carry the union of the effects of the functions that can be passed there, so F2502 names a callback that would free an arena slot the caller has lent out. See section 10 of [docs/SPEC-1.0-EXT.md](docs/SPEC-1.0-EXT.md) and `examples/own_callbacks.fsc`; existing programs compile to the same C.

**fascon-gc and local owns (same version).** gc_arena Ids kept inside local `own T`, `Option<own T>`, structs with own fields and arrays of them (locals, by-value parameters, temporaries, return slots) are now roots of `gc_collect`; before, they were collected and read back as `None`. Every move, drop, overwrite and `.take()` clears the C variable before the storage goes away, a temporary leaves the roots right before the call or literal that takes it, and `#[on_drop]` runs while the value is still a root. Programs without gc_arena generate the same C. See section 5.3.1 of [docs/SPEC-1.0-UNIVERSAL.ja.md](docs/SPEC-1.0-UNIVERSAL.ja.md) and `tests/ok/gc_local_own_roots.fsc`.

## Quick start

Downloads: [Releases → v1.0.0](https://github.com/super-clutch/Fascon-programming-language/releases/tag/v1.0.0) has `fascon-1.0.0.vsix` (VS Code, every platform), the command-line archives for Windows, Linux and macOS, and `SHA256SUMS.txt`. The release page also has step-by-step usage in English and Japanese.

- **VS Code:** install `fascon-1.0.0.vsix` (Extensions → "…" → Install from VSIX), run "Fascon: Show Version and Tool Check", then "Fascon: Open a 1.0 Example (kernel / GUI / dual-architecture / BIOS / Rust style / app / callbacks)" and "Fascon: Boot in QEMU (target from settings; portable = BIOS-less AArch64)".
- **Command line:**

```text
fascon doctor                                   # what is installed, what is missing
fascon qemu examples/kernel_core.fsc            # Mission 1: multi-arena kernel, ABA check, boots with no BIOS
fascon qemu examples/gui_desktop.fsc            # Mission 2: GUI on ramfb
fascon qemu examples/gui_desktop.fsc --screenshot shot.png --frames 3
fascon build examples/kernel_core.fsc           # build/kernel_core.fascon.c + fascon2_rt.h
fascon bios examples/bios_dual.fsc              # x86_64 + AArch64 virtual-BIOS images from one source
fascon qemu examples/gui_dual.fsc --target x86_64    # the same GUI on x86_64 (Fascon virtual BIOS)
fascon run examples/rust_style.rs               # plain Rust syntax through automatic reframing
fascon run examples/own_callbacks.fsc           # own fields (own i32), moves and callbacks (stack_only / F0520)
fascon build examples/rust_style.rs --emit-strict-fascon   # build/rust_style.strict.fsc
```

Booting in QEMU needs QEMU and LLVM (clang + ld.lld): `winget install --id SoftwareFreedomConservancy.QEMU -e` and `winget install --id LLVM.LLVM -e` on Windows, `brew install llvm lld qemu` on macOS, `apt install clang lld qemu-system-arm qemu-system-x86` on Debian/Ubuntu.

## Documentation

- [Specification](docs/SPEC-1.0.md) — type rules, generated C, QEMU runs, benchmark, 32-bit targets (ILP32) and the filtered RMW hybrid, constant-time and post-quantum cryptography (`crypto::`), guarantees and limits
- [Extensions](docs/SPEC-1.0-EXT.md) — inference, names without `@`, two-pass analysis, bump_arena, port_io, own_alloc, reframing, the strict form, the virtual BIOS
- [Kernel extensions (Japanese)](docs/SPEC-1.0-KERNEL.ja.md) — steps 1 to 4 are implemented: preemption (`irq`, `critical`, `task_arena`), storage (`#[wire]`, `dma`, virtio-blk), networking (virtio-net) and user space (`user_mem`, `syscall`, `trap`); examples `examples/kernel_preempt.fsc`, `kernel_storage.fsc`, `kernel_net.fsc`, `kernel_user.fsc`
- [SMP extension of Fascon 1.0 (Japanese)](docs/SPEC-1.0-SMP.ja.md) — `shared arena`, `chan`, `spawn_on`, `par()`; example `examples/smp_kernel.fsc` (QEMU `-smp 4` and the PC)
- [Universal OS specification](docs/SPEC-1.0-UNIVERSAL.md) ([Japanese, full](docs/SPEC-1.0-UNIVERSAL.ja.md)) — `--target rtos` / `--target generic-os` (64-bit Ids, per-CPU magazines, RCU, PAN/LDTR, PAC/BTI, guard pages, W^X), **fascon-gc** (`gc_arena`, precise GC with type descriptors, F2621–F2625), package safety labels, the standard HAL, `board.toml` real-hardware images (`fascon build --board`, spin table / PSCI / IPI, non-coherent DMA, `bus_addr`), board packages under `boards/`
- [Integration of multi-core, interrupts, user space and fascon-gc (November 2026)](docs/SPEC-1.0-INTEGRATION.md) — `spawn_on` with `irq` / `task_arena` / `dma_arena` / `syscall` / `trap` (F2614 retired), 4 KiB `user_mem` with demand paging and one address space per task (ASID / CR3), EL0 and ring 3 processes on every core with TOCTOU-free system calls, panic stop on every core (SGI / NMI), fascon-gc roots for temporaries and channel contents, the multi-core x86_64 virtual BIOS, and compile-and-link checks for ARMv7 / MIPS64 / RISC-V64 (`tools/cross_check.py`)
- [Floats, masked column RMW, GPU offload and the HPC profile](docs/SPEC-1.0-HPC.md) ([Japanese](docs/SPEC-1.0-HPC.ja.md)) — `f32` / `f64` with `#[fast_math]` float True-SoA columns, branch-free masked column updates, `gpu_arena` with `GpuBuf` / `GpuFence` through `fascon_plat_gpu_*`, and `--target hpc` (pinning, NUMA binding, F3901–F3903)
- [Quantum programming](docs/SPEC-1.0-QPU.md) ([Japanese](docs/SPEC-1.0-QPU.ja.md)) — `qpu_arena` with move-only `Qubit` and `QReg` handles (the no-cloning theorem at compile time: F0382 after measure, F0499 for a controlled gate on itself, F2735 for the same index in a register, no clone, F2730–F2735), indexed gates on registers in for loops, the automatic reset at scope exits (F2734), a command queue sent in batches through six `fascon_plat_qpu_*` hooks, batch circuit runs (`dispatch` / `reclaim` / `reclaim_wait`), a 16-qubit state-vector simulator for `fascon run` (`FASCON_QPU_SEED`), external engines through `FASCON_QPU_LIB` and the `--qpu=off` stub
- [Cell theory, photonic and quantum offload](docs/SPEC-1.0-ACCEL.md) ([Japanese](docs/SPEC-1.0-ACCEL.ja.md)) — `spe_arena` with `#[local_store]`, `#[spe_kernel]`, `SpeBuf` / `SpeFence`; `photonic_arena` with `OptMode` / `OptBus` / `OptFence`; `quantum_arena` through the common ABI `include/fascon_accel_abi.h`; automatic tiling with `bind_spe`; F2710–F2735, F3910–F3911; the PC engine, plugins and stubs
- [seq: sequences of compile-time steps](docs/SPEC-1.0-SEQ.md) ([Japanese](docs/SPEC-1.0-SEQ.ja.md)) — syntax and the three state forms, `next` / `done`, F2910–F2914, effects / F0515 / `fascon stack`, the switch jump table and panic 0x0017, filter columns of states in tables
- [C++ interop](docs/CPP-INTEROP.md) ([Japanese](docs/CPP-INTEROP.ja.md)) — `--emit-cpp` and its nine rewrites, `#include` with RAII, `tools/cpp_bridge.py` (Tier 1 / 2, slot tables, exceptions, views, facades), the `extern "C"` view change
- [Local recovery with catch_fault](docs/SPEC-1.0-RECOVERY.md) ([Japanese](docs/SPEC-1.0-RECOVERY.ja.md)) — O(1) bump and frame rewinds, drops on the error path, F3107, the weak hook `fascon_plat_fault_recovered`, regions lines
- [Distributed tiling with --target cluster](docs/SPEC-1.0-CLUSTER.md) ([Japanese](docs/SPEC-1.0-CLUSTER.ja.md)) — tiles, the kernel table, the PC nodes, cluster plugins (`fascon_spe_cluster_attach` / `fascon_spe_cluster_node_main`), `board.toml` `[spe]`, regions lines and labels
- [Extending without changing the compiler](docs/CONTRIBUTING.md) — plugins for the common accelerator ABI, libraries in Fascon, the JSON dictionaries
- [Architecture of the compiler](docs/ARCHITECTURE.md) — the passes, the split code generator, the accelerator and seq paths
- [Usage](docs/USAGE-1.0.md) — VS Code commands, CLI, troubleshooting
- [Benchmark results](bench/RESULTS.md)
- [Branch-free traversal, cache-line layout, huge pages and columns (November 2026)](docs/PERF-1.0.md)

## Honest limits

The checks cover code written in Fascon. They do not cover hardware faults (a bit flip in RAM), the hand-written C and assembly of the BSP and runtime, or an `mmio` declaration whose address does not match the hardware. Stack depth is not limited. An arena is finite (about 2.1–4.3 billion allocations), and a latched fault stops at the next commit point rather than at the access itself. Files that use only 0.1 features are handled by the bundled 0.1.0 engine (`fascon-core`). The Windows, macOS and Linux arm64 binaries are cross-compiled; runs were checked on Linux x64, QEMU virt (AArch64) and QEMU pc (x86_64, Fascon virtual BIOS). For this build (2026-12-10) the Linux arm64 build was run under qemu-user: for the 335 programs of `examples/` and `tests/` in the eleven modes of `tools/compare_c.py` (3,729 builds with the board variants) it gave byte-identical C, or the same errors, as the Linux x64 build. The Windows build was not run this time (no Wine was available; the previous build, of 2026-12-09, gave the same C as the Linux x64 build under Wine). The macOS build was not run (the page hashes of the ad-hoc signature of its Apple silicon part were checked), and none of the three was run on its own hardware. The C written for the 83 programs of `tests/ok` (those with an expected output) and `examples/` was compiled and linked with `bsp/host` for Windows x64 and for macOS (arm64 and x86-64) with zig cc 0.17.1, without running it: all of them build except, as in the release before this update, 2 on Windows (the two programs with EL0 user memory ask for a 2 MiB alignment, more than PE/COFF allows) and 9 on macOS (data placed in ELF-style linker sections such as `.bss.fascon_dma`, which Mach-O does not accept). QEMU TCG has no PCID, so the PCID path of the x86_64 BSP is implemented but was not executed; MIPS64 was compiled and linked, not run (see section 10 of [SPEC-1.0-INTEGRATION.md](docs/SPEC-1.0-INTEGRATION.md)); the 32-bit targets (i686, ARMv7, Cortex-M0 / M3, RV32I / IMAC) run in the tests under `-m32` on x86-64 and under QEMU user mode (qemu-arm, qemu-riscv32), not on their own hardware. The cryptography matches official test vectors and its constant-time form was reviewed in the generated C, but timing was not measured statistically, power / electromagnetic side channels and fault attacks are out of scope, random numbers come from getrandom on Linux PCs and from RNDR / RDRAND on the AArch64 / x86_64 BSPs (run under QEMU `-cpu max` only; arc4random_buf on macOS and RtlGenRandom on Windows were not run), and the FFI bridge was tried with mbedTLS 2.28 and BearSSL 0.6 only. The quantum extension (`qpu_arena`) ran only on the built-in state-vector simulator (up to 16 qubits, no noise model) and on a sample engine loaded through `FASCON_QPU_LIB` (the loading was checked on Linux and, as a DLL, under Wine); no quantum hardware or vendor SDK was used, and the `fascon_plat_qpu_*` hooks of a real device are for the platform layer to write. Likewise, `spe_arena`, `photonic_arena` and `quantum_arena` ran only on the PC engine of `bsp/host` and on the stubs (no Cell processor, photonic chip, quantum device or vendor SDK); the quantum engine has no noise model and is exact only up to its cell limit (`FASCON_ACCEL_MAX_CELL_BITS`), the photonic engine truncates Fock space (`FASCON_PHOTONIC_CUTOFF`), and accelerator plugins were loaded on Linux only. The vectorization hints of SPE kernels are hints to the C compiler.

## Building and testing

```text
cargo build --release                                  # Rust 1.74 or later, no external crates
python3 tests/run_tests.py target/release/fascon --qemu
```

License: MIT OR Apache-2.0, at your option (`LICENSE-MIT`, `LICENSE-APACHE`). Pull requests are generally not accepted, and the compiler core is maintained by the author; forks and extensions are welcome (see [CONTRIBUTING.md](CONTRIBUTING.md) for the intent of the project).

Three parts of the release are not built from the sources in this repository and are shipped in compiled or bundled form: `fascon-core` (the 0.1.0 engine, used only for files with 0.1-only syntax), `libmas_runtime.a` (the 0.1.0 runtime libraries under `runtime/<target>/` in the platform archives) and `vscode-extension/out/extension.js` (the 0.1.0 VS Code extension, bundled and minified). `extension.js` contains third-party packages (vscode-languageclient and others); their copyright and license notices are in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

---

## 日本語

Fascon は**ライフタイム注釈のない** Rust 風の言語です。メモリ安全性はコンパイル時に検査され、GCC / Clang がよく最適化できる読みやすい C に変換されます。1.0 では、世代タグ付き Id のアリーナ・`own T` のツリー・固定番地の MMIO リージョンが加わり、BIOS なしの AArch64 で小さな GUI カーネルが起動します。

### 拡張（版は 1.0 のまま）: x86_64 と AArch64 の BIOS・OS・GUI・一般アプリを 1 つの言語で

- **型推論**: `let task = create_process(100);` に型注釈は要りません（F0282 の根絶）。
- **`@` の廃止**: `pcb_table[task].state = 1;` は世代タグで検証する `.get_mut(task)` と同じ式です。古い `@名前` も使えます。
- **宣言順の自由化**: 2 パス解析（1 周目で名前を登録）。`main` を先頭に、構造体やアリーナを最後に書けます。
- **bump_arena**: 確保は先頭を進めるだけ、確保した関数のすべての出口で 1 回の格納で一括解放（O(1)）。Id は 64 ビットの世代付きなので、古い Id も検出されます。
- **port_io**: x86 の I/O ポート空間（MMIO とは別）。`--target x86_64` で `com1 = c;` が `out dx, al`、`--target aarch64` ではコンパイラが MMIO（COM1 → PL011）へ写します。
- **own_alloc(T)**: 型名を渡す動的確保（ジェネリクスなし）。own の子も 0 で作り、同じブロックに詰めます。
- **自動リフレーミング**（`#![reframing(rust)]` / `--reframing=rust`）: ふつうの Rust の構文を Fascon へ書き換え、Fascon の規則で検査します。`--emit-strict-fascon` で、型と検証付きのルックアップをすべて書いた「機能安全証明形態」を出力します（もう一度コンパイルすると同じ C）。
- **仮想 BIOS**: `fascon bios app.fsc` が 1 つのソースから x86_64（リセットベクタ → ロングモード → カーネル）と AArch64（フラッシュ → RAM）の QEMU `-bios` の像を作ります。
- **速さは同じ**: 既存のプログラムの生成 C は 1.0.0 と同じです（`tools/compare_c.py`）。
- **32 ビットのターゲット**（2026-12）: `--target i686 | armv7 | armv7m | armv6m | riscv32` で ILP32 の CPU 向けの C（ポインタ 4 バイト、同じ 32 ビットの Id で 1 アリーナ 2^20 スロットまで、SSE2 / NEON か SWAR の走査関数）。条件付きの列の一括更新は 64 スロットの語ごとに密 / 疎の道を選びます。詳しくは [docs/SPEC-1.0.ja.md](docs/SPEC-1.0.ja.md) の「32 ビットのターゲット」。
- **定数時間の暗号とポスト量子暗号**（2026-12）: `import crypto::ml_kem;` などで、SHA-3 / SHAKE・AES-256-GCM・ChaCha20-Poly1305・X25519・ML-KEM-768 / 1024（FIPS 203）・ML-DSA-65（FIPS 204）・TLS 1.3 のハイブリッド X25519MLKEM768・BearSSL / mbedTLS への `#[stable_abi]` の橋渡しを、純粋な Fascon（ヒープなし・再帰なし）で使えます。取り込むと暗号モードになり、`#[secret]` の値をふつうのコードのまま追い、秘密どうしの `==` は定数時間、秘密に依存する分岐・添字・除算・宣言のない公開はエラー（F3302・F3305〜F3307）、`select` と `declassify` は組み込み、`random_bytes` はプラットフォームの暗号論的乱数を読み、秘密はすべての出口で消えます。例は `examples/crypto_pqc.fsc`（X25519MLKEM768 と ML-DSA-65 で TLS 1.3 風の鍵交換を小さくまねる）。詳しくは [docs/SPEC-1.0.ja.md](docs/SPEC-1.0.ja.md) の「定数時間の暗号」。
- **量子プログラミング**（2026-12）: `qpu_arena @qpu:;` で最大 4096 本の論理量子ビットの表を宣言し、量子ビットを移動専用のハンドル（1 本の `Qubit<@qpu>` と、連続した N 本のレジスタ `QReg<@qpu, N>`）として渡して、複製不可能定理をコンパイル時に検査します。測定・リセットした量子ビットとレジスタはもう使えず（F0382）、量子ビットから自分自身への制御ゲートは F0499（レジスタの中の同じ添字は F2735、実行時に添字が重なればパニック 0x0014）、`.clone()` はなく、構造体・アリーナの要素・own・チャネル・static にはしまえません（F2732）。レジスタはふつうの for ループの中で添字でゲートを掛け（`h_at(&mut reg, i)`・`cx_at(&mut reg, c, t)`）、まとめて測ります（`measure_reg` は u64）。測らずに残した量子ビットは、早い return を含むすべての有効範囲の出口で自動的にリセットされ、警告 F2734 が出ます。ゲートは列に積まれ、測定のときにまとめてプラットフォームのフック `fascon_plat_qpu_*`（6 つ）へ送られます。`fascon run` では組み込みの 16 量子ビットの状態ベクトルのシミュレータが動き（`FASCON_QPU_SEED` で乱数を固定）、`FASCON_QPU_LIB` で大きな計算エンジンを共有ライブラリから実行時に読み込めます。`--qpu=off` はスタブを作ります（F2733）。例は `examples/quantum_bell.fsc`（ベル状態・GHZ 状態・テレポーテーション）と `tests/ok/qpu_qft_reg.fsc`（レジスタの量子フーリエ変換）。詳しくは [docs/SPEC-1.0-QPU.ja.md](docs/SPEC-1.0-QPU.ja.md)。
- **Cell 理論・光・量子のオフロード**（2026-12）: `#[local_store(262144)] spe_arena @spe: Chunk[N];` で Cell Broadband Engine の PPE / SPE のモデルを言語のレベルで再現します: ターゲットごとのローカルストア（1 KiB〜16 MiB。コンパイル時に検査、F2710）に合わせた塊、移動専用の `SpeBuf` / `SpeFence`、塊の上の純粋な計算として検査する `#[spe_kernel]`（F2712）。生成 C は 128 バイト境界の静的なローカルストアのレーンを通して走らせます（malloc もスレッドもなし）。`photonic_arena` は光子検出・ホモダイン・quench で消費する移動専用の光モード・光バス（`OptMode`・`OptBus<@o, N>`）を足し（自動の遮断は流れを追う警告 F2724）、`quantum_arena` は qpu_arena のゲートに `gate1` / `gate2`・`cnot`・`u3` を加えて、共通のプラグイン ABI `include/fascon_accel_abi.h`（32 バイトのコマンド・9 つのフック）の後ろに置きます。`@q.bind_spe(@spe)` は量子と光の仕事をローカルストアに合わせてタイリングします（ゲート融合と塊の並列、光円錐で重ねたメッシュのブロックと WDM の塊を仮想 SPE で）。`fascon run` には PC のエンジン（局所的なもつれなら 64 量子ビットの動的なセル分割・コヒーレント / Fock の光・乱数の種）が付き、プラグインは実行時に読み込め（`FASCON_PHOTONIC_LIB`・`FASCON_QPU_LIB`・`FASCON_SPE_LIB`。雛形は `examples/accel_plugin_stub.c`）、`--spe=off`・`--photonic=off`・`--quantum=off` のスタブは C ライブラリなしの Cortex-M と RV32 でも動きます。ライブラリは `quantum::bell_qft`・`quantum::cell_statevec`・`photonic::mesh`・`photonic::cell_mesh`。qpu_arena の番号は F2730〜F2735 へ移りました。詳しくは [docs/SPEC-1.0-ACCEL.ja.md](docs/SPEC-1.0-ACCEL.ja.md) と拡張の手引き [docs/CONTRIBUTING.md](docs/CONTRIBUTING.md)。
- **`seq`: コンパイル時の番号のステップで書く順次構文**（2026-12）: async / await の、決定論的でオーバーヘッドのない代わりで、ヒープ・ライフタイム・ジェネリクス・クロージャを使いません。`seq drive_job(j: &mut Job) -> bool { 0 => { ..; next(1); } 1 => { ..; done(); } }` は状態をふつうの整数（`&mut u8 / u16 / u32`、構造体の `step`、`Id<表>` で `表[id].step`）に持ち、呼ぶたびに今のステップを 1 回走らせます。`next(K)` は進んで false、`done()` は終わって true を返します。コンパイラはステップの番号と行き先（F2910〜F2912）を検査し、ステップ 0 から届かないステップを警告し（F2913、幅優先探索）、`done()` に決して届かない seq を拒みます（F2914）。中身はふつうの関数 1 つで、効果は全ステップの和（割り込みから呼ぶ Sleep のステップは F2603）、ステップをまたぐ参照はなく（F0515）、`fascon stack` がスタックを証明し、C は `switch (状態)` の飛び先の表で、壊れた状態は default でパニック 0x0017 です。表の中の状態での絞り込みは 1 ビットの列で走査します。詳しくは [docs/SPEC-1.0-SEQ.ja.md](docs/SPEC-1.0-SEQ.ja.md)。
- **Carbon にならない C++ との相互運用**（2026-12）: C++ を言語へ取り込みません。`fascon build --emit-cpp`（または
  `// fascon-emit: cpp`）は生成 C を `<名前>.fascon.cpp` として書き出し、g++ / clang++ の `-std=c++17` / `c++20 -Wall -Wextra
  -Werror` で翻訳でき、C++ のプロジェクトから `#include` してアリーナと seq の関数を RAII の包みからインラインで呼べます。
  C の出力との違いは文書にした 9 種類の書き換えだけで、付けなければ C は 1 バイトも変わりません。`tools/cpp_bridge.py`
  （Python の標準ライブラリだけ、コンパイラとは独立）は C++ のヘッダーと JSON / TOML の定義から C++ 側のグルーと Fascon の
  モジュールを作ります: C++ のオブジェクトは配置 new の固定長のスロット表に置き、Fascon は世代つきの `Id<@cpp_Class>`
  だけを持ち（古い Id は C++ へ届く前に 0x000D で止まる）、POD 構造体はレイアウトを `static_assert` した `#[stable_abi]`、
  `std::span` / ポインタ + 長さはゼロコピーのビュー、C++ の例外は `Result<T, FaultError>` になります。`extern "C"` の
  取り込みは呼び出しの間だけのビューと `f32` / `f64` を受け取れるようになりました。例は `examples/cpp_interop/`。詳しくは
  [docs/CPP-INTEROP.ja.md](docs/CPP-INTEROP.ja.md)。
- **`catch_fault` の局所回復**（2026-12、構文は増やさない）: `bump_arena` から確保し（呼ぶ関数の中の確保も）、フレームリージョンに
  `own` を置き、own や移動しかできないハンドルを作る `catch_fault` の区間は、`Err(FaultError)` を返すときにそのすべてを O(1) で
  元へ戻します。バンプの先頭とフレームの先頭を入口で取った印へ戻し、値はふつうの解放の糊でエラーの道でも解放します（例外表も、
  巻き戻しの探索も、setjmp も無い）。プロセスは止まらず、漏れも先頭のずれもありません。`critical` の中・そこから呼ばれる関数・
  `shared` アリーナへ書く区間ではコンパイル時に断り（F3107）、異常は今までどおりシステム全体の安全な停止になります。回復のたびに
  弱シンボルのフック `fascon_plat_fault_recovered`（`include/fascon_fault_hook.h`。`fascon run` は `<名前>.fault.c` をリンク）を
  呼ぶので、計数やテレメトリに使えます。`fascon regions` が区間ごとに巻き戻すものを示します。
  [docs/SPEC-1.0-RECOVERY.ja.md](docs/SPEC-1.0-RECOVERY.ja.md)。
- **`--target cluster` の分散タイリング**（2026-12、構文は増やさない）: 同じソースの `spe_arena` のチャンクと `bind_spe` の
  タイル（`#[local_store(N)]` の大きさ。`#[wire]` のバイト列か True-SoA の連続した配列。ダブルバッファリング）を計算ノードへ
  出します。生成 C が足すのは `FASCON2_SPE_CLUSTER` とカーネルの表だけで、カーネルはポインタではなく番号で送り、ソケット・RDMA・
  MPI の呼び出しは出ません。PC ではプログラムが複数のノードのプロセスとして走り（`FASCON_CLUSTER_NODES`。
  `FASCON_CLUSTER_MODE=threads` ならスレッド）、`FASCON_SPE_LIB` で何も作り直さずに自分の転送へ替えられます（雛形
  `examples/spe_cluster_plugin.c`: TCP、この機械のノードか `FASCON_CLUSTER_PEERS`）。結果はローカルとビット単位で同じです。
  `--target hpc+cluster`・`// fascon-target: cluster`・`board.toml` の `[spe] transport = "cluster"` でも。
  [docs/SPEC-1.0-CLUSTER.ja.md](docs/SPEC-1.0-CLUSTER.ja.md)。

詳しくは [docs/SPEC-1.0-EXT.ja.md](docs/SPEC-1.0-EXT.ja.md) と、例 `gui_dual.fsc`・`bios_dual.fsc`・`rust_style.rs`・`app_wordfreq.fsc`・`own_callbacks.fsc` を見てください。

### ライフタイムなしで安全な理由

1. **参照は第二級。** 引数と `if let` / `match` の束縛にしか現れず保存できないので、作ったブロックの中で必ず死にます（F0515）。
2. **Id はアリーナで色分け。** `Id<@file>` は `@process` に使えません（F2101）。`type FileId<@a: File>` は要素型も照合します（F2102）。
3. **世代タグ。** Id は [世代 32−K | 添字 K] で、K はアリーナの容量から決まります（65,536 スロットなら 16 | 16、64 スロットなら 26 | 6）。どのアリーナも約 21〜43 億回の確保まで使えます。スロットを解放すると世代が進むので、古い Id は他人のデータではなく `None` になります（ABA なし）。使い切ったスロットは一周させずに引退させます。
4. **証明できない Id でも分岐しない。** 添字は 2^K + 1 スロットの表へのマスクなので、どんな Id も表の外を指せません。証明できない Id での読み出しはラッチを立てるだけ、書き込みは番兵スロットへ逸れ、次のコミット点（呼び出し・出力・戻りの直前）でメモリを壊さずに止まります。

コンパイル時に証明できた検査は C から消え、残りも分岐しません。例のカーネルでは世代検査 50 か所のうち 9 か所が証明で消え、34 か所は分岐なし、残る 7 か所はソース自身が分岐する `Option` のルックアップです。`for id in @task { total += @task[id].vruntime; }` は表を一直線に走査する展開済みのループになり（`examples/vruntime_scan.fsc`）、VRAM の壁紙ループは生ポインタで手書きしたループと同じ NEON のコードになります。

**2026-11 の改修（版は 1.0.0 のまま）。** 表の走査は、スロットごとに分岐しなくなりました。一般の `for id in @a` は生存ビットマップを 64 スロットの 1 語ずつ読み、次の生存スロットを ctz（x86-64 は TZCNT、AArch64 は RBIT + CLZ）で求めます。条件付きの個数・条件付きの総和・最小 / 最大とその Id は分岐のないマスク付きの走査になり、コミット点は回数の決まったループの外へ出ます。アリーナの表は管理情報を専用の 128 バイトのブロックに置き、`#[repr(align(N))]` で構造体の整列を指定できます。アリーナは 2 MiB 境界のセクションに置かれます。BSP では 1 GiB ブロック 1 枚か、連続ビット付きの 2 MiB ブロックで覆い、Linux の PC では `madvise(MADV_HUGEPAGE)` を掛けます。関数の外へ出ない `own` は、スタックと同じ動きのフレームリージョンに置きます。ベンチマークでは、素の走査が 1 タスク 0.74 / 0.71 → 0.63 / 0.57 ns（GCC / clang、2.1 GHz）になりました。詳しくは [docs/PERF-1.0.ja.md](docs/PERF-1.0.ja.md) にあります。

**列（版は同じ）。** `for id in @a` の集計は、32 バイトのスロットではなく、その集計が読む値だけを並べた列を読むようになりました。総和と条件付き総和は 1 タスク 8 か 4 バイト、条件付きの個数は 1 ビット、最小 / 最大の選択は 8 バイトの鍵です。列はコンパイラが足し、書き込みのたび（alloc・free・Id での書き込み・`get_mut` の借用やスロットの中の場所を束縛した `match` / `if let` の終わり・`&mut` を渡した呼び出し）に同期させます。`@a.get(id)` は今までどおりスロットへのポインタを返します。ベンチマークでは素の総和が 0.45〜0.54 → 0.10〜0.21 ns、pick_next が 0.49〜0.63 → 0.07〜0.21 ns になり、どのビルドでも 1 タスク 1 クロック未満です（3.85 GHz）。列が読むフィールドを書くループはその分を払います。`--columns off` で前の表に戻ります。詳しくは [docs/PERF-1.0.ja.md](docs/PERF-1.0.ja.md) のフェーズ 4 にあります。

**完全列化（True SoA、版は同じ）。** 条件を満たすフィールドはスロットから外れ、列が唯一の正本になったので、そのフィールドへの書き込みはストア 1 回です（`--columns mirrored` で以前の写しの列）。1 台の KVM のホストで手書きの C（AoS）と比べると: 全タスクの一括更新と上書きが、6 万タスクで C の 0.44〜0.86 倍、400 万タスクで 0.10〜0.24 倍の時間（以前は 3.1〜3.5 倍と 1.4〜2.3 倍）、実行可能なタスクだけの書き込みが GCC で 0.97〜1.11 倍・clang で 1.22〜1.90 倍、読み出しは 6 万タスクで 1 タスク 1 クロック未満のまま、400 万タスクではメモリ帯域の上限で流れます。大きな一括上書きは非時間的ストアです（`--nontemporal auto|on|off`）。詳しくは [docs/PERF-1.0.ja.md](docs/PERF-1.0.ja.md) のフェーズ 5 にあります。

**修正（版は同じ）。** コピーできない場所の値全体を `match` / `if let` で束縛すると（構造体: `match @w[id].p { q => .. }`・要素まるごと・ローカル・参照の先のフィールド・static、配列、`Option<own T>` の全体）、検査は通るのに壊れた C が出ていました（コンパイルできないか、`Option<own T>` ではヒープを壊す）。この束縛は仕様どおり場所への参照になり、参照を通して配列全体を値として使う書き方（`a: &[T; N]` の `let h = a;`・`*a = b`）も配列全体を写すようになりました。own の場所の束縛を通した own の差し替えはエラー F0507 になります（元の場所へ代入してください）。ほかのプログラムの C は以前と同じです。詳しくは [vscode-extension/CHANGELOG.md](vscode-extension/CHANGELOG.md) にあります。

**own フィールドとコールバック（版は同じ）。** 構造体のフィールドに、どんな値の型でも所有権付きポインタとして持てるようになり、関数は関数ポインタを受け取れます。

```rust
struct MyContext { buffer: own i32, size: i32 }   // C では int32_t *。構造体と一緒に解放される
fn grow(c: &mut MyContext) { *c.buffer += c.size; } // 構造体でない own の中身は `*` で読み書きする
fn for_each(a: &mut [i32; 4], f: fn(&mut i32)) { for i in 0..4 { f(&mut a[i]); } }
```

own フィールドを持つ構造体は移動専用で、移動・スコープの終わり・上書き・`drop`・アリーナの free で中の own も解放されます（`fsc_drop_MyContext` → `fascon_own_free`）。F0382 / F0507 により、移動後の使用と二重解放は書けません。参照を受け取るコールバックは *stack_only* でなければならず、参照を通して読み書きし、さらに渡すのはよいのですが、アリーナ・static・呼び出し元の場所・own へ保存する、値渡しの引数へ移す、返すと **F0520 — 参照のエスケープ制約違反** になり、高階関数の呼び出しから逃げ先までの根本原因タイムラインが示されます。関数ポインタを通した呼び出しは、そこへ渡されうる関数の効果の和を持つので、呼び出し元が貸しているアリーナのスロットを解放しうるコールバックは F2502 で名指しされます。詳しくは [docs/SPEC-1.0-EXT.ja.md](docs/SPEC-1.0-EXT.ja.md) の 10 章と `examples/own_callbacks.fsc` にあります。既存のプログラムの C は以前と同じです。

**fascon-gc とローカルの own（版は同じ）。** ローカル・値渡しの仮引数・一時値・戻り値の入れ物の `own T`・`Option<own T>`・own フィールドを持つ構造体・その配列の中に置いた gc_arena の Id も、`gc_collect` の根になりました（以前は回収されて `None` に戻っていました）。移動・解放・上書き・`.take()` は記憶域が消える前に C の変数を NULL / 0 にし、一時値は受け取る呼び出し・リテラルへ渡す直前に根から外れ、`#[on_drop]` は値が根のまま走ります。gc_arena を使わないプログラムの C は変わりません。詳しくは [docs/SPEC-1.0-UNIVERSAL.ja.md](docs/SPEC-1.0-UNIVERSAL.ja.md) の 5.3.1 と `tests/ok/gc_local_own_roots.fsc` にあります。

### はじめかた

ダウンロード: [Releases → v1.0.0](https://github.com/super-clutch/Fascon-programming-language/releases/tag/v1.0.0) に `fascon-1.0.0.vsix`（VS Code、全 OS 用）、Windows・Linux・macOS 用のコマンドラインのアーカイブ、`SHA256SUMS.txt` があります。リリースのページには日本語と英語の手順も書いてあります。

- **VS Code:** `fascon-1.0.0.vsix` を入れ（拡張機能 →「…」→ VSIX からのインストール）、「Fascon: バージョンと必要なツールを確認」→「Fascon: 1.0 の例を開く（カーネル・GUI・両アーキテクチャ・BIOS・Rust 風・アプリ・コールバック）」→「Fascon: QEMU で起動（ターゲットは設定に従う。portable = BIOS なし AArch64）」。
- **コマンド:** 上の英語版と同じです。QEMU での起動には QEMU と LLVM（clang + ld.lld）が要ります。

### 資料

- [仕様書](docs/SPEC-1.0.ja.md) — 型規則・生成 C・QEMU での実行・ベンチマーク・32 ビットのターゲット（ILP32）とフィルタ付き RMW のハイブリッド・定数時間の暗号とポスト量子暗号（`crypto::`）・保証と限界
- [拡張仕様書](docs/SPEC-1.0-EXT.ja.md) — 型推論・@ なし・2 パス・bump_arena・port_io・own_alloc・リフレーミング・厳格形・仮想 BIOS
- [カーネル拡張 設計仕様書](docs/SPEC-1.0-KERNEL.ja.md) — Step 1〜4 を実装済み: プリエンプション（`irq`・`critical`・`task_arena`）、ストレージ（`#[wire]`・`dma`・virtio-blk）、ネットワーク（virtio-net）、ユーザー空間（`user_mem`・`syscall`・`trap`）。例は `examples/kernel_preempt.fsc`・`kernel_storage.fsc`・`kernel_net.fsc`・`kernel_user.fsc`
- [SMP 拡張（Fascon 1.0）](docs/SPEC-1.0-SMP.ja.md) — `shared arena`・`chan`・`spawn_on`・`par()`。例は `examples/smp_kernel.fsc`（QEMU の `-smp 4` と PC）
- [ユニバーサル OS 仕様](docs/SPEC-1.0-UNIVERSAL.ja.md) — `--target rtos` / `--target generic-os`（64 ビット Id・Per-CPU マガジン・RCU・PAN/LDTR・PAC/BTI・守りページ・W^X）、**fascon-gc**（`gc_arena`・型記述子による正確な GC・F2621〜F2625）、パッケージの安全性のラベル、標準 HAL、board.toml による実機の像（`fascon build --board`・スピンテーブル / PSCI / IPI・非一貫 DMA・`bus_addr`）、`boards/` のボードのパッケージ
- [Cell 理論・光・量子のオフロード（2026-12）](docs/SPEC-1.0-ACCEL.ja.md) — `#[local_store]`・`#[spe_kernel]`・`SpeBuf` / `SpeFence` の `spe_arena`、`OptMode` / `OptBus` / `OptFence` の `photonic_arena`、共通の ABI `include/fascon_accel_abi.h` を通る `quantum_arena`、`bind_spe` の自動タイリング、F2710〜F2735・F3910〜F3911、PC のエンジン・プラグイン・スタブ
- [seq: コンパイル時の番号のステップの順次構文（2026-12）](docs/SPEC-1.0-SEQ.ja.md) — 構文と 3 つの状態の形、`next` / `done`、F2910〜F2914、効果・F0515・`fascon stack`、switch の飛び先の表とパニック 0x0017、表の中の状態の絞り込みの列
- [C++ との相互運用（2026-12）](docs/CPP-INTEROP.ja.md) — `--emit-cpp` と 9 種類の書き換え、RAII での `#include`、`tools/cpp_bridge.py`（Tier 1 / 2・スロット表・例外・ビュー・ファサード）、`extern "C"` のビューの変更
- [catch_fault の局所回復（2026-12）](docs/SPEC-1.0-RECOVERY.ja.md) — バンプとフレームの O(1) の巻き戻し、エラーの道の解放、F3107、弱シンボルのフック `fascon_plat_fault_recovered`、regions の行
- [--target cluster の分散タイリング（2026-12）](docs/SPEC-1.0-CLUSTER.ja.md) — タイル、カーネルの表、PC のノード、クラスタのプラグイン（`fascon_spe_cluster_attach` / `fascon_spe_cluster_node_main`）、`board.toml` の `[spe]`、regions の行とラベル
- [コンパイラを変えずに広げる](docs/CONTRIBUTING.md) — 共通の加速器 ABI のプラグイン、Fascon のライブラリ、JSON の辞書
- [コンパイラの構成](docs/ARCHITECTURE.md) — パス、分けたコード生成、加速器と seq の道筋
- [使い方](docs/USAGE-1.0.ja.md) — VS Code のコマンド・CLI・困ったとき
- [ベンチマークの結果](bench/RESULTS.md)
- [分岐のない走査・キャッシュラインの配置・大きなページ・列（2026-11）](docs/PERF-1.0.ja.md)
- [マルチコア・割り込み・ユーザー空間・fascon-gc の統合（2026-11）](docs/SPEC-1.0-INTEGRATION.ja.md) — `spawn_on` と `irq`・`task_arena`・`dma_arena`・`syscall`・`trap` の併用（F2614 は廃止）、4 KiB の `user_mem` と要求時ページング・タスクごとのアドレス空間（ASID / CR3）、全コアの EL0 / Ring 3 のプロセスと TOCTOU なしのシステムコール、パニック時の全コア停止（SGI / NMI）、fascon-gc の一時値とチャネルの中の根、マルチコアになった x86_64 の仮想 BIOS、ARMv7・MIPS64・RISC-V64 の翻訳とリンクの検査（`tools/cross_check.py`）
- [量子プログラミング（2026-12）](docs/SPEC-1.0-QPU.ja.md) — `qpu_arena` と移動専用の `Qubit`・`QReg`（複製不可能定理をコンパイル時に: 測定後の F0382、自分自身への制御ゲートの F0499、レジスタの同じ添字の F2735、clone なし、F2730〜F2735）、for ループで添字を使うレジスタのゲート、有効範囲の出口の自動のリセット（F2734）、6 つの `fascon_plat_qpu_*` へまとめて送るコマンドの列、回路の一括実行（`dispatch` / `reclaim` / `reclaim_wait`）、`fascon run` の 16 量子ビットのシミュレータ（`FASCON_QPU_SEED`）、`FASCON_QPU_LIB` の外部の計算エンジン、`--qpu=off` のスタブ

### 正直な限界

検査の対象は Fascon で書いたコードです。ハードウェアの故障（RAM のビット反転）、BSP とランタイムの手書きの C・アセンブリ、実機と食い違う `mmio` 宣言は対象外です。スタックの深さは制限していません。アリーナは有限（約 21〜43 億回の確保まで）で、ラッチで受けたフォールトはアクセスの場所ではなく次のコミット点で止まります。0.1 だけの機能を使うファイルは同梱の 0.1.0 エンジン（`fascon-core`）が処理します。Windows・macOS・Linux arm64 版はクロスビルドで、実行を確かめたのは Linux x64・QEMU virt（AArch64）・QEMU pc（x86_64、Fascon の仮想 BIOS）です。この版（2026-12-10）では Linux arm64 版を qemu-user で動かし、`examples/` と `tests/` の 335 本を `tools/compare_c.py` の 11 のモードで翻訳して（ボードごとの分を含めて 3,729 回）、Linux x64 版と 1 バイトも違わない C（または同じエラー）になることを確かめました。Windows 版は今回は動かしていません（Wine を使えなかったため。前の 2026-12-09 の版は、Wine の上で Linux x64 版と同じ C を出しました）。macOS 版は動かしておらず（Apple シリコン用の部分のアドホック署名は、すべてのページのハッシュが合うことを確かめた）、3 つともそれぞれの実機では動かしていません。`tests/ok`（期待出力のあるもの）と `examples/` の 83 本は、書き出した C を `bsp/host` と合わせて Windows x64 と macOS（arm64・x86-64）向けに zig cc 0.17.1 で翻訳・リンクしました（実行はしていません）。この更新の前の版と同じく、Windows では 2 本（EL0 のユーザーメモリを持つ 2 本が、PE/COFF の上限を超える 2 MiB の整列を求める）、macOS では 9 本（`.bss.fascon_dma` のような ELF 流のリンカのセクションに置くデータを Mach-O が受け付けない）が通らず、ほかはすべて通ります。QEMU の TCG には PCID が無いので、x86_64 の BSP の PCID の道は実装してありますが動かしていません。MIPS64 は翻訳とリンクまでで、実行はしていません（[SPEC-1.0-INTEGRATION.ja.md](docs/SPEC-1.0-INTEGRATION.ja.md) の 10 節）。32 ビットのターゲット（i686・ARMv7・Cortex-M0 / M3・RV32I / IMAC）は、テストで x86-64 の上の `-m32` と QEMU のユーザーモード（qemu-arm・qemu-riscv32）で動かしており、それぞれの実機では動かしていません。暗号は公式のテストベクタと一致し、定数時間の形は生成 C を読んで確かめましたが、時間を統計的には測っておらず、電力・電磁波のサイドチャネルと故障の注入は対象外、乱数は Linux の PC では getrandom、AArch64 / x86_64 の BSP では RNDR / RDRAND から取ります（BSP は QEMU の `-cpu max` でだけ動かし、macOS の arc4random_buf と Windows の RtlGenRandom は動かしていません）、FFI の橋渡しは mbedTLS 2.28 と BearSSL 0.6 でだけ試しました。量子の拡張（`qpu_arena`）は組み込みの状態ベクトルのシミュレータ（16 量子ビットまで・雑音のモデルなし）と、`FASCON_QPU_LIB` で読み込む見本の計算エンジン（読み込みは Linux と、DLL として Wine の上で確かめた）でだけ動かし、量子計算機の実機やメーカーの SDK は使っていません。実機の `fascon_plat_qpu_*` のフックはプラットフォーム層が書くものです。同じく `spe_arena`・`photonic_arena`・`quantum_arena` は `bsp/host` の PC のエンジンとスタブでだけ動かしました（Cell のプロセッサ・光チップ・量子の装置・メーカーの SDK は使っていません）。量子のエンジンに雑音のモデルはなく、正確なのはセルの上限（`FASCON_ACCEL_MAX_CELL_BITS`）まで、光のエンジンは Fock 空間を打ち切り（`FASCON_PHOTONIC_CUTOFF`）、加速器のプラグインの読み込みは Linux でだけ確かめました。SPE のカーネルのベクトル化の指示は C コンパイラへの指示です。

ライセンス: MIT OR Apache-2.0（どちらか好きな方。`LICENSE-MIT`・`LICENSE-APACHE`）。プルリクエストは原則として受け付けず、コンパイラの中核は作者が保守します。フォークと拡張は歓迎します（趣旨は [CONTRIBUTING.md](CONTRIBUTING.md)）。

配布物のうち次の 3 つは、このリポジトリのソースからはビルドされず、コンパイル済みのバイナリ・バンドルとして同梱しています: `fascon-core`（0.1.0 のエンジン。0.1 だけの構文を使うファイルにだけ使います）、`libmas_runtime.a`（各プラットフォームのアーカイブの `runtime/<ターゲット>/` にある 0.1.0 のランタイムライブラリ）、`vscode-extension/out/extension.js`（0.1.0 の VS Code 拡張機能をバンドル・圧縮したもの）。`extension.js` には第三者のパッケージ（vscode-languageclient など）が含まれており、その著作権表示とライセンス文は [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) にあります。
