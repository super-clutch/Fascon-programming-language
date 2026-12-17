/* rmw_hybrid.c — 条件付き一括更新の密 / 疎のハイブリッドと 32 ビットの半語の道を、ふつうのスカラの更新と比べる
 * checks the dense / sparse hybrid of the masked RMW kernels and the 32-bit half-word paths against a plain scalar update
 *
 *   語の種類（語ごとに混ぜる）: 0・全部 1・1〜5 個のビット（疎と密の境目の 3 / 4 個を含む）・下の半語だけ / 上の半語だけの
 *   疎・片方の半語が全部 1 でもう片方が 0 / 疎 / 密・密度 1/2・1/4・1/16・1/64 の乱数。12 本の走査関数（u32 / u64 / i32 / i64 の
 *   加算と代入、f32 / f64 の代入と加算）を nt = 0 / 1 で。整数の加算は、あふれる語（疎の語・密の語・全部 1 の語、下の半語・上の
 *   半語）より前の語だけが更新され、その語の先頭の添字が返り、その語とそれより後ろは 1 ビットも変わらないこと。代入は浮動小数点
 *   もビットの並びのまま（NaN の中身・-0.0）。範囲の外（n より後ろ）には触れないこと
 *   word kinds (mixed per word): 0, all ones, 1-5 set bits (including 3 / 4 at the sparse-dense boundary), sparse in the
 *   lower or upper half only, one half all ones with the other 0 / sparse / dense, and random densities 1/2, 1/4, 1/16 and
 *   1/64. All 12 kernels (u32 / u64 / i32 / i64 add and set, f32 / f64 set and add) with nt = 0 / 1. An integer add must
 *   update only the words before the overflowing one (overflow placed in sparse, dense and all-one words, in the lower and
 *   upper halves), return that word's first index and leave it and every later word bit for bit unchanged. Assignments
 *   copy float bit patterns as they are (NaN payloads, -0.0). Nothing past n is touched
 *
 *   cc -O2 -std=gnu11 -I runtime tests/cols/rmw_hybrid.c -o h && ./h   (prints "ok <paths>" and exits 0)
 *   32 ビット: -m32（-msse2 / -march=i686 -mno-sse）、ARMv7（NEON あり / なし、qemu-arm） / 32-bit: -m32 (-msse2 /
 *   -march=i686 -mno-sse), ARMv7 (with / without NEON, qemu-arm)
 *   C ライブラリのない 32 ビット（Cortex-M0 / M3・RV32I）: -ffreestanding -nostdlib -DFASCON2_FREESTANDING と
 *   bsp/portable-stub/fascon2_plat_stub.c -DFASCON_STUB_LINUX_USER で作り、qemu-arm / qemu-riscv32 で走らせる
 *   32-bit without a C library (Cortex-M0 / M3, RV32I): build with -ffreestanding -nostdlib -DFASCON2_FREESTANDING and
 *   bsp/portable-stub/fascon2_plat_stub.c -DFASCON_STUB_LINUX_USER, then run on qemu-arm / qemu-riscv32 */
#if defined(FASCON2_FREESTANDING)
#define FASCON2_RT_IMPLEMENTATION
#endif
#include "fascon2_rt.h"
#if defined(FASCON2_FREESTANDING)
/* printf の代わり（%d・%u・%s だけ） / a printf stand-in (%d, %u and %s only) */
#include <stdarg.h>
static void put_u(uint32_t v) {
    char b[12];
    int i = 11;
    b[i] = 0;
    do {
        b[--i] = (char)('0' + v % 10u);
        v /= 10u;
    } while (v);
    fascon_plat_print(b + i, (size_t)(11 - i));
}
static int printf(const char *f, ...) {
    va_list ap;
    va_start(ap, f);
    for (; *f; f++) {
        if (*f != '%') {
            fascon_plat_print(f, 1);
            continue;
        }
        f++;
        if (*f == 'd') {
            int v = va_arg(ap, int);
            if (v < 0) {
                fascon_plat_print("-", 1);
                put_u((uint32_t)0 - (uint32_t)v);
            } else {
                put_u((uint32_t)v);
            }
        } else if (*f == 'u') {
            put_u(va_arg(ap, unsigned));
        } else if (*f == 's') {
            const char *s = va_arg(ap, const char *);
            size_t n = 0;
            while (s[n]) n++;
            fascon_plat_print(s, n);
        }
    }
    va_end(ap);
    return 0;
}
#define memcpy __builtin_memcpy
/* 生成 C が出す表の代わり（このテストはアリーナを持たない） / stand-ins for the tables generated C emits (this test has no
 * arenas) */
const FasconMmioRegion fascon2_mmio_regions[1] = {{NULL, 0u, 0u, 0u, 0u, 0u, 0u}};
const uint32_t fascon2_mmio_region_count = 0u;
#else
#include <stdio.h>
#include <string.h>
#endif

#define N 4096u
#define W (N / 64u)
static uint64_t st = 0x9E3779B97F4A7C15ull;
static uint64_t rnd(void) {
    st ^= st << 13;
    st ^= st >> 7;
    st ^= st << 17;
    return st;
}
static int bad = 0;
static unsigned seen_sparse = 0, seen_dense = 0, seen_half = 0, seen_ovf = 0;
static F20_ALIGN128 uint64_t mask[W + 1];
static F20_ALIGN128 uint32_t a32[N + 64], b32[N + 64];
static F20_ALIGN128 uint64_t a64[N + 64], b64[N + 64];
static F20_ALIGN128 float af[N + 64], bf[N + 64], ef[N + 64];
static F20_ALIGN128 double ad[N + 64], bd[N + 64], ed[N + 64];

static uint64_t bits(unsigned k) {
    uint64_t w = 0u;
    while ((unsigned)f20_popcount64(w) < k) w |= UINT64_C(1) << (rnd() & 63u);
    return w;
}
static uint32_t bits32(unsigned k) {
    uint32_t h = 0u;
    while (f20_popcount32(h) < k) h |= 1u << (rnd() & 31u);
    return h;
}
static uint64_t density(unsigned shift) {
    uint64_t w = ~UINT64_C(0);
    for (unsigned i = 0; i < shift; i++) w &= rnd();
    return w;
}
static uint64_t word_of_kind(unsigned k) {
    switch (k) {
    case 0: return 0u;
    case 1: return ~UINT64_C(0);
    case 2: return bits(1);
    case 3: return bits(2);
    case 4: return bits(3);
    case 5: return bits(4);
    case 6: return bits(5);
    case 7: return (uint64_t)bits32(1 + (unsigned)(rnd() % 3u));                       /* 下の半語だけの疎 / sparse low half */
    case 8: return (uint64_t)bits32(1 + (unsigned)(rnd() % 3u)) << 32;                 /* 上の半語だけの疎 / sparse high half */
    case 9: return 0xFFFFFFFFu;                                                        /* 下の半語が全部 1 / low half all ones */
    case 10: return UINT64_C(0xFFFFFFFF00000000);                                     /* 上の半語が全部 1 / high half all ones */
    case 11: return 0xFFFFFFFFu | ((uint64_t)bits32(1 + (unsigned)(rnd() % 3u)) << 32); /* 全部 1 + 疎 / all ones + sparse */
    case 12: return ((uint64_t)0xFFFFFFFFu << 32) | (uint32_t)density(2);              /* 全部 1 + 密 / all ones + dense */
    case 13: return (uint64_t)bits32(2) | ((uint64_t)(uint32_t)density(1) << 32);       /* 疎 + 密 / sparse + dense */
    case 14: return density(1);
    case 15: return density(2);
    case 16: return density(4);
    default: return density(6);
    }
}
static void masks(int mode) {
    for (uint32_t w = 0; w < W; w++) {
        unsigned k = mode < 0 ? (unsigned)(rnd() % 18u) : (unsigned)mode;
        mask[w] = word_of_kind(k);
        unsigned pc = f20_popcount64(mask[w]);
        if (pc > 0 && pc < 4) seen_sparse++;
        if (pc >= 4 && mask[w] != ~UINT64_C(0)) seen_dense++;
        if ((uint32_t)mask[w] == 0u || (uint32_t)(mask[w] >> 32) == 0u) seen_half++;
    }
    mask[W] = ~UINT64_C(0); /* n より後ろの語（読まれてはいけない） / a word past n (must never be read) */
}
static int on(uint32_t i) { return (int)((mask[i >> 6] >> (i & 63u)) & 1u); }
static uint32_t fbits(float v) { uint32_t b; memcpy(&b, &v, sizeof b); return b; }
static uint64_t dbits(double v) { uint64_t b; memcpy(&b, &v, sizeof b); return b; }

#define CHECK(cond, what)                                                                    \
    do {                                                                                     \
        if (!(cond)) {                                                                       \
            if (bad < 20) printf("BAD %s (round %d, slot %u)\n", what, round, (unsigned)i); \
            bad++;                                                                           \
        }                                                                                    \
    } while (0)

/* 値をあふれる寸前に置く: 語の中の選ばれたスロット 1 つ（疎・密・全部 1 のどの語でも、下・上の半語でも）
 * put one selected slot of a word right at the edge of overflow (in sparse, dense or all-one words, low or high half) */
static uint32_t pick_selected(uint32_t w) {
    uint64_t m = mask[w];
    if (m == 0u) return 0xFFFFFFFFu;
    unsigned k = (unsigned)(rnd() % f20_popcount64(m));
    while (k--) m &= m - 1u;
    return w * 64u + f20_ctz64(m);
}

#if defined(FASCON2_FREESTANDING)
#define RMW_ROUNDS 300
static int test_main(void);
void fascon2_main(void);
void fascon2_main(void) { fascon_plat_exit(test_main()); }
static int test_main(void) {
#else
#define RMW_ROUNDS 3000
int main(void) {
#endif
    for (int round = 0; round < RMW_ROUNDS; round++) {
        uint32_t i = 0;
        masks(round % 5 == 0 ? (int)(rnd() % 18u) : -1);
        const int nt = (int)(rnd() & 1u);
        const uint32_t n = 64u * (1u + (uint32_t)(rnd() % W));
        const int ovf = (round % 3) == 1;
        uint32_t ow = (uint32_t)(rnd() % (n / 64u)), oi = pick_selected(ow);
        /* ── u32 add ── */
        for (i = 0; i < N + 64; i++) a32[i] = b32[i] = (uint32_t)rnd() % 1000000u;
        const uint32_t x32 = 1u + (uint32_t)(rnd() % 1000u);
        if (ovf && oi != 0xFFFFFFFFu) a32[oi] = b32[oi] = 0xFFFFFFFFu - (uint32_t)(rnd() % x32);
        uint32_t stop = f20_col_masked_add_u32(a32, mask, n, x32, nt), want = F20_RMW_NONE;
        for (uint32_t w = 0; w < n / 64u && want == F20_RMW_NONE; w++)
            for (i = w * 64u; i < w * 64u + 64u; i++)
                if (on(i) && b32[i] + x32 < b32[i]) { want = w * 64u; break; }
        i = 0;
        CHECK(stop == want, "u32 stop");
        if (want != F20_RMW_NONE) seen_ovf++;
        for (i = 0; i < N + 64; i++) CHECK(a32[i] == ((i < n && i < want && on(i)) ? b32[i] + x32 : b32[i]), "u32 value");
        /* ── i32 add（負の x も） / i32 add (negative x too) ── */
        for (i = 0; i < N + 64; i++) a32[i] = b32[i] = (uint32_t)(int32_t)((int64_t)(rnd() % 2000001u) - 1000000);
        const int32_t xi32 = (round & 1) ? -(int32_t)(1 + rnd() % 999u) : (int32_t)(1 + rnd() % 999u);
        if (ovf && oi != 0xFFFFFFFFu) a32[oi] = b32[oi] = (uint32_t)(xi32 > 0 ? INT32_MAX - (int32_t)(rnd() % (uint32_t)xi32) : INT32_MIN + (int32_t)(rnd() % (uint32_t)(-xi32)));
        stop = f20_col_masked_add_i32((int32_t *)(void *)a32, mask, n, xi32, nt);
        want = F20_RMW_NONE;
        for (uint32_t w = 0; w < n / 64u && want == F20_RMW_NONE; w++)
            for (i = w * 64u; i < w * 64u + 64u; i++) {
                int32_t r;
                if (on(i) && __builtin_add_overflow((int32_t)b32[i], xi32, &r)) { want = w * 64u; break; }
            }
        i = 0;
        CHECK(stop == want, "i32 stop");
        for (i = 0; i < N + 64; i++) CHECK(a32[i] == ((i < n && i < want && on(i)) ? (uint32_t)((int32_t)b32[i] + xi32) : b32[i]), "i32 value");
        /* ── u64 add ── */
        for (i = 0; i < N + 64; i++) a64[i] = b64[i] = rnd() >> 8;
        /* 7 回に 1 回は x の最上位ビットが 1（x86 の 128 ビットの速いあふれの検査は x < 2^63 だけ。残りは一般の式） /
         * one round in 7 has the top bit of x set (the fast overflow check of x86 at 128 bits is for x < 2^63 only; the
         * rest takes the general formula) */
        const uint64_t x64 = (round % 7 == 3) ? (UINT64_C(1) << 63) + rnd() % 100000u : 1u + rnd() % 100000u;
        if (ovf && oi != 0xFFFFFFFFu) a64[oi] = b64[oi] = ~UINT64_C(0) - rnd() % x64;
        stop = f20_col_masked_add_u64(a64, mask, n, x64, nt);
        want = F20_RMW_NONE;
        for (uint32_t w = 0; w < n / 64u && want == F20_RMW_NONE; w++)
            for (i = w * 64u; i < w * 64u + 64u; i++)
                if (on(i) && b64[i] + x64 < b64[i]) { want = w * 64u; break; }
        i = 0;
        CHECK(stop == want, "u64 stop");
        for (i = 0; i < N + 64; i++) CHECK(a64[i] == ((i < n && i < want && on(i)) ? b64[i] + x64 : b64[i]), "u64 value");
        /* ── i64 add ── */
        for (i = 0; i < N + 64; i++) a64[i] = b64[i] = (uint64_t)((int64_t)(rnd() >> 4) - (INT64_C(1) << 58));
        const int64_t xi64 = (round & 2) ? -(int64_t)(1 + rnd() % 99999u) : (int64_t)(1 + rnd() % 99999u);
        if (ovf && oi != 0xFFFFFFFFu) a64[oi] = b64[oi] = (uint64_t)(xi64 > 0 ? INT64_MAX - (int64_t)(rnd() % (uint64_t)xi64) : INT64_MIN + (int64_t)(rnd() % (uint64_t)(-xi64)));
        stop = f20_col_masked_add_i64((int64_t *)(void *)a64, mask, n, xi64, nt);
        want = F20_RMW_NONE;
        for (uint32_t w = 0; w < n / 64u && want == F20_RMW_NONE; w++)
            for (i = w * 64u; i < w * 64u + 64u; i++) {
                int64_t r;
                if (on(i) && __builtin_add_overflow((int64_t)b64[i], xi64, &r)) { want = w * 64u; break; }
            }
        i = 0;
        CHECK(stop == want, "i64 stop");
        for (i = 0; i < N + 64; i++) CHECK(a64[i] == ((i < n && i < want && on(i)) ? (uint64_t)((int64_t)b64[i] + xi64) : b64[i]), "i64 value");
        /* ── 整数の代入 / integer sets ── */
        for (i = 0; i < N + 64; i++) a32[i] = b32[i] = (uint32_t)rnd();
        const uint32_t y32 = (uint32_t)rnd();
        f20_col_masked_set_u32(a32, mask, n, y32, nt);
        for (i = 0; i < N + 64; i++) CHECK(a32[i] == ((i < n && on(i)) ? y32 : b32[i]), "u32 set");
        f20_col_masked_set_i32((int32_t *)(void *)a32, mask, n, (int32_t)0x80000001u, nt);
        for (i = 0; i < N + 64; i++) CHECK(a32[i] == ((i < n && on(i)) ? 0x80000001u : b32[i]), "i32 set");
        for (i = 0; i < N + 64; i++) a64[i] = b64[i] = rnd();
        const uint64_t y64 = rnd();
        f20_col_masked_set_u64(a64, mask, n, y64, nt);
        for (i = 0; i < N + 64; i++) CHECK(a64[i] == ((i < n && on(i)) ? y64 : b64[i]), "u64 set");
        f20_col_masked_set_i64((int64_t *)(void *)a64, mask, n, INT64_MIN + 3, nt);
        for (i = 0; i < N + 64; i++) CHECK(a64[i] == ((i < n && on(i)) ? (uint64_t)(INT64_MIN + 3) : b64[i]), "i64 set");
        /* ── 浮動小数点: NaN の中身・-0.0 はビットのまま / floats: NaN payloads and -0.0 keep their bits ── */
        for (i = 0; i < N + 64; i++) {
            uint64_t k = rnd() % 10u;
            af[i] = k == 0 ? -0.0f : k == 1 ? f20_f32_from_bits(0x7FC00001u + (uint32_t)(rnd() % 8u)) : (float)((int64_t)(rnd() % 2001u) - 1000) * 0.25f;
            bf[i] = af[i];
            ad[i] = k == 0 ? -0.0 : k == 1 ? f20_f64_from_bits(UINT64_C(0x7FF8000000000001) + rnd() % 8u) : (double)((int64_t)(rnd() % 2001u) - 1000) * 0.125;
            bd[i] = ad[i];
        }
        const float yf = (round & 1) ? -0.0f : f20_f32_from_bits(0x7FC0ABCDu);
        f20_col_masked_set_f32(af, mask, n, yf, nt);
        for (i = 0; i < N + 64; i++) CHECK(fbits(af[i]) == ((i < n && on(i)) ? fbits(yf) : fbits(bf[i])), "f32 set");
        const double yd = (round & 1) ? f20_f64_from_bits(UINT64_C(0x7FF800000000BEEF)) : -0.0;
        f20_col_masked_set_f64(ad, mask, n, yd, nt);
        for (i = 0; i < N + 64; i++) CHECK(dbits(ad[i]) == ((i < n && on(i)) ? dbits(yd) : dbits(bd[i])), "f64 set");
        for (i = 0; i < N + 64; i++) {
            af[i] = bf[i];
            ad[i] = bd[i];
        }
        const float xf = (round % 4 == 0) ? -0.0f : (float)((int64_t)(rnd() % 101u) - 50) * 0.5f;
        const double xd = (round % 4 == 1) ? -0.0 : (double)((int64_t)(rnd() % 101u) - 50) * 0.25;
        for (i = 0; i < N + 64; i++) {
            ef[i] = bf[i] + xf;
            ed[i] = bd[i] + xd;
        }
        f20_col_masked_add_f32(af, mask, n, xf, nt);
        f20_col_masked_add_f64(ad, mask, n, xd, nt);
        for (i = 0; i < N + 64; i++) {
            CHECK(fbits(af[i]) == ((i < n && on(i)) ? fbits(ef[i]) : fbits(bf[i])), "f32 add");
            CHECK(dbits(ad[i]) == ((i < n && on(i)) ? dbits(ed[i]) : dbits(bd[i])), "f64 add");
        }
    }
    if (bad) {
        printf("%d mismatches\n", bad);
        return 1;
    }
    printf("ok (F20_MASK32=%d F20_SIMD=%d F20_RMW_SPARSE=%d F20_VECTOR_BYTES=%d; words: %u sparse, %u dense, %u with a zero half, %u overflow stops)\n", (int)F20_MASK32, (int)F20_SIMD, (int)F20_RMW_SPARSE, (int)F20_VECTOR_BYTES, seen_sparse, seen_dense, seen_half, seen_ovf);
    return 0;
}
