/* plugin_backend.c — FASCON_QPU_LIB の見本: fascon_plat_qpu_* と同じ名前の関数を持つ共有ライブラリ。64 本の量子ビットを
 * 古典のビットとして持つだけの小さな計算エンジン（X・CX・SWAP・Z だけ。基底状態のまま）で、送信の回数とコマンドの数を
 * 数え、終わりに標準エラーへ出す。コマンドの形は runtime/fascon2_rt.h の f20_qpu_cmd_t と同じ（このファイルはヘッダーを
 * 読まない: ABI だけで足りることの確かめ）
 *   cc -shared -fPIC -o libqpuplugin.so plugin_backend.c
 * a sample for FASCON_QPU_LIB: a shared library with functions named as fascon_plat_qpu_*. A tiny engine that keeps 64
 * qubits as classical bits (X, CX, SWAP and Z only; basis states stay basis states); it counts batches and commands and
 * prints them to stderr at the end. The command layout is f20_qpu_cmd_t of runtime/fascon2_rt.h (this file does not
 * read the header: the ABI alone is enough) */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

typedef struct {
    uint16_t op;
    uint16_t q0;
    uint16_t q1;
    double param;
} f20_qpu_cmd_t;

#define QUBITS 64u
#define NONE 0xFFFFFFFFu
static uint8_t bit[QUBITS], used[QUBITS];
static unsigned long batches, commands, ranges;

static void report(void) { fprintf(stderr, "[plugin] batches %lu commands %lu ranges %lu\n", batches, commands, ranges); }

uint32_t fascon_plat_qpu_alloc(uint32_t qpu_id, uint32_t count) {
    static int once;
    (void)qpu_id;
    if (!once) {
        once = 1;
        atexit(report);
    }
    for (uint32_t base = 0u; count > 0u && base + count <= QUBITS; base++) {
        uint32_t k = 0u;
        while (k < count && !used[base + k]) k++;
        if (k == count) {
            for (k = 0u; k < count; k++) {
                used[base + k] = 1u;
                bit[base + k] = 0u;
            }
            return base;
        }
    }
    return NONE;
}

void fascon_plat_qpu_flush_batch(uint32_t qpu_id, const f20_qpu_cmd_t *cmds, uint32_t len, uint8_t *out_meas) {
    (void)qpu_id;
    batches++;
    commands += len;
    for (uint32_t k = 0u; k < len; k++) {
        const uint32_t kind = cmds[k].op & 0xFF00u, gate = cmds[k].op & 0x00FFu, a = cmds[k].q0, b = cmds[k].q1;
        if (a >= QUBITS || b >= QUBITS || !used[a]) {
            fprintf(stderr, "[plugin] bad qubit %u\n", (unsigned)a);
            exit(3);
        }
        if (kind == 0x0100u && gate == 2u) bit[a] ^= 1u;              /* X */
        if (kind == 0x0200u && gate == 32u) bit[b] ^= bit[a];         /* CX */
        if (kind == 0x0200u && gate == 35u) {                         /* SWAP */
            const uint8_t t = bit[a];
            bit[a] = bit[b];
            bit[b] = t;
        }
        if (kind == 0x0300u) out_meas[k] = bit[a];                    /* MEASURE */
        if (kind == 0x0400u) {                                        /* RESET: |0> and give it back */
            bit[a] = 0u;
            used[a] = 0u;
        }
    }
}

void fascon_plat_qpu_reset_range(uint32_t qpu_id, uint32_t base_idx, uint32_t count) {
    (void)qpu_id;
    ranges++;
    for (uint32_t k = 0u; k < count && base_idx + k < QUBITS; k++) {
        bit[base_idx + k] = 0u;
        used[base_idx + k] = 0u;
    }
}
