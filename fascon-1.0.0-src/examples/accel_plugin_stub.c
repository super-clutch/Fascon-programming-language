/* accel_plugin_stub.c — 共通プラグイン ABI（include/fascon_accel_abi.h）のプラグインの雛形（2026-12）
 * accel_plugin_stub.c — a template plugin for the common plugin ABI (include/fascon_accel_abi.h) (December 2026)
 *
 * 光・量子の実機の SDK、FPGA のコントローラ、分散（MPI）エンジンなどを Fascon につなぐときは、このファイルを写して
 * 「ここを書き換える」の印の所を自分の装置の呼び出しに置き換える。コンパイラは改造しない。
 * to connect a photonic / quantum device SDK, an FPGA controller, a distributed (MPI) engine and the like to Fascon, copy
 * this file and replace the places marked "replace here" with calls to your device. The compiler stays untouched.
 *
 * この雛形そのものは、動作を確かめられる小さな「古典の」装置: 量子ビットは 0 / 1 のビット（X・CX・SWAP・CZ などの置換の
 * ゲートだけが値を変え、H などの重ね合わせのゲートは数えるだけ）、光モードは光子の数（単一光子を足し、θ = π/2 の
 * ビームスプリッタで入れ替える）。SPE の dispatch はその場で同期に走らせる。
 * the template itself is a small "classical" device you can test: qubits are 0 / 1 bits (only permutation gates such as X,
 * CX, SWAP and CZ change them; superposing gates such as H are only counted), optical modes are photon counts (a single
 * photon adds one, a beam splitter at θ = π/2 swaps them). SPE dispatches run synchronously in place.
 *
 * ビルドと実行 / build and run:
 *   Linux:   cc -shared -fPIC -O2 -Iinclude -o libfascon_accel_stub.so examples/accel_plugin_stub.c
 *   macOS:   cc -shared -fPIC -O2 -Iinclude -o libfascon_accel_stub.dylib examples/accel_plugin_stub.c
 *   Windows: x86_64-w64-mingw32-gcc -shared -O2 -Iinclude -o fascon_accel_stub.dll examples/accel_plugin_stub.c
 *   FASCON_QPU_LIB=./libfascon_accel_stub.so fascon run my_circuit.fsc       （quantum_arena）
 *   FASCON_PHOTONIC_LIB=./libfascon_accel_stub.so fascon run my_optics.fsc   （photonic_arena）
 *   FASCON_SPE_LIB=./libfascon_accel_stub.so fascon run my_cells.fsc         （spe_arena）
 *   FASCON_STUB_TRACE=1 で受け取ったコマンドを標準エラーへ出す / FASCON_STUB_TRACE=1 prints the received commands to stderr
 * MIT OR Apache-2.0 */
#if defined(_WIN32) && !defined(FASCON_ACCEL_API)
#define FASCON_ACCEL_API __declspec(dllexport) /* 宣言から公開の印を付ける / export from the declarations on */
#endif
#include "fascon_accel_abi.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#if defined(_WIN32)
#define STUB_EXPORT __declspec(dllexport)
#else
#define STUB_EXPORT __attribute__((visibility("default")))
#endif

/* ABI の版: 本体（ホスト）と同じでなければ読み込みは止まる。試しに違う版を返すには -DSTUB_ABI_VERSION=2 でビルドする
 * the ABI version: loading stops unless it equals the host's; build with -DSTUB_ABI_VERSION=2 to try a mismatch */
#ifndef STUB_ABI_VERSION
#define STUB_ABI_VERSION FASCON_ACCEL_ABI_VERSION
#endif

#define STUB_TABLES 32u   /* ドメインごとの表の数 / tables per domain */
#define STUB_CHANNELS 4096u

/* 表ごとの状態（ここを書き換える: 装置のハンドル・接続など） / per-table state (replace here: device handles, connections) */
typedef struct {
    int used;
    uint32_t capacity;
    uint8_t bit[STUB_CHANNELS];      /* 量子: 古典のビット / quantum: the classical bit */
    uint32_t photons[STUB_CHANNELS]; /* 光: 光子の数 / photonic: the photon count */
    uint64_t superposing;            /* 数えただけのゲート（H など） / gates only counted (H and the like) */
} stub_table;
static stub_table stub_tab[2][STUB_TABLES];

static int stub_trace(void) {
    const char *e = getenv("FASCON_STUB_TRACE");
    return e != NULL && *e != '\0' && *e != '0';
}
static stub_table *stub_get(uint16_t domain, uint32_t arena_id) {
    if ((domain != FASCON_ACCEL_DOMAIN_PHOTONIC && domain != FASCON_ACCEL_DOMAIN_QUANTUM) || arena_id >= STUB_TABLES) {
        fprintf(stderr, "[stub] unknown domain %u or table %u\n", (unsigned)domain, (unsigned)arena_id);
        abort();
    }
    return &stub_tab[domain - 1u][arena_id];
}

STUB_EXPORT uint32_t fascon_accel_plugin_abi_version(void) { return STUB_ABI_VERSION; }

/* 表の初めての使用（ここを書き換える: 装置を開く・量子ビットを確保する） / the first use of a table (replace here: open the
 * device, reserve qubits) */
STUB_EXPORT void fascon_plat_accel_init(uint16_t domain, uint32_t arena_id, uint32_t capacity) {
    stub_table *t = stub_get(domain, arena_id);
    memset(t, 0, sizeof *t);
    t->used = 1;
    t->capacity = capacity < STUB_CHANNELS ? capacity : STUB_CHANNELS;
    if (stub_trace()) fprintf(stderr, "[stub] init domain %u table %u capacity %u\n", (unsigned)domain, (unsigned)arena_id, (unsigned)capacity);
}

static void stub_quantum(stub_table *t, const f20_accel_cmd_t *c, double *out) {
    const uint32_t kind = FASCON_ACCEL_OP_KIND(c->op), id = FASCON_ACCEL_OP_ID(c->op);
    switch (kind) {
    case FASCON_ACCEL_OP_ELEM1:
        if (id == FASCON_QUANTUM_X || id == FASCON_QUANTUM_Y) {
            t->bit[c->ch0] ^= 1u;
        } else if (id == FASCON_QUANTUM_H || id == FASCON_QUANTUM_RX || id == FASCON_QUANTUM_RY || id == FASCON_QUANTUM_U3) {
            t->superposing++; /* ここを書き換える: 本物の装置へ送る / replace here: send to the real device */
        }
        break;
    case FASCON_ACCEL_OP_ELEM2:
        if (id == FASCON_QUANTUM_CX || id == FASCON_QUANTUM_CY) {
            t->bit[c->ch1] ^= t->bit[c->ch0];
        } else if (id == FASCON_QUANTUM_SWAP) {
            const uint8_t x = t->bit[c->ch0];
            t->bit[c->ch0] = t->bit[c->ch1];
            t->bit[c->ch1] = x;
        }
        break;
    case FASCON_ACCEL_OP_MEASURE: *out = (double)t->bit[c->ch0]; break;
    case FASCON_ACCEL_OP_RESET: t->bit[c->ch0] = 0u; break;
    case FASCON_ACCEL_OP_TILE: break; /* bind_spe の印（装置が自分でタイルに分けるなら使う） / the bind_spe hint */
    default: break;
    }
}
static void stub_photonic(stub_table *t, const f20_accel_cmd_t *c, double *out) {
    const uint32_t kind = FASCON_ACCEL_OP_KIND(c->op), id = FASCON_ACCEL_OP_ID(c->op);
    switch (kind) {
    case FASCON_ACCEL_OP_ELEM1:
        if (id == FASCON_OPT_SINGLE_PHOTON) t->photons[c->ch0] += 1u;
        break;
    case FASCON_ACCEL_OP_ELEM2:
        /* θ = π/2 のビームスプリッタ（と同じ働きの MZI）は 2 本のモードを入れ替える / a beam splitter at θ = π/2 swaps the
         * two modes */
        if (id == FASCON_OPT_BEAM_SPLITTER && c->param0 > 1.5 && c->param0 < 1.65) {
            const uint32_t x = t->photons[c->ch0];
            t->photons[c->ch0] = t->photons[c->ch1];
            t->photons[c->ch1] = x;
        }
        break;
    case FASCON_ACCEL_OP_DETECT: *out = (double)t->photons[c->ch0]; break;
    case FASCON_ACCEL_OP_HOMODYNE: *out = 0.0; break;
    case FASCON_ACCEL_OP_RESET: t->photons[c->ch0] = 0u; break;
    default: break;
    }
}

/* コマンドの列をまとめて受け取る（ここを書き換える: 装置へ送り、読み出しの結果を out_vals へ） / receive a batch of commands
 * (replace here: send to the device and put read results in out_vals) */
STUB_EXPORT void fascon_plat_accel_flush_batch(uint16_t domain, uint32_t arena_id, const f20_accel_cmd_t *cmds, uint32_t len, double *out_vals) {
    stub_table *t = stub_get(domain, arena_id);
    if (stub_trace()) fprintf(stderr, "[stub] flush domain %u table %u: %u command(s)\n", (unsigned)domain, (unsigned)arena_id, (unsigned)len);
    for (uint32_t i = 0u; i < len; i++) {
        out_vals[i] = 0.0;
        if (cmds[i].ch0 >= t->capacity || cmds[i].ch1 >= t->capacity) continue;
        if (domain == FASCON_ACCEL_DOMAIN_QUANTUM) {
            stub_quantum(t, &cmds[i], &out_vals[i]);
        } else {
            stub_photonic(t, &cmds[i], &out_vals[i]);
        }
    }
}

/* チャネルの返却（レジスタ・光バスは base_ch から count 本） / channels given back (registers and buses: count from base_ch) */
STUB_EXPORT void fascon_plat_accel_release_range(uint16_t domain, uint32_t arena_id, uint32_t base_ch, uint32_t count) {
    stub_table *t = stub_get(domain, arena_id);
    for (uint32_t c = base_ch; c < base_ch + count && c < t->capacity; c++) {
        t->bit[c] = 0u;
        t->photons[c] = 0u;
    }
}

/* バッチ実行（回路・メッシュ）: このホストでは組み込みのエンジンが受け持つので、雛形は「無い」と答える。装置が自分で回路を
 * 走らせるならここを書き換える / batch runs (circuits, meshes): the host keeps them on its built-in engine, so the template
 * answers "none"; replace here when your device runs circuits itself */
STUB_EXPORT int fascon_plat_accel_dispatch(uint16_t domain, uint32_t arena_id, uint32_t kernel_id, uint32_t batch_size, uint64_t *out_fence) {
    (void)domain;
    (void)arena_id;
    (void)kernel_id;
    (void)batch_size;
    *out_fence = 0u;
    return -1;
}
STUB_EXPORT int fascon_plat_accel_poll(uint64_t fence) {
    (void)fence;
    return 1;
}
STUB_EXPORT void fascon_plat_accel_wait(uint64_t fence) { (void)fence; }

/* Cell-SPE: 塊ごとの dispatch。雛形はその場で同期に走らせる（ここを書き換える: FPGA・リモートのノードへ送り、終わったら
 * 引換券を終わりにする） / Cell-SPE: one dispatch per chunk; the template runs it synchronously in place (replace here: send
 * it to an FPGA or a remote node and complete the ticket when it finishes) */
static uint64_t stub_spe_issued;
STUB_EXPORT int fascon_plat_spe_dispatch(uint32_t arena_id, uint32_t slot_idx, void (*kernel_fn)(void *, uint64_t), void *main_mem_ptr, size_t chunk_bytes, uint64_t arg, uint64_t *out_fence) {
    if (stub_trace()) fprintf(stderr, "[stub] spe dispatch table %u slot %u: %zu B\n", (unsigned)arena_id, (unsigned)slot_idx, chunk_bytes);
    kernel_fn(main_mem_ptr, arg);
    *out_fence = ++stub_spe_issued;
    return 0;
}
STUB_EXPORT int fascon_plat_spe_poll(uint64_t fence) { return fence <= stub_spe_issued; }
STUB_EXPORT void fascon_plat_spe_wait(uint64_t fence) { (void)fence; }
