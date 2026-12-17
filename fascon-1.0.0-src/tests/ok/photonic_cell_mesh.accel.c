/* photonic_cell_mesh.accel.c — FASCON_OPT_MESH(1): 64 モードの Clements メッシュ（深さ 64 列）を WDM の 64 波長で流し、
 * 分けないで計算した参照と比べる / FASCON_OPT_MESH(1): a 64-mode Clements mesh (depth 64 columns) on 64 WDM wavelengths,
 * compared with a reference computed without the split */
#include "fascon2_rt.h"

#define M 64u
#define W 64u
static double th[M * (M / 2u)], ph[M * (M / 2u)], in_re[W * M], in_im[W * M], out_re[W * M], out_im[W * M], ref_re[W * M], ref_im[W * M];
static uint32_t err_ppb, norm_ok;
static uint64_t lcg = 12345u;

static double rnd(void) {
    lcg = lcg * 6364136223846793005ull + 1442695040888963407ull;
    return (double)(lcg >> 11) * (1.0 / 9007199254740992.0);
}
/* e^(ix) の級数（|x| ≤ π） / the series of e^(ix) (|x| <= π) */
static void sc(double x, double *s, double *c) {
    while (x > 3.141592653589793) x -= 6.283185307179586;
    while (x < -3.141592653589793) x += 6.283185307179586;
    double re = 0.0, im = 0.0, tr = 1.0, ti = 0.0;
    for (int n = 0; n < 60; n++) {
        re += tr;
        im += ti;
        const double nr = -ti * x / (double)(n + 1), ni = tr * x / (double)(n + 1);
        tr = nr;
        ti = ni;
    }
    *s = im;
    *c = re;
}
static void mzi(double *xr, double *xi, double *yr, double *yi, double t, double p) {
    const double h = 0.70710678118654752440;
    double s, c;
    sc(p, &s, &c);
    double ar = *xr * c - *xi * s, ai = *xr * s + *xi * c;
    const double nar = h * (ar - *yr), nai = h * (ai - *yi), nbr = h * (ar + *yr), nbi = h * (ai + *yi);
    sc(t, &s, &c);
    ar = nar * c - nai * s;
    ai = nar * s + nai * c;
    *xr = h * (ar - nbr);
    *xi = h * (ai - nbi);
    *yr = h * (ar + nbr);
    *yi = h * (ai + nbi);
}
FASCON_OPT_MESH(1) {
    const uint32_t batch = fascon_accel_job_size(job);
    for (uint32_t k = 0u; k < M * (M / 2u); k++) {
        th[k] = rnd() * 6.283185307179586;
        ph[k] = rnd() * 6.283185307179586;
    }
    double n_in = 0.0;
    for (uint32_t k = 0u; k < batch * M; k++) {
        in_re[k] = rnd() - 0.5;
        in_im[k] = rnd() - 0.5;
        ref_re[k] = in_re[k];
        ref_im[k] = in_im[k];
        n_in += in_re[k] * in_re[k] + in_im[k] * in_im[k];
    }
    fascon_accel_job_mvm(job, M, th, ph, in_re, in_im, out_re, out_im, batch);
    for (uint32_t d = 0u; d < M; d++) {
        for (uint32_t i = (d & 1u); i + 1u < M; i += 2u) {
            const uint32_t k = d * (M / 2u) + i / 2u;
            for (uint32_t v = 0u; v < batch; v++) mzi(&ref_re[v * M + i], &ref_im[v * M + i], &ref_re[v * M + i + 1u], &ref_im[v * M + i + 1u], th[k], ph[k]);
        }
    }
    double err = 0.0, n_out = 0.0;
    for (uint32_t k = 0u; k < batch * M; k++) {
        const double e1 = out_re[k] - ref_re[k], e2 = out_im[k] - ref_im[k];
        const double e = (e1 < 0.0 ? -e1 : e1) + (e2 < 0.0 ? -e2 : e2);
        if (e > err) err = e;
        n_out += out_re[k] * out_re[k] + out_im[k] * out_im[k];
    }
    err_ppb = (uint32_t)(err * 1e9);
    norm_ok = (n_out - n_in < 1e-9 && n_out - n_in > -1e-9) ? 1u : 0u;
}
uint32_t mesh_err_ppb(void) { return err_ppb; }
uint32_t mesh_norm_ok(void) { return norm_ok; }
