/*
 * user.c — Fascon 1.0 ユーザープログラム（x86_64 の Ring 3）のプラットフォーム層
 *          the platform layer of Fascon 1.0 user programs (x86_64 ring 3)
 *
 * Ring 3 には装置も特権命令も無い。外へ出る道はカーネルのシステムコール（int $0x80）だけ:
 *   - print 系の出力は、ABI の `write(fd: u32, buf: &[u8])` の fd 1 へ（その宣言が無ければ捨てる）
 *   - main が戻ったとき・パニックのときは、ABI の `exit(code)` へ（無ければ ud2。カーネルの trap がタスクを終わらせる）
 * 生成 C が、ABI に合う宣言を見つけたときに fascon_user_console_write / fascon_user_exit を定義する（AArch64 と同じ）。
 * Ring 3 has no devices and no privileged instructions; the only way out is the system calls of the kernel (int $0x80):
 *   - printing goes to fd 1 of the `write(fd: u32, buf: &[u8])` of the ABI (dropped when there is no such declaration)
 *   - when main returns or the program panics, the `exit(code)` of the ABI is called (ud2 when there is none; the trap of
 *     the kernel then ends the task)
 * The generated C defines fascon_user_console_write / fascon_user_exit when the ABI has matching declarations (as on AArch64).
 *
 * 時計: Ring 3 で読める RDTSC を使う。速さは CPUID 15H（水晶の周波数と比）か 16H（基本周波数）から求め、どちらも無い CPU
 * （QEMU の TCG など）では 1 GHz とみなす（概算）
 * the clock: RDTSC, which ring 3 may read. Its rate comes from CPUID 15H (crystal frequency and ratio) or 16H (base
 * frequency); on CPUs with neither (QEMU TCG and others) 1 GHz is assumed (an estimate)
 */
#include "fascon2_rt.h"

void fascon2_main(void);
extern char __heap_start[], __heap_end[], __frame_start[], __frame_end[];

__attribute__((weak)) void fascon_user_console_write(const char *s, size_t n) {
    (void)s;
    (void)n;
}

__attribute__((weak)) void fascon_user_exit(int code) { (void)code; }

void fascon_plat_print(const char *s, size_t len) { fascon_user_console_write(s, len); }

FASCON_NORETURN void fascon_plat_exit(int code) {
    fascon_user_exit(code);
    for (;;) __asm__ __volatile__("ud2"); /* exit が無い・戻ってきた: カーネルの trap に任せる / leave it to the trap of the kernel */
}

FASCON_NORETURN void fascon_plat_halt(void) { fascon_plat_exit(0); }

static void user_puts(const char *s) {
    size_t n = 0;
    while (s[n]) n++;
    fascon_plat_print(s, n);
}

FASCON_NORETURN void fascon_plat_kernel_panic(uint32_t code, const char *msg) {
    char b[11] = "0x00000000";
    for (int i = 0; i < 8; i++) {
        const unsigned d = (code >> (28 - 4 * i)) & 0xfu;
        b[2 + i] = (char)(d < 10 ? '0' + d : 'a' + d - 10);
    }
    user_puts("\n*** USER PANIC ");
    user_puts(b);
    user_puts(": ");
    user_puts(msg);
    user_puts("\n");
    fascon_plat_exit(70);
}

uint32_t fascon_plat_cpu_id(void) { return 0u; }
uint32_t fascon_plat_cpu_count(void) { return 1u; }

static void user_cpuid(uint32_t leaf, uint32_t r[4]) { __asm__ __volatile__("cpuid" : "=a"(r[0]), "=b"(r[1]), "=c"(r[2]), "=d"(r[3]) : "a"(leaf), "c"(0u)); }

uint64_t fascon_plat_timer_freq(void) {
    static uint64_t hz;
    if (hz == 0u) {
        uint32_t r[4];
        user_cpuid(0u, r);
        const uint32_t max = r[0];
        if (max >= 0x15u) {
            user_cpuid(0x15u, r);
            if (r[0] != 0u && r[1] != 0u && r[2] != 0u) hz = (uint64_t)r[2] * r[1] / r[0];
        }
        if (hz == 0u && max >= 0x16u) {
            user_cpuid(0x16u, r);
            hz = (uint64_t)(r[0] & 0xFFFFu) * 1000000u;
        }
        if (hz == 0u) hz = 1000000000u;
    }
    return hz;
}

uint64_t fascon_plat_timer_now(void) {
    uint32_t lo, hi;
    __asm__ __volatile__("rdtsc" : "=a"(lo), "=d"(hi));
    return ((uint64_t)hi << 32) | lo;
}

void fascon_user_start(void);
void fascon_user_start(void) {
    fascon_heap_init(__heap_start, (size_t)(__heap_end - __heap_start));
    fascon_frame_init(__frame_start, (size_t)(__frame_end - __frame_start));
    fascon2_main();
    fascon_plat_exit(0);
}

#if defined(FASCON2_CRYPTO)
/* ユーザープログラム（EL0 / Ring 3）にはエントロピー源を置かない（-1 → random_bytes は EIO）。鍵はカーネルで作って渡す
 * user programs (EL0 / ring 3) get no entropy source (-1 → random_bytes is EIO); make keys in the kernel and hand them over */
int fascon_plat_csprng_fill(uint8_t *buf, size_t len) {
    (void)buf;
    (void)len;
    return -1;
}
#endif /* FASCON2_CRYPTO */
