/* seq_basic.gpu.c — seq_basic.fsc の GPU カーネル（PC ではワーカースレッドが走らせ、--gpu=off では呼んだコアで走る）
 * the GPU kernel of seq_basic.fsc (run by the worker thread on the PC, in place on the calling core with --gpu=off) */
#include "fascon2_rt.h"

typedef struct {
    float x;
    uint32_t steps;
} Particle;

/* steps += grid × block / steps += grid * block */
FASCON_GPU_KERNEL(1) {
    Particle *p = (Particle *)elem;
    (void)slot;
    p->steps += grid * block;
    p->x += 1.0f;
}
