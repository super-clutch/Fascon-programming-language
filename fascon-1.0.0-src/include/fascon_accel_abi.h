/* fascon_accel_abi.h — Fascon 1.0 の共通プラグイン ABI（光・量子・Cell-SPE。2026-12）
 * fascon_accel_abi.h — the common plugin ABI of Fascon 1.0 (photonic, quantum, Cell-SPE; December 2026)
 *
 * コンパイラを改造せずに、独自の光・量子シミュレータ、実機の SDK（.so / .dylib / .dll）、FPGA のコントローラ、スーパー
 * コンピュータの分散（MPI）エンジンを差し込むための C ヘッダ。生成 C は photonic_arena / quantum_arena の操作を 32 バイトの
 * コマンド（f20_accel_cmd_t）の列に積み、読み出し（測定・検出）・列が満杯・バッチ実行の待ちのときにまとめて
 * fascon_plat_accel_flush_batch へ渡す。spe_arena の dispatch は 1 つの塊（chunk）ごとに fascon_plat_spe_dispatch を呼ぶ。
 * the C header for plugging in your own photonic / quantum simulators, vendor SDKs (.so / .dylib / .dll), FPGA controllers
 * or distributed (MPI) supercomputer engines without changing the compiler. The generated C queues photonic_arena /
 * quantum_arena operations as 32-byte commands (f20_accel_cmd_t) and hands them to fascon_plat_accel_flush_batch in one
 * batch at reads (measurements, detections), when the queue is full, and before waiting on a batch run. An spe_arena
 * dispatch calls fascon_plat_spe_dispatch once per chunk.
 *
 * 読み込み / loading (fascon run, the PC host: bsp/host/fascon2_plat_host.c):
 *   FASCON_PHOTONIC_LIB=libmy_optics.so   光（photonic_arena）の init / flush_batch / release_range / photonic
 *   FASCON_QPU_LIB=libmy_qpu.so           量子（quantum_arena）の init / flush_batch / release_range / quantum
 *   FASCON_SPE_LIB=libmy_spe.so           Cell-SPE（spe_arena）の dispatch / poll / wait / Cell-SPE
 * fascon_accel_plugin_abi_version() が FASCON_ACCEL_ABI_VERSION と違うもの・関数が足りないものは、理由を出して止まる。
 * 雛形: examples/accel_plugin_stub.c。手順: docs/CONTRIBUTING.md。
 * a library whose fascon_accel_plugin_abi_version() differs from FASCON_ACCEL_ABI_VERSION, or that lacks functions, stops
 * the run with the reason. Template: examples/accel_plugin_stub.c. Guide: docs/CONTRIBUTING.md.
 *
 * 決まり / rules:
 *   - コマンドの列は呼び出しの間だけ有効（呼んだ側の静的な配列）。out_vals[i] は cmds[i] の結果（読み出し以外は 0.0）
 *     the command array is valid during the call only (the caller's static array); out_vals[i] is the result of cmds[i]
 *     (0.0 for everything but reads)
 *   - チャネル（ch0 / ch1）は表の中の番号（0 .. capacity-1）。FASCON_ACCEL_OP_RESET は ch0 を |0> / 真空へ戻して返す
 *     channels (ch0 / ch1) are numbers within the table (0 .. capacity-1); FASCON_ACCEL_OP_RESET gives ch0 back in |0> /
 *     the vacuum
 *   - 生成 C は malloc もスレッドの生成もしない。スレッド・メモリの確保はプラグイン（装置の層）の側だけ
 *     the generated C never calls malloc nor creates threads; threads and allocation live in the plugin (the device layer)
 * MIT OR Apache-2.0 */
#ifndef FASCON_ACCEL_ABI_H
#define FASCON_ACCEL_ABI_H
#include <stdint.h>
#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

#define FASCON_ACCEL_ABI_VERSION 1u

#define FASCON_ACCEL_DOMAIN_PHOTONIC 1u /* 光 / photonic */
#define FASCON_ACCEL_DOMAIN_QUANTUM 2u  /* 量子 / quantum */
#define FASCON_ACCEL_DOMAIN_SPE 3u      /* Cell-SPE */

typedef struct {
    uint16_t domain; /* 1 = Photonic, 2 = Quantum, 3 = Cell-SPE */
    uint16_t op;     /* ゲート/素子/カーネルID（種類 FASCON_ACCEL_OP_* | 番号） / gate / element / kernel id (kind | number) */
    uint16_t ch0;
    uint16_t ch1;
    double   param0;
    double   param1;
    double   param2;
} f20_accel_cmd_t; /* 32バイト固定レイアウト・アライメント保証 / a fixed 32-byte layout with guaranteed alignment */

#if defined(__cplusplus)
static_assert(sizeof(f20_accel_cmd_t) == 32, "f20_accel_cmd_t is 32 bytes");
#else
_Static_assert(sizeof(f20_accel_cmd_t) == 32, "f20_accel_cmd_t is 32 bytes");
#endif

/* コマンドの種類（op の上の 8 ビット） / command kinds (the high 8 bits of op) */
#define FASCON_ACCEL_OP_ELEM1 0x0100u    /* 1 チャネルの素子・ゲート / a one-channel element or gate */
#define FASCON_ACCEL_OP_ELEM2 0x0200u    /* 2 チャネル（ch0, ch1） / two channels (ch0, ch1) */
#define FASCON_ACCEL_OP_MEASURE 0x0300u  /* 量子: 計算基底で測る（0.0 / 1.0） / quantum: measure in the computational basis */
#define FASCON_ACCEL_OP_DETECT 0x0400u   /* 光: 光子の数 / photonic: the photon count */
#define FASCON_ACCEL_OP_HOMODYNE 0x0500u /* 光: 角度 param0 の直交位相 / photonic: the quadrature at angle param0 */
#define FASCON_ACCEL_OP_RESET 0x0600u    /* ch0 を |0> / 真空へ戻して返す / give ch0 back in |0> / the vacuum */
#define FASCON_ACCEL_OP_TILE 0x0700u     /* bind_spe: ch0 = spe_arena の番号、param0 = ローカルストアのバイト数、param1 = レーン数
                                          * bind_spe: ch0 = spe_arena number, param0 = local-store bytes, param1 = lanes */
#define FASCON_ACCEL_OP_KIND(op) ((uint32_t)(op) & 0xFF00u)
#define FASCON_ACCEL_OP_ID(op) ((uint32_t)(op) & 0x00FFu)

/* 光の素子（elem1 / elem2 の番号。128〜255 はプラグインが決める） / photonic elements (elem1 / elem2 numbers; 128-255 are
 * defined by plugins) */
#define FASCON_OPT_PHASE_SHIFT 1u   /* elem1: 位相 e^(i φ n)（p0 = φ） / phase e^(i φ n) (p0 = φ) */
#define FASCON_OPT_DISPLACE 2u      /* elem1: 変位 D(r e^(iφ))（p0 = r、p1 = φ） / displacement (p0 = r, p1 = φ) */
#define FASCON_OPT_SINGLE_PHOTON 3u /* elem1: 単一光子 |1> を用意する / prepare a single photon |1> */
#define FASCON_OPT_BEAM_SPLITTER 1u /* elem2: ビームスプリッタ BS(θ, φ)（p0 = θ、p1 = φ。θ = π/4 で 50:50） / beam splitter */
#define FASCON_OPT_MZI 2u           /* elem2: マッハツェンダー干渉計（Clements のセル。p0 = 内側の θ、p1 = 外側の φ） / MZI */

/* 量子ゲート（gate1 / gate2 の番号。qpu_arena の FASCON_QPU_* と同じ。13 = U3） / quantum gates (gate1 / gate2 numbers, the
 * same as FASCON_QPU_* of qpu_arena; 13 = U3) */
#define FASCON_QUANTUM_H 1u
#define FASCON_QUANTUM_X 2u
#define FASCON_QUANTUM_Y 3u
#define FASCON_QUANTUM_Z 4u
#define FASCON_QUANTUM_S 5u
#define FASCON_QUANTUM_SDG 6u
#define FASCON_QUANTUM_T 7u
#define FASCON_QUANTUM_TDG 8u
#define FASCON_QUANTUM_RX 9u
#define FASCON_QUANTUM_RY 10u
#define FASCON_QUANTUM_RZ 11u
#define FASCON_QUANTUM_P 12u
#define FASCON_QUANTUM_U3 13u /* U3(θ = p0, φ = p1, λ = p2) */
#define FASCON_QUANTUM_CX 32u
#define FASCON_QUANTUM_CY 33u
#define FASCON_QUANTUM_CZ 34u
#define FASCON_QUANTUM_SWAP 35u
#define FASCON_QUANTUM_CP 36u
#define FASCON_QUANTUM_CRZ 37u

/* Windows の DLL のプラグインは、このヘッダを取り込む前に FASCON_ACCEL_API を __declspec(dllexport) と定義すると、下の宣言が
 * 最初から公開の印を持つ（定義で印を足すと、clang の -Werror が再宣言への属性の追加として止める）。既定は空 / a plugin built as
 * a Windows DLL may define FASCON_ACCEL_API as __declspec(dllexport) before including this header, so the declarations
 * below carry the export from the start (adding it at the definition is an attribute on a redeclaration, which clang
 * -Werror stops). Empty by default */
#ifndef FASCON_ACCEL_API
#define FASCON_ACCEL_API
#endif

FASCON_ACCEL_API uint32_t fascon_accel_plugin_abi_version(void);
FASCON_ACCEL_API void     fascon_plat_accel_init(uint16_t domain, uint32_t arena_id, uint32_t capacity);
FASCON_ACCEL_API void     fascon_plat_accel_flush_batch(uint16_t domain, uint32_t arena_id, const f20_accel_cmd_t *cmds, uint32_t len, double *out_vals);
FASCON_ACCEL_API void     fascon_plat_accel_release_range(uint16_t domain, uint32_t arena_id, uint32_t base_ch, uint32_t count);
FASCON_ACCEL_API int      fascon_plat_accel_dispatch(uint16_t domain, uint32_t arena_id, uint32_t kernel_id, uint32_t batch_size, uint64_t *out_fence);
FASCON_ACCEL_API int      fascon_plat_accel_poll(uint64_t fence);
FASCON_ACCEL_API void     fascon_plat_accel_wait(uint64_t fence);

/* Cell-SPE ローカルストア DMA オフロード用フック / hooks for Cell-SPE local-store DMA offload
 * kernel_fn(main_mem_ptr, arg) は生成 C の DMA の踏み台: 塊をローカルストアへ get し、カーネルを走らせ、put する。
 * main_mem_ptr はメインメモリの塊（chunk_bytes バイト）。*out_fence は 0 以外の引換券（0 = もう終わった）
 * kernel_fn(main_mem_ptr, arg) is the DMA trampoline of the generated C: it gets the chunk into a local store, runs the
 * kernel and puts it back. main_mem_ptr is the chunk in main memory (chunk_bytes bytes); *out_fence is a non-zero ticket
 * (0 = already done) */
FASCON_ACCEL_API int      fascon_plat_spe_dispatch(uint32_t arena_id, uint32_t slot_idx, void (*kernel_fn)(void *, uint64_t),
                                                   void *main_mem_ptr, size_t chunk_bytes, uint64_t arg, uint64_t *out_fence);
FASCON_ACCEL_API int      fascon_plat_spe_poll(uint64_t fence);
FASCON_ACCEL_API void     fascon_plat_spe_wait(uint64_t fence);

/* ───── Cell-SPE クラスタ（--target cluster、2026-12。ABI の版は 1 のまま: 下はどれも任意） / the Cell-SPE cluster
 *       (--target cluster, December 2026; the ABI version stays 1: everything below is optional) ─────
 * --target cluster のプログラムでは、fascon_plat_spe_dispatch が受け取る単位はどれも「自己完結したタイル」: kernel_fn(タイル,
 * arg) はタイルのバイト列（chunk_bytes バイト）と arg とプログラムの像だけに依存し、タイルをその場で書き換える。だから同じ
 * プログラムが動いている所ならどこでも走らせてよい（別のプロセス・別の機械）。タイルのバイト列をそこへ送って結果を書き戻し、
 * 関数は host->kernel_id(kernel_fn) の番号で名指しする（ネットワークを通ったポインタを呼ばない）。#[wire] のチャンクはバイト順の
 * 決まったバイト列、ほかは同じ ABI のノードだけ（layout）。spe_arena の dispatch はチャンク 1 つ、bind_spe の自動タイリングは
 * 装置の層のタイル（FASCON_SPE_LAYOUT_HOST）
 * in a --target cluster program every unit fascon_plat_spe_dispatch receives is a self-contained tile: kernel_fn(tile,
 * arg) depends only on the tile bytes (chunk_bytes bytes), arg and the program image, and rewrites the tile in place. It
 * may therefore run wherever the same program runs (another process, another machine): ship the tile bytes there, write
 * the result back, and name the function by host->kernel_id(kernel_fn) (never call a pointer that came over a network).
 * #[wire] chunks are byte strings with a fixed byte order; others need nodes of the same ABI (layout). An spe_arena
 * dispatch is one chunk; the automatic tiling of bind_spe sends tiles of the device layer (FASCON_SPE_LAYOUT_HOST)
 *
 * 任意の公開関数（名前で引く。無いプラグインも今までどおり動く） / optional exports (looked up by name; plugins without them
 * keep working):
 *   void fascon_spe_cluster_attach(const fascon_spe_host_t *host);   読み込んだ直後に 1 回 / once, right after loading
 *   int  fascon_spe_cluster_node_main(const fascon_spe_host_t *host); FASCON_SPE_NODE が付いたプロセスはプログラムの代わりに
 *                                                                     これを走らせ、戻り値で終わる / a process started with
 *                                                                     FASCON_SPE_NODE runs this instead of the program and
 *                                                                     exits with its result
 * 雛形: examples/spe_cluster_plugin.c（TCP、同じ機械のノードを立てるか FASCON_CLUSTER_PEERS の機械へつなぐ）
 * template: examples/spe_cluster_plugin.c (TCP; starts nodes on the same machine or connects to the FASCON_CLUSTER_PEERS
 * machines) */
#ifndef FASCON_SPE_CLUSTER_ABI
#define FASCON_SPE_CLUSTER_ABI 1
#define FASCON_SPE_LAYOUT_NATIVE 0u  /* この CPU の並びのチャンク（同じ ABI のノードだけ） / a chunk in this CPU's layout (nodes of the same ABI only) */
#define FASCON_SPE_LAYOUT_WIRE_LE 1u /* #[wire(le)]: バイト順の決まったバイト列 / a byte string with a fixed byte order */
#define FASCON_SPE_LAYOUT_WIRE_BE 2u /* #[wire(be)] */
#define FASCON_SPE_LAYOUT_HOST 3u    /* 装置の層の bind_spe のタイル: [見出し | SoA の切れ端] / a bind_spe tile of the device layer: [header | SoA slices] */
#define FASCON_SPE_NO_KERNEL UINT64_C(0xFFFFFFFFFFFFFFFF)
typedef void (*fascon_spe_kernel_fn)(void *tile, uint64_t arg);
/* カーネルの表の 1 行（生成 C の fascon_spe_kernel_table） / one row of the kernel table (fascon_spe_kernel_table of the
 * generated C) */
typedef struct {
    fascon_spe_kernel_fn fn; /* DMA の踏み台: タイルを受けて同じ場所へ返す。ほかには何も触らない / the DMA trampoline: tile in, tile out, nothing else touched */
    uint32_t arena_id;       /* ARENA_<名前>_SPE_ID / ARENA_<name>_SPE_ID */
    uint32_t chunk_bytes;    /* 要素の大きさ / sizeof(element) */
    uint32_t local_store;    /* #[local_store(N)] = タイルの大きさ / the tile size */
    uint32_t layout;         /* FASCON_SPE_LAYOUT_* */
    const char *name;        /* "<表>.<カーネル>" / "<table>.<kernel>" */
} f20_spe_kernel_t;
/* 装置の層がクラスタのプラグインへ渡す道具 / what the device layer hands to cluster plugins */
typedef struct fascon_spe_host {
    uint32_t size;                                 /* sizeof(fascon_spe_host_t)（後ろにだけ伸びる / it only grows at the end） */
    uint32_t nodes;                                /* FASCON_CLUSTER_NODES（1〜64） */
    uint64_t (*kernel_id)(fascon_spe_kernel_fn fn); /* このプログラムのどのプロセスでも同じ番号（知らない関数は FASCON_SPE_NO_KERNEL） / the same number in every process of this program (FASCON_SPE_NO_KERNEL when unknown) */
    fascon_spe_kernel_fn (*kernel_fn)(uint64_t id); /* その番号のこのプロセスの関数（知らない番号は NULL） / the function of this process for the number (NULL when unknown) */
    uint32_t (*tile_bytes_max)(void);              /* このプログラムのタイルの最大のバイト数（ノードのバッファ） / the largest tile of this program (node buffers) */
    const char *node;                              /* ノードのプロセスなら FASCON_SPE_NODE、PPE なら NULL / FASCON_SPE_NODE in a node process, NULL on the PPE */
    const char *program;                           /* このプログラムの道（同じ機械にノードを立てるとき） / the path of this program (to start nodes on the same machine) */
} fascon_spe_host_t;
typedef void (*fascon_spe_cluster_attach_fn)(const fascon_spe_host_t *host);
typedef int (*fascon_spe_cluster_node_main_fn)(const fascon_spe_host_t *host);
#endif /* FASCON_SPE_CLUSTER_ABI */
FASCON_ACCEL_API void     fascon_spe_cluster_attach(const fascon_spe_host_t *host);
FASCON_ACCEL_API int      fascon_spe_cluster_node_main(const fascon_spe_host_t *host);

#ifdef __cplusplus
}
#endif

#endif
