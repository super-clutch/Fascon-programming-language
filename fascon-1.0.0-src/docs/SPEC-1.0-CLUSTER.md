# Fascon 1.0 — Distributed tiling with `--target cluster` (spe_arena and bind_spe across compute nodes)

The version stays **Fascon 1.0 (1.0.0)**. This document extends `spe_arena` and `bind_spe` (`SPEC-1.0-ACCEL.md`) to many compute nodes without any new syntax: the same Fascon source runs on one machine or on a cluster, and only the target changes (December 2026). The Japanese version is `SPEC-1.0-CLUSTER.ja.md`.

```sh
fascon run app.fsc                          # local: virtual SPEs on this machine
fascon run app.fsc --target cluster         # the same source; tiles go to compute nodes
FASCON_SPE_LIB=./libspe_cluster.so fascon run app.fsc --target cluster   # your own transport (TCP, RDMA, MPI, a custom bus)
```

The target can also be chosen as `--target hpc+cluster`, with the environment variable `FASCON_TARGET=cluster`, by `// fascon-target: cluster` in the first 20 lines of the main file (then `FASCON_SPE_LIB=./my_cluster_backend.so fascon run app.fsc` needs no flag at all), or by a board package:

```toml
[spe]
transport = "cluster"     # "local" (default) | "cluster" (also "network" / "remote")
nodes = 8                 # 1 to 64; FASCON_BOARD_SPE_NODES for the BSP (default 4 for cluster, 1 for local)
```

## 1. What travels

| Work | Tile | Layout on the wire |
| --- | --- | --- |
| `@spe.dispatch(kernel, arg, h)` | one chunk = one element of the `spe_arena`, at most `#[local_store(N)]` bytes (F2710) | `#[wire(le)]` / `#[wire(be)]`: bytes of a fixed byte order (nodes of any CPU); other POD: the layout of this CPU (nodes of the same ABI) |
| `@q.bind_spe(@spe)` (quantum) | a run of fused gates on 2^tb amplitudes, tb = log2(local store / 16) | the contiguous `re` / `im` slices of the tile (True-SoA) behind a header with the fused gate list |
| `@o.bind_spe(@spe)` (photonic) | one mesh-depth tile: the θ / φ of its columns and one WDM chunk of fields | the contiguous field slices behind a header |

No dynamic object graph is serialized: a tile is a flat byte range that the kernel reads and writes in place, exactly the chunk a local store would hold. Up to two tiles are in flight per node (**double buffering**): while a node computes one tile, its receiving thread reads the next one into the other buffer.

## 2. What the generated C adds — and what it never contains

For a program that uses `spe_arena`, `--target cluster` adds exactly two things to the generated C:

```c
#define FASCON2_SPE_CLUSTER 1 /* --target cluster: ... */
...
const f20_spe_kernel_t fascon_spe_kernel_table[] = {
    { fsc_spe_dma_spe_hadamard_low, ARENA_spe_SPE_ID, (uint32_t)sizeof(fsc_QChunk), ARENA_spe_LS, FASCON_SPE_LAYOUT_WIRE_LE, "spe.hadamard_low" },
};
const uint32_t fascon_spe_kernel_count = 1u;
```

The table lists the DMA trampolines of the program (spe_arena order, then function order) with the chunk size, the local store and the layout. **No socket, RDMA, MPI, process or thread API appears in the generated C**; it still calls only the three `fascon_plat_spe_*` hooks through the runtime. Programs without `spe_arena` compile to the same C with or without `--target cluster`, and every program compiles to the same C as 1.0.0 without it (`tools/compare_c.py`, 11 modes).

Kernels travel as **numbers of this table, never as pointers**. A node looks the number up in its own copy of the same program and refuses numbers outside the table and tiles whose size does not fit the kernel (it answers REFUSED and ends).

## 3. The PC implementation (`bsp/host/fascon2_plat_host.c`)

| Setting | Meaning |
| --- | --- |
| `FASCON_CLUSTER_NODES=N` | number of nodes, 1 to 64 (default 4) |
| `FASCON_CLUSTER_MODE=threads` | node threads in this process instead of node processes (Windows always uses node threads joined by pipes) |
| `FASCON_ACCEL_STATS=1` | per-node tile counts and bytes at exit; every node process reports its pid and tiles |
| `FASCON_SPE_LIB=path` | load a plugin that takes over the transport (§4) |
| `FASCON_SPE_NODE`, `FASCON_SPE_NODE_INDEX` | set by the PPE when it starts a node process (`fd:<n>` for the built-in nodes); a process started with it serves tiles instead of running `main` |

On POSIX the PPE (the process running `main`) starts the **same executable** again as N node processes (`posix_spawn`), joined by socket pairs; the 40-byte header is `{magic "FSCT", kind, seq, kernel, arg, bytes}`. Each node has a sender thread and a receiver thread on the PPE side and a receiving thread plus two buffers on the node side. Results come back in the order sent and are written straight into main memory (chunks) or unpacked by the tiler (bind_spe tiles). At exit the PPE finishes every queued tile, sends the end to all nodes and waits for them. If a node fails, the PPE stops with `FASCON PANIC 0x0014` and the reason; it never hangs.

The results are the same bit for bit as local runs: each tile is computed by the same compiled kernel on the same bytes, and the order of writes back to main memory does not depend on the node.

## 4. Plugins: your own transport without touching the compiler

The plugin ABI stays **version 1**. A cluster backend is an ordinary `FASCON_SPE_LIB` library (`fascon_accel_plugin_abi_version`, `fascon_plat_spe_dispatch` / `poll` / `wait`) with two optional exports declared in `include/fascon_accel_abi.h`:

```c
typedef struct fascon_spe_host {
    uint32_t size;                                   /* grows only at the end */
    uint32_t nodes;                                  /* FASCON_CLUSTER_NODES */
    uint64_t (*kernel_id)(fascon_spe_kernel_fn fn);  /* the same number in every process (FASCON_SPE_NO_KERNEL if unknown) */
    fascon_spe_kernel_fn (*kernel_fn)(uint64_t id);  /* the function of this process (NULL if unknown) */
    uint32_t (*tile_bytes_max)(void);                /* the largest tile (node buffers) */
    const char *node;                                /* FASCON_SPE_NODE in a node process, NULL on the PPE */
    const char *program;                             /* the path of this program */
} fascon_spe_host_t;

void fascon_spe_cluster_attach(const fascon_spe_host_t *host);   /* PPE: called once, before the first dispatch */
int  fascon_spe_cluster_node_main(const fascon_spe_host_t *host); /* node: serve tiles, return the exit code */
```

`examples/spe_cluster_plugin.c` is a complete TCP backend (POSIX and Winsock): it starts `FASCON_CLUSTER_NODES` node processes on this machine (2 by default), or connects to nodes started first on other machines:

```sh
cc -shared -fPIC -O2 -pthread -I include examples/spe_cluster_plugin.c -o libspe_cluster.so
# one machine
FASCON_SPE_LIB=./libspe_cluster.so fascon run app.fsc --target cluster
# across machines: the same program binary on every node, started first
node A:  FASCON_SPE_NODE=listen:7000 FASCON_SPE_LIB=./libspe_cluster.so ./app
node B:  FASCON_SPE_NODE=listen:7000 FASCON_SPE_LIB=./libspe_cluster.so ./app
PPE:     FASCON_CLUSTER_PEERS=nodeA:7000,nodeB:7000 FASCON_SPE_LIB=./libspe_cluster.so ./app
```

Its headers are fixed little-endian, so nodes may have another CPU when the chunks are `#[wire]`. To move to RDMA, MPI or a custom bus, replace its four transport functions (`node_connect`, `node_accept`, `io_read`, `io_write`). The template has no authentication or encryption: run it inside a trusted network or a tunnel. Plugins without the two cluster exports keep working: a function without a number (`kernel_id` gives `FASCON_SPE_NO_KERNEL`, as in programs built without `--target cluster`) runs in place.

## 5. Bare-metal boards

`[spe] transport = "cluster"` in `board.toml` sets `FASCON2_SPE_CLUSTER` for the program and `#define FASCON_BOARD_SPE_CLUSTER 1` / `#define FASCON_BOARD_SPE_NODES N` in `fascon_board.h`. A board whose `fascon_plat_spe_*` layer reaches other SoCs or accelerators over its own bus uses the kernel table the same way: send the number and the tile, run `fascon_spe_kernel_table[number].fn` on the far side.

## 6. Transparency and labels

`fascon regions --target cluster` shows, per `spe_arena` and per bound table, the tile size, the layout, double buffering, the kernel numbers and the transport:

```
  spe_arena spe: chunk = 131,072 B / 262,144 B local_store (50.0% — fits in L2 cache)
                    ...
                    --target cluster: one chunk = one tile (131,072 B, within #[local_store(262,144)]) sent to a compute node as
                    #[wire(le)] little-endian bytes (nodes of any CPU); up to 2 tiles in flight per node (double buffering); kernels
                    travel as numbers of fascon_spe_kernel_table (#0 spe.hadamard_low); transfers go through the fascon_plat_spe_*
                    layer only (PC: FASCON_CLUSTER_NODES node processes, 4 by default; FASCON_SPE_LIB: a TCP / RDMA / MPI plugin,
                    template examples/spe_cluster_plugin.c)
```

`fascon pkg` adds the reason "Cluster offload (spe_arena tiles to compute nodes)" to a package that uses `spe_arena` and asks for the cluster (`// fascon-target: cluster` or `[spe] transport` in its `board.toml`), and labels the C it ships for the toolchain to load: "native C: SPE / cluster plugin (loaded through FASCON_SPE_LIB)" and "native C: accelerator plugin". A package without `spe_arena` stays "Pure Safe" even with the directive, because nothing is offloaded.

## 7. Limits

- Nodes run the same program image: kernel numbers are fixed per build.
- Chunks without `#[wire]` need nodes of the same ABI; with `#[wire]` any CPU works.
- `--spe=off` runs every chunk in place on the calling core, cluster or not.
- The built-in PC nodes are a simulation of a cluster on one machine (they show the protocol, the double buffering and the bit-exact results); real clusters use a plugin.

## 8. Quality gates

| Gate | Check |
| --- | --- |
| No new syntax | `src/lexer.rs`, `src/parser.rs`, `src/ast.rs` unchanged; strict form round trip with `--target cluster` |
| Existing C unchanged | `python3 tools/compare_c.py` (11 modes); programs without `spe_arena` give the same C with `--target cluster` |
| No network API in the generated C | `tests/run_tests.py` scans the C of every cluster build for socket / RDMA / MPI / process / thread / dlopen calls |
| Same results as local runs | `spe_cell_quantum`, `quantum_cell_tiled`, `photonic_cell_mesh`, `lib_accel` and `tests/accel/plugin.fsc` with 4, 1 and 3 node processes and with node threads; through `examples/spe_cluster_plugin.c` (gcc / clang, 2 and 3 nodes, `FASCON_CLUSTER_PEERS` with listening nodes) and through `examples/accel_plugin_stub.c` |
| Robustness | nodes refuse unknown kernel numbers and wrong sizes; a missing plugin stops with 0x0014 instead of hanging; ASan + UBSan and TSan on node processes and node threads; gcc / clang `-Wall -Wextra -Werror` |
| ABI | `include/fascon_accel_abi.h` agrees with the runtime in both include orders, C11 and C++17 |
