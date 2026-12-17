# Fascon 1.0 — Cell theory, photonic and quantum offload (spe_arena, photonic_arena, quantum_arena, bind_spe)

The version stays **Fascon 1.0 (1.0.0)**. This document extends `gpu_arena` (`SPEC-1.0-HPC.md` §3), `--target hpc` (§4) and the move-only types (`own`, `Dma`, `GpuBuf`, `Qubit`) in three directions, added in December 2026:

1. **Cell theory at the language level**: `spe_arena` with a local store whose size is chosen per target (`#[local_store(bytes)]`), pure kernels (`#[spe_kernel]`) and the move-only handles `SpeBuf` / `SpeFence`. The asymmetric PPE / SPE model of the Cell Broadband Engine: a managing core lends chunks to compute cores that read and write only their own local store.
2. **Photonic computing**: `photonic_arena` with move-only optical modes and buses (`OptMode`, `OptBus`, `OptFence`), consumed by detection or quench, and optical-mesh offload.
3. **Gate-model quantum computing through a common ABI**: `quantum_arena`, the handles and gates of `qpu_arena` plus generic gates, sent through the common plugin ABI.

Both kinds of table can be bound to an spe_arena (`bind_spe`): their work is then split into tiles that fit the local store and run in parallel on virtual SPEs. A shared C header, `include/fascon_accel_abi.h`, lets contributors connect simulators, device SDKs, FPGAs or distributed engines without changing the compiler (see [CONTRIBUTING.md](CONTRIBUTING.md)). The Japanese version is `SPEC-1.0-ACCEL.ja.md`.

| Addition | In the source | Section |
| --- | --- | --- |
| Cell theory: chunks, a local store, pure kernels | `#[local_store(262144)] spe_arena @spe: T[N];`, `SpeBuf<@spe>`, `SpeFence<@spe>`, `#[spe_kernel]` | §1 |
| Photonic computing | `photonic_arena @opt: N;`, `OptMode<@opt>`, `OptBus<@opt, N>`, `OptFence<@opt>` | §2 |
| Gate-model quantum computing through the common ABI | `quantum_arena @qpu: N;`, `Qubit<@qpu>`, `QReg<@qpu, N>`, `gate1` / `gate2` | §3 |
| Automatic tiling on virtual SPEs | `@opt.bind_spe(@spe);`, `@qpu.bind_spe(@spe);` | §4 |
| Diagnostics | F2710–F2715, F2720–F2725, F2730–F2735, F3910–F3911 | §5 |
| The common plugin ABI and the runtime | `include/fascon_accel_abi.h`, `fascon_plat_accel_*` (6), `fascon_plat_spe_*` (3) | §6 |
| The PC engine and plugins | `bsp/host/fascon2_plat_host.c`, `FASCON_*_LIB`, `FASCON_*_SEED` | §7 |
| Stubs | `--spe=off`, `--photonic=off`, `--quantum=off`, `#[allow(spe_stub)]` and friends | §8 |
| Transparency | `fascon regions`, `--emit-strict-fascon` | §9 |
| The HPC profile | F3910 (warning), F3911 | §10 |
| Libraries in pure Fascon | `quantum::bell_qft`, `quantum::cell_statevec`, `photonic::mesh`, `photonic::cell_mesh` | §11 |

## 0. Invariants (quality gates)

| Gate | How it is checked |
| --- | --- |
| The generated C of existing programs that use none of the three tables does not change by a single byte (comments and whitespace aside) | `python3 tools/compare_c.py`: every program of `examples/` and `tests/` in 11 modes (default, `--columns mirrored / off`, `--nontemporal on / off`, `--fast-math`, `--lang ja`, `--target x86_64 / i686 / hpc / generic-os`) against `tests/golden_c.json`, recorded with the released 1.0.0 binary. The code generator was first split into `codegen.rs` (hub), `codegen_ir.rs`, `codegen_mono.rs`, `codegen_soa.rs`, `codegen_kernel.rs`, `codegen_tsoa.rs` and `codegen_gc.rs` with the same check (see [ARCHITECTURE.md](ARCHITECTURE.md)) |
| No lifetimes, generics, raw pointers, `unsafe` or 0.1-only syntax; the new keywords are contextual | `spe_arena`, `photonic_arena` and `quantum_arena` only at the start of an item in the form `name @x:`; `SpeBuf`, `SpeFence`, `OptMode`, `OptBus`, `OptFence`, `Qubit`, `QReg` and `QpuFence` yield to a struct of the same name, and the `<@x>` of a handle is an arena argument like that of `Id<@a>` (the `N` of `OptBus<@o, N>` is a compile-time integer, as in `[T; N]`) |
| Zero external crates; 32-bit and freestanding builds | `Cargo.toml` has no dependencies. The generated C compiles without warnings under `-Werror=int-conversion -Werror=incompatible-pointer-types` (the tests use `-Wall -Wextra -Werror` with gcc and clang), with `FASCON2_FREESTANDING` and on `--target i686 / armv7 / armv7m / armv6m / riscv32` (the stubs run on Cortex-M0 / M3 and RV32 without a C library) |
| No black boxes | The command queues, SPE fence tables, channel bitmaps and local-store lanes are static arrays whose size is known at compile time (.bss). The generated C calls no malloc and creates no thread; threads exist only in the device layer (`bsp/host`). Every size, the local-store check, the tiling split, the automatic releases and the flush lines are shown by `fascon regions` and `--emit-strict-fascon` (§9) |
| Dictionary, rules and fixes | The new codes are in `data/dictionary.json` (Japanese and English), `data/rules.json` and `data/fixes.json`; `python3 tools/sync_dictionary.py && python3 tools/check_dictionary.py` pass, and `fascon explain --engine 1` prints the three steps for every `tests/err` file |
| Strict form round trip | Compiling the `--emit-strict-fascon` output again gives the same C (the sugar is written as `gate1` / `gate2` / `elem1` / `elem2`, automatic releases as explicit statements, §9) |
| Package safety label | `src/pkg.rs` labels programs that use the three tables "Cell-SPE / Photonic / Quantum offload" (Low-Level / Hardware) |

## 1. Cell theory: `spe_arena`, `#[local_store]`, `#[spe_kernel]`, `SpeBuf`, `SpeFence`

The local store is not a fixed hardware number: it is written per target, for the L2 of a PC (256 KiB to 1 MiB), the HBM / L2 of a supercomputer (2 to 16 MiB) or the SRAM of a microcontroller (16 to 64 KiB).

```fascon
#[wire(le)]
struct QChunk {
    re: [f64; 4096],
    im: [f64; 4096],
}

#[local_store(262144)]                 // 1,024 B to 16 MiB; left out: 262,144 (the 256 KiB of a Cell SPE)
spe_arena @spe: QChunk[4];             // 4 chunks (1 to 4096; left out: 16); one chunk must fit the local store (F2710)

#[spe_kernel]
fn hadamard_low(c: &mut QChunk, q: u64) {   // only its chunk and constants (F2712)
    // ...
}

fn main() {
    let h: SpeBuf<@spe> = @spe.alloc(QChunk { re: [0.0; 4096], im: [0.0; 4096] }).unwrap();
    @spe[h].re[0] = 1.0;                              // the PPE (calling core) reads and writes chunks
    let f: SpeFence<@spe> = @spe.dispatch(hadamard_low, 0, h);   // h moves to an SPE (using h now is F0382)
    let back: SpeBuf<@spe> = @spe.reclaim_wait(f).unwrap();        // or reclaim(f): Some when done, no wait
    @spe.free(back);
}
```

- **Elements** are plain old data: integers, floats and arrays / structs of them (F2714). One element is one chunk and is copied whole into a local store, so it must fit `#[local_store]` (F2710). A table cannot be iterated with `for` (F2711).
- **Operations**: `alloc`, `free`, `dispatch(kernel, arg, h)`, `reclaim(f)`, `reclaim_wait(f)` (the Sleep effect), `local_store()`, `len()`, `capacity()`. `SpeBuf` and `SpeFence` of another spe_arena are F2711.
- **Kernels**: `#[spe_kernel] fn k(chunk: &mut T, arg: u64)` (the argument is an integer or a float and may be left out; no result). The kernel is checked as a pure computation over its chunk: no heap, no other arena, no I/O, no system call, no call to a function that does any of these (F2712). Its chunk pointer is `restrict` and its loops carry the vectorization hint `F20_SPE_SIMD` (clang); `F20_SPE_KERNEL` marks it hot.
- **Generated C**: per kernel a DMA trampoline `fsc_spe_dma_<table>_<kernel>` takes a free local-store lane, copies the chunk in (get), runs the kernel and copies it back (put). The lanes are `static FASCON_MAYBE_UNUSED F20_ALIGN128 uint8_t arena_<table>_ls[LANES][LS]` with `LANES = min(64 MiB / LS, 8)`, and `_Static_assert(sizeof(T) <= LS)` repeats F2710 in C. The device is reached only through `f20_spe_*` of the runtime and the three hooks `fascon_plat_spe_dispatch / poll / wait`. A stale `SpeBuf` (or a second reclaim of one ticket) stops with panic 0x0014 or gives `None`.

## 2. Photonic computing: `photonic_arena`, `OptMode`, `OptBus`, `OptFence`

```fascon
photonic_arena @opt: 256;              // 1 to 4096 optical modes (`photonic_arena @opt:;` holds 4096)

fn main() {
    let m0: OptMode<@opt> = @opt.alloc().unwrap();       // a mode in the vacuum
    let m1: OptMode<@opt> = @opt.alloc().unwrap();
    @opt.single_photon(&mut m0);
    @opt.phase_shift(&mut m0, 1.5707963);
    @opt.beam_splitter(&mut m0, &mut m1, 0.785398, 0.0); // the same mode twice is F0499
    let p0: u32 = @opt.photon_detect(m0);                // consumes m0 (using it again is F0382)
    let x1: f64 = @opt.homodyne(m1, 0.0);                // the quadrature at angle 0

    let bus: OptBus<@opt, 16> = @opt.alloc_bus(16).unwrap();   // 16 contiguous modes (1 to 64)
    @opt.beam_splitter_at(&mut bus, 0, 1, 0.785398, 0.0);       // equal constant indices: F2725
    let hits: u64 = @opt.detect_bus(bus);                       // bit i = mode i counted photons
}
```

- **Elements** take `&mut` modes: `phase_shift(m, φ)`, `displace(m, r, φ)`, `single_photon(m)`, `beam_splitter(a, b, θ, φ)`, `mzi(a, b, θ, φ)`; on a bus each has an `_at` form that picks modes by index. The generic forms `elem1(&mut m, id, p0, p1)`, `elem2(&mut a, &mut b, id, p0, p1)`, `elem1_at`, `elem2_at` take the `FASCON_OPT_*` numbers of `include/fascon_accel_abi.h` (128 to 255 are left to plugins). An unknown element is F2720 with the list of known ones.
- **Reads consume the handle**: `photon_detect(m)` (u32 photon count), `homodyne(m, θ)` (f64 quadrature), `detect_bus(bus)` (u64 click mask); `quench(m)` and `quench_bus(bus)` return modes to the vacuum without reading them. A mode or bus that leaves its scope on any path without one of these is quenched automatically, with warning F2724 (§2.1).
- **Batch mesh runs**: `@opt.dispatch_mvm(mesh, wavelengths)` starts a matrix-vector multiplication of a mesh registered in C with `FASCON_OPT_MESH(id)` (in `<name>.accel.c`, built along with the program) and returns `OptFence<@opt>`, waited for with `reclaim(f)` / `reclaim_wait(f)`.
- **Storage**: optical modes and buses live only in locals, parameters, return values and Options / arrays of them. `#[wire]`, `#[stable_abi]`, `#[secret]`, shared arenas, gc_arena, bump_arena and statics are F2722; another table or `for id in @opt` is F2721. Two-input elements on a bus whose indices are equal at run time stop with panic 0x0015 before anything reaches the device.

### 2.1 Where the automatic quench and reset happen (F2724 / F2734)

The flow analysis (`flow.rs`) follows every path: early returns, `?`, `break`, both arms of an `if` and every arm of a `match`. At a join the set of handles that "may still be held" is the union of the arms, so a mode detected in one branch only is quenched at the scope exit of the other path. The automatic release is code like any other: `fascon regions` lists the lines, and the strict form writes it as an explicit statement (`opt.quench(m); // automatic quench (F2724)`), which compiles to the same C.

## 3. Gate-model quantum computing: `quantum_arena`

```fascon
quantum_arena @qpu: 1024;              // 1 to 4096 qubits

fn main() {
    let q0: Qubit<@qpu> = @qpu.alloc().unwrap();
    let q1: Qubit<@qpu> = @qpu.alloc().unwrap();
    @qpu.gate1(&mut q0, 1, 0.0, 0.0, 0.0);          // generic: FASCON_QUANTUM_H = 1
    @qpu.h(&mut q0);
    @qpu.cnot(&mut q0, &mut q1);                    // = cx; the same qubit twice is F0499
    let r: QReg<@qpu, 8> = @qpu.alloc_reg(8).unwrap();    // 8 contiguous qubits (1 to 64)
    @qpu.cnot_at(&mut r, 0, 1);                     // equal constant indices: F2735 (at run time: panic 0x0016)
    let b0: u8 = @qpu.measure(q0);
    let bits: u64 = @qpu.measure_reg(r);
    @qpu.reset(q1);
}
```

- The handles (`Qubit<@q>`, `QReg<@q, N>`, `QpuFence<@q>`), the gates `h x y z s sdg t tdg rx ry rz p u3` and `cx (= cnot) cy cz swap cp crz` (with `_at` on registers), measurement, reset and the no-cloning checks are those of `qpu_arena` ([SPEC-1.0-QPU.md](SPEC-1.0-QPU.md)). The generic forms `gate1(&mut q, id, p0, p1, p2)`, `gate2(&mut a, &mut b, id, p0, p1, p2)`, `gate1_at`, `gate2_at` take `FASCON_QUANTUM_*` numbers (1 to 13 for one qubit, 13 = U3(θ, φ, λ); 32 to 37 for two; 128 to 255 for plugins).
- Unlike `qpu_arena`, a `quantum_arena` goes through the common plugin ABI (`fascon_plat_accel_*`, §6), so one plugin can serve photonic and quantum tables, and it can be tiled with `bind_spe`. Batch circuit runs use `@q.dispatch(id, shots)` with circuits registered by `FASCON_QUANTUM_CIRCUIT(id)` in `<name>.accel.c`.
- Diagnostics F2730–F2735 are shared with `qpu_arena` (the numbers moved from F2710–F2715 to F2730–F2735 in December 2026 so that the Cell codes could take F2710–F2715): capacities and widths F2730, another table / `for` / indexing F2731, storage F2732, `--quantum=off` F2733 (warning), the automatic reset F2734 (warning), the same index in a register F2735.

## 4. Automatic tiling: `bind_spe`

```fascon
#[local_store(262144)]
spe_arena @spe: Tile[8];
quantum_arena @qpu: 64;
photonic_arena @opt: 128;
@qpu.bind_spe(@spe);                   // at top level: bound from initialization (static)
@opt.bind_spe(@spe);                   // inside a function: bound from that statement on
```

- **Quantum** (gate fusion and chunk parallelism): a tile is local store / 16 bytes of amplitudes, the low log2(LS / 16) qubits of a cell (2^14 amplitudes for 256 KiB). Consecutive gates on those bits are fused into runs (up to 64 gates per run) and applied tile by tile in the cache; the chunks of the high bits run in parallel on the virtual SPEs with double buffering. `QReg<@qpu, 16>` fully entangled is a 1 MiB cell, 4 chunks of 2^14.
- **Photonic** (space, depth and wavelength): `dispatch_mvm` meshes are split into spatial mode blocks overlapped by the light cone on both sides, mesh-depth tiles (columns of MZIs) and wavelength (WDM) chunks, sized so a block fits the local store, and run in parallel with ping-pong planes.
- **Checks**: only photonic and quantum tables can be bound, and only to an spe_arena (F2721 / F2731; a qpu_arena is F2730). The local store must hold the smallest tile: 32,768 bytes for quantum (two buffers of 1,024 amplitudes) and 16,384 bytes for photonic tables (two buffers of a 16 × 16 block of the transfer matrix and the fields of 16 wavelengths) (F2715).
- The simple mode (no `bind_spe`), automatic tiling and hand-written `#[spe_kernel]` code are all available, one at a time or together (opt-in step by step).

## 5. Errors and warnings

| Code | Meaning |
| --- | --- |
| F2710 | One chunk of an spe_arena exceeds `#[local_store]`; the local store (1,024 B to 16 MiB) or capacity (1 to 4096) is out of range; an operation that does not exist |
| F2711 | `SpeBuf` / `SpeFence` of another spe_arena, the wrong type, a table that is not an spe_arena, `for id in @spe` |
| F2712 | An `#[spe_kernel]` touches something outside its local store (heap, another arena, I/O, system calls) or has the wrong shape; dispatching a function that is not a kernel |
| F2713 (warning) | An spe_arena compiled with `--spe=off` (chunks run in place in main memory, one by one) |
| F2714 | The element of an spe_arena is not plain old data (own, Id, references, handles, Option, function pointers) |
| F2715 | The local store of the spe_arena given to `bind_spe` is too small for the smallest tile |
| F2720 | A photonic capacity (1 to 4096) or bus width (1 to 64) out of range, an element or operation that does not exist |
| F2721 | Optical modes, buses or tickets of another table, `OptMode<@a>` of an ordinary arena, `for id in @opt`, indexing |
| F2722 | An optical mode or bus stored in `#[wire]` / `#[stable_abi]` / `#[secret]`, a shared table, gc_arena, bump_arena or a static |
| F2723 (warning) | A photonic_arena compiled with `--photonic=off` |
| F2724 (warning) | An optical mode or bus left its scope without detection or quench and was quenched automatically |
| F2725 | A two-input element on a bus (`beam_splitter_at`, `elem2_at`, ...) whose two indices are the same constant or variable (at run time: panic 0x0015) |
| F2730–F2735 | As for `qpu_arena` (§3); `--quantum=off` is F2733 |
| F3910 (warning) | `--target hpc`: a function reachable from a compute-core root works on a photonic or quantum table (`#[allow(hpc_io)]` lifts it) |
| F3911 | A batch flush or `reclaim_wait` inside `critical`, `irq`, `rcu_read` or `atomic` (photonic, quantum and Cell-SPE) |
| F0382 / F0499 | Reused: a handle used after dispatch, free, detection, measure or reset; the same mode or qubit borrowed twice by one element or gate |
| F2603 | Reused: an operation with the Sleep effect (`reclaim_wait`) reached from `irq` or `critical` |

Every code has a dictionary entry and an explanation rule, and many have quick fixes (`data/fixes.json`): F2724 inserts `@opt.quench(m);` (or `quench_bus`) before the scope exit, F2713 / F2723 / F2733 add `#[allow(spe_stub)]` / `#[allow(photonic_stub)]` / `#[allow(quantum_stub)]`, and F2725 / F2735 move the second index to the next channel.

## 6. The common plugin ABI and the runtime

`include/fascon_accel_abi.h` is the public C header (C11 and C++17, `extern "C"`):

```c
#define FASCON_ACCEL_ABI_VERSION 1u
typedef struct {
    uint16_t domain;   /* 1 = photonic, 2 = quantum, 3 = Cell-SPE */
    uint16_t op;       /* kind | number (FASCON_ACCEL_OP_*, FASCON_OPT_*, FASCON_QUANTUM_*) */
    uint16_t ch0, ch1;
    double param0, param1, param2;
} f20_accel_cmd_t;     /* 32 bytes, checked with a static assertion */

uint32_t fascon_accel_plugin_abi_version(void);
void fascon_plat_accel_init(uint16_t domain, uint32_t arena_id, uint32_t capacity);
void fascon_plat_accel_flush_batch(uint16_t domain, uint32_t arena_id, const f20_accel_cmd_t *cmds, uint32_t len, double *out_vals);
void fascon_plat_accel_release_range(uint16_t domain, uint32_t arena_id, uint32_t base_ch, uint32_t count);
int  fascon_plat_accel_dispatch(uint16_t domain, uint32_t arena_id, uint32_t kernel_id, uint32_t batch_size, uint64_t *out_fence);
int  fascon_plat_accel_poll(uint64_t fence);
void fascon_plat_accel_wait(uint64_t fence);
int  fascon_plat_spe_dispatch(uint32_t arena_id, uint32_t slot_idx, void (*kernel_fn)(void *, uint64_t),
                              void *main_mem_ptr, size_t chunk_bytes, uint64_t arg, uint64_t *out_fence);
int  fascon_plat_spe_poll(uint64_t fence);
void fascon_plat_spe_wait(uint64_t fence);
```

- The runtime (`runtime/fascon2_rt.h`, the section guarded by `FASCON2_SPE || FASCON2_ACCEL`) keeps one static command queue per table (256 commands of 32 bytes, 256 results of 8 bytes), a channel bitmap, a batch-run table of 64 entries and the SPE fence tables. Elements and gates are queued; the queue is sent with `fascon_plat_accel_flush_batch` at reads (detection, homodyne, measurement), waits, and when it is full. Values read back come through `out_vals`.
- Platform layers implement the nine hooks: `bsp/host` (the PC engine, §7), and `bsp/portable-stub` or any BSP that leaves them out gets the runtime stubs (`F20_SPE_STUB`, `F20_ACCEL_STUB`): kernels run in place, elements and gates do nothing, reads give 0.
- Panics: 0x0014 SPE (cannot offload, a stale `SpeBuf`), 0x0015 photonic and common (a stale handle, a cell that is too large, a plugin that cannot be loaded, equal bus indices), 0x0016 equal register indices in a quantum_arena.

## 7. The PC engine (`bsp/host/fascon2_plat_host.c`) and plugins

`fascon run` links a dependency-free engine into the PC build:

- **Virtual SPEs**: a pool of worker threads (`FASCON_SPE_WORKERS`, by default the number of logical CPUs, 1 to 8) takes jobs from a FIFO. Each worker owns 128-byte-aligned local stores; the DMA model copies chunks in and out.
- **Quantum, dynamic cell partitioning**: every qubit starts as its own cell of two amplitudes. A two-qubit gate joins two cells by a tensor product only when it connects them, and measurement and reset project and take the qubit out of its cell again. One cell holds at most `FASCON_ACCEL_MAX_CELL_BITS` qubits (20 by default, 2 to 28; a larger cell stops with panic 0x0015), so 64 or more qubits run as long as entanglement stays local (`tests/ok/quantum_cell_64q.fsc`).
- **Photonic**: vacuum and coherent light are kept as a product of complex amplitudes; modes join a Fock cell in the photon-number basis (`FASCON_PHOTONIC_CUTOFF` levels per mode, 4 by default) only when non-classical light such as single photons mixes. Beam-splitter coefficients are cached per photon-number pair. The Hong-Ou-Mandel dip comes out exactly (`tests/ok/photonic_hom.fsc`).
- **Tiling** (with `bind_spe`): quantum tiles of log2(min(LS, 256 KiB) / 16) bits with fusion runs of up to 64 gates; photonic meshes in min(modes, 8)-column depth tiles, light-cone-overlapped mode blocks and wavelength chunks.
- **Reproducibility**: `FASCON_QPU_SEED` and `FASCON_PHOTONIC_SEED` fix measurements, detections and homodyne noise (the tests compare x86-64 with i686, and with armv7 where its toolchain is installed: the same bits).
- **Plugins**: `FASCON_PHOTONIC_LIB`, `FASCON_QPU_LIB` and `FASCON_SPE_LIB` name shared libraries (.so / .dylib / .dll) loaded at run time. The host checks `fascon_accel_plugin_abi_version()` and the required symbols and stops with the reason (panic 0x0015) on a mismatch or a missing library. The template is `examples/accel_plugin_stub.c`.
- **Cluster** (December 2026): `--target cluster` sends the same spe_arena chunks and bind_spe tiles to compute nodes through this `fascon_plat_spe_*` layer (node processes or threads on the PC, cluster plugins through `FASCON_SPE_LIB`); see [SPEC-1.0-CLUSTER.md](SPEC-1.0-CLUSTER.md).
- **Statistics**: `FASCON_ACCEL_STATS=1` prints, at exit, the virtual SPEs, flushes, commands, cell merges / splits and the largest cell, and the fused gates and chunks of tiled runs.

## 8. Stubs: `--spe=off`, `--photonic=off`, `--quantum=off`

`--spe=off` (or `FASCON_SPE=off`) runs kernels in place in main memory, in order, with no `fascon_plat_spe_*` call (warning F2713; the output is the same). `--photonic=off` / `FASCON_PHOTONIC=off` (F2723) and `--quantum=off` / `FASCON_QUANTUM=off` (F2733, separate from `--qpu=off` of qpu_arena) build stubs whose elements and gates do nothing and whose reads give 0; the PC engine is not linked. `#[allow(spe_stub)]`, `#[allow(photonic_stub)]` and `#[allow(quantum_stub)]` on the table silence the warnings and survive the strict form.

## 9. Transparency: `fascon regions` and the strict form

`fascon regions` shows, per table:

```text
spe_arena spe: chunk = 131,072 B / 262,144 B local_store (50.0% — fits in L2 cache)
  local-store lanes: 8 × 262,144 B = 2,097,152 B (.bss, static arrays on a 128 B boundary: DMA get -> kernel -> put), fence tables ...
  #[spe_kernel] fn hadamard_low(c: &mut QChunk, q: u64) — checked (F2712)
quantum_arena qpu: 64 channels; static runtime memory ≈ 11,090 B (command queue 256 × 32 B + results 256 × 8 B, ...); no malloc and no thread creation
  bind_spe(spe) static (top level; from initialization): tile = local store 262,144 B / 16 B = 2^14 amplitudes (the low 14 qubits of a cell) ...
    QReg<@qpu, 16>: 1,048,576 B cell (when fully entangled) → 4 chunks × 2^14 (262,144 B)
  batch flushes (lines that send the command queue; also whenever the queue is full): 38 measure_reg, 56 measure_reg
  how handles are consumed: 2 explicit / 0 automatic reset at a scope exit (F2734)
```

`--emit-strict-fascon` writes the sugar as the generic operations (`qpu.gate2(a, b, 32u32, 0.0f64, 0.0f64, 0.0f64);`, `opt.elem2_at(bus, i, i + 1u32, 2u32, theta, 0.0f64);`), every automatic quench or reset as an explicit statement with a comment, `bind_spe` as a statement and `#[local_store(..)]` with its value; compiling it again gives the same C.

## 10. The HPC profile (`--target hpc`)

Compute cores must not wait on a device: a function reachable from a compute-core root (`spawn_on(1.., ...)`) that works on a photonic or quantum table is warning F3910 (`#[allow(hpc_io)]` on the function lifts it; the management core is not affected). A batch flush or `reclaim_wait` inside `critical`, `irq`, `rcu_read` or `atomic` is error F3911 for all three tables, and the Sleep effect of `reclaim_wait` reaching `irq` / `critical` is F2603 as before.

## 11. Libraries in pure Fascon

| Module | What it offers |
| --- | --- |
| `quantum::bell_qft` | `bell`, `ghz8`, `teleport`, `qft4` / `iqft4`, `qft_roundtrip`, `phase_estimate`, `in_use` on a quantum_arena of 64 qubits |
| `quantum::cell_statevec` | A Cell-style state-vector engine (1 to 16 qubits) in an spe_arena: gates on the low 12 qubits are queued, fused (up to 32) and run on every chunk in parallel by the kernel `run_low`; gates on high bits mix chunk pairs on the PPE. `init`, `h`, `x`, `z`, `rz`, `ry`, `p`, `cx`, `cz`, `prob`, `measure_all`, `fused`, `runs`, `chunks` |
| `photonic::mesh` | 8-mode Clements and Reck meshes on a bus (`clements8`, `reck8`), boson sampling (`boson8`), Hong-Ou-Mandel (`hom`), coherent homodyne |
| `photonic::cell_mesh` | An optical NPU: a 16-mode Clements / Reck mesh (120 MZIs) over up to 256 wavelengths, split into chunks of 32 wavelengths run in parallel by the kernel `mesh_tile`; `load_clements`, `load_reck`, `set_field`, `field_re`, `field_im`, `power`, `run`, `runs`, `mvm` (a mesh registered in C, tiled by `bind_spe`) |

Import them with `import quantum::cell_statevec;` and friends; `tests/ok/lib_accel.fsc` checks all four.

## 12. Tests

- `tests/ok`: `spe_cell_quantum.fsc` (256 KiB chunks and double-buffered kernels), `photonic_cell_mesh.fsc` (a 64-channel bus, Clements mesh and WDM batches with `bind_spe`), `quantum_cell_tiled.fsc` (gate fusion on `QReg<@qpu, 16>`), `photonic_hom.fsc`, `quantum_bell.fsc`, `quantum_cell_64q.fsc` (the simple mode), `lib_accel.fsc` (the four libraries). Each also runs on `--target i686`, and the strict round trip covers them.
- `tests/err`: every code of §5, including the warnings (files marked `// fascon-test: warning`).
- `tests/accel`: where F2724 / F2734 / F3910 land, the panics 0x0015 / 0x0016, the seeds, plugins (the template, a version mismatch, a missing library) and the stubs without a C library on Cortex-M0 / M3 and RV32.
- `tests/run_tests.py` also checks the generated C and the runtime (only the nine hooks; no malloc, threads, SDKs or assembly), the public header against the runtime (both include orders, C11 and C++17), the PC engine under ASan + UBSan and TSan, `-Wall -Wextra -Werror` with gcc and clang (real and stub), the regions lines, the package label and the strict form.

## 13. Scope of the guarantees and limits

The engines run on PCs only: no Cell processor, photonic chip, quantum device or vendor SDK was used, and the hooks of a real device are for its platform layer or plugin to write. The quantum engine is exact up to the cell limit and has no noise model; the photonic engine truncates Fock space at `FASCON_PHOTONIC_CUTOFF` levels. Plugins were loaded on Linux (the template and the version and missing-library checks); the PC engine was compiled and linked for Windows x64 and macOS (arm64, x86-64) with zig cc, but run on Linux only; the 32-bit targets ran under `-m32` and QEMU user mode. The vectorization hints are hints: whether a loop is vectorized is up to the C compiler.
