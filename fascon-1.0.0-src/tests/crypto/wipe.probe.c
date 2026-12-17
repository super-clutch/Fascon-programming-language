/*
 * tests/crypto/wipe.probe.c — tests/crypto/wipe.fsc の探り（Linux）: いまのスタックの底（呼んだ時点のスタックポインタの
 * 下 48 KiB）からスタックの最上部まで、型のバイトの 4 バイトの並びが残っていないかを数える。戻った関数のフレーム
 * （と、C コンパイラが main へ展開した関数の場所）を全部含む。ASan / UBSan の計装を外して、生のメモリを読む
 * the probe of tests/crypto/wipe.fsc (Linux): counts 4-byte runs of the pattern bytes left anywhere from 48 KiB below
 * the current stack pointer up to the top of the stack. That covers every frame of the functions that returned (and the
 * places of functions the C compiler inlined into main). Raw memory is read without ASan / UBSan instrumentation
 */
#if !defined(_GNU_SOURCE)
#define _GNU_SOURCE 1 /* pthread_getattr_np */
#endif
#include <pthread.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#define PROBE_DEPTH 49152u

/* 型のバイト（crypto_wipe.fsc の配列と同じ式。which = 0: 公開、1: 秘密） / pattern bytes (the same formula as the arrays in
 * crypto_wipe.fsc; which = 0: public, 1: secret) */
#define PAT(which, j) ((uint32_t)(((j) * (j) * 7u + (j) * 31u + (which) * 0x6du + 0x2bu) & 0xffu))

#if defined(__clang__) || defined(__GNUC__)
#define PROBE_RAW __attribute__((noinline, no_sanitize_address, no_sanitize("undefined")))
#else
#define PROBE_RAW
#endif

static const volatile uint8_t *stack_top;

/* スタックの最上部を覚え、PROBE_DEPTH + 4 KiB を先に触って 0 で埋める（調べる範囲がすべて写像され、前のごみも残らない）
 * remember the top of the stack, and touch PROBE_DEPTH + 4 KiB first, filling it with zero (the whole scanned range is
 * mapped, with no old garbage) */
PROBE_RAW uint32_t probe_init(void) {
    pthread_attr_t a;
    void *base = NULL;
    size_t size = 0;
    if (pthread_getattr_np(pthread_self(), &a) == 0) {
        if (pthread_attr_getstack(&a, &base, &size) == 0) stack_top = (const volatile uint8_t *)base + size;
        pthread_attr_destroy(&a);
    }
    volatile uint8_t buf[PROBE_DEPTH + 4096u];
    for (size_t i = 0; i < sizeof buf; i++) buf[i] = 0u;
    return buf[0];
}

PROBE_RAW uint32_t probe_scan(uint32_t which) {
    /* 局所の配列を持たない。型のバイトはその場で計算する / no local arrays; pattern bytes are computed on the spot */
    const volatile uint8_t *top = (const volatile uint8_t *)__builtin_frame_address(0);
    const volatile uint8_t *lo = top - PROBE_DEPTH;
    const volatile uint8_t *hi = stack_top != NULL ? stack_top : top;
    uint32_t found = 0;
    for (const volatile uint8_t *p = lo; p + 4 <= hi; p++) {
        const uint32_t b0 = p[0];
        for (uint32_t j = 0; j + 4u <= 64u; j += 4u) {
            if (b0 == PAT(which, j) && p[1] == PAT(which, j + 1u) && p[2] == PAT(which, j + 2u) && p[3] == PAT(which, j + 3u)) {
                found++;
                break;
            }
        }
    }
    return found;
}
