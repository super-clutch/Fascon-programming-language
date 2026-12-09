/*
 * fascon2_plat_host.c — Fascon 1.0 の生成 C を PC（Linux / macOS / Windows）上で動かすプラットフォーム層
 * Platform layer to run Fascon 1.0 generated C on a PC (Linux / macOS / Windows).
 *
 *   cc -O2 -std=c11 -DFASCON2_HOSTED_MMIO -Ibuild build/app.fascon.c fascon2_plat_host.c -o app
 *   （`fascon run app.fsc` がこのコマンドを自動で実行します / `fascon run app.fsc` runs this for you）
 *
 * - 生成 C の MMIO リージョン表にある各リージョンの実体を、プロセス内のメモリに確保する（デバイスの代わりのただのメモリ）。
 *   FASCON2_HOSTED_MMIO のときだけ、生成 C は固定番地の代わりに fascon2_host_mmio_base[] の番地を使う
 *   （ベアメタルのビルドでは番地は定数のまま＝コストゼロ）。
 *   allocates every region of the generated MMIO region table in process memory (plain memory standing in for devices).
 *   Only under FASCON2_HOSTED_MMIO does the generated C use the addresses in fascon2_host_mmio_base[] instead of the
 *   fixed addresses (bare-metal builds keep the constant address = zero cost).
 * - 終了時・halt() 時に #[framebuffer] リージョンを PPM 画像（既定 fascon_screen.ppm、環境変数 FASCON_SCREENSHOT）へ保存
 *   at exit / halt() the #[framebuffer] region is saved as a PPM image (default fascon_screen.ppm, env FASCON_SCREENSHOT)
 * - デバイスのリージョン（UART など）は 0 で埋まったメモリ。受信待ちのループは「受信あり・値 0」を読んですぐ進む
 *   device regions (UART, ...) are zero-filled memory: a receive-poll loop reads "data ready, value 0" and moves on
 * - Linux では 1 MiB 以上のアリーナ（生成 C が 2 MiB 境界に置く）に madvise(MADV_HUGEPAGE) を掛け、最初に触る前に
 *   2 MiB の透過的ヒュージページを頼む（THP が "madvise" か "always" のとき有効。無効なら何も起きない）
 *   on Linux, arenas of 1 MiB or more (placed on a 2 MiB boundary by the generated C) get madvise(MADV_HUGEPAGE) before
 *   their first touch, asking for 2 MiB transparent huge pages (effective when THP is "madvise" or "always"; a no-op otherwise)
 */
#if defined(__linux__) && defined(FASCON2_HPC) && !defined(_GNU_SOURCE)
#define _GNU_SOURCE 1 /* --target hpc: sched_setaffinity・CPU_SET（-std=c11 でも） / sched_setaffinity, CPU_SET even with -std=c11 */
#endif
#if defined(__linux__) && !defined(_DEFAULT_SOURCE)
#define _DEFAULT_SOURCE 1 /* madvise / MADV_HUGEPAGE（-std=c11 でも） / madvise / MADV_HUGEPAGE even with -std=c11 */
#endif
#if defined(__APPLE__) && !defined(_XOPEN_SOURCE)
#define _XOPEN_SOURCE 700 /* ucontext（タスクの切り替え） / ucontext (task switching) */
#endif
#ifndef FASCON2_HOSTED_MMIO
#define FASCON2_HOSTED_MMIO 1
#endif
#include "fascon2_rt.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#if defined(__linux__)
#include <sys/mman.h>
#endif
#if !defined(_WIN32)
#include <unistd.h>
#endif

void fascon2_main(void);

void fascon_plat_print(const char *s, size_t len) { fwrite(s, 1, len, stdout); }

#if defined(FASCON2_CRYPTO)
/* ───── 暗号論的な乱数（random_bytes の入口）: OS の CSPRNG だけを使う / cryptographic random bytes (behind random_bytes):
 * only the operating system's CSPRNG ─────
 *   Linux: getrandom(2)（古いカーネルで ENOSYS なら /dev/urandom）/ getrandom(2) (/dev/urandom when an old kernel says ENOSYS)
 *   macOS・BSD: arc4random_buf（失敗しない） / arc4random_buf (cannot fail)
 *   Windows: RtlGenRandom（advapi32 の SystemFunction036） / RtlGenRandom (SystemFunction036 in advapi32) */
#if defined(_WIN32)
#include <windows.h>
#if defined(_MSC_VER) || defined(__clang__)
#pragma comment(lib, "advapi32")
#endif
BOOLEAN NTAPI SystemFunction036(PVOID RandomBuffer, ULONG RandomBufferLength);
int fascon_plat_csprng_fill(uint8_t *buf, size_t len) {
    while (len > 0u) {
        const ULONG n = len > 0x10000000u ? 0x10000000u : (ULONG)len;
        if (!SystemFunction036(buf, n)) return -1;
        buf += n;
        len -= n;
    }
    return 0;
}
#elif defined(__APPLE__) || defined(__FreeBSD__) || defined(__OpenBSD__) || defined(__NetBSD__)
void arc4random_buf(void *buf, size_t nbytes);
int fascon_plat_csprng_fill(uint8_t *buf, size_t len) {
    arc4random_buf(buf, len);
    return 0;
}
#elif defined(__linux__)
#include <errno.h>
#include <fcntl.h>
#include <sys/syscall.h>
int fascon_plat_csprng_fill(uint8_t *buf, size_t len) {
#if defined(SYS_getrandom)
    while (len > 0u) {
        const long r = syscall(SYS_getrandom, buf, len, 0);
        if (r < 0) {
            if (errno == EINTR) continue;
            if (errno == ENOSYS) break;
            return -1;
        }
        buf += r;
        len -= (size_t)r;
    }
    if (len == 0u) return 0;
#endif
    const int fd = open("/dev/urandom", O_RDONLY | O_CLOEXEC);
    if (fd < 0) return -1;
    while (len > 0u) {
        const ssize_t r = read(fd, buf, len);
        if (r < 0 && errno == EINTR) continue;
        if (r <= 0) {
            close(fd);
            return -1;
        }
        buf += r;
        len -= (size_t)r;
    }
    close(fd);
    return 0;
}
#else
int fascon_plat_csprng_fill(uint8_t *buf, size_t len) {
    (void)buf;
    (void)len;
    return -1; /* エントロピー源を知らない OS / an operating system whose entropy source is unknown */
}
#endif
#endif /* FASCON2_CRYPTO */

static int screen_saved = 0;

static void save_screen(void) {
    if (screen_saved) return;
    for (uint32_t i = 0; i < fascon2_mmio_region_count; i++) {
        const FasconMmioRegion *r = &fascon2_mmio_regions[i];
        if (!(r->flags & FASCON_MMIO_FRAMEBUFFER) || r->bpp != 32 || fascon2_host_mmio_base[i] == 0) continue;
        const char *path = getenv("FASCON_SCREENSHOT");
        if (path == NULL || path[0] == 0) path = "fascon_screen.ppm";
        FILE *f = fopen(path, "wb");
        if (f == NULL) {
            fprintf(stderr, "[host] cannot write %s\n", path);
            return;
        }
        fprintf(f, "P6\n%u %u\n255\n", (unsigned)r->width, (unsigned)r->height);
        const uint32_t *px = (const uint32_t *)fascon2_host_mmio_base[i];
        for (uint32_t k = 0; k < r->width * r->height; k++) {
            unsigned char rgb[3] = {(unsigned char)(px[k] >> 16), (unsigned char)(px[k] >> 8), (unsigned char)px[k]};
            fwrite(rgb, 1, 3, f);
        }
        fclose(f);
        screen_saved = 1;
        fprintf(stderr, "[host] framebuffer %s (%ux%u, device address %#lx) saved to %s\n", r->name, (unsigned)r->width, (unsigned)r->height,
                (unsigned long)r->base, path);
        return;
    }
}

FASCON_NORETURN void fascon_plat_kernel_panic(uint32_t code, const char *msg) {
    fflush(stdout);
    fprintf(stderr, "FASCON PANIC 0x%04x %s\n", (unsigned)code, msg ? msg : "");
    exit(70);
}

FASCON_NORETURN void fascon_plat_exit(int code) {
    fflush(stdout);
    save_screen();
    exit(code);
}

FASCON_NORETURN void fascon_plat_halt(void) {
    fflush(stdout);
    save_screen();
    exit(0);
}

/* ───── マルチコア（PC ではコア = スレッド） / multi-core (on the PC a core is a thread) ─────
 * コアごとの実体（ふつうのアリーナ・フレームリージョン・own ヒープ）は __thread なので、スレッドごとの実体になる。
 * コア 1〜3 のスレッドは最初の spawn_on で作り、関数が戻ると次の仕事を待つ（ベアメタルの BSP と同じ動き）。
 * Per-core instances (plain arenas, the frame region, the own heap) are __thread, so they become per-thread instances.
 * The threads of cores 1 to 3 are created by their first spawn_on and wait for the next job when the function returns
 * (the same behaviour as the bare-metal BSP). */
#if defined(FASCON2_SMP)
#if defined(_WIN32)
#include <windows.h>
#else
#include <pthread.h>
#include <sched.h>
#endif
static __thread uint32_t host_core;
static struct {
    void (*fn)(uint64_t);
    uint64_t arg;
    uint32_t busy;
    uint32_t started;
} host_cores[FASCON2_MAX_CPUS];

static void host_core_setup(uint32_t core) {
    host_core = core;
    fascon_smp_core_init(core);
    void *frame = malloc(1u << 20);
    if (frame != NULL) fascon_frame_init(frame, 1u << 20);
}

static void host_worker(uint32_t core) {
    host_core_setup(core);
    for (;;) {
        void (*fn)(uint64_t) = __atomic_load_n(&host_cores[core].fn, __ATOMIC_ACQUIRE);
        if (fn == NULL) {
            fascon_smp_relax();
#if defined(_WIN32)
            Sleep(0);
#else
            sched_yield();
#endif
            continue;
        }
        fn(host_cores[core].arg);
        __atomic_store_n(&host_cores[core].fn, (void (*)(uint64_t))NULL, __ATOMIC_RELEASE);
        __atomic_store_n(&host_cores[core].busy, 0u, __ATOMIC_RELEASE);
    }
}
#if defined(_WIN32)
static DWORD WINAPI host_thread(LPVOID p) {
    host_worker((uint32_t)(uintptr_t)p);
    return 0;
}
#else
static void *host_thread(void *p) {
    host_worker((uint32_t)(uintptr_t)p);
    return NULL;
}
#endif

#if defined(FASCON2_HPC)
/* --target hpc: このプロセスが使ってよい論理 CPU の数（コアの上限まで） / --target hpc: the logical CPUs this process may use
 * (up to the core limit) */
static void host_hpc_scan(void);
static int host_hpc_ncpu;
uint32_t fascon_plat_cpu_count(void) {
    host_hpc_scan();
    return (uint32_t)host_hpc_ncpu < FASCON2_MAX_CPUS ? (uint32_t)host_hpc_ncpu : FASCON2_MAX_CPUS;
}
#else
uint32_t fascon_plat_cpu_count(void) { return FASCON2_MAX_CPUS; }
#endif
uint32_t fascon_plat_cpu_id(void) { return host_core; }

void fascon_plat_spawn_on(uint32_t core, void (*fn)(uint64_t), uint64_t arg) {
    uint32_t idle = 0u;
    if (core == 0u || core >= FASCON2_MAX_CPUS) fascon_plat_kernel_panic(FASCON_PANIC_SMP, "spawn_on: no such core (cores 1 to cpu_count() - 1 can be started)");
    if (!__atomic_compare_exchange_n(&host_cores[core].busy, &idle, 1u, false, __ATOMIC_ACQUIRE, __ATOMIC_RELAXED)) fascon_plat_kernel_panic(FASCON_PANIC_SMP, "spawn_on: the core is still running an earlier function");
    host_cores[core].arg = arg;
    __atomic_store_n(&host_cores[core].fn, fn, __ATOMIC_RELEASE);
    if (!host_cores[core].started) {
        host_cores[core].started = 1u;
#if defined(_WIN32)
        if (CreateThread(NULL, 0, host_thread, (LPVOID)(uintptr_t)core, 0, NULL) == NULL) fascon_plat_kernel_panic(FASCON_PANIC_SMP, "spawn_on: cannot create a thread");
#else
        pthread_t t;
        if (pthread_create(&t, NULL, host_thread, (void *)(uintptr_t)core) != 0) fascon_plat_kernel_panic(FASCON_PANIC_SMP, "spawn_on: cannot create a thread");
        pthread_detach(t);
#endif
    }
}
#else
uint32_t fascon_plat_cpu_count(void) { return 1u; }
uint32_t fascon_plat_cpu_id(void) { return 0; }
void fascon_plat_spawn_on(uint32_t core, void (*fn)(uint64_t), uint64_t arg) {
    (void)core;
    (void)fn;
    (void)arg;
    fascon_plat_kernel_panic(FASCON_PANIC_SMP, "spawn_on: this program was built for one core");
}
#endif

/* ───── --target hpc: 計算ノードの形・ピン留め・NUMA の固定 / --target hpc: node shape, pinning and NUMA binding ─────
 * Linux: 使ってよい論理 CPU（sched_getaffinity: taskset・cgroup を尊重）を、/sys の topology（package・core_id）で物理
 * コアごとにまとめる。コア k は、k が物理コアの数より小さければ k 番目の物理コアの最初のスレッドへ（SMT の兄弟を使わない）、
 * それ以上なら兄弟スレッドへ順に回す。NUMA ノードは /sys/devices/system/cpu/cpuN/nodeM、固定は mbind（システムコールを
 * 直接。libnuma は使わない）。どれも助言なので、失敗しても止まらない（コンテナで拒まれる・NUMA の無いカーネル）。
 * 環境変数 FASCON_HPC_NO_PIN で、ピン留めと固定を止められる。macOS・Windows: Windows はピン留めだけ、ほかは何もしない
 * Linux: the usable logical CPUs (sched_getaffinity: honours taskset and cgroups) are grouped into physical cores by the
 * /sys topology (package, core_id). Core k goes to the first thread of the k-th physical core while k is below the
 * physical core count (no SMT sibling is used), then round the sibling threads. The NUMA node comes from
 * /sys/devices/system/cpu/cpuN/nodeM and binding is mbind (the raw system call; no libnuma). All of it is advisory and
 * never stops the program (containers may refuse it, kernels may lack NUMA). FASCON_HPC_NO_PIN turns pinning and binding
 * off. macOS / Windows: Windows pins only, the others do nothing */
#if defined(FASCON2_HPC)
#if defined(__linux__)
#include <sched.h>
#include <dirent.h>
#include <sys/syscall.h>
#endif
#if defined(_WIN32)
#include <windows.h>
#endif
#define HOST_HPC_MAX 1024
static int host_hpc_ready;
#if !defined(FASCON2_SMP)
static int host_hpc_ncpu; /* 使ってよい論理 CPU / usable logical CPUs */
#endif
static int host_hpc_cpu[HOST_HPC_MAX];      /* コア k に使う論理 CPU の並び / logical CPUs in the order cores take them */
static int host_hpc_node[HOST_HPC_MAX];     /* 並びと同じ順の NUMA ノード / NUMA nodes in the same order */
static uint32_t host_hpc_phys, host_hpc_smt, host_hpc_nodes;

#if defined(__linux__)
static long host_hpc_read_long(const char *path) {
    FILE *f = fopen(path, "r");
    long v = -1;
    if (f != NULL) {
        if (fscanf(f, "%ld", &v) != 1) v = -1;
        fclose(f);
    }
    return v;
}
static int host_hpc_node_of(int cpu) {
    char path[96];
    snprintf(path, sizeof path, "/sys/devices/system/cpu/cpu%d", cpu);
    DIR *d = opendir(path);
    int node = 0;
    if (d != NULL) {
        struct dirent *e;
        while ((e = readdir(d)) != NULL) {
            if (strncmp(e->d_name, "node", 4) == 0 && e->d_name[4] >= '0' && e->d_name[4] <= '9') {
                node = atoi(e->d_name + 4);
                break;
            }
        }
        closedir(d);
    }
    return node;
}
#endif

static void host_hpc_scan(void) {
    if (host_hpc_ready) return;
    host_hpc_ready = 1;
    host_hpc_ncpu = 0;
#if defined(__linux__)
    cpu_set_t set;
    CPU_ZERO(&set);
    int cpus[HOST_HPC_MAX];
    long key[HOST_HPC_MAX];
    int n = 0;
    if (sched_getaffinity(0, sizeof set, &set) == 0) {
        for (int c = 0; c < CPU_SETSIZE && n < HOST_HPC_MAX; c++) {
            if (!CPU_ISSET(c, &set)) continue;
            char path[128];
            snprintf(path, sizeof path, "/sys/devices/system/cpu/cpu%d/topology/physical_package_id", c);
            const long pkg = host_hpc_read_long(path);
            snprintf(path, sizeof path, "/sys/devices/system/cpu/cpu%d/topology/core_id", c);
            const long core = host_hpc_read_long(path);
            cpus[n] = c;
            key[n] = (pkg < 0 || core < 0) ? -1 - (long)c : (pkg << 20) | core;
            n++;
        }
    }
    /* 物理コアの順（最初に現れた順）と、その中の兄弟の順 / physical cores in order of first appearance, siblings within */
    long phys[HOST_HPC_MAX];
    int nphys = 0;
    for (int i = 0; i < n; i++) {
        int seen = 0;
        for (int j = 0; j < nphys; j++) seen |= phys[j] == key[i];
        if (!seen) phys[nphys++] = key[i];
    }
    uint32_t smt = 1u;
    for (int round = 0; host_hpc_ncpu < n; round++) {
        for (int p = 0; p < nphys; p++) {
            int k = 0;
            for (int i = 0; i < n; i++) {
                if (key[i] != phys[p]) continue;
                if (k++ == round) {
                    host_hpc_cpu[host_hpc_ncpu] = cpus[i];
                    host_hpc_node[host_hpc_ncpu] = host_hpc_node_of(cpus[i]);
                    host_hpc_ncpu++;
                }
            }
            if ((uint32_t)k > smt) smt = (uint32_t)k;
        }
        if (round > HOST_HPC_MAX) break;
    }
    host_hpc_phys = (uint32_t)(nphys > 0 ? nphys : 1);
    host_hpc_smt = smt;
    uint32_t nodes = 1u;
    for (int i = 0; i < host_hpc_ncpu; i++) {
        if ((uint32_t)host_hpc_node[i] + 1u > nodes) nodes = (uint32_t)host_hpc_node[i] + 1u;
    }
    host_hpc_nodes = nodes;
#elif defined(_WIN32)
    SYSTEM_INFO si;
    GetSystemInfo(&si);
    host_hpc_ncpu = (int)si.dwNumberOfProcessors < HOST_HPC_MAX ? (int)si.dwNumberOfProcessors : HOST_HPC_MAX;
    for (int i = 0; i < host_hpc_ncpu; i++) {
        host_hpc_cpu[i] = i;
        host_hpc_node[i] = 0;
    }
    host_hpc_phys = (uint32_t)host_hpc_ncpu;
    host_hpc_smt = 1u;
    host_hpc_nodes = 1u;
#endif
    if (host_hpc_ncpu == 0) {
        host_hpc_ncpu = 1;
        host_hpc_cpu[0] = 0;
        host_hpc_node[0] = 0;
        host_hpc_phys = host_hpc_smt = host_hpc_nodes = 1u;
    }
}

void fascon_plat_topology(FasconTopology *t) {
    host_hpc_scan();
    t->cpus = (uint32_t)host_hpc_ncpu;
    t->cores = host_hpc_phys;
    t->smt = host_hpc_smt;
    t->numa_nodes = host_hpc_nodes;
}

void fascon_plat_pin_core(uint32_t core) {
    host_hpc_scan();
    if (getenv("FASCON_HPC_NO_PIN") != NULL) return;
    const int cpu = host_hpc_cpu[core % (uint32_t)host_hpc_ncpu];
#if defined(__linux__)
    cpu_set_t set;
    CPU_ZERO(&set);
    CPU_SET(cpu, &set);
    (void)sched_setaffinity(0, sizeof set, &set);
#elif defined(_WIN32)
    if (cpu < 64) (void)SetThreadAffinityMask(GetCurrentThread(), (DWORD_PTR)1 << cpu);
#else
    (void)cpu;
#endif
}

uint32_t fascon_plat_numa_node(uint32_t core) {
    host_hpc_scan();
    return (uint32_t)host_hpc_node[core % (uint32_t)host_hpc_ncpu];
}

int fascon_plat_numa_bind(void *base, size_t bytes, uint32_t node) {
#if defined(__linux__) && defined(SYS_mbind)
    if (getenv("FASCON_HPC_NO_PIN") != NULL || bytes == 0u || node >= 1024u) return 0;
    const uintptr_t b = (uintptr_t)base & ~(uintptr_t)4095u;
    const uintptr_t e = ((uintptr_t)base + bytes + 4095u) & ~(uintptr_t)4095u;
    unsigned long mask[1024 / (8 * sizeof(unsigned long))];
    memset(mask, 0, sizeof mask);
    mask[node / (8u * sizeof(unsigned long))] = 1ul << (node % (8u * sizeof(unsigned long)));
    /* MPOL_BIND = 2、MPOL_MF_MOVE = 2（このプロセスだけが使うページを移す） / MPOL_BIND = 2, MPOL_MF_MOVE = 2 (move pages
     * used by this process only). maxnode はビット数 + 1（カーネルは 1 引いて使う） / maxnode is bits + 1 (the kernel uses
     * one less) */
    return syscall(SYS_mbind, (void *)b, (unsigned long)(e - b), 2, mask, (unsigned long)(sizeof mask * 8u + 1u), 2u) == 0 ? 0 : -1;
#else
    (void)base;
    (void)bytes;
    (void)node;
    return 0;
#endif
}
#endif

/* ───── GPU の真似（gpu_arena） / GPU emulation (gpu_arena) ─────
 * fascon_plat_gpu_dispatch は仕事を FIFO に積み、1 本のワーカースレッドが積んだ順に、FASCON_GPU_KERNEL(番号) で登録された
 * C の関数をスロットの要素に対して走らせる。引換券（fence）は 1 から増える番号で、FIFO なので「番号 ≤ 終えた数」が完了。
 * 終えた数は release で書き、poll は acquire で読む（カーネルが書いた要素は、回収した CPU から見える）。終了時（exit・
 * panic）は積んだ仕事を走らせ終えてから終わる（装置が書いている最中の表をプロセスが捨てない）
 * fascon_plat_gpu_dispatch queues work in a FIFO; one worker thread runs, in queue order, the C functions registered with
 * FASCON_GPU_KERNEL(id) on the slots' elements. A fence is a number counting from 1 and, the queue being FIFO, it is
 * complete when it is <= the number of finished jobs. That count is stored with release and poll loads it with acquire
 * (what a kernel wrote is visible to the CPU that reclaims the slot). At exit (exit or panic) the queued work is finished
 * first (the process never drops a table the device is still writing) */
#if defined(FASCON2_GPU) && !defined(FASCON2_GPU_OFF)
#if defined(_WIN32)
#include <windows.h>
static SRWLOCK host_gpu_lock = SRWLOCK_INIT;
static CONDITION_VARIABLE host_gpu_work = CONDITION_VARIABLE_INIT, host_gpu_progress = CONDITION_VARIABLE_INIT;
#define HOST_GPU_LOCK() AcquireSRWLockExclusive(&host_gpu_lock)
#define HOST_GPU_UNLOCK() ReleaseSRWLockExclusive(&host_gpu_lock)
#define HOST_GPU_WAIT(cv) SleepConditionVariableSRW(&(cv), &host_gpu_lock, INFINITE, 0)
#define HOST_GPU_BROADCAST(cv) WakeAllConditionVariable(&(cv))
#else
#include <pthread.h>
static pthread_mutex_t host_gpu_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t host_gpu_work = PTHREAD_COND_INITIALIZER, host_gpu_progress = PTHREAD_COND_INITIALIZER;
#define HOST_GPU_LOCK() pthread_mutex_lock(&host_gpu_lock)
#define HOST_GPU_UNLOCK() pthread_mutex_unlock(&host_gpu_lock)
#define HOST_GPU_WAIT(cv) pthread_cond_wait(&(cv), &host_gpu_lock)
#define HOST_GPU_BROADCAST(cv) pthread_cond_broadcast(&(cv))
#endif
#define HOST_GPU_QUEUE 1024u
typedef struct {
    uint32_t arena, slot, kernel;
    uint64_t grid, block;
} host_gpu_job;
static host_gpu_job host_gpu_q[HOST_GPU_QUEUE];
static uint64_t host_gpu_issued; /* 積んだ数 = 最後の引換券 / jobs queued = the last fence */
static uint64_t host_gpu_done;   /* 終えた数 / jobs finished */
static int host_gpu_started;

static void host_gpu_run(void) {
    for (;;) {
        HOST_GPU_LOCK();
        while (host_gpu_issued == __atomic_load_n(&host_gpu_done, __ATOMIC_RELAXED)) HOST_GPU_WAIT(host_gpu_work);
        const host_gpu_job j = host_gpu_q[host_gpu_done % HOST_GPU_QUEUE];
        HOST_GPU_UNLOCK();
        const fascon_gpu_kernel_fn fn = fascon_gpu_kernel_lookup(j.kernel);
        const FasconGpuArena *a = &fascon2_gpu_arenas[j.arena];
        if (fn != NULL) fn((uint8_t *)a->base + (size_t)j.slot * a->stride, j.slot, j.grid, j.block);
        HOST_GPU_LOCK();
        __atomic_store_n(&host_gpu_done, __atomic_load_n(&host_gpu_done, __ATOMIC_RELAXED) + 1u, __ATOMIC_RELEASE);
        HOST_GPU_BROADCAST(host_gpu_progress);
        HOST_GPU_UNLOCK();
    }
}
#if defined(_WIN32)
static DWORD WINAPI host_gpu_thread(LPVOID p) {
    (void)p;
    host_gpu_run();
    return 0;
}
#else
static void *host_gpu_thread(void *p) {
    (void)p;
    host_gpu_run();
    return NULL;
}
#endif

/* 積んだ仕事を終えるまで待つ（終了の前） / wait for the queued work to finish (before exiting) */
static void host_gpu_drain(void) {
    HOST_GPU_LOCK();
    while (__atomic_load_n(&host_gpu_done, __ATOMIC_RELAXED) < host_gpu_issued) HOST_GPU_WAIT(host_gpu_progress);
    HOST_GPU_UNLOCK();
}

/* 呼ぶときは錠を持っている / called with the lock held */
static int host_gpu_start(void) {
    if (host_gpu_started) return 0;
#if defined(_WIN32)
    if (CreateThread(NULL, 0, host_gpu_thread, NULL, 0, NULL) == NULL) return -1;
#else
    pthread_t t;
    if (pthread_create(&t, NULL, host_gpu_thread, NULL) != 0) return -1;
    pthread_detach(t);
#endif
    host_gpu_started = 1;
    atexit(host_gpu_drain);
    return 0;
}

int fascon_plat_gpu_register(void *base, size_t bytes, uint32_t arena_id) {
    if (arena_id >= fascon2_gpu_arena_count || base != fascon2_gpu_arenas[arena_id].base || bytes != fascon2_gpu_arenas[arena_id].bytes) return -1;
    HOST_GPU_LOCK();
    const int r = host_gpu_start();
    HOST_GPU_UNLOCK();
    return r;
}

int fascon_plat_gpu_dispatch(uint32_t arena_id, uint32_t slot_idx, uint32_t kernel_id, uint64_t grid, uint64_t block, uint64_t *out_fence) {
    if (arena_id >= fascon2_gpu_arena_count || (size_t)slot_idx >= fascon2_gpu_arenas[arena_id].bytes / fascon2_gpu_arenas[arena_id].stride) return -1;
    if (fascon_gpu_kernel_lookup(kernel_id) == NULL) {
        fprintf(stderr, "[host] gpu: no kernel registered with id %u (FASCON_GPU_KERNEL(%u) in <name>.gpu.c)\n", (unsigned)kernel_id, (unsigned)kernel_id);
        return -1;
    }
    HOST_GPU_LOCK();
    if (host_gpu_start() != 0) {
        HOST_GPU_UNLOCK();
        return -1;
    }
    /* 列が満杯なら空くまで待つ / wait for room when the queue is full */
    while (host_gpu_issued - __atomic_load_n(&host_gpu_done, __ATOMIC_RELAXED) >= HOST_GPU_QUEUE) HOST_GPU_WAIT(host_gpu_progress);
    host_gpu_job *j = &host_gpu_q[host_gpu_issued % HOST_GPU_QUEUE];
    j->arena = arena_id;
    j->slot = slot_idx;
    j->kernel = kernel_id;
    j->grid = grid;
    j->block = block;
    host_gpu_issued++;
    *out_fence = host_gpu_issued;
    HOST_GPU_BROADCAST(host_gpu_work);
    HOST_GPU_UNLOCK();
    return 0;
}

int fascon_plat_gpu_poll(uint64_t fence) { return __atomic_load_n(&host_gpu_done, __ATOMIC_ACQUIRE) >= fence; }

void fascon_plat_gpu_wait(uint64_t fence) {
    if (fascon_plat_gpu_poll(fence)) return;
    HOST_GPU_LOCK();
    while (__atomic_load_n(&host_gpu_done, __ATOMIC_ACQUIRE) < fence) HOST_GPU_WAIT(host_gpu_progress);
    HOST_GPU_UNLOCK();
}
#endif

/* ───── QPU の真似（qpu_arena）: 状態ベクトルのシミュレータと、外部の計算エンジンの読み込み / QPU emulation (qpu_arena):
 *       a state-vector simulator, and loading an external engine ─────
 * - 量子ビットは最大 16 本（HOST_QPU_QUBITS）。状態は 2^16 = 65,536 個の複素数（実部と虚部の double の配列、合わせて 1 MiB）で、
 *   最初の alloc のときに確保する（qpu_arena を宣言しても使わなければメモリを取らない）。どの qpu_arena の量子ビットも 1 つの
 *   レジスタに並ぶ（別の表の量子ビットどうしはゲートでつながらないので、積の状態のまま）
 * - 速さ: 割り当て中の量子ビットのいちばん大きい番号 + 1 = nq とし、振幅は [0, 2^nq) だけを持つ（それより上の量子ビットは
 *   |0> で、振幅は 0）。2 本なら 4 個、10 本なら 1,024 個だけを回す。割り当ては小さい番号から（count 本の連続した空きを
 *   探す）、返した上の番号から nq は縮む
 * - コマンドの列（fascon_plat_qpu_flush_batch）は順に実行する: GATE1・GATE2 はゲート、MEASURE は out_meas[k] へ 0 / 1、
 *   RESET は |0> へ戻して返す。reset_range は範囲をまとめて返す
 * - 乱数: splitmix64。環境変数 FASCON_QPU_SEED（10 進か 0x の 16 進）で固定でき、同じ種なら同じ結果（sin / cos / sqrt も
 *   C ライブラリを使わずここで計算するので、OS・CPU が違っても同じビット）。無ければ OS の乱数（/dev/urandom）と時刻から
 * - 測定は確率 |振幅|^2 で 0 / 1 を選び、合わない振幅を 0 にして正規化し直す。リセット（返却）は測ってから |1> なら X で
 *   |0> へ戻す（もつれた相手はそのとき崩れる。物理のリセットと同じ）
 * - 環境変数 FASCON_QPU_LIB: 共有ライブラリ（Linux / macOS は dlopen、Windows は LoadLibrary）を読み込み、
 *   fascon_plat_qpu_alloc / flush_batch / reset_range（必須）と dispatch / poll / wait（3 つそろえば）をそこへ任せる。17 本
 *   以上の大きなシミュレータ・GPU・クラウドの装置のためで、Fascon の側（外部クレート・生成 C）には何も足さない。読めない・
 *   関数が足りないときは理由を出して止まる（黙って組み込みのシミュレータへ戻ると、量子ビットの数などが食い違うため）
 * - 回路のバッチ実行（dispatch）: 仕事を FIFO に積み、1 本のワーカースレッドが別のレジスタで、ショットごとに |0..0> から
 *   FASCON_QPU_CIRCUIT(番号) の関数を呼ぶ。引換券は 1 から増える番号で、終えた数を release で書き、poll は acquire で読む
 *   （回路が書いた結果は、reclaim が true を返したあとの CPU から見える）。終了時は積んだ仕事を走らせ終えてから終わる
 * - at most 16 qubits (HOST_QPU_QUBITS); the state is 2^16 = 65,536 complex amplitudes (arrays of doubles for the real
 *   and imaginary parts, 1 MiB together), allocated at the first alloc (a qpu_arena that is declared but never used takes
 *   no memory). The qubits of every qpu_arena share one register (qubits of different tables are never joined by a
 *   gate, so they stay in a product state)
 * - speed: nq = the largest assigned qubit number + 1, and only the amplitudes in [0, 2^nq) are kept (the qubits above are
 *   |0> and their amplitudes are 0): 4 amplitudes for 2 qubits, 1,024 for 10. Qubits are assigned from the lowest number
 *   (count contiguous free ones), and nq shrinks as the top ones are returned
 * - the command queue (fascon_plat_qpu_flush_batch) runs in order: GATE1 / GATE2 are gates, MEASURE stores 0 / 1 in
 *   out_meas[k], RESET returns the qubit to |0> and gives it back; reset_range gives back a whole range
 * - randomness: splitmix64. It can be fixed with the environment variable FASCON_QPU_SEED (decimal or 0x hex): the same
 *   seed gives the same results (sin / cos / sqrt are computed here, without the C library, so the bits agree across
 *   operating systems and CPUs). Without it the seed comes from the OS (/dev/urandom) and the clock
 * - measurement picks 0 / 1 with probability |amplitude|^2, zeroes the amplitudes that disagree and renormalizes; a reset
 *   (returning a qubit) measures it and applies X when it was |1> (an entangled partner collapses then, as with a physical
 *   reset)
 * - the environment variable FASCON_QPU_LIB: a shared library (dlopen on Linux / macOS, LoadLibrary on Windows) is loaded
 *   and fascon_plat_qpu_alloc / flush_batch / reset_range (required) and dispatch / poll / wait (when all three are there)
 *   go to it: for larger simulators of 17 qubits or more, GPUs and cloud devices, with nothing added on the Fascon side
 *   (no external crate, no change in the generated C). When it cannot be loaded or lacks functions, the run stops with
 *   the reason (falling back to the built-in simulator silently would change the number of qubits and more)
 * - batch circuit runs (dispatch): jobs are queued in a FIFO; one worker thread runs, on a register of its own and from
 *   |0..0> on every shot, the function registered with FASCON_QPU_CIRCUIT(id). A fence is a number counting from 1; the
 *   count of finished jobs is stored with release and poll loads it with acquire (what a circuit wrote is visible to the
 *   CPU once reclaim gives true). At exit the queued work is finished first */
#if defined(FASCON2_QPU) && !defined(FASCON2_QPU_OFF)
#include <time.h>
#if defined(_WIN32)
#include <windows.h>
#else
#include <dlfcn.h>
#include <pthread.h>
#endif
#define HOST_QPU_QUBITS 16u
#define HOST_QPU_DIM (1u << HOST_QPU_QUBITS)
typedef struct {
    double *re, *im;                   /* 2^16 個ずつ（使う前に host_qpu_open） / 2^16 each (host_qpu_open before use) */
    uint32_t nq;                       /* 振幅を持つ量子ビットの数 / qubits whose amplitudes are kept */
    uint32_t owner[HOST_QPU_QUBITS];   /* 持ち主の qpu_id + 1（0 = 空き） / qpu_id + 1 of the holder (0 = free) */
    uint64_t rng;                      /* splitmix64 の状態 / the splitmix64 state */
} host_qpu_reg;
static host_qpu_reg host_qpu_main; /* 対話の量子ビット（alloc・コマンドの列） / interactive qubits (alloc, the command queue) */
static host_qpu_reg host_qpu_job;  /* 回路のバッチ実行（ワーカースレッドだけが触る） / batch circuit runs (worker thread only) */
static int host_qpu_ready;
static uint64_t host_qpu_seed;

/* 錠: sim は対話のレジスタ（どの qpu_arena も 1 つのレジスタを共有し、別々のコアから同時に来ることがある）、lock は回路の
 * 仕事の列 / locks: sim guards the interactive register (every qpu_arena shares it, and calls may come from different cores
 * at once), lock guards the queue of circuit jobs */
#if defined(_WIN32)
static SRWLOCK host_qpu_lock = SRWLOCK_INIT, host_qpu_sim = SRWLOCK_INIT;
static CONDITION_VARIABLE host_qpu_work = CONDITION_VARIABLE_INIT, host_qpu_progress = CONDITION_VARIABLE_INIT;
#define HOST_QPU_LOCK() AcquireSRWLockExclusive(&host_qpu_lock)
#define HOST_QPU_UNLOCK() ReleaseSRWLockExclusive(&host_qpu_lock)
#define HOST_QPU_SIM_LOCK() AcquireSRWLockExclusive(&host_qpu_sim)
#define HOST_QPU_SIM_UNLOCK() ReleaseSRWLockExclusive(&host_qpu_sim)
#define HOST_QPU_WAIT(cv) SleepConditionVariableSRW(&(cv), &host_qpu_lock, INFINITE, 0)
#define HOST_QPU_BROADCAST(cv) WakeAllConditionVariable(&(cv))
#else
static pthread_mutex_t host_qpu_lock = PTHREAD_MUTEX_INITIALIZER, host_qpu_sim = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t host_qpu_work = PTHREAD_COND_INITIALIZER, host_qpu_progress = PTHREAD_COND_INITIALIZER;
#define HOST_QPU_LOCK() pthread_mutex_lock(&host_qpu_lock)
#define HOST_QPU_UNLOCK() pthread_mutex_unlock(&host_qpu_lock)
#define HOST_QPU_SIM_LOCK() pthread_mutex_lock(&host_qpu_sim)
#define HOST_QPU_SIM_UNLOCK() pthread_mutex_unlock(&host_qpu_sim)
#define HOST_QPU_WAIT(cv) pthread_cond_wait(&(cv), &host_qpu_lock)
#define HOST_QPU_BROADCAST(cv) pthread_cond_broadcast(&(cv))
#endif

/* FASCON_QPU_LIB で読み込んだ計算エンジン（on = 0 なら組み込みのシミュレータ） / the engine loaded with FASCON_QPU_LIB (on = 0:
 * the built-in simulator) */
typedef uint32_t (*host_qpu_alloc_fn)(uint32_t, uint32_t);
typedef void (*host_qpu_flush_fn)(uint32_t, const f20_qpu_cmd_t *, uint32_t, uint8_t *);
typedef void (*host_qpu_reset_fn)(uint32_t, uint32_t, uint32_t);
typedef int (*host_qpu_dispatch_fn)(uint32_t, uint32_t, uint32_t, uint64_t *);
typedef int (*host_qpu_poll_fn)(uint64_t);
typedef void (*host_qpu_wait_fn)(uint64_t);
static struct {
    int on;
    host_qpu_alloc_fn alloc;
    host_qpu_flush_fn flush_batch;
    host_qpu_reset_fn reset_range;
    host_qpu_dispatch_fn dispatch; /* NULL なら回路は組み込みのワーカーで / NULL: circuits stay on the built-in worker */
    host_qpu_poll_fn poll;
    host_qpu_wait_fn wait;
} host_qpu_be;

static uint64_t host_qpu_next(uint64_t *s) {
    uint64_t z = (*s += 0x9E3779B97F4A7C15ull);
    z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9ull;
    z = (z ^ (z >> 27)) * 0x94D049BB133111EBull;
    return z ^ (z >> 31);
}
/* [0, 1) の一様乱数（53 ビット） / a uniform number in [0, 1) (53 bits) */
static double host_qpu_uniform(host_qpu_reg *r) { return (double)(host_qpu_next(&r->rng) >> 11) * (1.0 / 9007199254740992.0); }

/* C ライブラリを使わない sqrt（ニュートン法。正規化の 1 / sqrt(p) にだけ使う） / sqrt without the C library (the Newton method;
 * used only for the 1 / sqrt(p) of renormalization) */
static double host_qpu_sqrt(double x) {
    if (!(x > 0.0)) return 0.0;
    double y = x, scale = 1.0;
    while (y > 4.0) {
        y *= 0.25;
        scale *= 2.0;
    }
    while (y < 0.25) {
        y *= 4.0;
        scale *= 0.5;
    }
    double g = 0.5 * (y + 1.0);
    for (int k = 0; k < 8; k++) g = 0.5 * (g + y / g);
    return g * scale;
}
/* C ライブラリを使わない sin / cos（2π と π/2 で縮めてから [-π/4, π/4] のテイラー級数） / sin / cos without the C library
 * (reduced by 2π and π/2, then a Taylor series on [-π/4, π/4]) */
static void host_qpu_sincos(double x, double *s, double *c) {
    const double two_pi = 6.283185307179586476925, half_pi = 1.570796326794896619231;
    if (!(x == x) || x > 1e15 || x < -1e15) {
        *s = 0.0;
        *c = 1.0;
        return;
    }
    double k = x / two_pi;
    k = (double)(int64_t)(k + (k >= 0.0 ? 0.5 : -0.5));
    double y = x - k * two_pi;
    double q = y / half_pi;
    int64_t n = (int64_t)(q + (q >= 0.0 ? 0.5 : -0.5));
    double t = y - (double)n * half_pi, t2 = t * t;
    double ss = t, cc = 1.0, term = t;
    for (int i = 1; i <= 11; i++) {
        term *= -t2 / (double)((2 * i) * (2 * i + 1));
        ss += term;
    }
    term = 1.0;
    for (int i = 1; i <= 11; i++) {
        term *= -t2 / (double)((2 * i - 1) * (2 * i));
        cc += term;
    }
    switch ((int)(((n % 4) + 4) % 4)) {
    case 0: *s = ss; *c = cc; break;
    case 1: *s = cc; *c = -ss; break;
    case 2: *s = -ss; *c = -cc; break;
    default: *s = -cc; *c = ss; break;
    }
}

static uint64_t host_qpu_entropy(void) {
    uint64_t s = 0u;
#if !defined(_WIN32)
    FILE *f = fopen("/dev/urandom", "rb");
    if (f != NULL) {
        if (fread(&s, sizeof s, 1, f) != 1) s = 0u;
        fclose(f);
    }
#else
    LARGE_INTEGER pc;
    QueryPerformanceCounter(&pc);
    s = (uint64_t)pc.QuadPart ^ ((uint64_t)GetCurrentProcessId() << 32) ^ (uint64_t)GetTickCount64();
#endif
    s ^= (uint64_t)time(NULL) * 0x9E3779B97F4A7C15ull ^ (uint64_t)(uintptr_t)&s ^ (uint64_t)clock();
    return s;
}

/* レジスタの振幅の配列を確保して |0..0> に（まだなら） / allocate the amplitude arrays of a register and set |0..0> (once) */
static void host_qpu_open(host_qpu_reg *r) {
    if (r->re == NULL) {
        r->re = (double *)calloc(HOST_QPU_DIM, sizeof(double));
        r->im = (double *)calloc(HOST_QPU_DIM, sizeof(double));
        if (r->re == NULL || r->im == NULL) fascon_plat_kernel_panic(FASCON_PANIC_QPU, "qpu: out of memory for the state vector (1 MiB)");
    }
    r->re[0] = 1.0;
    r->im[0] = 0.0;
    r->nq = 0u;
}

static void host_qpu_clear(host_qpu_reg *r) {
    r->re[0] = 1.0;
    r->im[0] = 0.0;
    r->nq = 0u;
}

/* 共有ライブラリの関数を 1 つ引く（無ければ NULL） / look up one function of the shared library (NULL when missing) */
#if defined(_WIN32)
typedef HMODULE host_qpu_lib;
static void (*host_qpu_sym(host_qpu_lib h, const char *name))(void) { return (void (*)(void))GetProcAddress(h, name); }
#else
typedef void *host_qpu_lib;
static void (*host_qpu_sym(host_qpu_lib h, const char *name))(void) {
    void *p = dlsym(h, name);
    void (*f)(void) = NULL;
    memcpy(&f, &p, sizeof f < sizeof p ? sizeof f : sizeof p);
    return f;
}
#endif

/* FASCON_QPU_LIB の読み込み（host_qpu_init から 1 回） / loading FASCON_QPU_LIB (once, from host_qpu_init) */
static void host_qpu_backend_load(void) {
    const char *path = getenv("FASCON_QPU_LIB");
    if (path == NULL || *path == 0) return;
#if defined(_WIN32)
    host_qpu_lib h = LoadLibraryA(path);
    if (h == NULL) {
        fprintf(stderr, "[host] qpu: cannot load FASCON_QPU_LIB=%s (Windows error %lu)\n", path, (unsigned long)GetLastError());
        fascon_plat_kernel_panic(FASCON_PANIC_QPU, "qpu: the library of FASCON_QPU_LIB could not be loaded");
    }
#else
    host_qpu_lib h = dlopen(path, RTLD_NOW | RTLD_LOCAL);
    if (h == NULL) {
        const char *why = dlerror();
        fprintf(stderr, "[host] qpu: cannot load FASCON_QPU_LIB=%s: %s\n", path, why != NULL ? why : "unknown error");
        fascon_plat_kernel_panic(FASCON_PANIC_QPU, "qpu: the library of FASCON_QPU_LIB could not be loaded");
    }
#endif
    host_qpu_be.alloc = (host_qpu_alloc_fn)host_qpu_sym(h, "fascon_plat_qpu_alloc");
    host_qpu_be.flush_batch = (host_qpu_flush_fn)host_qpu_sym(h, "fascon_plat_qpu_flush_batch");
    host_qpu_be.reset_range = (host_qpu_reset_fn)host_qpu_sym(h, "fascon_plat_qpu_reset_range");
    host_qpu_be.dispatch = (host_qpu_dispatch_fn)host_qpu_sym(h, "fascon_plat_qpu_dispatch");
    host_qpu_be.poll = (host_qpu_poll_fn)host_qpu_sym(h, "fascon_plat_qpu_poll");
    host_qpu_be.wait = (host_qpu_wait_fn)host_qpu_sym(h, "fascon_plat_qpu_wait");
    const int circuits = host_qpu_be.dispatch != NULL && host_qpu_be.poll != NULL && host_qpu_be.wait != NULL;
    const int some = host_qpu_be.dispatch != NULL || host_qpu_be.poll != NULL || host_qpu_be.wait != NULL;
    if (host_qpu_be.alloc == NULL || host_qpu_be.flush_batch == NULL || host_qpu_be.reset_range == NULL || (some && !circuits)) {
        fprintf(stderr, "[host] qpu: FASCON_QPU_LIB=%s must export fascon_plat_qpu_alloc, fascon_plat_qpu_flush_batch and fascon_plat_qpu_reset_range (and either all or none of fascon_plat_qpu_dispatch, _poll and _wait)\n", path);
        fascon_plat_kernel_panic(FASCON_PANIC_QPU, "qpu: the library of FASCON_QPU_LIB lacks functions");
    }
    if (!circuits) host_qpu_be.dispatch = NULL;
    host_qpu_be.on = 1;
    fprintf(stderr, "[host] qpu: FASCON_QPU_LIB=%s (qubits, gates and measurements%s go to this library)\n", path, circuits ? " and batch circuit runs" : "");
}

/* 呼ぶ前に 1 回: 種を決め、FASCON_QPU_LIB を読み、対話のレジスタを用意する（sim の錠を持って呼ぶ） / once before use: pick
 * the seed, load FASCON_QPU_LIB and prepare the interactive register (called with the sim lock held) */
static void host_qpu_init(void) {
    if (host_qpu_ready) return;
    const char *e = getenv("FASCON_QPU_SEED");
    if (e != NULL && *e != 0) {
        host_qpu_seed = (uint64_t)strtoull(e, NULL, 0);
    } else {
        host_qpu_seed = host_qpu_entropy();
    }
    host_qpu_main.rng = host_qpu_seed;
    host_qpu_job.rng = host_qpu_seed ^ 0xD1B54A32D192ED03ull;
    host_qpu_backend_load();
    if (!host_qpu_be.on) host_qpu_open(&host_qpu_main);
    host_qpu_ready = 1;
}

/* 量子ビット q を振幅の範囲に入れる（新しく入る上の半分は 0） / bring qubit q into the kept range (the new upper halves are 0) */
static void host_qpu_touch(host_qpu_reg *r, uint32_t q) {
    while (r->nq <= q) {
        const uint32_t d = 1u << r->nq;
        memset(&r->re[d], 0, d * sizeof(double));
        memset(&r->im[d], 0, d * sizeof(double));
        r->nq++;
    }
}

/* 2 × 2 のユニタリを量子ビット q に掛ける（ctrl の量子ビットがすべて 1 の振幅だけ） / apply a 2 x 2 unitary to qubit q (only to
 * the amplitudes whose ctrl qubits are all 1) */
static void host_qpu_apply(host_qpu_reg *r, uint32_t q, uint32_t ctrl, const double m[8]) {
    const uint32_t dim = 1u << r->nq, bit = 1u << q;
    for (uint32_t i = 0u; i < dim; i++) {
        if ((i & bit) != 0u || (i & ctrl) != ctrl) continue;
        const uint32_t j = i | bit;
        const double ar = r->re[i], ai = r->im[i], br = r->re[j], bi = r->im[j];
        r->re[i] = m[0] * ar - m[1] * ai + m[2] * br - m[3] * bi;
        r->im[i] = m[0] * ai + m[1] * ar + m[2] * bi + m[3] * br;
        r->re[j] = m[4] * ar - m[5] * ai + m[6] * br - m[7] * bi;
        r->im[j] = m[4] * ai + m[5] * ar + m[6] * bi + m[7] * br;
    }
}

/* ゲートの行列 {m00, m01, m10, m11}（各複素数は実部・虚部の順）。知らない番号は 0 / the gate matrix {m00, m01, m10, m11}
 * (each complex number as real, imaginary); 0 for an unknown number */
static int host_qpu_matrix(uint32_t op, double th, double m[8]) {
    const double h = 0.70710678118654752440;
    double s = 0.0, c = 1.0;
    for (int k = 0; k < 8; k++) m[k] = 0.0;
    switch (op) {
    case FASCON_QPU_H: m[0] = h; m[2] = h; m[4] = h; m[6] = -h; return 1;
    case FASCON_QPU_X: case FASCON_QPU_CX: m[2] = 1.0; m[4] = 1.0; return 1;
    case FASCON_QPU_Y: case FASCON_QPU_CY: m[3] = -1.0; m[5] = 1.0; return 1;
    case FASCON_QPU_Z: case FASCON_QPU_CZ: m[0] = 1.0; m[6] = -1.0; return 1;
    case FASCON_QPU_S: m[0] = 1.0; m[7] = 1.0; return 1;
    case FASCON_QPU_SDG: m[0] = 1.0; m[7] = -1.0; return 1;
    case FASCON_QPU_T: m[0] = 1.0; m[6] = h; m[7] = h; return 1;
    case FASCON_QPU_TDG: m[0] = 1.0; m[6] = h; m[7] = -h; return 1;
    case FASCON_QPU_RX:
        host_qpu_sincos(th * 0.5, &s, &c);
        m[0] = c; m[3] = -s; m[5] = -s; m[6] = c;
        return 1;
    case FASCON_QPU_RY:
        host_qpu_sincos(th * 0.5, &s, &c);
        m[0] = c; m[2] = -s; m[4] = s; m[6] = c;
        return 1;
    case FASCON_QPU_RZ: case FASCON_QPU_CRZ:
        host_qpu_sincos(th * 0.5, &s, &c);
        m[0] = c; m[1] = -s; m[6] = c; m[7] = s;
        return 1;
    case FASCON_QPU_P: case FASCON_QPU_CP:
        host_qpu_sincos(th, &s, &c);
        m[0] = 1.0; m[6] = c; m[7] = s;
        return 1;
    default: return 0;
    }
}

static void host_qpu_gate1(host_qpu_reg *r, uint32_t op, uint32_t q, double th) {
    double m[8];
    if (op >= FASCON_QPU_CX || !host_qpu_matrix(op, th, m)) fascon_plat_kernel_panic(FASCON_PANIC_QPU, "qpu: unknown one-qubit gate");
    host_qpu_touch(r, q);
    host_qpu_apply(r, q, 0u, m);
}

static void host_qpu_gate2(host_qpu_reg *r, uint32_t op, uint32_t q0, uint32_t q1, double th) {
    double m[8];
    host_qpu_touch(r, q0 > q1 ? q0 : q1);
    if (op == FASCON_QPU_SWAP) {
        const uint32_t dim = 1u << r->nq, a = 1u << q0, b = 1u << q1;
        for (uint32_t i = 0u; i < dim; i++) {
            if ((i & a) == 0u || (i & b) != 0u) continue;
            const uint32_t j = (i & ~a) | b;
            const double tr = r->re[i], ti = r->im[i];
            r->re[i] = r->re[j];
            r->im[i] = r->im[j];
            r->re[j] = tr;
            r->im[j] = ti;
        }
        return;
    }
    if (op < FASCON_QPU_CX || !host_qpu_matrix(op, th, m)) fascon_plat_kernel_panic(FASCON_PANIC_QPU, "qpu: unknown two-qubit gate");
    host_qpu_apply(r, q1, 1u << q0, m);
}

/* 計算基底で測る: 1 の確率 p1 で 0 / 1 を選び、合わない振幅を 0 にして正規化し直す / measure in the computational basis: pick 0 / 1
 * with p1 = P(1), zero the amplitudes that disagree and renormalize */
static uint8_t host_qpu_measure_reg(host_qpu_reg *r, uint32_t q) {
    host_qpu_touch(r, q);
    const uint32_t dim = 1u << r->nq, bit = 1u << q;
    double p0 = 0.0, p1 = 0.0;
    for (uint32_t i = 0u; i < dim; i++) {
        const double p = r->re[i] * r->re[i] + r->im[i] * r->im[i];
        if ((i & bit) != 0u) {
            p1 += p;
        } else {
            p0 += p;
        }
    }
    const double u = host_qpu_uniform(r) * (p0 + p1);
    const uint8_t out = (uint8_t)(u < p1 ? 1u : 0u);
    const double keep = out ? p1 : p0;
    const double k = keep > 0.0 ? 1.0 / host_qpu_sqrt(keep) : 0.0;
    for (uint32_t i = 0u; i < dim; i++) {
        if (((i & bit) != 0u) == (out != 0u)) {
            r->re[i] *= k;
            r->im[i] *= k;
        } else {
            r->re[i] = 0.0;
            r->im[i] = 0.0;
        }
    }
    return out;
}

/* 量子ビットを |0> へ戻す（測ってから、1 なら X） / return a qubit to |0> (measure it, then X when it was 1) */
static void host_qpu_zero(host_qpu_reg *r, uint32_t q) {
    if (host_qpu_measure_reg(r, q) != 0u) {
        double m[8];
        (void)host_qpu_matrix(FASCON_QPU_X, 0.0, m);
        host_qpu_apply(r, q, 0u, m);
    }
}

static void host_qpu_check(uint32_t qpu_id, uint32_t q) {
    if (q >= HOST_QPU_QUBITS || host_qpu_main.owner[q] != qpu_id + 1u) fascon_plat_kernel_panic(FASCON_PANIC_QPU, "qpu: a qubit number this QPU did not assign");
}

/* 返却: |0> へ戻して空きにする。上の空いた量子ビットは |0> なので、振幅の範囲を縮める / giving back: return to |0> and free
 * it; free qubits at the top are |0>, so the kept range shrinks */
static void host_qpu_release(uint32_t qpu_id, uint32_t q) {
    host_qpu_check(qpu_id, q);
    host_qpu_zero(&host_qpu_main, q);
    host_qpu_main.owner[q] = 0u;
    while (host_qpu_main.nq > 0u && host_qpu_main.owner[host_qpu_main.nq - 1u] == 0u) host_qpu_main.nq--;
}

uint32_t fascon_plat_qpu_alloc(uint32_t qpu_id, uint32_t count) {
    HOST_QPU_SIM_LOCK();
    host_qpu_init();
    uint32_t got = FASCON_QPU_NONE;
    if (host_qpu_be.on) {
        got = host_qpu_be.alloc(qpu_id, count);
    } else if (count >= 1u && count <= HOST_QPU_QUBITS) {
        /* 連続した count 本の空き（小さい番号から） / count contiguous free qubits (lowest numbers first) */
        for (uint32_t base = 0u; base + count <= HOST_QPU_QUBITS && got == FASCON_QPU_NONE; base++) {
            uint32_t k = 0u;
            while (k < count && host_qpu_main.owner[base + k] == 0u) k++;
            if (k == count) got = base;
        }
        if (got != FASCON_QPU_NONE) {
            for (uint32_t k = 0u; k < count; k++) host_qpu_main.owner[got + k] = qpu_id + 1u;
            host_qpu_touch(&host_qpu_main, got + count - 1u);
        }
    }
    HOST_QPU_SIM_UNLOCK();
    return got;
}

void fascon_plat_qpu_flush_batch(uint32_t qpu_id, const f20_qpu_cmd_t *cmds, uint32_t len, uint8_t *out_meas) {
    HOST_QPU_SIM_LOCK();
    host_qpu_init();
    if (host_qpu_be.on) {
        host_qpu_be.flush_batch(qpu_id, cmds, len, out_meas);
        HOST_QPU_SIM_UNLOCK();
        return;
    }
    for (uint32_t k = 0u; k < len; k++) {
        const uint32_t op = cmds[k].op, q0 = cmds[k].q0, q1 = cmds[k].q1;
        switch (FASCON_QPU_OP_KIND(op)) {
        case FASCON_QPU_OP_GATE1:
            host_qpu_check(qpu_id, q0);
            host_qpu_gate1(&host_qpu_main, FASCON_QPU_OP_GATE(op), q0, cmds[k].param);
            break;
        case FASCON_QPU_OP_GATE2:
            host_qpu_check(qpu_id, q0);
            host_qpu_check(qpu_id, q1);
            if (q0 == q1) fascon_plat_kernel_panic(FASCON_PANIC_QPU, "qpu: a two-qubit gate on a single qubit");
            host_qpu_gate2(&host_qpu_main, FASCON_QPU_OP_GATE(op), q0, q1, cmds[k].param);
            break;
        case FASCON_QPU_OP_MEASURE:
            host_qpu_check(qpu_id, q0);
            out_meas[k] = host_qpu_measure_reg(&host_qpu_main, q0);
            break;
        case FASCON_QPU_OP_RESET:
            host_qpu_release(qpu_id, q0);
            break;
        default:
            fascon_plat_kernel_panic(FASCON_PANIC_QPU, "qpu: an unknown command in the batch");
        }
    }
    HOST_QPU_SIM_UNLOCK();
}

void fascon_plat_qpu_reset_range(uint32_t qpu_id, uint32_t base_idx, uint32_t count) {
    HOST_QPU_SIM_LOCK();
    host_qpu_init();
    if (host_qpu_be.on) {
        host_qpu_be.reset_range(qpu_id, base_idx, count);
    } else {
        for (uint32_t k = 0u; k < count; k++) host_qpu_release(qpu_id, base_idx + k);
    }
    HOST_QPU_SIM_UNLOCK();
}

/* 回路の中のレジスタの操作（ワーカースレッドが呼ぶ） / register operations inside circuits (called by the worker thread) */
static host_qpu_reg *host_qpu_job_reg(FasconQpuJob *job, uint32_t q) {
    if (job == NULL || job->reg == NULL || q >= HOST_QPU_QUBITS) fascon_plat_kernel_panic(FASCON_PANIC_QPU, "qpu: a circuit used a qubit outside 0..15");
    return (host_qpu_reg *)job->reg;
}

void fascon_qpu_job_gate1(FasconQpuJob *job, uint32_t gate_op, uint32_t q, double param) { host_qpu_gate1(host_qpu_job_reg(job, q), gate_op, q, param); }

void fascon_qpu_job_gate2(FasconQpuJob *job, uint32_t gate_op, uint32_t q0, uint32_t q1, double param) {
    host_qpu_reg *r = host_qpu_job_reg(job, q0);
    (void)host_qpu_job_reg(job, q1);
    if (q0 == q1) fascon_plat_kernel_panic(FASCON_PANIC_QPU, "qpu: a two-qubit gate on a single qubit");
    host_qpu_gate2(r, gate_op, q0, q1, param);
}

uint8_t fascon_qpu_job_measure(FasconQpuJob *job, uint32_t q) { return host_qpu_measure_reg(host_qpu_job_reg(job, q), q); }

/* コマンドの配列をまとめて走らせる（回路の中の RESET は |0> へ戻すだけ: レジスタは仕事のもの） / run an array of commands at
 * once (inside a circuit RESET only returns the qubit to |0>: the register belongs to the job) */
void fascon_qpu_job_batch(FasconQpuJob *job, const f20_qpu_cmd_t *cmds, uint32_t len, uint8_t *out_meas) {
    for (uint32_t k = 0u; k < len; k++) {
        const uint32_t op = cmds[k].op, q0 = cmds[k].q0, q1 = cmds[k].q1;
        switch (FASCON_QPU_OP_KIND(op)) {
        case FASCON_QPU_OP_GATE1: fascon_qpu_job_gate1(job, FASCON_QPU_OP_GATE(op), q0, cmds[k].param); break;
        case FASCON_QPU_OP_GATE2: fascon_qpu_job_gate2(job, FASCON_QPU_OP_GATE(op), q0, q1, cmds[k].param); break;
        case FASCON_QPU_OP_MEASURE: out_meas[k] = fascon_qpu_job_measure(job, q0); break;
        case FASCON_QPU_OP_RESET: host_qpu_zero(host_qpu_job_reg(job, q0), q0); break;
        default: fascon_plat_kernel_panic(FASCON_PANIC_QPU, "qpu: an unknown command in a circuit");
        }
    }
}

#define HOST_QPU_QUEUE 256u
typedef struct {
    uint32_t qpu, circuit, shots;
} host_qpu_task;
static host_qpu_task host_qpu_q[HOST_QPU_QUEUE];
static uint64_t host_qpu_issued; /* 積んだ数 = 最後の引換券 / jobs queued = the last fence */
static uint64_t host_qpu_done;   /* 終えた数 / jobs finished */
static int host_qpu_started;

static void host_qpu_run(void) {
    for (;;) {
        HOST_QPU_LOCK();
        while (host_qpu_issued == __atomic_load_n(&host_qpu_done, __ATOMIC_RELAXED)) HOST_QPU_WAIT(host_qpu_work);
        const host_qpu_task t = host_qpu_q[host_qpu_done % HOST_QPU_QUEUE];
        HOST_QPU_UNLOCK();
        const fascon_qpu_circuit_fn fn = fascon_qpu_circuit_lookup(t.circuit);
        if (fn != NULL) {
            FasconQpuJob job = { t.qpu, t.circuit, t.shots, 0u, &host_qpu_job };
            for (job.shot = 0u; job.shot < t.shots; job.shot++) {
                host_qpu_clear(&host_qpu_job);
                fn(&job);
            }
        }
        HOST_QPU_LOCK();
        __atomic_store_n(&host_qpu_done, __atomic_load_n(&host_qpu_done, __ATOMIC_RELAXED) + 1u, __ATOMIC_RELEASE);
        HOST_QPU_BROADCAST(host_qpu_progress);
        HOST_QPU_UNLOCK();
    }
}
#if defined(_WIN32)
static DWORD WINAPI host_qpu_thread(LPVOID p) {
    (void)p;
    host_qpu_run();
    return 0;
}
#else
static void *host_qpu_thread(void *p) {
    (void)p;
    host_qpu_run();
    return NULL;
}
#endif

/* 積んだ仕事を終えるまで待つ（終了の前） / wait for the queued work to finish (before exiting) */
static void host_qpu_drain(void) {
    HOST_QPU_LOCK();
    while (__atomic_load_n(&host_qpu_done, __ATOMIC_RELAXED) < host_qpu_issued) HOST_QPU_WAIT(host_qpu_progress);
    HOST_QPU_UNLOCK();
}

/* 呼ぶときは錠を持っている。回路のレジスタ（1 MiB）はここで確保する / called with the lock held; the circuit register (1 MiB)
 * is allocated here */
static int host_qpu_start(void) {
    if (host_qpu_started) return 0;
    host_qpu_open(&host_qpu_job);
#if defined(_WIN32)
    if (CreateThread(NULL, 0, host_qpu_thread, NULL, 0, NULL) == NULL) return -1;
#else
    pthread_t t;
    if (pthread_create(&t, NULL, host_qpu_thread, NULL) != 0) return -1;
    pthread_detach(t);
#endif
    host_qpu_started = 1;
    atexit(host_qpu_drain);
    return 0;
}

int fascon_plat_qpu_dispatch(uint32_t qpu_id, uint32_t circuit_id, uint32_t shots, uint64_t *out_fence) {
    HOST_QPU_SIM_LOCK();
    host_qpu_init();
    HOST_QPU_SIM_UNLOCK();
    if (host_qpu_be.dispatch != NULL) return host_qpu_be.dispatch(qpu_id, circuit_id, shots, out_fence);
    if (fascon_qpu_circuit_lookup(circuit_id) == NULL) {
        fprintf(stderr, "[host] qpu: no circuit registered with id %u (FASCON_QPU_CIRCUIT(%u) in <name>.qpu.c)\n", (unsigned)circuit_id, (unsigned)circuit_id);
        return -1;
    }
    HOST_QPU_LOCK();
    if (host_qpu_start() != 0) {
        HOST_QPU_UNLOCK();
        return -1;
    }
    /* 列が満杯なら空くまで待つ / wait for room when the queue is full */
    while (host_qpu_issued - __atomic_load_n(&host_qpu_done, __ATOMIC_RELAXED) >= HOST_QPU_QUEUE) HOST_QPU_WAIT(host_qpu_progress);
    host_qpu_task *t = &host_qpu_q[host_qpu_issued % HOST_QPU_QUEUE];
    t->qpu = qpu_id;
    t->circuit = circuit_id;
    t->shots = shots;
    host_qpu_issued++;
    *out_fence = host_qpu_issued;
    HOST_QPU_BROADCAST(host_qpu_work);
    HOST_QPU_UNLOCK();
    return 0;
}

int fascon_plat_qpu_poll(uint64_t fence) {
    if (host_qpu_be.dispatch != NULL) return host_qpu_be.poll(fence);
    return __atomic_load_n(&host_qpu_done, __ATOMIC_ACQUIRE) >= fence;
}

void fascon_plat_qpu_wait(uint64_t fence) {
    if (host_qpu_be.dispatch != NULL) {
        host_qpu_be.wait(fence);
        return;
    }
    if (fascon_plat_qpu_poll(fence)) return;
    HOST_QPU_LOCK();
    while (__atomic_load_n(&host_qpu_done, __ATOMIC_ACQUIRE) < fence) HOST_QPU_WAIT(host_qpu_progress);
    HOST_QPU_UNLOCK();
}
#endif

/* ───── I/O ポート（port_io）の真似 / emulated I/O ports (port_io) ─────
 *   - COM1（0x3f8〜0x3ff）は 16550 を真似る: 送信（THR）は標準出力へ、LSR は「送信可」（0x60）。DLAB = 1 の間の 0x3f8 は除数
 *   - 受信（RBR）は既定で MMIO の真似と同じ「受信あり・値 0」。環境変数 FASCON_HOST_STDIN=1 なら標準入力から読む
 *     （LSR の bit0 = まだ読める）
 *   - isa-debug-exit（0xf4 / 0x501）への書き込みは QEMU と同じ終了コード (値 << 1) | 1 で終わる
 *   - それ以外のポートは 64 KiB のただのメモリ（書いた値がそのまま読める）
 *   - COM1 (0x3f8-0x3ff) emulates a 16550: transmit (THR) goes to stdout, LSR says "transmit ready" (0x60); 0x3f8 is the
 *     divisor while DLAB = 1
 *   - receive (RBR) says "data ready, value 0" by default, like the MMIO stand-in; with FASCON_HOST_STDIN=1 it reads stdin
 *     (LSR bit 0 = more to read)
 *   - a write to isa-debug-exit (0xf4 / 0x501) exits with the same code as QEMU: (value << 1) | 1
 *   - every other port is 64 KiB of plain memory (a value written can be read back) */
static uint8_t host_ports[65536];
static int host_stdin = -1; /* -1 = まだ調べていない / not checked yet, 0 = 無効 / off, 1 = 有効 / on */
static int host_peek = -2;  /* 先読みした 1 文字（-2 = なし、EOF = 終わり） / one character read ahead (-2 = none) */

static int host_stdin_on(void) {
    if (host_stdin < 0) {
        const char *e = getenv("FASCON_HOST_STDIN");
        host_stdin = (e != NULL && e[0] != 0 && e[0] != '0') ? 1 : 0;
    }
    return host_stdin;
}

/* 受信あり? 標準入力を使わないときは MMIO の真似と同じく「受信あり・値 0」（受信待ちのループはすぐ進む）
 * data ready? Without stdin this matches the MMIO stand-in: "data ready, value 0" (receive-poll loops move on at once) */
static int host_rx_ready(void) {
    if (!host_stdin_on()) return 1;
    if (host_peek == -2) host_peek = getchar();
    return host_peek != EOF;
}

uint32_t fascon2_host_pio_in(uint32_t port, uint32_t bits) {
    port &= 0xFFFFu;
    const int dlab = (host_ports[0x3FBu] & 0x80u) != 0;
    switch (port) {
    case 0x3F8u:
        if (!dlab) {
            if (!host_stdin_on() || !host_rx_ready()) return 0u;
            const int c = host_peek;
            host_peek = -2;
            return (uint32_t)(unsigned char)c;
        }
        break;
    case 0x3FAu:
        return 0x01u; /* IIR: 割り込みなし / no interrupt pending */
    case 0x3FDu:
        fflush(stdout);
        return 0x60u | (uint32_t)host_rx_ready(); /* LSR */
    case 0x3FEu:
        return 0xB0u; /* MSR: DCD | DSR | CTS */
    case 0x2FDu:
    case 0x3EDu:
    case 0x2EDu:
        return 0x60u; /* COM2〜4 の LSR: 送信可 / LSR of COM2-4: transmit ready */
    default:
        break;
    }
    uint32_t v = 0u;
    for (uint32_t b = 0; b < bits / 8u; b++) v |= (uint32_t)host_ports[(port + b) & 0xFFFFu] << (8u * b);
    return v;
}

void fascon2_host_pio_out(uint32_t port, uint32_t bits, uint32_t value) {
    port &= 0xFFFFu;
    if (port == 0x3F8u && (host_ports[0x3FBu] & 0x80u) == 0u) {
        const char c = (char)(value & 0xFFu);
        fascon_plat_print(&c, 1u); /* COM1 の送信 → 標準出力 / COM1 transmit → stdout */
        return;
    }
    if (port == 0xF4u || port == 0x501u) fascon_plat_exit((int)(((value & 0xFFu) << 1) | 1u)); /* isa-debug-exit */
    for (uint32_t b = 0; b < bits / 8u; b++) host_ports[(port + b) & 0xFFFFu] = (uint8_t)(value >> (8u * b));
}

static void map_regions(void) {
    for (uint32_t i = 0; i < fascon2_mmio_region_count; i++) {
        const FasconMmioRegion *r = &fascon2_mmio_regions[i];
        /* 4 KiB 境界にそろえた 0 埋めのメモリ / zero-filled memory aligned to 4 KiB */
        unsigned char *p = (unsigned char *)calloc(1, (size_t)r->size + 4096u);
        if (p == NULL) {
            fprintf(stderr, "[host] cannot allocate MMIO region %s (%lu bytes)\n", r->name, (unsigned long)r->size);
            exit(72);
        }
        fascon2_host_mmio_base[i] = ((uintptr_t)p + 4095u) & ~(uintptr_t)4095u;
    }
}

/* 大きなアリーナに 2 MiB ページを頼む（助言なので失敗しても続ける）。環境変数 FASCON_NO_HUGEPAGE で止められる
 * ask for 2 MiB pages for large arenas (advisory); the FASCON_NO_HUGEPAGE environment variable turns it off.
 * 効いたかどうかは /proc/<pid>/smaps の AnonHugePages で確かめられる / check AnonHugePages in /proc/<pid>/smaps to see it took effect */
static void hint_huge_pages(void) {
#if defined(__linux__) && defined(MADV_HUGEPAGE)
    if (getenv("FASCON_NO_HUGEPAGE") != NULL) return;
    for (uint32_t i = 0; i < fascon2_arena_region_count; i++) {
        const FasconArenaRegion *r = &fascon2_arena_regions[i];
#if !defined(FASCON2_HPC)
        /* --target hpc はすべての表（2 MiB 境界に置かれる）に頼む / --target hpc asks for every table (all 2 MiB aligned) */
        if (r->size < F20_HUGE_MIN) continue;
#endif
        const uintptr_t b = (uintptr_t)r->base & ~(uintptr_t)4095u;
        const uintptr_t e = ((uintptr_t)r->base + r->size + 4095u) & ~(uintptr_t)4095u;
        (void)madvise((void *)b, (size_t)(e - b), MADV_HUGEPAGE);
    }
#endif
}

/* ───── カーネル拡張の PC 版: 割り込み・タイマー・タスク（決定的な模擬）
 *       the PC version of the kernel extensions: interrupts, the timer and tasks (a deterministic simulation)
 *
 * - 割り込みの禁止は 1 つのフラグ。タイマーは仮想の時計で、cpu_relax()・wait_irq()・timer_now() が進める
 *   interrupt masking is one flag; the timer is a virtual clock advanced by cpu_relax(), wait_irq() and timer_now()
 * - 期限が来ていて割り込みが許可されていれば、その場でタイマーのハンドラ（INTID 27 か 30）を呼ぶ。ハンドラが
 *   resume(id) を予約していれば、戻る前にそのタスクへ切り替える
 *   when the deadline has passed and interrupts are enabled, the timer handler (INTID 27 or 30) is called on the spot;
 *   if it requested resume(id), the switch happens before returning
 * - タスクの文脈は、POSIX では ucontext、Windows ではファイバー
 *   task contexts are ucontext on POSIX and fibers on Windows
 * 実機と違い、命令の途中では割り込まれない（割り込まれうる点は上の 3 つと、閉じた区間の出口だけ）。
 * Unlike real hardware nothing is interrupted between instructions (the points above and the end of a closed section
 * are the only ones). */
#if defined(_WIN32)
#include <windows.h>
typedef LPVOID host_ctx_t;
#else
#include <ucontext.h>
typedef ucontext_t host_ctx_t;
#endif

typedef struct {
    host_ctx_t ctx;
    f20_id_t id;
    int alive;
    uint64_t masked;
    void (*entry)(uint64_t);
    uint64_t arg;
    void (*on_exit)(void);
    uint8_t *stack;
    uint8_t *f_top, *f_end, *f_base;
} HostTask;

/* マルチコア: タスクの表・いまのタスク・割り込みの禁止・仮想の時計はコア（= スレッド）ごと。task_arena がコアごとの実体なので、
 * スロットの番号もコアごとに別のタスクを指す
 * multi-core: the task table, the current task, interrupt masking and the virtual clock are per core (= per thread);
 * task_arena has one instance per core, so slot numbers name different tasks on different cores */
#if defined(FASCON2_SMP)
#define HOST_PER_CORE __thread
#else
#define HOST_PER_CORE
#endif
static HOST_PER_CORE HostTask host_tasks[FASCON2_TASK_MAX];
static HOST_PER_CORE int host_cur = -1;      /* -1: 起動時（main） / -1: boot (main) */
static HOST_PER_CORE int host_pending = -1;  /* resume で予約されたタスク / the task requested by resume */
static HOST_PER_CORE uint64_t host_masked = 1;
static HOST_PER_CORE uint64_t host_now = 0, host_deadline = 0;
static HOST_PER_CORE int host_armed = 0, host_in_irq = 0;
static const FasconIrqEntry *host_irqs = NULL;
static uint32_t host_irq_count = 0;
#if defined(_WIN32)
static HOST_PER_CORE LPVOID host_boot_fiber = NULL;
#endif

/* このコアのタスクが尽きた・起こすものが無い: 1 コアのプログラムと CPU0 は終了（今までどおり）。マルチコアのほかのコアは
 * 止まったまま待つ（ほかのコアがまだ動いているかもしれない。終わりはプログラムか CPU0 が決める）
 * this core ran out of tasks or has nothing to wake it: single-core programs and CPU0 exit (as before); other cores of a
 * multi-core program stay halted (other cores may still run; the program or CPU0 decides when it ends) */
static FASCON_NORETURN void host_core_done(void) {
#if defined(FASCON2_SMP)
    if (fascon_plat_cpu_id() != 0u) {
        host_masked = 1;
        for (;;) {
#if defined(_WIN32)
            Sleep(10);
#else
            usleep(10000);
#endif
        }
    }
#endif
    fascon_plat_exit(0);
}

static void host_check_canary(int t) {
    if (t >= 0 && host_tasks[t].stack != NULL) {
        uint64_t c;
        memcpy(&c, host_tasks[t].stack, sizeof c);
        if (c != FASCON_STACK_CANARY) fascon_plat_kernel_panic(FASCON_PANIC_STACK, "task stack overflow (the canary at the bottom of the stack was overwritten)");
    }
}

/* いまのタスクを保存して to へ（save = 0 なら保存しない: enter / exit） / save the current task and switch to `to` */
static void host_switch(int to, int save) {
    const int from = host_cur;
    if (to == from) return;
    host_check_canary(from);
    if (from >= 0 && save) {
        host_tasks[from].masked = host_masked;
        host_tasks[from].f_top = fascon__frame.top;
        host_tasks[from].f_end = fascon__frame.end;
        host_tasks[from].f_base = fascon__frame.base;
    }
    host_cur = to;
    host_masked = host_tasks[to].masked;
    fascon__frame.top = host_tasks[to].f_top;
    fascon__frame.end = host_tasks[to].f_end;
    fascon__frame.base = host_tasks[to].f_base;
#if defined(_WIN32)
    SwitchToFiber(host_tasks[to].ctx);
#else
    if (from >= 0 && save) {
        swapcontext(&host_tasks[from].ctx, &host_tasks[to].ctx);
    } else {
        setcontext(&host_tasks[to].ctx);
    }
#endif
}

#if defined(_WIN32)
static VOID CALLBACK host_trampoline(LPVOID unused) {
    (void)unused;
#else
static void host_trampoline(void) {
#endif
    HostTask *t = &host_tasks[host_cur];
    t->entry(t->arg);
    t->on_exit(); /* 入口から戻った = 終了 / returning from the entry = exit */
    host_core_done();
}

/* 期限の来たタイマー割り込みを届ける / deliver a due timer interrupt */
static void host_deliver(void) {
    while (!host_masked && !host_in_irq && host_armed && host_now >= host_deadline) {
        host_armed = 0;
        host_in_irq = 1;
        host_masked = 1;
        for (uint32_t i = 0; i < host_irq_count; i++) {
            if (host_irqs[i].intid == 27u || host_irqs[i].intid == 30u) host_irqs[i].handler();
        }
        host_in_irq = 0;
        host_masked = 0;
        if (host_pending >= 0) {
            const int to = host_pending;
            host_pending = -1;
            if (host_cur >= 0 && host_tasks[to].alive) host_switch(to, 1);
        }
    }
}

void fascon2_host_poll(void) {
    host_now += 1000u;
    host_deliver();
}

void fascon_plat_irq_register(const FasconIrqEntry *table, uint32_t count) {
    host_irqs = table;
    host_irq_count = count;
}

uint64_t fascon_plat_irq_save(void) {
    const uint64_t prev = host_masked;
    host_masked = 1;
    return prev;
}

void fascon_plat_irq_restore(uint64_t state) {
    host_masked = state;
    host_deliver();
}

void fascon_plat_irq_open(void) {
    host_masked = 0;
    host_deliver();
}

void fascon_plat_wait_irq(void) {
    if (!host_armed) {
        /* 起こすものが何も無い: PC ではここで終わる（実機では止まったまま）
           nothing can wake us: a PC run ends here (real hardware would stay halted) */
        host_core_done();
    }
    if (host_now < host_deadline) host_now = host_deadline;
    const uint64_t prev = host_masked;
    host_masked = 0;
    host_deliver();
    host_masked = prev;
}

uint64_t fascon_plat_timer_freq(void) { return 62500000u; }
uint64_t fascon_plat_timer_now(void) { return ++host_now; }
void fascon_plat_timer_arm(uint64_t ticks) {
    host_deadline = host_now + ticks;
    host_armed = 1;
}

/* ユーザー空間（EL0）は PC では再現しない: 例外レベルとページ表が要るので、`fascon qemu` で動かす
 * user space (EL0) is not simulated on the PC: it needs exception levels and page tables, so run it with `fascon qemu` */
void fascon_plat_user_register(uint8_t *mem, uint64_t size, uint64_t va, uint32_t slots) { (void)mem; (void)size; (void)va; (void)slots; }
void fascon_plat_syscall_register(const FasconSyscallFn *table, uint32_t count) { (void)table; (void)count; }
void fascon_plat_trap_register(void (*handler)(uint64_t, uint64_t, uint64_t)) { (void)handler; }
bool fascon_plat_user_window(uint64_t addr, uint64_t len, f20_slice_t *out) { (void)addr; (void)len; (void)out; return false; }
bool fascon_plat_task_create_user(uint32_t slot, f20_id_t id, uint64_t entry, uint64_t sp, void *stack, size_t stack_size, void (*on_exit)(void)) {
    (void)slot; (void)id; (void)entry; (void)sp; (void)stack; (void)stack_size; (void)on_exit;
    fascon_plat_kernel_panic(FASCON_PANIC_TASK, "EL0 tasks (start_user) run only on the QEMU target: use `fascon qemu`");
}

bool fascon_plat_task_create(uint32_t slot, f20_id_t id, void (*entry)(uint64_t), uint64_t arg, void *stack, size_t stack_size, void (*on_exit)(void)) {
    if (slot >= FASCON2_TASK_MAX || stack_size < 4096u) return false;
    HostTask *t = &host_tasks[slot];
    const size_t fr = (stack_size / 4u) & ~(size_t)15u;
#if defined(_WIN32)
    if (host_boot_fiber == NULL) host_boot_fiber = ConvertThreadToFiber(NULL);
    if (t->ctx != NULL) DeleteFiber(t->ctx);
    t->ctx = CreateFiber(stack_size < 65536u ? 65536u : stack_size, host_trampoline, NULL);
    if (t->ctx == NULL) return false;
#else
    if (getcontext(&t->ctx) != 0) return false;
    t->ctx.uc_stack.ss_sp = (uint8_t *)stack + fr;
    t->ctx.uc_stack.ss_size = stack_size - fr;
    t->ctx.uc_link = NULL;
    makecontext(&t->ctx, host_trampoline, 0);
#endif
    t->id = id;
    t->alive = 1;
    t->masked = 0;
    t->entry = entry;
    t->arg = arg;
    t->on_exit = on_exit;
    t->stack = (uint8_t *)stack;
    /* スタックの下 1/4 はフレームリージョン。いちばん下の 8 バイトは番兵語
       the lowest quarter of the stack is the frame region; its lowest 8 bytes are the canary */
    const uint64_t canary = FASCON_STACK_CANARY;
    memcpy(stack, &canary, sizeof canary);
    t->f_base = (uint8_t *)stack + 16;
    t->f_top = t->f_base;
    t->f_end = (uint8_t *)stack + fr;
    return true;
}

f20_id_t fascon_plat_task_current(void) { return host_cur >= 0 ? host_tasks[host_cur].id : 0u; }

void fascon_plat_task_yield(uint32_t slot, f20_id_t id) {
    if (host_in_irq) fascon_plat_kernel_panic(FASCON_PANIC_TASK, "yield_to inside an interrupt handler");
    if (host_cur < 0 || slot >= FASCON2_TASK_MAX || !host_tasks[slot].alive || host_tasks[slot].id != id) return;
    host_switch((int)slot, 1);
    host_deliver();
}

void fascon_plat_task_resume(uint32_t slot, f20_id_t id) {
    if (slot < FASCON2_TASK_MAX && host_tasks[slot].alive && host_tasks[slot].id == id) host_pending = (int)slot;
}

FASCON_NORETURN void fascon_plat_task_enter(uint32_t slot, f20_id_t id) {
    if (slot >= FASCON2_TASK_MAX || !host_tasks[slot].alive || host_tasks[slot].id != id) fascon_plat_kernel_panic(FASCON_PANIC_TASK, "enter: the task does not exist");
    host_switch((int)slot, 0);
    host_core_done();
}

FASCON_NORETURN void fascon_plat_task_exit(void) {
    if (host_cur >= 0) {
        host_check_canary(host_cur);
        host_tasks[host_cur].alive = 0;
        for (uint32_t k = 1; k <= FASCON2_TASK_MAX; k++) {
            const uint32_t i = ((uint32_t)host_cur + k) % FASCON2_TASK_MAX;
            if (host_tasks[i].alive) host_switch((int)i, 0);
        }
    }
    host_core_done(); /* 生きているタスクが無い / no live task is left */
}


#if defined(FASCON2_UNIVERSAL)
/* ───── ユニバーサル OS 拡張: PC 実行の装置の窓（bind_mmio） / universal-OS extension: device windows on PC runs ─────
 *   バス列挙（DTB / ACPI / PCIe）の代わりに、QEMU virt と同じ並びの窓を起動時に登録する（--board の board.toml があれば
 *   生成 C の fascon_board_init がそれを足す）。窓の中身はホストのメモリの影（0 で初期化、窓ごとに最大 16 MiB）
 *   instead of bus enumeration (DTB / ACPI / PCIe), windows laid out like QEMU virt are registered at start-up (a board.toml
 *   given with --board adds its own through fascon_board_init in the generated C). Window contents are shadows in host
 *   memory (zero-filled, at most 16 MiB per window) */
#define HOST_WIN_MAX 16u
#define HOST_SHADOW_MAX ((uint64_t)16u << 20)
static struct {
    uint64_t phys, size;
    uint8_t *shadow;
} host_win[HOST_WIN_MAX];
static uint32_t host_nwin;
static void host_win_add(uint64_t phys, uint64_t size) {
    if (host_nwin < HOST_WIN_MAX) {
        host_win[host_nwin].phys = phys;
        host_win[host_nwin].size = size < HOST_SHADOW_MAX ? size : HOST_SHADOW_MAX;
        host_win[host_nwin].shadow = NULL;
        host_nwin++;
        fascon_mmio_register_window(phys, size < HOST_SHADOW_MAX ? size : HOST_SHADOW_MAX);
    }
}
uintptr_t fascon_plat_mmio_va(uint64_t phys) {
    for (uint32_t i = 0; i < host_nwin; i++) {
        if (phys >= host_win[i].phys && phys - host_win[i].phys < host_win[i].size) {
            if (host_win[i].shadow == NULL) host_win[i].shadow = (uint8_t *)calloc(1, (size_t)host_win[i].size);
            if (host_win[i].shadow == NULL) fascon_plat_kernel_panic(FASCON_PANIC_OOM, "no memory for the shadow of a device window");
            return (uintptr_t)(host_win[i].shadow + (phys - host_win[i].phys));
        }
    }
    return 0u;
}
static void host_default_windows(void) {
    host_win_add(UINT64_C(0x08000000), UINT64_C(0x00020000)); /* GIC */
    host_win_add(UINT64_C(0x09000000), UINT64_C(0x00001000)); /* PL011 UART */
    host_win_add(UINT64_C(0x0a000000), UINT64_C(0x00004000)); /* virtio-mmio x 32 */
    host_win_add(UINT64_C(0x10000000), UINT64_C(0x2eff0000)); /* PCIe MMIO (the first 16 MiB are shadowed) */
}
#endif

int main(void) {
    hint_huge_pages();
    map_regions();
#if defined(FASCON2_UNIVERSAL)
    host_default_windows();
#endif
#if defined(FASCON2_SMP)
    host_core_setup(0);
#endif
    fascon2_main();
    fflush(stdout);
    save_screen();
    return 0;
}
