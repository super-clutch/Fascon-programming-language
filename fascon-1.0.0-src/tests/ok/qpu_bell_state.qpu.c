/* qpu_bell_state.qpu.c — qpu_bell_state.fsc の量子回路（PC ではワーカースレッドが状態ベクトルのシミュレータで走らせ、
 * --qpu=off では呼んだコアでスタブの上で走る）。1 ショットごとに呼ばれ、レジスタはショットごとに |0..0> から始まる
 * the quantum circuits of qpu_bell_state.fsc (run by the worker thread on the state-vector simulator on the PC, in place on
 * the calling core on the stub with --qpu=off). Each call is one shot, and the register starts from |0..0> every shot.
 * 結果はこのファイルの変数に数え、extern "C" の関数で Fascon へ渡す（reclaim が true を返したあとに読む）
 * results are counted in this file and handed to Fascon through extern "C" functions (read once reclaim gives true) */
#include "fascon2_rt.h"

static uint32_t bell_counts[4];
static uint32_t flip_count;

/* BELL: (|00> + |11>) / √2 を測る / BELL: measure (|00> + |11>) / √2 */
FASCON_QPU_CIRCUIT(1) {
    fascon_qpu_job_gate1(job, FASCON_QPU_H, 0u, 0.0);
    fascon_qpu_job_gate2(job, FASCON_QPU_CX, 0u, 1u, 0.0);
    const uint8_t a = fascon_qpu_job_measure(job, 0u);
    const uint8_t b = fascon_qpu_job_measure(job, 1u);
    bell_counts[(a << 1) | b]++;
}

/* FLIP: X のあとの量子ビットは 1 / FLIP: a qubit after X is 1 */
FASCON_QPU_CIRCUIT(2) {
    fascon_qpu_job_gate1(job, FASCON_QPU_X, 3u, 0.0);
    flip_count += fascon_qpu_job_measure(job, 3u);
}

uint32_t qpu_bell_count(uint32_t k) { return bell_counts[k & 3u]; }

uint32_t qpu_flip_count(void) { return flip_count; }
