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

uint32_t fascon_accel_plugin_abi_version(void);
void     fascon_plat_accel_init(uint16_t domain, uint32_t arena_id, uint32_t capacity);
void     fascon_plat_accel_flush_batch(uint16_t domain, uint32_t arena_id, const f20_accel_cmd_t *cmds, uint32_t len, double *out_vals);
void     fascon_plat_accel_release_range(uint16_t domain, uint32_t arena_id, uint32_t base_ch, uint32_t count);
int      fascon_plat_accel_dispatch(uint16_t domain, uint32_t arena_id, uint32_t kernel_id, uint32_t batch_size, uint64_t *out_fence);
int      fascon_plat_accel_poll(uint64_t fence);
void     fascon_plat_accel_wait(uint64_t fence);

/* Cell-SPE ローカルストア DMA オフロード用フック / hooks for Cell-SPE local-store DMA offload
 * kernel_fn(main_mem_ptr, arg) は生成 C の DMA の踏み台: 塊をローカルストアへ get し、カーネルを走らせ、put する。
 * main_mem_ptr はメインメモリの塊（chunk_bytes バイト）。*out_fence は 0 以外の引換券（0 = もう終わった）
 * kernel_fn(main_mem_ptr, arg) is the DMA trampoline of the generated C: it gets the chunk into a local store, runs the
 * kernel and puts it back. main_mem_ptr is the chunk in main memory (chunk_bytes bytes); *out_fence is a non-zero ticket
 * (0 = already done) */
int      fascon_plat_spe_dispatch(uint32_t arena_id, uint32_t slot_idx, void (*kernel_fn)(void *, uint64_t),
                                  void *main_mem_ptr, size_t chunk_bytes, uint64_t arg, uint64_t *out_fence);
int      fascon_plat_spe_poll(uint64_t fence);
void     fascon_plat_spe_wait(uint64_t fence);

#ifdef __cplusplus
}
#endif

#endif
