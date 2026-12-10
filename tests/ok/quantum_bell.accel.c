/* quantum_bell.accel.c — quantum_bell.fsc の量子回路（共通プラグイン ABI の仕事の API。PC では仕事のスレッドが動的なセル分割の
 * エンジンで走らせ、--quantum=off では呼んだコアでスタブの上で走る）。1 ショットごとに呼ばれ、64 本の量子ビットは
 * ショットごとに |0..0> から始まる
 * the quantum circuits of quantum_bell.fsc (the job API of the common plugin ABI; run by the job thread on the engine with
 * dynamic cell partitioning on the PC, in place on the calling core on the stub with --quantum=off). Each call is one
 * shot, and the 64 qubits start from |0..0> every shot.
 * 結果はこのファイルの変数に数え、extern "C" の関数で Fascon へ渡す（reclaim が true を返したあとに読む）
 * results are counted in this file and handed to Fascon through extern "C" functions (read once reclaim gives true) */
#include "fascon2_rt.h"

static uint32_t bell_counts[4];
static uint32_t flip_count;

/* BELL: (|00> + |11>) / √2 を測る / BELL: measure (|00> + |11>) / √2 */
FASCON_QUANTUM_CIRCUIT(1) {
    fascon_accel_job_op1(job, FASCON_QUANTUM_H, 0u, 0.0, 0.0, 0.0);
    fascon_accel_job_op2(job, FASCON_QUANTUM_CX, 0u, 1u, 0.0, 0.0, 0.0);
    const uint32_t a = (uint32_t)fascon_accel_job_read(job, FASCON_ACCEL_OP_MEASURE, 0u, 0.0);
    const uint32_t b = (uint32_t)fascon_accel_job_read(job, FASCON_ACCEL_OP_MEASURE, 1u, 0.0);
    bell_counts[((a << 1) | b) & 3u]++;
}

/* FLIP: X のあとの量子ビットは 1 / FLIP: a qubit after X is 1 */
FASCON_QUANTUM_CIRCUIT(2) {
    fascon_accel_job_op1(job, FASCON_QUANTUM_X, 3u, 0.0, 0.0, 0.0);
    flip_count += (uint32_t)fascon_accel_job_read(job, FASCON_ACCEL_OP_MEASURE, 3u, 0.0);
}

uint32_t qpu_bell_count(uint32_t k) { return bell_counts[k & 3u]; }

uint32_t qpu_flip_count(void) { return flip_count; }
