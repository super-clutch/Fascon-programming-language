/* views.fsc の C の側（extern "C" の取り込みの実装） / the C side of views.fsc (implementations of the extern "C" imports) */
#include <math.h>
#include <stdbool.h>
#include <stdint.h>

#include "fascon2_rt.h"

typedef struct {
    double x, y, z;
} vec3_t;
typedef struct {
    uint32_t id;
    bool ok;
    float w[2];
} sample_t;

uint64_t c_sum(const f20_slice_t *d) {
    uint64_t s = 0;
    for (uint64_t i = 0; i < d->n; i++) s += d->p[i];
    return s;
}
void c_fill(f20_slice_t *o, uint8_t v) {
    for (uint64_t i = 0; i < o->n; i++) o->p[i] = v;
}
double c_mean(const float *xs) { return (xs[0] + xs[1] + xs[2] + xs[3]) / 4.0; }
double c_len(const vec3_t *v) { return sqrt(v->x * v->x + v->y * v->y + v->z * v->z); }
void c_scale(vec3_t *v, double k) {
    v->x *= k;
    v->y *= k;
    v->z *= k;
}
int32_t c_get(int64_t *o) {
    *o = 42;
    return 7;
}
float c_halve(float x) { return x / 2.0f; }
float c_samples(const sample_t *s) { return (s[0].ok ? s[0].w[0] + s[0].w[1] : 0.0f) + (s[1].ok ? 1000.0f : (float)s[1].id); }
void c_add(uint64_t *v, uint64_t by) { *v += by; }
