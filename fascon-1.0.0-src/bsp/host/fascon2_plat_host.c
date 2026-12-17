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

/* ───── Cell 理論（spe_arena）・光（photonic_arena）・量子（quantum_arena）の PC の実装（2026-12） / the PC implementation of
 *       the Cell-theory (spe_arena), photonic (photonic_arena) and quantum (quantum_arena) extensions ─────
 * 共通プラグイン ABI（include/fascon_accel_abi.h）の組み込みの実装。依存なし（C ライブラリの数学関数も使わない）。
 * the built-in implementation of the common plugin ABI (include/fascon_accel_abi.h); no dependencies (not even the math
 * functions of the C library).
 *
 * 1. 仮想 SPE の溜まり: ワーカースレッド（FASCON_SPE_WORKERS、既定は論理 CPU の数で 1〜8 本）が FIFO から仕事を取る。
 *    spe_arena の dispatch は生成 C の DMA の踏み台（ローカルストアへの get → カーネル → put）をそのまま走らせる。引換券は
 *    1 から増える番号で、終えた番号を release で書き、poll は acquire で読む。自動タイリングの仕事（下の 4）は各ワーカーが
 *    自分の静的なローカルストア 2 面（128 バイト境界の .bss、HOST_ACC_LS_MAX = 256 KiB ずつ）へ写して走らせる。表の
 *    裏の面へ次のチャンクを get してから表の面を計算して put する（ダブルバッファリング。PC の写しは同期だが、順序は Cell
 *    の SPE と同じ）
 *    the virtual-SPE pool: worker threads (FASCON_SPE_WORKERS, by default the number of logical CPUs, 1 to 8) take work
 *    from a FIFO. An spe_arena dispatch runs the DMA trampoline of the generated C as it is (get into a local store ->
 *    kernel -> put). A fence is a number counting from 1; finished numbers are stored with release and poll loads them
 *    with acquire. Automatic-tiling work (4 below) is copied into each worker's own two static local stores (.bss on a
 *    128-byte boundary, HOST_ACC_LS_MAX = 256 KiB each): the next chunk is fetched into the back buffer before the front
 *    buffer is computed and put back (double buffering; the PC copies synchronously, in the same order as a Cell SPE)
 * 2. 量子（quantum_arena）: 動的なセル分割（Connected-Component Partitioning）の状態ベクトル。2^N を最初から持たず、量子ビット
 *    ごとに複素振幅 2 個の独立なセルで始め、2 量子ビットのゲートが別々のセルにまたがるときだけテンソル積で結ぶ。測定と
 *    リセットは射影で崩したうえで、その量子ビットをセルから外す。1 つのセルの上限は FASCON_ACCEL_MAX_CELL_BITS（既定 20
 *    ビット = 振幅 2^20 個、16 MiB）。乱数は FASCON_QPU_SEED で固定できる
 *    quantum (quantum_arena): a state vector with dynamic cell partitioning (connected-component partitioning). Instead of
 *    holding 2^N amplitudes from the start, every qubit starts as an independent cell of two complex amplitudes; cells are
 *    joined by a tensor product only when a two-qubit gate spans two of them. Measurement and reset collapse by
 *    projection and then take the qubit out of its cell. One cell holds at most FASCON_ACCEL_MAX_CELL_BITS (20 bits =
 *    2^20 amplitudes, 16 MiB by default). FASCON_QPU_SEED fixes the randomness
 * 3. 光（photonic_arena）: 光モードごとのセル。真空とコヒーレント状態は複素振幅 α だけで持ち、線形光学（位相・変位・
 *    ビームスプリッタ・MZI）はその場で α を写す（何本のモードでも積の状態のまま）。単一光子などの非古典の光がビーム
 *    スプリッタで混ざるときだけ、光子数の基底（モードごとに FASCON_PHOTONIC_CUTOFF 段、既定 4 = 0〜3 個）の Fock セルへ結ぶ。
 *    検出（光子数・ホモダイン）と遮断は射影で崩してからモードを外す。乱数は FASCON_PHOTONIC_SEED で固定
 *    photonic (photonic_arena): one cell per optical mode. The vacuum and coherent states are held as their complex
 *    amplitude α, and linear optics (phase, displacement, beam splitter, MZI) maps α in place (any number of modes stays a
 *    product state). Only when non-classical light such as single photons meets a beam splitter are modes joined into a
 *    Fock cell in the photon-number basis (FASCON_PHOTONIC_CUTOFF levels per mode, 4 = 0 to 3 photons by default).
 *    Detection (photon number, homodyne) and quench collapse by projection, then take the mode out. FASCON_PHOTONIC_SEED
 *    fixes the randomness
 * 4. bind_spe の自動タイリング（TILE のコマンドを受けた表）: 量子はローカルストア / 16 バイト個の振幅（下位
 *    log2(LS / 16) ビット）のチャンクに収まる連続したゲートを融合し（Gate Fusion）、上位ビットのチャンクを並列に流す。光は
 *    dispatch_mvm の Clements メッシュ（fascon_accel_job_mvm）を、空間モードの区画（両側に光錐の分を重ねる）× メッシュの深さ
 *    のタイル × 波長（WDM）のチャンクに分けて並列に流す。FASCON_ACCEL_STATS=1 で終了時に数を出す
 *    automatic tiling of bind_spe (a table that received the TILE command): quantum gates that stay inside a chunk of
 *    local store / 16 bytes amplitudes (the low log2(LS / 16) bits) are fused (gate fusion) and the chunks of the high
 *    bits run in parallel. On the photonic side the Clements meshes of dispatch_mvm (fascon_accel_job_mvm) run split into
 *    spatial mode blocks (overlapped by the light cone on both sides) x mesh-depth tiles x wavelength (WDM) chunks, in
 *    parallel. FASCON_ACCEL_STATS=1 prints the counts at exit
 * 5. プラグイン: FASCON_PHOTONIC_LIB / FASCON_QPU_LIB（fascon_plat_accel_init / flush_batch / release_range）と FASCON_SPE_LIB
 *    （fascon_plat_spe_dispatch / poll / wait）の共有ライブラリを実行時に読み込む。fascon_accel_plugin_abi_version() が 1
 *    でないもの・関数が足りないものは理由を出して止まる（黙って組み込みに戻ると量子ビットの数などが変わるので）。回路・
 *    メッシュのバッチ実行は組み込みのエンジンで走る
 *    plugins: shared libraries named by FASCON_PHOTONIC_LIB / FASCON_QPU_LIB (fascon_plat_accel_init / flush_batch /
 *    release_range) and FASCON_SPE_LIB (fascon_plat_spe_dispatch / poll / wait) are loaded at run time. A library whose
 *    fascon_accel_plugin_abi_version() is not 1, or that lacks functions, stops the run with the reason (falling back to
 *    the built-in engine silently would change the number of qubits and more). Batch runs of circuits and meshes stay on
 *    the built-in engines */
#if (defined(FASCON2_SPE) && !defined(F20_SPE_STUB)) || defined(F20_ACCEL_LIVE)
#include <time.h>
#if defined(_WIN32)
#include <windows.h>
#else
#include <dlfcn.h>
#include <pthread.h>
#include <unistd.h>
#endif
#if defined(__APPLE__)
/* macOS: ucontext のために _XOPEN_SOURCE を立てているので、<unistd.h> の _SC_NPROCESSORS_ONLN は隠れ、<sys/sysctl.h> も
 * u_int などが無くて読めない。libSystem の sysctlbyname をここで宣言して hw.activecpu を読む
 * macOS: _XOPEN_SOURCE is set for ucontext, which hides _SC_NPROCESSORS_ONLN of <unistd.h> and keeps <sys/sysctl.h> from
 * compiling (no u_int and the like), so sysctlbyname of libSystem is declared here and hw.activecpu is read */
extern int sysctlbyname(const char *name, void *oldp, size_t *oldlenp, void *newp, size_t newlen);
#endif
#ifndef HOST_ACC_LS_MAX
#define HOST_ACC_LS_MAX 262144u /* ワーカーごとのローカルストア 1 面（バイト。Cell の SPE と同じ 256 KiB） / one local store per worker (bytes) */
#endif
#define HOST_ACC_WORKERS_MAX 8u
#define HOST_ACC_TASKS 256u
#define HOST_ACC_SPE_RING 256u

/* ── 錠・条件変数 / locks, condition variables ── */
#if defined(_WIN32)
static SRWLOCK host_acc_lock = SRWLOCK_INIT;
static CONDITION_VARIABLE host_acc_work = CONDITION_VARIABLE_INIT, host_acc_done = CONDITION_VARIABLE_INIT;
#define HOST_ACC_LOCK() AcquireSRWLockExclusive(&host_acc_lock)
#define HOST_ACC_UNLOCK() ReleaseSRWLockExclusive(&host_acc_lock)
#define HOST_ACC_WAIT(cv) SleepConditionVariableSRW(&(cv), &host_acc_lock, INFINITE, 0)
#define HOST_ACC_BROADCAST(cv) WakeAllConditionVariable(&(cv))
#else
static pthread_mutex_t host_acc_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t host_acc_work = PTHREAD_COND_INITIALIZER, host_acc_done = PTHREAD_COND_INITIALIZER;
#define HOST_ACC_LOCK() pthread_mutex_lock(&host_acc_lock)
#define HOST_ACC_UNLOCK() pthread_mutex_unlock(&host_acc_lock)
#define HOST_ACC_WAIT(cv) pthread_cond_wait(&(cv), &host_acc_lock)
#define HOST_ACC_BROADCAST(cv) pthread_cond_broadcast(&(cv))
#endif

/* 共有ライブラリの関数を 1 つ引く（無ければ NULL） / look up one function of a shared library (NULL when missing) */
#if defined(_WIN32)
typedef HMODULE host_acc_lib;
static host_acc_lib host_acc_open(const char *path) { return LoadLibraryA(path); }
static FASCON_MAYBE_UNUSED void (*host_acc_sym(host_acc_lib h, const char *name))(void) { return (void (*)(void))GetProcAddress(h, name); }
static const char *host_acc_dlerror(void) { return "LoadLibraryA failed"; }
#else
typedef void *host_acc_lib;
static host_acc_lib host_acc_open(const char *path) { return dlopen(path, RTLD_NOW | RTLD_LOCAL); }
static FASCON_MAYBE_UNUSED void (*host_acc_sym(host_acc_lib h, const char *name))(void) {
    void *p = dlsym(h, name);
    void (*f)(void) = NULL;
    memcpy(&f, &p, sizeof f < sizeof p ? sizeof f : sizeof p);
    return f;
}
static const char *host_acc_dlerror(void) {
    const char *why = dlerror();
    return why != NULL ? why : "unknown error";
}
#endif
uint32_t fascon_accel_plugin_abi_version(void) { return FASCON_ACCEL_ABI_VERSION; }
static int host_acc_stats(void) {
    const char *e = getenv("FASCON_ACCEL_STATS");
    return e != NULL && *e != '\0' && *e != '0';
}

/* ── 仮想 SPE の溜まり / the virtual-SPE pool ──
 * 仕事は 2 種類: kind 0 = spe_arena の dispatch（1 つのチャンク）、kind 1 = 並列 for の担当（group の項目を next から
 * 取れるだけ取り、get / run / put をダブルバッファで回す）。呼んだ側は項目を走らせない（ローカルストアはワーカーだけが
 * 持つ）
 * two kinds of task: kind 0 = an spe_arena dispatch (one chunk), kind 1 = a share of a parallel for (takes items of the
 * group from next while there are any, cycling get / run / put with double buffering). Callers never run items (only
 * workers own local stores) */
typedef struct host_acc_group host_acc_group;
typedef struct {
    uint32_t kind;
    void (*fn)(void *, uint64_t);
    void *ptr;
    uint64_t arg;
    uint64_t seq;          /* SPE の dispatch の番号 / the number of an SPE dispatch */
    host_acc_group *group; /* 並列 for / a parallel for */
} host_acc_task;
struct host_acc_group {
    void (*get)(void *ctx, unsigned char *ls, uint64_t i); /* メインメモリ → ローカルストア / main memory -> local store */
    void (*run)(void *ctx, unsigned char *ls, uint64_t i); /* ローカルストアの上で計算 / compute on the local store */
    void (*put)(void *ctx, unsigned char *ls, uint64_t i); /* ローカルストア → メインメモリ / local store -> main memory */
    void *ctx;
    uint64_t n;
    uint64_t next;   /* 次の項目（不可分に増やす） / the next item (atomically incremented) */
    uint32_t active; /* 終わっていない担当（錠の中で減らす） / shares not finished (decremented under the lock) */
};
static host_acc_task host_acc_q[HOST_ACC_TASKS];
static uint32_t host_acc_head, host_acc_tail; /* [head, tail) が積んだ仕事 / [head, tail) are queued tasks */
static uint32_t host_acc_nworkers;
static int host_acc_started;
static uint64_t host_acc_spe_issued;                   /* SPE の dispatch の数 = 最後の引換券 / SPE dispatches = the last fence */
static uint64_t host_acc_spe_done[HOST_ACC_SPE_RING];  /* 番号 % RING の場所に、終えた仕事の番号 / finished job numbers at number % RING */
static uint64_t host_acc_spe_pending;                  /* まだ終わらない SPE の仕事 / SPE jobs not finished yet */
static uint64_t host_acc_groups, host_acc_items;       /* 並列 for と項目の数（FASCON_ACCEL_STATS） / parallel fors and items */
static __thread uint32_t host_acc_worker_id;
static __thread int host_acc_busy; /* このスレッドが仕事を走らせている（終了時の待ちを飛ばす） / this thread is running work (exit skips the wait) */
/* ワーカーごとのローカルストア 2 面。128 バイト境界の静的な配列（.bss。触ったページだけが実メモリになる） / two local
 * stores per worker; static 128-byte-aligned arrays (.bss; only touched pages become real memory) */
static __attribute__((aligned(128))) unsigned char host_acc_ls[HOST_ACC_WORKERS_MAX][2][HOST_ACC_LS_MAX];

static void host_acc_run_group(host_acc_group *g) {
    unsigned char *front = host_acc_ls[host_acc_worker_id][0], *back = host_acc_ls[host_acc_worker_id][1];
    uint64_t i = __atomic_fetch_add(&g->next, 1u, __ATOMIC_RELAXED);
    if (i < g->n) g->get(g->ctx, front, i);
    while (i < g->n) {
        /* 次のチャンクを裏の面へ取ってから、表の面を計算して書き戻す / fetch the next chunk into the back buffer, then compute
         * the front buffer and write it back */
        const uint64_t j = __atomic_fetch_add(&g->next, 1u, __ATOMIC_RELAXED);
        if (j < g->n) g->get(g->ctx, back, j);
        g->run(g->ctx, front, i);
        g->put(g->ctx, front, i);
        unsigned char *t = front;
        front = back;
        back = t;
        i = j;
    }
}
static void host_acc_run_task(host_acc_task *t) {
    host_acc_busy = 1;
    if (t->kind == 0u) {
        t->fn(t->ptr, t->arg);
        host_acc_busy = 0;
        HOST_ACC_LOCK();
        __atomic_store_n(&host_acc_spe_done[t->seq % HOST_ACC_SPE_RING], t->seq, __ATOMIC_RELEASE);
        host_acc_spe_pending--;
        HOST_ACC_BROADCAST(host_acc_done);
        HOST_ACC_UNLOCK();
    } else {
        host_acc_run_group(t->group);
        host_acc_busy = 0;
        HOST_ACC_LOCK();
        t->group->active--;
        HOST_ACC_BROADCAST(host_acc_done);
        HOST_ACC_UNLOCK();
    }
}
#if defined(_WIN32)
static DWORD WINAPI host_acc_thread(LPVOID p)
#else
static void *host_acc_thread(void *p)
#endif
{
    host_acc_worker_id = (uint32_t)(uintptr_t)p;
    for (;;) {
        HOST_ACC_LOCK();
        while (host_acc_head == host_acc_tail) HOST_ACC_WAIT(host_acc_work);
        host_acc_task t = host_acc_q[host_acc_head % HOST_ACC_TASKS];
        host_acc_head++;
        HOST_ACC_BROADCAST(host_acc_done); /* 列に空きができた / room in the queue */
        HOST_ACC_UNLOCK();
        host_acc_run_task(&t);
    }
#if defined(_WIN32)
    return 0;
#else
    return NULL;
#endif
}
static uint32_t host_acc_cpus(void) {
#if defined(_WIN32)
    SYSTEM_INFO si;
    GetSystemInfo(&si);
    return (uint32_t)si.dwNumberOfProcessors;
#elif defined(__APPLE__)
    int n = 0;
    size_t len = sizeof n;
    return sysctlbyname("hw.activecpu", &n, &len, NULL, 0) == 0 && n > 0 ? (uint32_t)n : 1u;
#else
    const long n = sysconf(_SC_NPROCESSORS_ONLN);
    return n > 0 ? (uint32_t)n : 1u;
#endif
}
/* 終了時: 積んだ SPE の仕事を終えてから（仕事の中からの終了・パニックなら待たない） / at exit: finish the queued SPE jobs first
 * (no wait when the exit or panic comes from inside a job) */
static void host_acc_drain(void) {
    if (host_acc_busy) return;
    HOST_ACC_LOCK();
    while (host_acc_spe_pending != 0u) HOST_ACC_WAIT(host_acc_done);
    HOST_ACC_UNLOCK();
}
static void host_acc_pool_report(void) {
    if (!host_acc_stats()) return;
    HOST_ACC_LOCK();
    fprintf(stderr, "[host] virtual SPEs: %u worker(s) with 2 x %u B local stores each; %llu spe dispatch(es), %llu tiled run(s) of %llu chunk(s)\n", (unsigned)host_acc_nworkers, (unsigned)HOST_ACC_LS_MAX, (unsigned long long)host_acc_spe_issued, (unsigned long long)host_acc_groups, (unsigned long long)host_acc_items);
    HOST_ACC_UNLOCK();
}
static void host_acc_pool_start(void) {
    if (__atomic_load_n(&host_acc_started, __ATOMIC_ACQUIRE)) return;
    HOST_ACC_LOCK();
    if (!host_acc_started) {
        uint32_t n = host_acc_cpus();
        const char *e = getenv("FASCON_SPE_WORKERS");
        if (e != NULL && *e != '\0') n = (uint32_t)strtoul(e, NULL, 10);
        if (n < 1u) n = 1u;
        if (n > HOST_ACC_WORKERS_MAX) n = HOST_ACC_WORKERS_MAX;
        host_acc_nworkers = n;
        for (uint32_t w = 0u; w < n; w++) {
#if defined(_WIN32)
            HANDLE th = CreateThread(NULL, 0, host_acc_thread, (LPVOID)(uintptr_t)w, 0, NULL);
            if (th == NULL) fascon_plat_kernel_panic(FASCON_PANIC_SPE, "spe: cannot create a virtual-SPE worker thread");
            CloseHandle(th);
#else
            pthread_t th;
            if (pthread_create(&th, NULL, host_acc_thread, (void *)(uintptr_t)w) != 0) fascon_plat_kernel_panic(FASCON_PANIC_SPE, "spe: cannot create a virtual-SPE worker thread");
            pthread_detach(th);
#endif
        }
        atexit(host_acc_pool_report); /* 後に登録した drain が先に走る / drain, registered later, runs first */
        atexit(host_acc_drain);
        __atomic_store_n(&host_acc_started, 1, __ATOMIC_RELEASE);
    }
    HOST_ACC_UNLOCK();
}
/* 錠を持って呼ぶ: 仕事を積む（満杯なら空くまで待つ） / call with the lock held: queue a task (wait for room when full) */
static void host_acc_put(const host_acc_task *t) {
    while (host_acc_tail - host_acc_head >= HOST_ACC_TASKS) HOST_ACC_WAIT(host_acc_done);
    host_acc_q[host_acc_tail % HOST_ACC_TASKS] = *t;
    host_acc_tail++;
    HOST_ACC_BROADCAST(host_acc_work);
}
/* 並列 for: 項目 0..n-1 を get / run / put で。ワーカーの数だけ担当を積み、全部終わるまで待つ / a parallel for: items 0..n-1
 * through get / run / put; queues one share per worker and waits until all are done */
static FASCON_MAYBE_UNUSED void host_acc_parallel(uint64_t n, void (*get)(void *, unsigned char *, uint64_t), void (*run)(void *, unsigned char *, uint64_t), void (*put)(void *, unsigned char *, uint64_t), void *ctx) {
    if (n == 0u) return;
    host_acc_pool_start();
    host_acc_group g = { get, run, put, ctx, n, 0u, 0u };
    const uint32_t shares = n < (uint64_t)host_acc_nworkers ? (uint32_t)n : host_acc_nworkers;
    HOST_ACC_LOCK();
    g.active = shares;
    host_acc_groups++;
    host_acc_items += n;
    for (uint32_t k = 0u; k < shares; k++) {
        host_acc_task t = { 1u, NULL, NULL, 0u, 0u, &g };
        host_acc_put(&t);
    }
    while (g.active != 0u) HOST_ACC_WAIT(host_acc_done);
    HOST_ACC_UNLOCK();
}

/* ───────────── 仮想 SPE（spe_arena の dispatch） / virtual SPEs (spe_arena dispatch) ───────────── */
#if defined(FASCON2_SPE) && !defined(F20_SPE_STUB)
typedef int (*host_spe_dispatch_fn)(uint32_t, uint32_t, void (*)(void *, uint64_t), void *, size_t, uint64_t, uint64_t *);
typedef int (*host_spe_poll_fn)(uint64_t);
typedef void (*host_spe_wait_fn)(uint64_t);
static struct {
    int checked, on;
    host_spe_dispatch_fn dispatch;
    host_spe_poll_fn poll;
    host_spe_wait_fn wait;
} host_spe_be;
/* ───────────── --target cluster: 計算ノードへのタイル（FASCON2_SPE_CLUSTER。2026-12、docs/SPEC-1.0-CLUSTER.md） /
 *       --target cluster: tiles for compute nodes (FASCON2_SPE_CLUSTER; December 2026, docs/SPEC-1.0-CLUSTER.md) ─────────────
 * 生成 C はこれまでどおり fascon_plat_spe_dispatch / poll / wait だけを呼ぶ。この層が、チャンク（spe_arena の dispatch）と
 * bind_spe のタイルを計算ノードへ送り、結果を書き戻す。PC の組み込みの模擬:
 *   - ノード = 同じプログラムを FASCON_SPE_NODE 付きで起動し直した別のプロセス（POSIX。main の前に分かれ、プログラムは
 *     走らせない）か、Windows と FASCON_CLUSTER_MODE=threads ではノードのスレッド。どちらも PPE のメモリには触れず、
 *     タイルのバイト列だけをソケット・パイプで受けて返す（分散メモリの形）
 *   - ノードの数は FASCON_CLUSTER_NODES（既定 4、1〜64）。タイルはノードごとに 2 枚まで送っておき（ダブルバッファリング）、
 *     ノードは受け取りのスレッドが裏の面へ次のタイルを読む間に表の面を計算して送り返す
 *   - 関数はカーネルの表の番号で名指しする（生成 C の fascon_spe_kernel_table、装置の層のタイルは 0x10000 から）。ノードは
 *     表の外の番号・大きさの合わないタイルを拒み、ネットワークを通ったポインタは決して呼ばない
 *   - FASCON_SPE_LIB のプラグインがあれば、チャンクもタイルもそちらへ（fascon_spe_cluster_attach で上の道具を渡す。雛形は
 *     examples/spe_cluster_plugin.c の TCP）
 * the generated C still calls fascon_plat_spe_dispatch / poll / wait only. This layer sends chunks (spe_arena dispatch)
 * and bind_spe tiles to compute nodes and writes the results back. The built-in simulation on the PC:
 *   - a node = another process of the same program started again with FASCON_SPE_NODE (POSIX; it branches off before main
 *     and never runs the program), or a node thread on Windows and with FASCON_CLUSTER_MODE=threads. Neither touches the
 *     PPE's memory: they receive and return tile bytes over sockets or pipes (the distributed-memory model)
 *   - FASCON_CLUSTER_NODES nodes (4 by default, 1 to 64). Up to two tiles are sent ahead per node (double buffering); a
 *     node computes the front buffer and sends it back while its receiving thread reads the next tile into the back one
 *   - functions are named by their number in the kernel table (fascon_spe_kernel_table of the generated C; tiles of the
 *     device layer from 0x10000). Nodes refuse numbers outside the table and tiles of the wrong size, and never call a
 *     pointer that came over a network
 *   - with a FASCON_SPE_LIB plugin, chunks and tiles go there instead (fascon_spe_cluster_attach hands it the tools
 *     above; the template is the TCP plugin examples/spe_cluster_plugin.c) */
#if defined(FASCON2_SPE_CLUSTER)
#define HOST_CL_ON 1
#if !defined(_WIN32)
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <spawn.h>
#include <sys/socket.h>
#include <sys/types.h>
#include <sys/wait.h>
extern char **environ;
#endif
#if defined(__APPLE__)
extern int _NSGetExecutablePath(char *buf, uint32_t *bufsize);
#endif
#define HOST_CL_NODES_MAX 64u
#define HOST_CL_WINDOW 2u       /* ノードごとに送っておくタイル（ダブルバッファリング） / tiles sent ahead per node (double buffering) */
#define HOST_CL_QUEUE 256u      /* ノードを待つチャンク / chunks waiting for a node */
#define HOST_CL_MAGIC 0x54435346u /* "FSCT" */
#define HOST_CL_TILE 1u
#define HOST_CL_RESULT 0x81u
#define HOST_CL_REFUSED 0x82u
#define HOST_CL_HOST_BASE 0x10000u /* 装置の層のタイルの番号の始まり / the first number of device-layer tiles */
#if defined(_WIN32)
#define HOST_CL_LINK "pipes"
#else
#define HOST_CL_LINK "socket pairs"
#endif
/* 装置の層のタイル（bind_spe）の最大: ローカルストア 1 面 + 見出しとゲート・角度の表 / the largest device-layer tile
 * (bind_spe): one local store + the header and the gate / angle tables */
#define HOST_CL_HOST_TILE_MAX (HOST_ACC_LS_MAX + 327680u)
/* 1 つのメッセージの見出し（同じ機械の模擬なのでこの CPU のバイト順。機械をまたぐプラグインは自分の形を決める） / the
 * header of one message (this CPU's byte order: the simulation stays on one machine; plugins crossing machines define
 * their own form) */
typedef struct {
    uint32_t magic;
    uint32_t kind;
    uint64_t seq;
    uint64_t kernel;
    uint64_t arg;
    uint64_t bytes;
} host_cl_hdr;
F20_STATIC_ASSERT(sizeof(host_cl_hdr) == 40u, "host_cl_hdr is 40 bytes");
/* 装置の層のタイルの詰め方（PPE で詰めて送り、結果を戻す） / how device-layer tiles are packed (packed on the PPE, sent,
 * and the result put back) */
typedef struct {
    uint32_t kernel;                                                     /* HOST_CL_HOST_BASE + n */
    size_t (*pack)(void *ctx, uint64_t item, unsigned char *buf, size_t cap); /* [見出し | 表 | SoA の切れ端] / [header | tables | SoA slices] */
    void (*unpack)(void *ctx, uint64_t item, const unsigned char *buf);  /* 切れ端をメインメモリへ / the slices back to main memory */
} host_cl_tiler;
typedef struct host_cl_group {
    const host_cl_tiler *t;
    void *ctx;
    uint64_t n, next, left;
} host_cl_group;
typedef struct {
    uint64_t seq; /* SPE の引換券（タイルなら 0） / the SPE fence (0 for tiles) */
    uint64_t kernel;
    uint64_t arg;
    unsigned char *mem; /* チャンク: メインメモリ / a chunk: main memory */
    uint64_t bytes;
    host_cl_group *group; /* タイル: 詰め方と項目 / a tile: how to pack it and the item */
    uint64_t item;
    int sent; /* 送り終えた（結果をメインメモリへ書く前に錠の上で確かめる: 送りの読みと受けの書きの順序） / sent (checked under
               * the lock before the result is written to main memory: orders the sender's reads before the receiver's writes) */
} host_cl_job;
/* 接続（POSIX: ファイル記述子、Windows: パイプの組） / a connection (POSIX: a file descriptor, Windows: a pair of pipes) */
#if defined(_WIN32)
typedef struct {
    HANDLE rd, wr;
} host_cl_io;
#else
typedef struct {
    int rd, wr;
} host_cl_io;
#endif
typedef struct {
    host_cl_io io;
    int up;
#if defined(_WIN32)
    HANDLE thread;
#else
    pid_t pid; /* 0 ならノードはスレッド / 0 when the node is a thread */
#endif
    host_cl_job fly[HOST_CL_WINDOW];
    uint32_t fhead, ftail;
    unsigned char *sbuf, *rbuf; /* タイルを詰める・受ける面 / buffers to pack and receive tiles */
    uint64_t tiles, bytes_out, bytes_in;
} host_cl_node;
static host_cl_node host_cl_nodes[HOST_CL_NODES_MAX];
static uint32_t host_cl_n;
static int host_cl_started, host_cl_threads, host_cl_stop;
static host_cl_job host_cl_q[HOST_CL_QUEUE];
static uint32_t host_cl_qh, host_cl_qt;
static host_cl_group *host_cl_grp;
static uint64_t host_cl_groups, host_cl_items;
static fascon_spe_host_t host_cl_api;
static char host_cl_exe[4096];
static uint64_t host_cl_served; /* ノードのプロセスが返したタイル（FASCON_ACCEL_STATS） / tiles a node process returned */

/* ── カーネルの番号 / kernel numbers ── */
#if defined(F20_ACCEL_LIVE)
static void host_cl_q_tile(void *tile, uint64_t arg);
static void host_cl_mvm_tile(void *tile, uint64_t arg);
static const fascon_spe_kernel_fn host_cl_host_kernels[] = { host_cl_q_tile, host_cl_mvm_tile };
#define HOST_CL_HOST_KERNELS 2u
#else
#define HOST_CL_HOST_KERNELS 0u
#endif
static uint64_t host_cl_kernel_id(fascon_spe_kernel_fn fn) {
    for (uint32_t i = 0u; i < fascon_spe_kernel_count; i++) {
        if (fascon_spe_kernel_table[i].fn == fn) return (uint64_t)i;
    }
#if defined(F20_ACCEL_LIVE)
    for (uint32_t i = 0u; i < HOST_CL_HOST_KERNELS; i++) {
        if (host_cl_host_kernels[i] == fn) return (uint64_t)(HOST_CL_HOST_BASE + i);
    }
#endif
    return FASCON_SPE_NO_KERNEL;
}
static fascon_spe_kernel_fn host_cl_kernel_fn(uint64_t id) {
    if (id < (uint64_t)fascon_spe_kernel_count) return fascon_spe_kernel_table[id].fn;
#if defined(F20_ACCEL_LIVE)
    if (id >= HOST_CL_HOST_BASE && id < (uint64_t)HOST_CL_HOST_BASE + HOST_CL_HOST_KERNELS) return host_cl_host_kernels[id - HOST_CL_HOST_BASE];
#endif
    return NULL;
}
/* 番号ごとのタイルの大きさ（生成 C のカーネルはチャンクのバイト数ちょうど、装置の層のタイルは最大まで） / the tile size per
 * number (generated kernels take exactly the chunk bytes; device-layer tiles up to the maximum) */
static int host_cl_size_ok(uint64_t id, uint64_t bytes) {
    if (id < (uint64_t)fascon_spe_kernel_count) return bytes == (uint64_t)fascon_spe_kernel_table[id].chunk_bytes;
    return bytes >= 16u && bytes <= (uint64_t)HOST_CL_HOST_TILE_MAX;
}
static uint32_t host_cl_tile_max(void) {
    uint32_t m = HOST_CL_HOST_KERNELS > 0u ? (uint32_t)HOST_CL_HOST_TILE_MAX : 16u;
    for (uint32_t i = 0u; i < fascon_spe_kernel_count; i++) {
        if (fascon_spe_kernel_table[i].chunk_bytes > m) m = fascon_spe_kernel_table[i].chunk_bytes;
    }
    return m;
}

/* ── 読み書き（全部そろうまで） / reads and writes (until everything is through) ── */
static int host_cl_read(host_cl_io io, void *p, size_t n) {
    unsigned char *b = (unsigned char *)p;
    while (n > 0u) {
#if defined(_WIN32)
        DWORD got = 0;
        if (!ReadFile(io.rd, b, n > 0x40000000u ? 0x40000000u : (DWORD)n, &got, NULL) || got == 0) return -1;
#else
        const ssize_t got = read(io.rd, b, n);
        if (got < 0 && errno == EINTR) continue;
        if (got <= 0) return -1;
#endif
        b += (size_t)got;
        n -= (size_t)got;
    }
    return 0;
}
static int host_cl_write(host_cl_io io, const void *p, size_t n) {
    const unsigned char *b = (const unsigned char *)p;
    while (n > 0u) {
#if defined(_WIN32)
        DWORD put = 0;
        if (!WriteFile(io.wr, b, n > 0x40000000u ? 0x40000000u : (DWORD)n, &put, NULL) || put == 0) return -1;
#else
#if defined(MSG_NOSIGNAL)
        ssize_t put = send(io.wr, b, n, MSG_NOSIGNAL);
        if (put < 0 && errno == ENOTSOCK) put = write(io.wr, b, n);
#else
        const ssize_t put = write(io.wr, b, n);
#endif
        if (put < 0 && errno == EINTR) continue;
        if (put <= 0) return -1;
#endif
        b += (size_t)put;
        n -= (size_t)put;
    }
    return 0;
}
static void host_cl_close(host_cl_io io) {
#if defined(_WIN32)
    if (io.rd != NULL) CloseHandle(io.rd);
    if (io.wr != NULL && io.wr != io.rd) CloseHandle(io.wr);
#else
    if (io.rd >= 0) close(io.rd);
    if (io.wr >= 0 && io.wr != io.rd) close(io.wr);
#endif
}
/* 送受のスレッドが続けられないとき: 印を立ててから止める（終了時の後始末は印を見て、送りかけのタイルを待たない） / when an I/O
 * thread cannot go on: raise the mark, then stop (the clean-up at exit sees the mark and does not wait for tiles in flight) */
static int host_cl_broken;
static FASCON_NORETURN void host_cl_fatal(const char *msg) {
    __atomic_store_n(&host_cl_broken, 1, __ATOMIC_RELEASE);
    fascon_plat_kernel_panic(FASCON_PANIC_SPE, msg);
}
static void *host_cl_alloc(size_t n) {
    void *p = calloc(1u, n);
    if (p == NULL) fascon_plat_kernel_panic(FASCON_PANIC_SPE, "cluster: no memory for tile buffers");
    return p;
}

/* ── ノード: タイルを受けて計算して返す（ダブルバッファリング） / a node: receive a tile, compute, send it back (double
 *    buffering) ──
 * 受け取りのスレッドが面 k % 2 へ読み、計算のスレッド（呼んだ側）が順に計算して送り返す / a receiving thread reads into
 * buffer k % 2 and the computing thread (the caller) computes them in order and sends them back */
typedef struct {
    host_cl_io io;
    unsigned char *buf[2];
    host_cl_hdr hdr[2];
    int state[2]; /* 0 = 空き、1 = 受けた、2 = 終わり / 0 = free, 1 = received, 2 = the end */
    size_t cap;
#if defined(_WIN32)
    SRWLOCK lock;
    CONDITION_VARIABLE cv;
#else
    pthread_mutex_t lock;
    pthread_cond_t cv;
#endif
} host_cl_serve_t;
#if defined(_WIN32)
#define HOST_CL_SLOCK(s) AcquireSRWLockExclusive(&(s)->lock)
#define HOST_CL_SUNLOCK(s) ReleaseSRWLockExclusive(&(s)->lock)
#define HOST_CL_SWAIT(s) SleepConditionVariableSRW(&(s)->cv, &(s)->lock, INFINITE, 0)
#define HOST_CL_SWAKE(s) WakeAllConditionVariable(&(s)->cv)
#else
#define HOST_CL_SLOCK(s) pthread_mutex_lock(&(s)->lock)
#define HOST_CL_SUNLOCK(s) pthread_mutex_unlock(&(s)->lock)
#define HOST_CL_SWAIT(s) pthread_cond_wait(&(s)->cv, &(s)->lock)
#define HOST_CL_SWAKE(s) pthread_cond_broadcast(&(s)->cv)
#endif
#if defined(_WIN32)
static DWORD WINAPI host_cl_recv_thread(LPVOID p)
#else
static void *host_cl_recv_thread(void *p)
#endif
{
    host_cl_serve_t *S = (host_cl_serve_t *)p;
    for (uint64_t k = 0u;; k++) {
        const uint32_t b = (uint32_t)(k & 1u);
        HOST_CL_SLOCK(S);
        while (S->state[b] != 0) HOST_CL_SWAIT(S);
        HOST_CL_SUNLOCK(S);
        host_cl_hdr h;
        int end = host_cl_read(S->io, &h, sizeof h) != 0 || h.magic != HOST_CL_MAGIC || h.kind != HOST_CL_TILE;
        if (!end && (h.bytes > (uint64_t)S->cap || host_cl_read(S->io, S->buf[b], (size_t)h.bytes) != 0)) end = 1;
        HOST_CL_SLOCK(S);
        S->hdr[b] = h;
        S->state[b] = end ? 2 : 1;
        HOST_CL_SWAKE(S);
        HOST_CL_SUNLOCK(S);
        if (end) break;
    }
#if defined(_WIN32)
    return 0;
#else
    return NULL;
#endif
}
static int host_cl_serve(host_cl_io io) {
    host_cl_serve_t *S = (host_cl_serve_t *)host_cl_alloc(sizeof *S);
    S->io = io;
    S->cap = host_cl_tile_max();
    S->buf[0] = (unsigned char *)host_cl_alloc(S->cap + 16u);
    S->buf[1] = (unsigned char *)host_cl_alloc(S->cap + 16u);
#if defined(_WIN32)
    InitializeSRWLock(&S->lock);
    InitializeConditionVariable(&S->cv);
    HANDLE th = CreateThread(NULL, 0, host_cl_recv_thread, S, 0, NULL);
    if (th == NULL) return 3;
#else
    pthread_mutex_init(&S->lock, NULL);
    pthread_cond_init(&S->cv, NULL);
    pthread_t th;
    if (pthread_create(&th, NULL, host_cl_recv_thread, S) != 0) return 3;
#endif
    int rc = 0;
    for (uint64_t k = 0u;; k++) {
        const uint32_t b = (uint32_t)(k & 1u);
        HOST_CL_SLOCK(S);
        while (S->state[b] == 0) HOST_CL_SWAIT(S);
        const int st = S->state[b];
        host_cl_hdr h = S->hdr[b];
        HOST_CL_SUNLOCK(S);
        if (st == 2) break;
        /* 表の外の番号・大きさの合わないタイルは拒む（ポインタは受け取らない） / refuse numbers outside the table and tiles of the
         * wrong size (no pointer is ever received) */
        const fascon_spe_kernel_fn fn = host_cl_kernel_fn(h.kernel);
        if (fn == NULL || !host_cl_size_ok(h.kernel, h.bytes)) {
            fprintf(stderr, "[host] cluster node: refused a tile (kernel number %llu, %llu B): %s\n", (unsigned long long)h.kernel, (unsigned long long)h.bytes, fn == NULL ? "the number is outside the kernel table" : "the size does not fit its kernel");
            h.kind = HOST_CL_REFUSED;
            h.bytes = 0u;
            rc = 4;
        } else {
            fn(S->buf[b], h.arg);
            h.kind = HOST_CL_RESULT;
            __atomic_fetch_add(&host_cl_served, 1u, __ATOMIC_RELAXED);
        }
        if (host_cl_write(io, &h, sizeof h) != 0 || (h.bytes > 0u && host_cl_write(io, S->buf[b], (size_t)h.bytes) != 0)) break;
        HOST_CL_SLOCK(S);
        S->state[b] = 0;
        HOST_CL_SWAKE(S);
        HOST_CL_SUNLOCK(S);
        if (rc != 0) break;
    }
    /* 拒んだときは受けのスレッドを待たない（両方の面が埋まっていると待ち続けるため。呼び手はすぐにプロセスを終える）
     * after a refusal, do not wait for the receiving thread (it may wait forever when both buffers are full; the caller ends
     * the process right away) */
    if (rc != 0) return rc;
#if defined(_WIN32)
    WaitForSingleObject(th, INFINITE);
    CloseHandle(th);
#else
    pthread_join(th, NULL);
#endif
    host_cl_close(io);
    free(S->buf[0]);
    free(S->buf[1]);
    free(S);
    return rc;
}

/* ── プラグイン・ノードの役のための道具 / the tools for plugins and the node role ── */
static uint32_t host_cl_env_nodes(void) {
    const char *e = getenv("FASCON_CLUSTER_NODES");
    uint32_t n = 4u;
    if (e != NULL && *e != '\0') n = (uint32_t)strtoul(e, NULL, 10);
    if (n < 1u) n = 1u;
    if (n > HOST_CL_NODES_MAX) n = HOST_CL_NODES_MAX;
    return n;
}
static const char *host_cl_program(void) {
    if (host_cl_exe[0] != '\0') return host_cl_exe;
#if defined(_WIN32)
    if (GetModuleFileNameA(NULL, host_cl_exe, (DWORD)sizeof host_cl_exe) == 0) host_cl_exe[0] = '\0';
#elif defined(__APPLE__)
    uint32_t n = (uint32_t)sizeof host_cl_exe;
    if (_NSGetExecutablePath(host_cl_exe, &n) != 0) host_cl_exe[0] = '\0';
#elif defined(__linux__)
    const ssize_t n = readlink("/proc/self/exe", host_cl_exe, sizeof host_cl_exe - 1u);
    host_cl_exe[n > 0 ? (size_t)n : 0u] = '\0';
#endif
    return host_cl_exe;
}
static const fascon_spe_host_t *host_cl_host(void) {
    host_cl_api.size = (uint32_t)sizeof host_cl_api;
    host_cl_api.nodes = host_cl_env_nodes();
    host_cl_api.kernel_id = host_cl_kernel_id;
    host_cl_api.kernel_fn = host_cl_kernel_fn;
    host_cl_api.tile_bytes_max = host_cl_tile_max;
    host_cl_api.node = getenv("FASCON_SPE_NODE");
    host_cl_api.program = host_cl_program();
    return &host_cl_api;
}

/* ── PPE: ノードを立てる / the PPE: starting the nodes ── */
#if defined(_WIN32)
static DWORD WINAPI host_cl_node_thread(LPVOID p) {
    host_cl_io *io = (host_cl_io *)p;
    host_cl_io mine = *io;
    free(io);
    return (DWORD)host_cl_serve(mine);
}
#else
static void *host_cl_node_thread(void *p) {
    host_cl_io *io = (host_cl_io *)p;
    host_cl_io mine = *io;
    free(io);
    if (host_cl_serve(mine) != 0) host_cl_fatal("cluster: a node thread refused a tile");
    return NULL;
}
#endif
static void host_cl_spawn(host_cl_node *N, uint32_t k) {
#if defined(_WIN32)
    /* Windows: ノードはスレッド。向きごとに匿名のパイプ / Windows: the node is a thread, with one anonymous pipe per direction */
    HANDLE a_rd, a_wr, b_rd, b_wr;
    if (!CreatePipe(&a_rd, &a_wr, NULL, 0) || !CreatePipe(&b_rd, &b_wr, NULL, 0)) fascon_plat_kernel_panic(FASCON_PANIC_SPE, "cluster: cannot create the pipes of a node");
    host_cl_io *nio = (host_cl_io *)host_cl_alloc(sizeof *nio);
    nio->rd = a_rd;
    nio->wr = b_wr;
    N->io.rd = b_rd;
    N->io.wr = a_wr;
    N->thread = CreateThread(NULL, 0, host_cl_node_thread, nio, 0, NULL);
    if (N->thread == NULL) fascon_plat_kernel_panic(FASCON_PANIC_SPE, "cluster: cannot create a node thread");
    host_cl_threads = 1;
    (void)k;
#else
    int sv[2];
    if (socketpair(AF_UNIX, SOCK_STREAM, 0, sv) != 0) fascon_plat_kernel_panic(FASCON_PANIC_SPE, "cluster: cannot create the socket pair of a node");
    (void)fcntl(sv[0], F_SETFD, FD_CLOEXEC);
#if defined(SO_NOSIGPIPE)
    {
        int one = 1;
        (void)setsockopt(sv[0], SOL_SOCKET, SO_NOSIGPIPE, &one, sizeof one);
    }
#endif
    N->io.rd = sv[0];
    N->io.wr = sv[0];
    const char *mode = getenv("FASCON_CLUSTER_MODE");
    const char *exe = host_cl_program();
    if ((mode != NULL && strcmp(mode, "threads") == 0) || exe[0] == '\0') {
        (void)fcntl(sv[1], F_SETFD, FD_CLOEXEC);
        host_cl_io *nio = (host_cl_io *)host_cl_alloc(sizeof *nio);
        nio->rd = sv[1];
        nio->wr = sv[1];
        pthread_t th;
        if (pthread_create(&th, NULL, host_cl_node_thread, nio) != 0) fascon_plat_kernel_panic(FASCON_PANIC_SPE, "cluster: cannot create a node thread");
        pthread_detach(th);
        N->pid = 0;
        host_cl_threads = 1;
        return;
    }
    /* 同じプログラムを FASCON_SPE_NODE=fd:<番号> で起動し直す（標準入力・出力は /dev/null、標準エラーは共有） / start the same
     * program again with FASCON_SPE_NODE=fd:<number> (stdin and stdout are /dev/null, stderr is shared) */
    size_t ne = 0u;
    while (environ[ne] != NULL) ne++;
    char **envp = (char **)host_cl_alloc((ne + 3u) * sizeof *envp);
    size_t j = 0u;
    for (size_t i = 0u; i < ne; i++) {
        if (strncmp(environ[i], "FASCON_SPE_NODE=", 16u) != 0 && strncmp(environ[i], "FASCON_SPE_NODE_INDEX=", 22u) != 0) envp[j++] = environ[i];
    }
    char node_var[48], index_var[48];
    snprintf(node_var, sizeof node_var, "FASCON_SPE_NODE=fd:%d", sv[1]);
    snprintf(index_var, sizeof index_var, "FASCON_SPE_NODE_INDEX=%u", (unsigned)k);
    envp[j++] = node_var;
    envp[j++] = index_var;
    envp[j] = NULL;
    posix_spawn_file_actions_t fa;
    posix_spawn_file_actions_init(&fa);
    posix_spawn_file_actions_addopen(&fa, 0, "/dev/null", O_RDONLY, 0);
    posix_spawn_file_actions_addopen(&fa, 1, "/dev/null", O_WRONLY, 0);
    char *argv[2];
    argv[0] = (char *)exe;
    argv[1] = NULL;
    pid_t pid = 0;
    const int rc = posix_spawn(&pid, exe, &fa, NULL, argv, envp);
    posix_spawn_file_actions_destroy(&fa);
    free(envp);
    close(sv[1]);
    if (rc != 0) fascon_plat_kernel_panic(FASCON_PANIC_SPE, "cluster: cannot start a node process");
    N->pid = pid;
#endif
}

/* 送りのスレッド: 窓に空きがあればチャンクかタイルを 1 つ取って送る / the sending thread: when the window has room, take one
 * chunk or tile and send it */
#if defined(_WIN32)
static DWORD WINAPI host_cl_send_thread(LPVOID p)
#else
static void *host_cl_send_thread(void *p)
#endif
{
    host_cl_node *N = (host_cl_node *)p;
    HOST_ACC_LOCK();
    for (;;) {
        while (!host_cl_stop && !(N->ftail - N->fhead < HOST_CL_WINDOW && (host_cl_qh != host_cl_qt || (host_cl_grp != NULL && host_cl_grp->next < host_cl_grp->n)))) HOST_ACC_WAIT(host_acc_work);
        if (host_cl_stop) break;
        host_cl_job j;
        if (host_cl_qh != host_cl_qt) {
            j = host_cl_q[host_cl_qh % HOST_CL_QUEUE];
            host_cl_qh++;
        } else {
            memset(&j, 0, sizeof j);
            j.group = host_cl_grp;
            j.item = host_cl_grp->next++;
            j.kernel = host_cl_grp->t->kernel;
            j.arg = j.item;
        }
        const uint32_t slot = N->ftail % HOST_CL_WINDOW;
        N->fly[slot] = j;
        N->ftail++;
        HOST_ACC_BROADCAST(host_acc_done); /* 列に空きができた / room in the queue */
        HOST_ACC_UNLOCK();
        const unsigned char *payload = j.mem;
        if (j.group != NULL) {
            /* タイルを詰め、その長さを窓の記録へ（結果の長さの検査に使う。送る前に書くので受けのスレッドは必ず見る） / pack the
             * tile and record its length in the window (checked against the result; written before sending, so the
             * receiving thread always sees it) */
            j.bytes = (uint64_t)j.group->t->pack(j.group->ctx, j.item, N->sbuf, (size_t)HOST_CL_HOST_TILE_MAX);
            j.arg = j.bytes; /* 装置の層のタイルの arg はバイト数（ノードが形を確かめる） / the arg of a device-layer tile is its byte count (the node checks the shape) */
            payload = N->sbuf;
            HOST_ACC_LOCK();
            N->fly[slot].bytes = j.bytes;
            N->fly[slot].arg = j.arg;
            HOST_ACC_UNLOCK();
        }
        host_cl_hdr h;
        h.magic = HOST_CL_MAGIC;
        h.kind = HOST_CL_TILE;
        h.seq = j.seq;
        h.kernel = j.kernel;
        h.arg = j.arg;
        h.bytes = j.bytes;
        if (host_cl_write(N->io, &h, sizeof h) != 0 || host_cl_write(N->io, payload, (size_t)h.bytes) != 0) host_cl_fatal("cluster: a node does not take tiles any more");
        HOST_ACC_LOCK();
        N->fly[slot].sent = 1;
        HOST_ACC_BROADCAST(host_acc_done);
        N->tiles++;
        N->bytes_out += h.bytes;
    }
    HOST_ACC_UNLOCK();
#if defined(_WIN32)
    return 0;
#else
    return NULL;
#endif
}
/* 受けのスレッド: 結果は送った順に返る。チャンクはメインメモリへそのまま、タイルは詰め方の unpack で戻す / the receiving
 * thread: results come back in the order sent. Chunks go straight to main memory, tiles back through the unpack of their
 * tiler */
#if defined(_WIN32)
static DWORD WINAPI host_cl_recv_main(LPVOID p)
#else
static void *host_cl_recv_main(void *p)
#endif
{
    host_cl_node *N = (host_cl_node *)p;
    for (;;) {
        host_cl_hdr h;
        if (host_cl_read(N->io, &h, sizeof h) != 0) {
            if (__atomic_load_n(&host_cl_stop, __ATOMIC_ACQUIRE)) break;
            host_cl_fatal("cluster: a node closed its connection");
        }
        HOST_ACC_LOCK();
        const int any = N->ftail != N->fhead;
        /* 結果は送り終えた後にしか届かないが、送りのスレッドが送りの関数から戻るのを待ってから書く（メモリの順序をはっきりさせる）
         * a result can only arrive after the tile was sent; still wait until the sending thread has returned from its send
         * before writing (makes the memory ordering explicit) */
        while (any && !N->fly[N->fhead % HOST_CL_WINDOW].sent) HOST_ACC_WAIT(host_acc_done);
        const host_cl_job j = N->fly[N->fhead % HOST_CL_WINDOW];
        HOST_ACC_UNLOCK();
        if (h.magic != HOST_CL_MAGIC || h.kind == HOST_CL_REFUSED || !any || h.seq != j.seq || h.kernel != j.kernel) host_cl_fatal("cluster: a node refused a tile or answered out of order");
        if (h.bytes != j.bytes) host_cl_fatal("cluster: a result of the wrong size");
        if (j.group != NULL) {
            if (host_cl_read(N->io, N->rbuf, (size_t)h.bytes) != 0) host_cl_fatal("cluster: a node closed its connection");
            j.group->t->unpack(j.group->ctx, j.item, N->rbuf);
        } else if (host_cl_read(N->io, j.mem, (size_t)h.bytes) != 0) {
            host_cl_fatal("cluster: a node closed its connection");
        }
        HOST_ACC_LOCK();
        N->fhead++;
        N->bytes_in += h.bytes;
        if (j.group != NULL) {
            j.group->left--;
        } else {
            __atomic_store_n(&host_acc_spe_done[j.seq % HOST_ACC_SPE_RING], j.seq, __ATOMIC_RELEASE);
            host_acc_spe_pending--;
        }
        HOST_ACC_BROADCAST(host_acc_done);
        HOST_ACC_BROADCAST(host_acc_work); /* 窓に空きができた / room in the window */
        HOST_ACC_UNLOCK();
    }
#if defined(_WIN32)
    return 0;
#else
    return NULL;
#endif
}
/* 終了時: 積んだチャンクとタイルを終えてから、ノードへ終わりを知らせて待つ / at exit: finish the queued chunks and tiles,
 * then tell the nodes to stop and wait for them */
static void host_cl_shutdown(void) {
    if (__atomic_load_n(&host_cl_broken, __ATOMIC_ACQUIRE)) return; /* 止まる途中: ノードは接続が切れたのを読んで終わる / stopping: the nodes read the dropped connection and end */
    HOST_ACC_LOCK();
    while (host_acc_spe_pending != 0u || host_cl_grp != NULL) HOST_ACC_WAIT(host_acc_done);
    __atomic_store_n(&host_cl_stop, 1, __ATOMIC_RELEASE);
    HOST_ACC_BROADCAST(host_acc_work);
    HOST_ACC_UNLOCK();
    /* 先に全部のノードへ終わりを送ってから待つ（ノードは並んで終われる） / send the end to every node first, then wait
     * (the nodes can finish side by side) */
    for (uint32_t i = 0u; i < host_cl_n; i++) {
        host_cl_node *N = &host_cl_nodes[i];
#if defined(_WIN32)
        CloseHandle(N->io.wr); /* ノードの受けが終わりを読む / the node's receiver reads the end */
        N->io.wr = NULL;
#else
        shutdown(N->io.wr, SHUT_WR);
#endif
    }
    for (uint32_t i = 0u; i < host_cl_n; i++) {
        host_cl_node *N = &host_cl_nodes[i];
#if defined(_WIN32)
        WaitForSingleObject(N->thread, INFINITE);
        CloseHandle(N->thread);
#else
        if (N->pid > 0) {
            int st = 0;
            while (waitpid(N->pid, &st, 0) < 0 && errno == EINTR) {
            }
        }
#endif
    }
    if (host_acc_stats() && host_cl_n > 0u) {
        uint64_t t = 0u, bo = 0u, bi = 0u;
        for (uint32_t i = 0u; i < host_cl_n; i++) {
            t += host_cl_nodes[i].tiles;
            bo += host_cl_nodes[i].bytes_out;
            bi += host_cl_nodes[i].bytes_in;
        }
        fprintf(stderr, "[host] cluster: %u node %s (window %u, double-buffered), %llu tile(s) = %llu B out / %llu B in, %llu tiled run(s) of %llu tile(s);", (unsigned)host_cl_n, host_cl_threads ? "thread(s) over " HOST_CL_LINK : "process(es) over socket pairs", (unsigned)HOST_CL_WINDOW, (unsigned long long)t, (unsigned long long)bo, (unsigned long long)bi, (unsigned long long)host_cl_groups, (unsigned long long)host_cl_items);
        for (uint32_t i = 0u; i < host_cl_n; i++) fprintf(stderr, " node %u: %llu", (unsigned)i, (unsigned long long)host_cl_nodes[i].tiles);
        fprintf(stderr, "\n");
    }
}
static void host_cl_start(void) {
    if (__atomic_load_n(&host_cl_started, __ATOMIC_ACQUIRE)) return;
    HOST_ACC_LOCK();
    if (!host_cl_started) {
        host_cl_n = host_cl_env_nodes();
        for (uint32_t k = 0u; k < host_cl_n; k++) {
            host_cl_node *N = &host_cl_nodes[k];
            N->sbuf = (unsigned char *)host_cl_alloc((size_t)HOST_CL_HOST_TILE_MAX + 16u);
            N->rbuf = (unsigned char *)host_cl_alloc((size_t)HOST_CL_HOST_TILE_MAX + 16u);
            host_cl_spawn(N, k);
#if defined(_WIN32)
            HANDLE ts = CreateThread(NULL, 0, host_cl_send_thread, N, 0, NULL), tr = CreateThread(NULL, 0, host_cl_recv_main, N, 0, NULL);
            if (ts == NULL || tr == NULL) fascon_plat_kernel_panic(FASCON_PANIC_SPE, "cluster: cannot create the I/O threads of a node");
            CloseHandle(ts);
            CloseHandle(tr);
#else
            pthread_t ts, tr;
            if (pthread_create(&ts, NULL, host_cl_send_thread, N) != 0 || pthread_create(&tr, NULL, host_cl_recv_main, N) != 0) fascon_plat_kernel_panic(FASCON_PANIC_SPE, "cluster: cannot create the I/O threads of a node");
            pthread_detach(ts);
            pthread_detach(tr);
#endif
            N->up = 1;
        }
        atexit(host_cl_shutdown);
        __atomic_store_n(&host_cl_started, 1, __ATOMIC_RELEASE);
    }
    HOST_ACC_UNLOCK();
}
/* チャンク 1 つをノードへ（引換券は仮想 SPE と同じ番号の輪） / one chunk to a node (fences share the ring of the virtual
 * SPEs) */
static int host_cl_dispatch(void *mem, size_t bytes, fascon_spe_kernel_fn fn, uint64_t arg, uint64_t *out_fence) {
    const uint64_t id = host_cl_kernel_id(fn);
    if (id == FASCON_SPE_NO_KERNEL) return -1;
    host_cl_start();
    HOST_ACC_LOCK();
    while (host_acc_spe_issued >= HOST_ACC_SPE_RING && __atomic_load_n(&host_acc_spe_done[(host_acc_spe_issued + 1u) % HOST_ACC_SPE_RING], __ATOMIC_ACQUIRE) + HOST_ACC_SPE_RING < host_acc_spe_issued + 1u) HOST_ACC_WAIT(host_acc_done);
    while (host_cl_qt - host_cl_qh >= HOST_CL_QUEUE) HOST_ACC_WAIT(host_acc_done);
    const uint64_t seq = ++host_acc_spe_issued;
    host_acc_spe_pending++;
    host_cl_job j;
    memset(&j, 0, sizeof j);
    j.seq = seq;
    j.kernel = id;
    j.arg = arg;
    j.mem = (unsigned char *)mem;
    j.bytes = (uint64_t)bytes;
    host_cl_q[host_cl_qt % HOST_CL_QUEUE] = j;
    host_cl_qt++;
    HOST_ACC_BROADCAST(host_acc_work);
    HOST_ACC_UNLOCK();
    *out_fence = seq;
    return 0;
}
/* ノードの役: FASCON_SPE_NODE が付いていれば、プログラムの代わりにタイルを受けて返し、そのまま終わる（main の最初に呼ぶ）
 * the node role: with FASCON_SPE_NODE set, serve tiles instead of running the program, then exit (called first in main) */
static void host_cl_node_check(void) {
    const char *node = getenv("FASCON_SPE_NODE");
    if (node == NULL || *node == '\0') return;
    const char *lib = getenv("FASCON_SPE_LIB");
    int rc;
    if (lib != NULL && *lib != '\0') {
        host_acc_lib h = host_acc_open(lib);
        fascon_spe_cluster_node_main_fn nm = h != NULL ? (fascon_spe_cluster_node_main_fn)host_acc_sym(h, "fascon_spe_cluster_node_main") : NULL;
        if (nm == NULL) {
            fprintf(stderr, "[host] cluster: FASCON_SPE_NODE=%s needs FASCON_SPE_LIB=%s to export fascon_spe_cluster_node_main\n", node, lib);
            fflush(stderr);
            _exit(2);
        }
        rc = nm(host_cl_host());
    } else {
#if defined(_WIN32)
        fprintf(stderr, "[host] cluster: FASCON_SPE_NODE=%s: the built-in node processes are POSIX only (Windows runs node threads); use a FASCON_SPE_LIB plugin\n", node);
        rc = 2;
#else
        if (strncmp(node, "fd:", 3u) != 0) {
            fprintf(stderr, "[host] cluster: FASCON_SPE_NODE=%s: the built-in nodes take fd:<n> (or set FASCON_SPE_LIB to a plugin)\n", node);
            rc = 2;
        } else {
            host_cl_io io;
            io.rd = io.wr = (int)strtol(node + 3, NULL, 10);
            rc = host_cl_serve(io);
            if (host_acc_stats()) {
                const char *ix = getenv("FASCON_SPE_NODE_INDEX");
                fprintf(stderr, "[host] cluster node %s (pid %ld): %llu tile(s) served\n", ix != NULL ? ix : "?", (long)getpid(), (unsigned long long)__atomic_load_n(&host_cl_served, __ATOMIC_RELAXED));
            }
        }
#endif
    }
    fflush(stderr);
    _exit(rc);
}
/* 並列 for を計算ノードで（bind_spe のタイル）: プラグインがあればそちらへ波ごとに、無ければ組み込みのノードへ / a parallel
 * for on compute nodes (bind_spe tiles): in waves to a plugin when there is one, else to the built-in nodes */
static void host_spe_load(void);
static FASCON_MAYBE_UNUSED void host_cl_parallel(uint64_t n, const host_cl_tiler *t, void *ctx, uint32_t arena_id) {
    if (n == 0u) return;
    host_spe_load();
    if (host_spe_be.on) {
        enum { WAVE = 16 };
        static unsigned char *bufs[WAVE];
        static int busy;
        uint64_t fences[WAVE];
        HOST_ACC_LOCK();
        while (busy) HOST_ACC_WAIT(host_acc_done);
        busy = 1;
        HOST_ACC_UNLOCK();
        const fascon_spe_kernel_fn fn = host_cl_kernel_fn(t->kernel);
        for (uint64_t base = 0u; base < n; base += WAVE) {
            const uint32_t m = (uint32_t)(n - base < WAVE ? n - base : WAVE);
            for (uint32_t j = 0u; j < m; j++) {
                if (bufs[j] == NULL) bufs[j] = (unsigned char *)host_cl_alloc((size_t)HOST_CL_HOST_TILE_MAX + 16u);
                const size_t len = t->pack(ctx, base + j, bufs[j], (size_t)HOST_CL_HOST_TILE_MAX);
                fences[j] = 0u;
                if (host_spe_be.dispatch(arena_id, j, fn, bufs[j], len, (uint64_t)len, &fences[j]) != 0) fascon_plat_kernel_panic(FASCON_PANIC_SPE, "cluster: the plugin cannot take a tile");
            }
            for (uint32_t j = 0u; j < m; j++) {
                if (fences[j] != 0u) host_spe_be.wait(fences[j]);
                t->unpack(ctx, base + j, bufs[j]);
            }
        }
        HOST_ACC_LOCK();
        busy = 0;
        host_cl_groups++;
        host_cl_items += n;
        HOST_ACC_BROADCAST(host_acc_done);
        HOST_ACC_UNLOCK();
        return;
    }
    host_cl_start();
    host_cl_group g;
    g.t = t;
    g.ctx = ctx;
    g.n = n;
    g.next = 0u;
    g.left = n;
    HOST_ACC_LOCK();
    while (host_cl_grp != NULL) HOST_ACC_WAIT(host_acc_done);
    host_cl_grp = &g;
    host_cl_groups++;
    host_cl_items += n;
    HOST_ACC_BROADCAST(host_acc_work);
    while (g.left != 0u) HOST_ACC_WAIT(host_acc_done);
    host_cl_grp = NULL;
    HOST_ACC_BROADCAST(host_acc_done);
    HOST_ACC_BROADCAST(host_acc_work);
    HOST_ACC_UNLOCK();
}
#endif /* FASCON2_SPE_CLUSTER */

/* FASCON_SPE_LIB: 外部の SPE エンジン（FPGA・スーパーコンピュータの分散エンジンなど）を読み込む（最初の dispatch で 1 回）
 * FASCON_SPE_LIB: load an external SPE engine (an FPGA, a distributed supercomputer engine, ...) once, at the first dispatch */
static void host_spe_load(void) {
    if (__atomic_load_n(&host_spe_be.checked, __ATOMIC_ACQUIRE)) return;
    /* 止める理由は錠を放してから出す（終了時の後始末が同じ錠を取るので、持ったまま止めると固まる） / the stop happens after the
     * lock is released (the clean-up at exit takes the same lock, so stopping while holding it would hang) */
    const char *why = NULL;
    HOST_ACC_LOCK();
    if (!host_spe_be.checked) {
        const char *path = getenv("FASCON_SPE_LIB");
        if (path != NULL && *path != '\0') {
            host_acc_lib h = host_acc_open(path);
            if (h == NULL) {
                fprintf(stderr, "[host] spe: cannot load FASCON_SPE_LIB=%s: %s\n", path, host_acc_dlerror());
                why = "spe: the library of FASCON_SPE_LIB could not be loaded";
            } else {
                uint32_t (*ver)(void) = (uint32_t (*)(void))host_acc_sym(h, "fascon_accel_plugin_abi_version");
                host_spe_be.dispatch = (host_spe_dispatch_fn)host_acc_sym(h, "fascon_plat_spe_dispatch");
                host_spe_be.poll = (host_spe_poll_fn)host_acc_sym(h, "fascon_plat_spe_poll");
                host_spe_be.wait = (host_spe_wait_fn)host_acc_sym(h, "fascon_plat_spe_wait");
                if (ver != NULL && ver() != FASCON_ACCEL_ABI_VERSION) {
                    fprintf(stderr, "[host] spe: FASCON_SPE_LIB=%s speaks plugin ABI version %u; this host speaks version %u (include/fascon_accel_abi.h)\n", path, (unsigned)ver(), (unsigned)FASCON_ACCEL_ABI_VERSION);
                    why = "spe: the library of FASCON_SPE_LIB has another ABI version";
                } else if (ver == NULL || host_spe_be.dispatch == NULL || host_spe_be.poll == NULL || host_spe_be.wait == NULL) {
                    fprintf(stderr, "[host] spe: FASCON_SPE_LIB=%s must export fascon_accel_plugin_abi_version, fascon_plat_spe_dispatch, fascon_plat_spe_poll and fascon_plat_spe_wait\n", path);
                    why = "spe: the library of FASCON_SPE_LIB lacks functions";
                } else {
                    host_spe_be.on = 1;
                    fprintf(stderr, "[host] spe: FASCON_SPE_LIB=%s (spe_arena chunks go to this library)\n", path);
#if defined(HOST_CL_ON)
                    /* --target cluster: クラスタのプラグインにカーネルの番号の道具を渡す（任意の公開関数。無ければ今までどおり。
                     * 最初の dispatch より前に） / --target cluster: hand a cluster plugin the kernel-number tools (an optional
                     * export; without it nothing changes; before the first dispatch) */
                    fascon_spe_cluster_attach_fn at = (fascon_spe_cluster_attach_fn)host_acc_sym(h, "fascon_spe_cluster_attach");
                    if (at != NULL) at(host_cl_host());
#endif
                }
            }
        }
        __atomic_store_n(&host_spe_be.checked, 1, __ATOMIC_RELEASE);
    }
    HOST_ACC_UNLOCK();
    if (why != NULL) fascon_plat_kernel_panic(FASCON_PANIC_SPE, why);
}
int fascon_plat_spe_dispatch(uint32_t arena_id, uint32_t slot_idx, void (*kernel_fn)(void *, uint64_t), void *main_mem_ptr, size_t chunk_bytes, uint64_t arg, uint64_t *out_fence) {
    host_spe_load();
    if (host_spe_be.on) return host_spe_be.dispatch(arena_id, slot_idx, kernel_fn, main_mem_ptr, chunk_bytes, arg, out_fence);
#if defined(HOST_CL_ON)
    /* --target cluster: チャンクを計算ノードへ（表に無い関数だけ、この機械の仮想 SPE で） / --target cluster: the chunk goes to a
     * compute node (only a function missing from the table stays on this machine's virtual SPEs) */
    if (host_cl_dispatch(main_mem_ptr, chunk_bytes, kernel_fn, arg, out_fence) == 0) return 0;
#endif
    (void)arena_id;
    (void)slot_idx;
    (void)chunk_bytes;
    host_acc_pool_start();
    HOST_ACC_LOCK();
    /* 番号の輪の場所の前の持ち主（番号 - RING）が終わるまで待つ（poll が取り違えないように） / wait until the previous owner
     * of the ring entry (number - RING) has finished, so poll never mistakes one for the other */
    while (host_acc_spe_issued >= HOST_ACC_SPE_RING && __atomic_load_n(&host_acc_spe_done[(host_acc_spe_issued + 1u) % HOST_ACC_SPE_RING], __ATOMIC_ACQUIRE) + HOST_ACC_SPE_RING < host_acc_spe_issued + 1u) HOST_ACC_WAIT(host_acc_done);
    const uint64_t seq = ++host_acc_spe_issued;
    host_acc_spe_pending++;
    host_acc_task t = { 0u, kernel_fn, main_mem_ptr, arg, seq, NULL };
    host_acc_put(&t);
    HOST_ACC_UNLOCK();
    *out_fence = seq;
    return 0;
}
int fascon_plat_spe_poll(uint64_t fence) {
    if (host_spe_be.on) return host_spe_be.poll(fence);
    return __atomic_load_n(&host_acc_spe_done[fence % HOST_ACC_SPE_RING], __ATOMIC_ACQUIRE) >= fence;
}
void fascon_plat_spe_wait(uint64_t fence) {
    if (host_spe_be.on) {
        host_spe_be.wait(fence);
        return;
    }
    if (fascon_plat_spe_poll(fence)) return;
    HOST_ACC_LOCK();
    while (__atomic_load_n(&host_acc_spe_done[fence % HOST_ACC_SPE_RING], __ATOMIC_ACQUIRE) < fence) HOST_ACC_WAIT(host_acc_done);
    HOST_ACC_UNLOCK();
}
#endif /* FASCON2_SPE */

/* ───────────── 光・量子のエンジン（photonic_arena / quantum_arena） / the photonic and quantum engines ───────────── */
#if defined(F20_ACCEL_LIVE)
#define HOST_ACC_ARENAS 32u
#define HOST_ACC_NONE 0xFFFFFFFFu
#define HOST_ACC_JOBBUF 64u

/* ── 乱数と数学（C ライブラリを使わない: OS・CPU が違っても同じビット） / randomness and math (no C library: the same bits
 *    on every OS and CPU) ── */
static uint64_t host_acc_next(uint64_t *s) {
    uint64_t z = (*s += 0x9E3779B97F4A7C15ull);
    z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9ull;
    z = (z ^ (z >> 27)) * 0x94D049BB133111EBull;
    return z ^ (z >> 31);
}
static double host_acc_uniform(uint64_t *s) { return (double)(host_acc_next(s) >> 11) * (1.0 / 9007199254740992.0); }
static double host_acc_sqrt(double x) {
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
static void host_acc_sincos(double x, double *s, double *c) {
    const double two_pi = 6.283185307179586476925, half_pi = 1.570796326794896619231;
    if (!(x == x) || x > 1e15 || x < -1e15) {
        *s = 0.0;
        *c = 1.0;
        return;
    }
    double k = x / two_pi;
    k = (double)(int64_t)(k + (k >= 0.0 ? 0.5 : -0.5));
    const double y = x - k * two_pi;
    const double q = y / half_pi;
    const int64_t n = (int64_t)(q + (q >= 0.0 ? 0.5 : -0.5));
    const double t = y - (double)n * half_pi, t2 = t * t;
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
/* e^x（ln 2 で縮めてからテイラー級数） / e^x (reduced by ln 2, then a Taylor series) */
static double host_acc_exp(double x) {
    if (x < -745.0) return 0.0;
    if (x > 709.0) x = 709.0;
    const double ln2 = 0.6931471805599453094172;
    const double kf = (double)(int64_t)(x / ln2 + (x >= 0.0 ? 0.5 : -0.5));
    const double r = x - kf * ln2;
    double sum = 1.0, term = 1.0;
    for (int n = 1; n < 22; n++) {
        term *= r / (double)n;
        sum += term;
    }
    for (int64_t k = (int64_t)kf; k > 0; k--) sum *= 2.0;
    for (int64_t k = (int64_t)kf; k < 0; k++) sum *= 0.5;
    return sum;
}
/* ln x（x = m · 2^e、ln m = 2 artanh((m - 1) / (m + 1))） / ln x */
static double host_acc_log(double x) {
    if (!(x > 0.0)) return -745.0;
    const double ln2 = 0.6931471805599453094172;
    int e = 0;
    while (x > 1.4142135623730951) {
        x *= 0.5;
        e++;
    }
    while (x < 0.7071067811865476) {
        x *= 2.0;
        e--;
    }
    const double t = (x - 1.0) / (x + 1.0), t2 = t * t;
    double sum = 0.0, p = t;
    for (int n = 0; n < 30; n++) {
        sum += p / (double)(2 * n + 1);
        p *= t2;
    }
    return 2.0 * sum + (double)e * ln2;
}
/* 標準正規分布の 1 つ（ボックス＝ミュラー） / one standard normal sample (Box-Muller) */
static double host_acc_gauss(uint64_t *rng) {
    const double u1 = host_acc_uniform(rng), u2 = host_acc_uniform(rng);
    double s, c;
    host_acc_sincos(6.283185307179586 * u2, &s, &c);
    return host_acc_sqrt(-2.0 * host_acc_log(u1 > 0.0 ? u1 : 1e-300)) * c;
}
static uint64_t host_acc_seed_of(const char *env) {
    const char *e = getenv(env);
    if (e != NULL && *e != '\0') return (uint64_t)strtoull(e, NULL, 0);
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
    s = (uint64_t)pc.QuadPart ^ ((uint64_t)GetCurrentProcessId() << 32);
#endif
    return s ^ (uint64_t)time(NULL) * 0x9E3779B97F4A7C15ull ^ (uint64_t)clock();
}
static uint32_t host_acc_env_u32(const char *name, uint32_t def, uint32_t lo, uint32_t hi) {
    const char *e = getenv(name);
    uint32_t v = (e != NULL && *e != '\0') ? (uint32_t)strtoul(e, NULL, 10) : def;
    if (v < lo) v = lo;
    if (v > hi) v = hi;
    return v;
}
/* 1 つのセルの上限（ビット）と光の段の数（環境変数は最初に 1 回だけ読む） / the cell limit (bits) and the photonic levels
 * (environment variables are read once) */
static uint32_t host_acc_max_cell_bits(void) {
    static uint32_t v;
    uint32_t x = __atomic_load_n(&v, __ATOMIC_RELAXED);
    if (x == 0u) {
        x = host_acc_env_u32("FASCON_ACCEL_MAX_CELL_BITS", 20u, 2u, 28u);
        __atomic_store_n(&v, x, __ATOMIC_RELAXED);
    }
    return x;
}
static uint32_t host_opt_cut(void) {
    static uint32_t v;
    uint32_t x = __atomic_load_n(&v, __ATOMIC_RELAXED);
    if (x == 0u) {
        x = host_acc_env_u32("FASCON_PHOTONIC_CUTOFF", 4u, 2u, 16u);
        __atomic_store_n(&v, x, __ATOMIC_RELAXED);
    }
    return x;
}

/* ── 表の状態 / table state ── */
typedef struct {
    uint32_t nq;      /* 量子ビットの数 / qubits */
    uint32_t live;
    double *re, *im;  /* 2^nq 個 / 2^nq each */
    uint32_t *qubit;  /* ビット b の量子ビット（チャネル） / the qubit (channel) of bit b */
} host_qcell;
typedef struct {
    uint8_t kind;    /* 0 = 真空、1 = コヒーレント（α）、2 = Fock のセルの一員 / 0 = vacuum, 1 = coherent (α), 2 = member of a Fock cell */
    double are, aim; /* α */
} host_omode;
typedef struct {
    uint32_t nm;     /* モードの数 / modes */
    uint32_t live;
    double *re, *im; /* D^nm 個（位置 k のモードの桁 = (i / D^k) % D） / D^nm each (the digit of the mode at position k) */
    uint32_t *mode;  /* 位置 k のモード / the mode at position k */
} host_ocell;
typedef struct {
    int used;
    uint16_t domain;
    uint32_t capacity;
    uint32_t *cell_of; /* チャネル → セル（HOST_ACC_NONE = セル無し: |0> / 真空・コヒーレント） / channel -> cell (NONE = no cell) */
    uint32_t *pos_of;  /* チャネル → セルの中のビット・桁の位置 / channel -> its bit / digit position in the cell */
    host_omode *mode;  /* 光のモード / photonic modes */
    host_qcell *qc;    /* 量子のセル / quantum cells */
    host_ocell *oc;    /* 光の Fock セル / photonic Fock cells */
    uint32_t ncells, cap_cells;
    uint64_t rng;
    /* bind_spe */
    int tile;
    uint32_t tile_ls, tile_lanes;
    uint32_t tile_spe; /* 結び付けた spe_arena の番号（--target cluster のタイルの行き先の表） / the bound spe_arena number (the table cluster tiles name) */
    /* 数（FASCON_ACCEL_STATS） / counts */
    uint64_t flushes, cmds, fused, runs, chunks, merges, splits, maxcell, mvms;
    uint32_t mvm_b, mvm_t, mvm_w, mvm_modes;
} host_acc_arena;
static host_acc_arena host_acc_tab[2][HOST_ACC_ARENAS]; /* [domain - 1][arena_id] */

/* ── プラグイン（FASCON_PHOTONIC_LIB / FASCON_QPU_LIB） / plugins ── */
typedef void (*host_acc_init_fn)(uint16_t, uint32_t, uint32_t);
typedef void (*host_acc_flush_fn)(uint16_t, uint32_t, const f20_accel_cmd_t *, uint32_t, double *);
typedef void (*host_acc_release_fn)(uint16_t, uint32_t, uint32_t, uint32_t);
static struct {
    int checked, on;
    host_acc_init_fn init;
    host_acc_flush_fn flush_batch;
    host_acc_release_fn release_range;
} host_acc_be[2];
static void host_acc_load(uint16_t domain) {
    const uint32_t d = domain - 1u;
    if (__atomic_load_n(&host_acc_be[d].checked, __ATOMIC_ACQUIRE)) return;
    HOST_ACC_LOCK();
    if (!host_acc_be[d].checked) {
        const char *var = domain == FASCON_ACCEL_DOMAIN_PHOTONIC ? "FASCON_PHOTONIC_LIB" : "FASCON_QPU_LIB";
        const char *path = getenv(var);
        if (path != NULL && *path != '\0') {
            host_acc_lib h = host_acc_open(path);
            if (h == NULL) {
                fprintf(stderr, "[host] accel: cannot load %s=%s: %s\n", var, path, host_acc_dlerror());
                fascon_plat_kernel_panic(FASCON_PANIC_ACCEL, "accel: the plugin library could not be loaded");
            }
            uint32_t (*ver)(void) = (uint32_t (*)(void))host_acc_sym(h, "fascon_accel_plugin_abi_version");
            host_acc_be[d].init = (host_acc_init_fn)host_acc_sym(h, "fascon_plat_accel_init");
            host_acc_be[d].flush_batch = (host_acc_flush_fn)host_acc_sym(h, "fascon_plat_accel_flush_batch");
            host_acc_be[d].release_range = (host_acc_release_fn)host_acc_sym(h, "fascon_plat_accel_release_range");
            if (ver != NULL && ver() != FASCON_ACCEL_ABI_VERSION) {
                fprintf(stderr, "[host] accel: %s=%s speaks plugin ABI version %u; this host speaks version %u (include/fascon_accel_abi.h)\n", var, path, (unsigned)ver(), (unsigned)FASCON_ACCEL_ABI_VERSION);
                fascon_plat_kernel_panic(FASCON_PANIC_ACCEL, "accel: the plugin library has another ABI version");
            }
            if (ver == NULL || host_acc_be[d].init == NULL || host_acc_be[d].flush_batch == NULL || host_acc_be[d].release_range == NULL) {
                fprintf(stderr, "[host] accel: %s=%s must export fascon_accel_plugin_abi_version, fascon_plat_accel_init, fascon_plat_accel_flush_batch and fascon_plat_accel_release_range\n", var, path);
                fascon_plat_kernel_panic(FASCON_PANIC_ACCEL, "accel: the plugin library lacks functions");
            }
            host_acc_be[d].on = 1;
            fprintf(stderr, "[host] accel: %s=%s (%s channels, elements and reads go to this library)\n", var, path, domain == FASCON_ACCEL_DOMAIN_PHOTONIC ? "photonic" : "quantum");
        }
        __atomic_store_n(&host_acc_be[d].checked, 1, __ATOMIC_RELEASE);
    }
    HOST_ACC_UNLOCK();
}

static void *host_acc_calloc(size_t n, size_t sz) {
    void *p = calloc(n == 0u ? 1u : n, sz);
    if (p == NULL) fascon_plat_kernel_panic(FASCON_PANIC_ACCEL, "accel: out of memory for a cell");
    return p;
}
static void host_acc_arena_open(host_acc_arena *A, uint16_t domain, uint32_t capacity, uint64_t seed) {
    memset(A, 0, sizeof *A);
    A->used = 1;
    A->domain = domain;
    A->capacity = capacity;
    A->cell_of = (uint32_t *)host_acc_calloc(capacity, sizeof(uint32_t));
    A->pos_of = (uint32_t *)host_acc_calloc(capacity, sizeof(uint32_t));
    for (uint32_t c = 0u; c < capacity; c++) A->cell_of[c] = HOST_ACC_NONE;
    A->cap_cells = capacity;
    if (domain == FASCON_ACCEL_DOMAIN_QUANTUM) {
        A->qc = (host_qcell *)host_acc_calloc(capacity, sizeof(host_qcell));
    } else {
        A->oc = (host_ocell *)host_acc_calloc(capacity, sizeof(host_ocell));
        A->mode = (host_omode *)host_acc_calloc(capacity, sizeof(host_omode));
    }
    A->rng = seed;
}
static host_acc_arena *host_acc_get(uint16_t domain, uint32_t arena_id) {
    if ((domain != FASCON_ACCEL_DOMAIN_PHOTONIC && domain != FASCON_ACCEL_DOMAIN_QUANTUM) || arena_id >= HOST_ACC_ARENAS) fascon_plat_kernel_panic(FASCON_PANIC_ACCEL, "accel: an unknown domain or table number (the built-in engine holds 32 tables per domain)");
    host_acc_arena *A = &host_acc_tab[domain - 1u][arena_id];
    if (!A->used) fascon_plat_kernel_panic(FASCON_PANIC_ACCEL, "accel: a table used before fascon_plat_accel_init");
    return A;
}
static uint32_t host_acc_new_cell(host_acc_arena *A) {
    for (uint32_t c = 0u; c < A->ncells; c++) {
        if (A->domain == FASCON_ACCEL_DOMAIN_QUANTUM ? !A->qc[c].live : !A->oc[c].live) return c;
    }
    if (A->ncells == A->cap_cells) fascon_plat_kernel_panic(FASCON_PANIC_ACCEL, "accel: too many cells");
    return A->ncells++;
}
static void host_acc_report_all(void);

void fascon_plat_accel_init(uint16_t domain, uint32_t arena_id, uint32_t capacity) {
    if (domain != FASCON_ACCEL_DOMAIN_PHOTONIC && domain != FASCON_ACCEL_DOMAIN_QUANTUM) fascon_plat_kernel_panic(FASCON_PANIC_ACCEL, "accel: an unknown domain");
    host_acc_load(domain);
    if (host_acc_be[domain - 1u].on) {
        host_acc_be[domain - 1u].init(domain, arena_id, capacity);
        return;
    }
    if (arena_id >= HOST_ACC_ARENAS) fascon_plat_kernel_panic(FASCON_PANIC_ACCEL, "accel: an unknown table number (the built-in engine holds 32 tables per domain)");
    host_acc_arena *A = &host_acc_tab[domain - 1u][arena_id];
    if (A->used) return;
    const uint64_t seed = host_acc_seed_of(domain == FASCON_ACCEL_DOMAIN_PHOTONIC ? "FASCON_PHOTONIC_SEED" : "FASCON_QPU_SEED");
    host_acc_arena_open(A, domain, capacity, seed + 0x632BE59BD9B4E019ull * (uint64_t)(arena_id + 1u));
    static int reported;
    HOST_ACC_LOCK();
    if (!reported && host_acc_stats()) {
        reported = 1;
        atexit(host_acc_report_all);
    }
    HOST_ACC_UNLOCK();
}

/* ═══════ 量子のセル分割エンジン / the quantum cell-partitioning engine ═══════ */
/* 1 量子ビットのゲートの 2x2（行優先の複素数: m[0..3] = 実部、m[4..7] = 虚部） / the 2x2 of a one-qubit gate (row-major
 * complex: m[0..3] real parts, m[4..7] imaginary parts) */
static int host_q_matrix(uint32_t id, double p0, double p1, double p2, double m[8]) {
    const double r2 = 0.70710678118654752440;
    double s, c;
    for (int k = 0; k < 8; k++) m[k] = 0.0;
    switch (id) {
    case FASCON_QUANTUM_H: m[0] = r2; m[1] = r2; m[2] = r2; m[3] = -r2; return 1;
    case FASCON_QUANTUM_X: m[1] = 1.0; m[2] = 1.0; return 1;
    case FASCON_QUANTUM_Y: m[5] = -1.0; m[6] = 1.0; return 1;
    case FASCON_QUANTUM_Z: m[0] = 1.0; m[3] = -1.0; return 1;
    case FASCON_QUANTUM_S: m[0] = 1.0; m[7] = 1.0; return 1;
    case FASCON_QUANTUM_SDG: m[0] = 1.0; m[7] = -1.0; return 1;
    case FASCON_QUANTUM_T: m[0] = 1.0; m[3] = r2; m[7] = r2; return 1;
    case FASCON_QUANTUM_TDG: m[0] = 1.0; m[3] = r2; m[7] = -r2; return 1;
    case FASCON_QUANTUM_RX: host_acc_sincos(p0 * 0.5, &s, &c); m[0] = c; m[3] = c; m[5] = -s; m[6] = -s; return 1;
    case FASCON_QUANTUM_RY: host_acc_sincos(p0 * 0.5, &s, &c); m[0] = c; m[1] = -s; m[2] = s; m[3] = c; return 1;
    case FASCON_QUANTUM_RZ: host_acc_sincos(p0 * 0.5, &s, &c); m[0] = c; m[4] = -s; m[3] = c; m[7] = s; return 1;
    case FASCON_QUANTUM_P: host_acc_sincos(p0, &s, &c); m[0] = 1.0; m[3] = c; m[7] = s; return 1;
    case FASCON_QUANTUM_U3: {
        /* U3(θ, φ, λ) = [[cos θ/2, -e^(iλ) sin θ/2], [e^(iφ) sin θ/2, e^(i(φ+λ)) cos θ/2]] */
        double st, ct, sp, cp, sl, cl, spl, cpl;
        host_acc_sincos(p0 * 0.5, &st, &ct);
        host_acc_sincos(p1, &sp, &cp);
        host_acc_sincos(p2, &sl, &cl);
        host_acc_sincos(p1 + p2, &spl, &cpl);
        m[0] = ct;
        m[1] = -cl * st;
        m[5] = -sl * st;
        m[2] = cp * st;
        m[6] = sp * st;
        m[3] = cpl * ct;
        m[7] = spl * ct;
        return 1;
    }
    default: return 0;
    }
}
/* 2 量子ビットのゲート: 制御つきの 2x2（CX = X、CY = Y、CZ = Z、CP = P(θ)、CRZ = RZ(θ)）。SWAP は別 / two-qubit gates: a
 * controlled 2x2 (CX = X, CY = Y, CZ = Z, CP = P(θ), CRZ = RZ(θ)); SWAP is separate */
static int host_q_ctrl(uint32_t id, double p0, double m[8]) {
    switch (id) {
    case FASCON_QUANTUM_CX: return host_q_matrix(FASCON_QUANTUM_X, 0.0, 0.0, 0.0, m);
    case FASCON_QUANTUM_CY: return host_q_matrix(FASCON_QUANTUM_Y, 0.0, 0.0, 0.0, m);
    case FASCON_QUANTUM_CZ: return host_q_matrix(FASCON_QUANTUM_Z, 0.0, 0.0, 0.0, m);
    case FASCON_QUANTUM_CP: return host_q_matrix(FASCON_QUANTUM_P, p0, 0.0, 0.0, m);
    case FASCON_QUANTUM_CRZ: return host_q_matrix(FASCON_QUANTUM_RZ, p0, 0.0, 0.0, m);
    default: return 0;
    }
}
/* 量子ビット q のセル（無ければ |0> の 1 量子ビットのセルを作る） / the cell of qubit q (a one-qubit cell in |0> is made when
 * there is none) */
static uint32_t host_q_cell(host_acc_arena *A, uint32_t q) {
    if (q >= A->capacity) fascon_plat_kernel_panic(FASCON_PANIC_ACCEL, "quantum: a channel outside the table");
    if (A->cell_of[q] != HOST_ACC_NONE) return A->cell_of[q];
    const uint32_t c = host_acc_new_cell(A);
    host_qcell *C = &A->qc[c];
    C->nq = 1u;
    C->live = 1u;
    C->re = (double *)host_acc_calloc(2u, sizeof(double));
    C->im = (double *)host_acc_calloc(2u, sizeof(double));
    C->qubit = (uint32_t *)host_acc_calloc(1u, sizeof(uint32_t));
    C->re[0] = 1.0;
    C->qubit[0] = q;
    A->cell_of[q] = c;
    A->pos_of[q] = 0u;
    if (A->maxcell < 1u) A->maxcell = 1u;
    return c;
}
static void host_q_free_cell(host_acc_arena *A, uint32_t c) {
    host_qcell *C = &A->qc[c];
    free(C->re);
    free(C->im);
    free(C->qubit);
    memset(C, 0, sizeof *C);
}
/* 2 つのセルをテンソル積で 1 つに（b の量子ビットは上位のビットへ） / join two cells by a tensor product (b's qubits go to the
 * high bits) */
static uint32_t host_q_merge(host_acc_arena *A, uint32_t a, uint32_t b) {
    host_qcell *X = &A->qc[a], *Y = &A->qc[b];
    const uint32_t nq = X->nq + Y->nq;
    if (nq > host_acc_max_cell_bits()) {
        fprintf(stderr, "[host] quantum: joining two cells would hold %u entangled qubits (FASCON_ACCEL_MAX_CELL_BITS = %u)\n", (unsigned)nq, (unsigned)host_acc_max_cell_bits());
        fascon_plat_kernel_panic(FASCON_PANIC_ACCEL, "quantum: one entangled cell would exceed FASCON_ACCEL_MAX_CELL_BITS");
    }
    const size_t nx = (size_t)1u << X->nq, ny = (size_t)1u << Y->nq;
    double *re = (double *)host_acc_calloc(nx * ny, sizeof(double)), *im = (double *)host_acc_calloc(nx * ny, sizeof(double));
    for (size_t j = 0u; j < ny; j++) {
        for (size_t i = 0u; i < nx; i++) {
            re[i | (j << X->nq)] = X->re[i] * Y->re[j] - X->im[i] * Y->im[j];
            im[i | (j << X->nq)] = X->re[i] * Y->im[j] + X->im[i] * Y->re[j];
        }
    }
    uint32_t *qs = (uint32_t *)host_acc_calloc(nq, sizeof(uint32_t));
    for (uint32_t k = 0u; k < X->nq; k++) qs[k] = X->qubit[k];
    for (uint32_t k = 0u; k < Y->nq; k++) {
        qs[X->nq + k] = Y->qubit[k];
        A->cell_of[Y->qubit[k]] = a;
        A->pos_of[Y->qubit[k]] = X->nq + k;
    }
    free(X->re);
    free(X->im);
    free(X->qubit);
    X->re = re;
    X->im = im;
    X->qubit = qs;
    X->nq = nq;
    host_q_free_cell(A, b);
    A->merges++;
    if (nq > A->maxcell) A->maxcell = nq;
    return a;
}
/* 振幅の配列（長さ len）のビット b に 2x2 を掛ける / apply a 2x2 to bit b of an amplitude array (length len) */
static void host_q_apply1(double *re, double *im, uint64_t len, uint32_t b, const double m[8]) {
    const uint64_t s = (uint64_t)1u << b;
    for (uint64_t i = 0u; i < len; i++) {
        if (i & s) continue;
        const uint64_t j = i | s;
        const double ar = re[i], ai = im[i], br = re[j], bi = im[j];
        re[i] = m[0] * ar - m[4] * ai + m[1] * br - m[5] * bi;
        im[i] = m[0] * ai + m[4] * ar + m[1] * bi + m[5] * br;
        re[j] = m[2] * ar - m[6] * ai + m[3] * br - m[7] * bi;
        im[j] = m[2] * ai + m[6] * ar + m[3] * bi + m[7] * br;
    }
}
/* 制御ビット c が 1 の振幅だけ、ビット t に 2x2 / a 2x2 on bit t, only for amplitudes whose control bit c is 1 */
static void host_q_apply_ctrl(double *re, double *im, uint64_t len, uint32_t c, uint32_t t, const double m[8]) {
    const uint64_t sc = (uint64_t)1u << c, st = (uint64_t)1u << t;
    for (uint64_t i = 0u; i < len; i++) {
        if (!(i & sc) || (i & st)) continue;
        const uint64_t j = i | st;
        const double ar = re[i], ai = im[i], br = re[j], bi = im[j];
        re[i] = m[0] * ar - m[4] * ai + m[1] * br - m[5] * bi;
        im[i] = m[0] * ai + m[4] * ar + m[1] * bi + m[5] * br;
        re[j] = m[2] * ar - m[6] * ai + m[3] * br - m[7] * bi;
        im[j] = m[2] * ai + m[6] * ar + m[3] * bi + m[7] * br;
    }
}
static void host_q_apply_swap(double *re, double *im, uint64_t len, uint32_t a, uint32_t b) {
    const uint64_t sa = (uint64_t)1u << a, sb = (uint64_t)1u << b;
    for (uint64_t i = 0u; i < len; i++) {
        if ((i & sa) && !(i & sb)) {
            const uint64_t j = (i & ~sa) | sb;
            double t = re[i];
            re[i] = re[j];
            re[j] = t;
            t = im[i];
            im[i] = im[j];
            im[j] = t;
        }
    }
}
/* 1 つのゲート（セルの中のビットで）。融合したタイルの中でも、まるごとのセルでも同じ / one gate (on bits of a cell); the same
 * for fused tiles and whole cells */
typedef struct {
    uint32_t op; /* FASCON_ACCEL_OP_ELEM1 / ELEM2 */
    uint32_t b0, b1;
    double m[8];
    int swap;
} host_q_gate;
static void host_q_run(const host_q_gate *g, double *re, double *im, uint64_t len) {
    if (g->op == FASCON_ACCEL_OP_ELEM1) {
        host_q_apply1(re, im, len, g->b0, g->m);
    } else if (g->swap) {
        host_q_apply_swap(re, im, len, g->b0, g->b1);
    } else {
        host_q_apply_ctrl(re, im, len, g->b0, g->b1, g->m);
    }
}
/* タイルのビット数: ローカルストア（バイト）/ 16 バイト（実部と虚部）の 2 の対数。PC のローカルストア 1 面（256 KiB）で抑える
 * the tile bits: log2 of local store (bytes) / 16 bytes (real and imaginary parts), capped by one PC local store (256 KiB) */
static uint32_t host_q_tile_bits(const host_acc_arena *A) {
    uint64_t ls = A->tile_ls;
    if (ls > HOST_ACC_LS_MAX) ls = HOST_ACC_LS_MAX;
    uint32_t b = 0u;
    while (((uint64_t)16u << (b + 1u)) <= ls) b++;
    return b;
}
/* 融合したゲートの列をチャンクごとに: チャンク k（振幅 2^tb 個）をローカルストアへ写し（get）、列をまとめて掛け、書き戻す
 * （put） / a fused run per chunk: copy chunk k (2^tb amplitudes) into a local store (get), apply the whole run, write it
 * back (put) */
typedef struct {
    host_qcell *C;
    const host_q_gate *g;
    uint32_t n;
    uint32_t tb;
} host_q_tilejob;
static void host_q_tile_get(void *ctx, unsigned char *ls, uint64_t k) {
    const host_q_tilejob *J = (const host_q_tilejob *)ctx;
    const uint64_t len = (uint64_t)1u << J->tb;
    double *re = (double *)(void *)ls, *im = re + len;
    memcpy(re, J->C->re + k * len, (size_t)len * sizeof(double));
    memcpy(im, J->C->im + k * len, (size_t)len * sizeof(double));
}
static FASCON_MAYBE_UNUSED void host_q_tile_run(void *ctx, unsigned char *ls, uint64_t k) {
    const host_q_tilejob *J = (const host_q_tilejob *)ctx;
    const uint64_t len = (uint64_t)1u << J->tb;
    double *re = (double *)(void *)ls, *im = re + len;
    (void)k;
    for (uint32_t i = 0u; i < J->n; i++) host_q_run(&J->g[i], re, im, len);
}
static void host_q_tile_put(void *ctx, unsigned char *ls, uint64_t k) {
    const host_q_tilejob *J = (const host_q_tilejob *)ctx;
    const uint64_t len = (uint64_t)1u << J->tb;
    const double *re = (const double *)(const void *)ls, *im = re + len;
    memcpy(J->C->re + k * len, re, (size_t)len * sizeof(double));
    memcpy(J->C->im + k * len, im, (size_t)len * sizeof(double));
}
#if defined(HOST_CL_ON)
/* --target cluster: 融合したゲートの列のタイル = [見出し 16 B | ゲート n 個 | 実部 2^tb | 虚部 2^tb]（SoA の切れ端）。ノードは
 * host_q_tile_run と同じ順に同じゲートを掛けるので、結果はこの機械で計算したものとビットまで同じ / --target cluster: a
 * fused-run tile = [16-byte header | n gates | real parts 2^tb | imaginary parts 2^tb] (SoA slices). A node applies the
 * same gates in the same order as host_q_tile_run, so the result matches this machine's bit for bit */
typedef struct {
    uint32_t magic, n, tb, pad;
} host_cl_qhdr;
#define HOST_CL_QMAGIC 0x4C545146u /* "FQTL" */
static size_t host_cl_q_need(uint32_t n, uint32_t tb) { return sizeof(host_cl_qhdr) + (size_t)n * sizeof(host_q_gate) + 2u * ((size_t)1u << tb) * sizeof(double); }
static size_t host_cl_q_pack(void *ctx, uint64_t k, unsigned char *buf, size_t cap) {
    const host_q_tilejob *J = (const host_q_tilejob *)ctx;
    const size_t need = host_cl_q_need(J->n, J->tb);
    if (need > cap) fascon_plat_kernel_panic(FASCON_PANIC_SPE, "cluster: a quantum tile larger than the tile buffer");
    host_cl_qhdr h = { HOST_CL_QMAGIC, J->n, J->tb, 0u };
    memcpy(buf, &h, sizeof h);
    memcpy(buf + sizeof h, J->g, (size_t)J->n * sizeof(host_q_gate));
    host_q_tile_get(ctx, buf + sizeof h + (size_t)J->n * sizeof(host_q_gate), k);
    return need;
}
static void host_cl_q_unpack(void *ctx, uint64_t k, const unsigned char *buf) {
    const host_q_tilejob *J = (const host_q_tilejob *)ctx;
    host_cl_qhdr h;
    memcpy(&h, buf, sizeof h);
    if (h.magic != HOST_CL_QMAGIC || h.n != J->n || h.tb != J->tb) fascon_plat_kernel_panic(FASCON_PANIC_SPE, "cluster: a node refused a quantum tile");
    host_q_tile_put(ctx, (unsigned char *)(uintptr_t)(buf + sizeof h + (size_t)J->n * sizeof(host_q_gate)), k);
}
/* ノードの上: 見出しを確かめ（arg = タイルのバイト数）、ゲートを掛ける。形の合わないタイルは見出しを 0 にして返す（PPE が拒む）
 * on a node: check the header (arg = the tile bytes) and apply the gates; a malformed tile goes back with its header
 * zeroed (the PPE refuses it) */
static void host_cl_q_tile(void *tile, uint64_t arg) {
    unsigned char *b = (unsigned char *)tile;
    host_cl_qhdr h;
    memcpy(&h, b, sizeof h);
    if (h.magic != HOST_CL_QMAGIC || h.tb > 24u || h.n > 4096u || host_cl_q_need(h.n, h.tb) > arg) {
        memset(b, 0, sizeof h);
        return;
    }
    const uint64_t len = (uint64_t)1u << h.tb;
    const host_q_gate *g = (const host_q_gate *)(const void *)(b + sizeof h);
    double *re = (double *)(void *)(b + sizeof h + (size_t)h.n * sizeof(host_q_gate)), *im = re + len;
    for (uint32_t i = 0u; i < h.n; i++) host_q_run(&g[i], re, im, len);
}
static const host_cl_tiler host_cl_q_tiler = { HOST_CL_HOST_BASE + 0u, host_cl_q_pack, host_cl_q_unpack };
#endif
/* セル c にたまった融合の列を流す / flush the fused run pending on cell c */
static void host_q_fuse_flush(host_acc_arena *A, uint32_t c, host_q_gate *g, uint32_t *n) {
    if (*n == 0u) return;
    host_qcell *C = &A->qc[c];
    host_q_tilejob J = { C, g, *n, host_q_tile_bits(A) };
    const uint64_t chunks = (uint64_t)1u << (C->nq - J.tb);
#if defined(HOST_CL_ON)
    /* --target cluster: チャンクは計算ノードで / --target cluster: the chunks run on compute nodes */
    host_cl_parallel(chunks, &host_cl_q_tiler, &J, A->tile_spe);
#else
    host_acc_parallel(chunks, host_q_tile_get, host_q_tile_run, host_q_tile_put, &J);
#endif
    A->fused += *n;
    A->runs++;
    A->chunks += chunks;
    *n = 0u;
}
/* 測定: 確率 |振幅|^2 で 0 / 1 を選び、射影して正規化し直し、量子ビットをセルから外す（結果どおりの 1 量子ビットのセルへ）。
 * 射影のあとその量子ビットは基底状態なので、セルは積に分かれる / measurement: pick 0 / 1 with probability |amplitude|^2,
 * project, renormalize, and take the qubit out of its cell (into a one-qubit cell holding the result); after the
 * projection the qubit is in a basis state, so the cell factors into a product */
static uint32_t host_q_measure(host_acc_arena *A, uint32_t q) {
    const uint32_t c = host_q_cell(A, q);
    host_qcell *C = &A->qc[c];
    const uint32_t b = A->pos_of[q];
    const uint64_t len = (uint64_t)1u << C->nq, s = (uint64_t)1u << b;
    double p1 = 0.0, tot = 0.0;
    for (uint64_t i = 0u; i < len; i++) {
        const double w = C->re[i] * C->re[i] + C->im[i] * C->im[i];
        tot += w;
        if (i & s) p1 += w;
    }
    const uint32_t m = host_acc_uniform(&A->rng) * tot < p1 ? 1u : 0u;
    if (C->nq == 1u) {
        C->re[0] = m ? 0.0 : 1.0;
        C->im[0] = 0.0;
        C->re[1] = m ? 1.0 : 0.0;
        C->im[1] = 0.0;
        return m;
    }
    const double norm = m ? p1 : tot - p1;
    const double k = norm > 0.0 ? 1.0 / host_acc_sqrt(norm) : 0.0;
    /* 残りの量子ビット（ビット b を除いて詰める） / the other qubits (packed without bit b) */
    const uint64_t half = len >> 1;
    double *re = (double *)host_acc_calloc((size_t)half, sizeof(double)), *im = (double *)host_acc_calloc((size_t)half, sizeof(double));
    for (uint64_t r = 0u; r < half; r++) {
        const uint64_t lo = r & (s - 1u), hi = (r & ~(s - 1u)) << 1;
        const uint64_t i = hi | (m ? s : 0u) | lo;
        re[r] = C->re[i] * k;
        im[r] = C->im[i] * k;
    }
    free(C->re);
    free(C->im);
    C->re = re;
    C->im = im;
    for (uint32_t j = b; j + 1u < C->nq; j++) {
        C->qubit[j] = C->qubit[j + 1u];
        A->pos_of[C->qubit[j]] = j;
    }
    C->nq--;
    A->cell_of[q] = HOST_ACC_NONE;
    A->splits++;
    const uint32_t nc = host_q_cell(A, q);
    A->qc[nc].re[0] = m ? 0.0 : 1.0;
    A->qc[nc].re[1] = m ? 1.0 : 0.0;
    return m;
}
/* リセット（返却）: 測ってからセルを捨てる。チャネルは |0>（セル無し）へ / reset (giving back): measure, then drop the cell;
 * the channel returns to |0> (no cell) */
static void host_q_reset(host_acc_arena *A, uint32_t q) {
    if (q >= A->capacity || A->cell_of[q] == HOST_ACC_NONE) return;
    (void)host_q_measure(A, q);
    host_q_free_cell(A, A->cell_of[q]);
    A->cell_of[q] = HOST_ACC_NONE;
}
static void host_q_flush(host_acc_arena *A, const f20_accel_cmd_t *cmds, uint32_t len, double *out) {
    host_q_gate run[64];
    uint32_t nrun = 0u, run_cell = HOST_ACC_NONE;
    for (uint32_t k = 0u; k < len; k++) {
        const f20_accel_cmd_t *x = &cmds[k];
        const uint32_t kind = FASCON_ACCEL_OP_KIND(x->op), id = FASCON_ACCEL_OP_ID(x->op);
        out[k] = 0.0;
        if (kind == FASCON_ACCEL_OP_ELEM1 || kind == FASCON_ACCEL_OP_ELEM2) {
            uint32_t c = host_q_cell(A, x->ch0);
            if (kind == FASCON_ACCEL_OP_ELEM2) {
                if (x->ch0 == x->ch1) fascon_plat_kernel_panic(FASCON_PANIC_QUANTUM_SELF, "quantum: a two-qubit gate on a single qubit");
                const uint32_t c2 = host_q_cell(A, x->ch1);
                if (c2 != c) {
                    if (run_cell == c || run_cell == c2) {
                        host_q_fuse_flush(A, run_cell, run, &nrun);
                        run_cell = HOST_ACC_NONE;
                    }
                    c = host_q_merge(A, c < c2 ? c : c2, c < c2 ? c2 : c);
                }
            }
            host_q_gate g;
            memset(&g, 0, sizeof g);
            g.op = kind;
            g.b0 = A->pos_of[x->ch0];
            if (kind == FASCON_ACCEL_OP_ELEM1) {
                if (!host_q_matrix(id, x->param0, x->param1, x->param2, g.m)) fascon_plat_kernel_panic(FASCON_PANIC_ACCEL, "quantum: an unknown one-qubit gate (gate1 numbers of the built-in engine are 1 to 13)");
            } else {
                g.b1 = A->pos_of[x->ch1];
                if (id == FASCON_QUANTUM_SWAP) {
                    g.swap = 1;
                } else if (!host_q_ctrl(id, x->param0, g.m)) {
                    fascon_plat_kernel_panic(FASCON_PANIC_ACCEL, "quantum: an unknown two-qubit gate (gate2 numbers of the built-in engine are 32 to 37)");
                }
            }
            host_qcell *C = &A->qc[c];
            /* bind_spe: タイル（下位 tb ビット）に収まるゲートはためて融合する / bind_spe: gates inside a tile (the low tb bits)
             * are gathered and fused */
            if (A->tile) {
                const uint32_t tb = host_q_tile_bits(A);
                const int local = C->nq > tb && g.b0 < tb && (kind == FASCON_ACCEL_OP_ELEM1 || g.b1 < tb);
                if (local) {
                    if (run_cell != c || nrun == 64u) {
                        if (run_cell != HOST_ACC_NONE) host_q_fuse_flush(A, run_cell, run, &nrun);
                        run_cell = c;
                    }
                    run[nrun++] = g;
                    continue;
                }
                if (run_cell == c) {
                    host_q_fuse_flush(A, run_cell, run, &nrun);
                    run_cell = HOST_ACC_NONE;
                }
            }
            host_q_run(&g, C->re, C->im, (uint64_t)1u << C->nq);
            continue;
        }
        /* 読み出し・返却・設定の前に、ためた列を流す / flush the pending run before reads, releases and settings */
        if (run_cell != HOST_ACC_NONE) {
            host_q_fuse_flush(A, run_cell, run, &nrun);
            run_cell = HOST_ACC_NONE;
        }
        switch (kind) {
        case FASCON_ACCEL_OP_MEASURE: out[k] = (double)host_q_measure(A, x->ch0); break;
        case FASCON_ACCEL_OP_RESET: host_q_reset(A, x->ch0); break;
        case FASCON_ACCEL_OP_TILE:
            A->tile = 1;
            A->tile_ls = (uint32_t)x->param0;
            A->tile_lanes = (uint32_t)x->param1;
            A->tile_spe = (uint32_t)x->ch0;
            break;
        default: fascon_plat_kernel_panic(FASCON_PANIC_ACCEL, "quantum: an unknown command in the batch");
        }
    }
    if (run_cell != HOST_ACC_NONE) host_q_fuse_flush(A, run_cell, run, &nrun);
}

/* ═══════ 光: コヒーレントのモードと Fock のセル / photonic: coherent modes and Fock cells ═══════ */
static uint64_t host_o_pow(uint32_t d, uint32_t n) {
    uint64_t v = 1u;
    while (n-- > 0u) v *= d;
    return v;
}
static double host_o_sqrt_fact(uint32_t n) {
    double v = 1.0;
    for (uint32_t k = 2u; k <= n; k++) v *= (double)k;
    return host_acc_sqrt(v);
}
static void host_o_free_cell(host_acc_arena *A, uint32_t c) {
    host_ocell *C = &A->oc[c];
    free(C->re);
    free(C->im);
    free(C->mode);
    memset(C, 0, sizeof *C);
}
/* モードを 1 モードの Fock セルにする（真空・コヒーレントは光子数の振幅を D 段で打ち切って正規化し直す） / turn a mode into a
 * one-mode Fock cell (the vacuum or a coherent state, its photon-number amplitudes truncated at D levels and renormalized) */
static uint32_t host_o_fock(host_acc_arena *A, uint32_t m) {
    if (A->mode[m].kind == 2u) return A->cell_of[m];
    const uint32_t D = host_opt_cut();
    const uint32_t c = host_acc_new_cell(A);
    host_ocell *C = &A->oc[c];
    C->nm = 1u;
    C->live = 1u;
    C->re = (double *)host_acc_calloc(D, sizeof(double));
    C->im = (double *)host_acc_calloc(D, sizeof(double));
    C->mode = (uint32_t *)host_acc_calloc(1u, sizeof(uint32_t));
    C->mode[0] = m;
    if (A->mode[m].kind == 1u) {
        /* |α> ∝ Σ α^n / sqrt(n!) |n> */
        const double ar = A->mode[m].are, ai = A->mode[m].aim;
        double pr = 1.0, pi = 0.0, tot = 0.0;
        for (uint32_t n = 0u; n < D; n++) {
            const double f = 1.0 / host_o_sqrt_fact(n);
            C->re[n] = pr * f;
            C->im[n] = pi * f;
            tot += C->re[n] * C->re[n] + C->im[n] * C->im[n];
            const double nr = pr * ar - pi * ai, ni = pr * ai + pi * ar;
            pr = nr;
            pi = ni;
        }
        const double k = 1.0 / host_acc_sqrt(tot);
        for (uint32_t n = 0u; n < D; n++) {
            C->re[n] *= k;
            C->im[n] *= k;
        }
    } else {
        C->re[0] = 1.0;
    }
    A->mode[m].kind = 2u;
    A->cell_of[m] = c;
    A->pos_of[m] = 0u;
    if (A->maxcell < 1u) A->maxcell = 1u;
    return c;
}
static uint32_t host_o_merge(host_acc_arena *A, uint32_t a, uint32_t b) {
    host_ocell *X = &A->oc[a], *Y = &A->oc[b];
    const uint32_t D = host_opt_cut();
    const uint32_t nm = X->nm + Y->nm;
    uint32_t bits = 0u;
    while (((uint64_t)1u << bits) < host_o_pow(D, nm)) bits++;
    if (bits > host_acc_max_cell_bits()) {
        fprintf(stderr, "[host] photonic: joining two cells would hold %u modes x %u levels = 2^%u amplitudes (FASCON_ACCEL_MAX_CELL_BITS = %u)\n", (unsigned)nm, (unsigned)D, (unsigned)bits, (unsigned)host_acc_max_cell_bits());
        fascon_plat_kernel_panic(FASCON_PANIC_ACCEL, "photonic: one Fock cell would exceed FASCON_ACCEL_MAX_CELL_BITS");
    }
    const uint64_t nx = host_o_pow(D, X->nm), ny = host_o_pow(D, Y->nm);
    double *re = (double *)host_acc_calloc((size_t)(nx * ny), sizeof(double)), *im = (double *)host_acc_calloc((size_t)(nx * ny), sizeof(double));
    for (uint64_t j = 0u; j < ny; j++) {
        for (uint64_t i = 0u; i < nx; i++) {
            re[i + j * nx] = X->re[i] * Y->re[j] - X->im[i] * Y->im[j];
            im[i + j * nx] = X->re[i] * Y->im[j] + X->im[i] * Y->re[j];
        }
    }
    uint32_t *ms = (uint32_t *)host_acc_calloc(nm, sizeof(uint32_t));
    for (uint32_t k = 0u; k < X->nm; k++) ms[k] = X->mode[k];
    for (uint32_t k = 0u; k < Y->nm; k++) {
        ms[X->nm + k] = Y->mode[k];
        A->cell_of[Y->mode[k]] = a;
        A->pos_of[Y->mode[k]] = X->nm + k;
    }
    free(X->re);
    free(X->im);
    free(X->mode);
    X->re = re;
    X->im = im;
    X->mode = ms;
    X->nm = nm;
    host_o_free_cell(A, b);
    A->merges++;
    if (nm > A->maxcell) A->maxcell = nm;
    return a;
}
/* ビームスプリッタ BS(θ, φ): a† → c a† + r b†、b† → -r* a† + c b†（c = cos θ、r = e^(iφ) sin θ）。Fock の基底の要素は二項展開で
 * the beam splitter BS(θ, φ): a† -> c a† + r b†, b† -> -r* a† + c b† (c = cos θ, r = e^(iφ) sin θ); its Fock-basis
 * elements come from the binomial expansion */
static void host_o_bs_coeff(uint32_t na, uint32_t nb, double th, double ph, double *cr, double *ci) {
    double s, c, sp, cp;
    host_acc_sincos(th, &s, &c);
    host_acc_sincos(ph, &sp, &cp);
    const uint32_t N = na + nb;
    for (uint32_t ma = 0u; ma <= N; ma++) {
        cr[ma] = 0.0;
        ci[ma] = 0.0;
    }
    const double rr = cp * s, ri = sp * s, qr = -cp * s, qi = sp * s; /* r、-r* / r, -r* */
    double binom_a = 1.0;
    for (uint32_t j = 0u; j <= na; j++) {
        if (j > 0u) binom_a = binom_a * (double)(na - j + 1u) / (double)j;
        double binom_b = 1.0;
        for (uint32_t k = 0u; k <= nb; k++) {
            if (k > 0u) binom_b = binom_b * (double)(nb - k + 1u) / (double)k;
            /* C(na, j) C(nb, k) c^(j + nb - k) r^(na - j) (-r*)^k */
            double tr = binom_a * binom_b, ti = 0.0;
            for (uint32_t x = 0u; x < j + nb - k; x++) tr *= c;
            for (uint32_t x = 0u; x < na - j; x++) {
                const double nr = tr * rr - ti * ri, ni = tr * ri + ti * rr;
                tr = nr;
                ti = ni;
            }
            for (uint32_t x = 0u; x < k; x++) {
                const double nr = tr * qr - ti * qi, ni = tr * qi + ti * qr;
                tr = nr;
                ti = ni;
            }
            const uint32_t ma = j + k, mb = N - ma;
            const double f = host_o_sqrt_fact(ma) * host_o_sqrt_fact(mb) / (host_o_sqrt_fact(na) * host_o_sqrt_fact(nb));
            cr[ma] += tr * f;
            ci[ma] += ti * f;
        }
    }
}
static void host_o_bs_fock(host_acc_arena *A, uint32_t c, uint32_t pa, uint32_t pb, double th, double ph) {
    host_ocell *C = &A->oc[c];
    const uint32_t D = host_opt_cut();
    const uint64_t len = host_o_pow(D, C->nm), wa = host_o_pow(D, pa), wb = host_o_pow(D, pb);
    double *re = (double *)host_acc_calloc((size_t)len, sizeof(double)), *im = (double *)host_acc_calloc((size_t)len, sizeof(double));
    /* 係数は (na, nb) ごとに 1 回だけ（D × D 組。光子の数ごとの二項展開） / coefficients once per (na, nb) (D x D pairs; the
     * binomial expansion per photon number) */
    double *cr = (double *)host_acc_calloc((size_t)D * D * 32u, sizeof(double)), *ci = (double *)host_acc_calloc((size_t)D * D * 32u, sizeof(double));
    uint8_t have[256];
    memset(have, 0, sizeof have);
    for (uint64_t i = 0u; i < len; i++) {
        if (C->re[i] == 0.0 && C->im[i] == 0.0) continue;
        const uint32_t na = (uint32_t)((i / wa) % D), nb = (uint32_t)((i / wb) % D);
        const uint64_t base = i - (uint64_t)na * wa - (uint64_t)nb * wb;
        const size_t at = ((size_t)na * D + nb) * 32u;
        if (!have[na * D + nb]) {
            host_o_bs_coeff(na, nb, th, ph, cr + at, ci + at);
            have[na * D + nb] = 1u;
        }
        const double *kr = cr + at, *ki = ci + at;
        const uint32_t N = na + nb;
        for (uint32_t ma = 0u; ma <= N; ma++) {
            const uint32_t mb = N - ma;
            if (ma >= D || mb >= D) continue; /* 打ち切りの外（D 段より多い光子） / beyond the cut-off */
            const uint64_t o = base + (uint64_t)ma * wa + (uint64_t)mb * wb;
            re[o] += kr[ma] * C->re[i] - ki[ma] * C->im[i];
            im[o] += kr[ma] * C->im[i] + ki[ma] * C->re[i];
        }
    }
    free(cr);
    free(ci);
    free(C->re);
    free(C->im);
    C->re = re;
    C->im = im;
}
static void host_o_phase(host_acc_arena *A, uint32_t m, double ph) {
    if (A->mode[m].kind == 1u) {
        double s, c;
        host_acc_sincos(ph, &s, &c);
        const double ar = A->mode[m].are, ai = A->mode[m].aim;
        A->mode[m].are = ar * c - ai * s;
        A->mode[m].aim = ar * s + ai * c;
    } else if (A->mode[m].kind == 2u) {
        host_ocell *C = &A->oc[A->cell_of[m]];
        const uint32_t D = host_opt_cut();
        const uint64_t len = host_o_pow(D, C->nm), w = host_o_pow(D, A->pos_of[m]);
        for (uint64_t i = 0u; i < len; i++) {
            const uint32_t n = (uint32_t)((i / w) % D);
            if (n == 0u) continue;
            double s, c;
            host_acc_sincos(ph * (double)n, &s, &c);
            const double r = C->re[i], im = C->im[i];
            C->re[i] = r * c - im * s;
            C->im[i] = r * s + im * c;
        }
    }
}
/* 変位 D(β)（β = r e^(iφ)）: 真空・コヒーレントは α += β。Fock のモードには打ち切った生成子 β a† - β* a の指数関数（2^k で
 * 縮めた級数を k 回 2 乗） / the displacement D(β) (β = r e^(iφ)): α += β for the vacuum and coherent states; a Fock mode gets
 * the exponential of the truncated generator β a† - β* a (a series scaled by 2^k, squared k times) */
static void host_o_displace(host_acc_arena *A, uint32_t m, double r, double ph) {
    double s, c;
    host_acc_sincos(ph, &s, &c);
    const double br = r * c, bi = r * s;
    if (A->mode[m].kind != 2u) {
        A->mode[m].kind = 1u;
        A->mode[m].are += br;
        A->mode[m].aim += bi;
        return;
    }
    const uint32_t D = host_opt_cut();
    double Gr[256], Gi[256], Ur[256], Ui[256], Tr[256], Ti[256], Pr[256], Pi[256];
    for (uint32_t k = 0u; k < D * D; k++) Gr[k] = Gi[k] = 0.0;
    for (uint32_t n = 0u; n + 1u < D; n++) {
        const double f = host_acc_sqrt((double)(n + 1u));
        Gr[(n + 1u) * D + n] = br * f; /* β a† */
        Gi[(n + 1u) * D + n] = bi * f;
        Gr[n * D + (n + 1u)] = -br * f; /* -β* a */
        Gi[n * D + (n + 1u)] = bi * f;
    }
    int sq = 0;
    double mag = r < 0.0 ? -r : r;
    while (mag > 0.25 && sq < 40) {
        mag *= 0.5;
        sq++;
    }
    double k0 = 1.0;
    for (int q = 0; q < sq; q++) k0 *= 0.5;
    for (uint32_t k = 0u; k < D * D; k++) {
        Gr[k] *= k0;
        Gi[k] *= k0;
        Ur[k] = (k % (D + 1u) == 0u) ? 1.0 : 0.0;
        Ui[k] = 0.0;
        Pr[k] = Ur[k];
        Pi[k] = 0.0;
    }
    for (uint32_t t = 1u; t < 16u; t++) {
        for (uint32_t i = 0u; i < D; i++) {
            for (uint32_t j = 0u; j < D; j++) {
                double ar = 0.0, ai = 0.0;
                for (uint32_t x = 0u; x < D; x++) {
                    ar += Pr[i * D + x] * Gr[x * D + j] - Pi[i * D + x] * Gi[x * D + j];
                    ai += Pr[i * D + x] * Gi[x * D + j] + Pi[i * D + x] * Gr[x * D + j];
                }
                Tr[i * D + j] = ar / (double)t;
                Ti[i * D + j] = ai / (double)t;
            }
        }
        for (uint32_t k = 0u; k < D * D; k++) {
            Pr[k] = Tr[k];
            Pi[k] = Ti[k];
            Ur[k] += Pr[k];
            Ui[k] += Pi[k];
        }
    }
    for (int q = 0; q < sq; q++) {
        for (uint32_t i = 0u; i < D; i++) {
            for (uint32_t j = 0u; j < D; j++) {
                double ar = 0.0, ai = 0.0;
                for (uint32_t x = 0u; x < D; x++) {
                    ar += Ur[i * D + x] * Ur[x * D + j] - Ui[i * D + x] * Ui[x * D + j];
                    ai += Ur[i * D + x] * Ui[x * D + j] + Ui[i * D + x] * Ur[x * D + j];
                }
                Tr[i * D + j] = ar;
                Ti[i * D + j] = ai;
            }
        }
        for (uint32_t k = 0u; k < D * D; k++) {
            Ur[k] = Tr[k];
            Ui[k] = Ti[k];
        }
    }
    host_ocell *C = &A->oc[A->cell_of[m]];
    const uint64_t len = host_o_pow(D, C->nm), w = host_o_pow(D, A->pos_of[m]);
    double vr[16], vi[16];
    for (uint64_t i = 0u; i < len; i++) {
        if ((i / w) % D != 0u) continue;
        for (uint32_t n = 0u; n < D; n++) {
            vr[n] = C->re[i + n * w];
            vi[n] = C->im[i + n * w];
        }
        for (uint32_t n = 0u; n < D; n++) {
            double ar = 0.0, ai = 0.0;
            for (uint32_t x = 0u; x < D; x++) {
                ar += Ur[n * D + x] * vr[x] - Ui[n * D + x] * vi[x];
                ai += Ur[n * D + x] * vi[x] + Ui[n * D + x] * vr[x];
            }
            C->re[i + n * w] = ar;
            C->im[i + n * w] = ai;
        }
    }
}
/* Fock のセルからモードを外す（桁 n の振幅だけを残して詰め、k を掛ける）。モードは真空へ / take a mode out of a Fock cell
 * (keep the amplitudes with digit n, packed, scaled by k); the mode returns to the vacuum */
static void host_o_remove(host_acc_arena *A, uint32_t m, uint32_t n, double k) {
    const uint32_t c = A->cell_of[m];
    host_ocell *C = &A->oc[c];
    const uint32_t D = host_opt_cut(), p = A->pos_of[m];
    if (C->nm == 1u) {
        host_o_free_cell(A, c);
    } else {
        const uint64_t len = host_o_pow(D, C->nm), w = host_o_pow(D, p), nl = len / D;
        double *re = (double *)host_acc_calloc((size_t)nl, sizeof(double)), *im = (double *)host_acc_calloc((size_t)nl, sizeof(double));
        for (uint64_t r = 0u; r < nl; r++) {
            const uint64_t lo = r % w, hi = r / w;
            const uint64_t i = lo + (uint64_t)n * w + hi * w * D;
            re[r] = C->re[i] * k;
            im[r] = C->im[i] * k;
        }
        free(C->re);
        free(C->im);
        C->re = re;
        C->im = im;
        for (uint32_t j = p; j + 1u < C->nm; j++) {
            C->mode[j] = C->mode[j + 1u];
            A->pos_of[C->mode[j]] = j;
        }
        C->nm--;
        A->splits++;
    }
    A->cell_of[m] = HOST_ACC_NONE;
    A->mode[m].kind = 0u;
    A->mode[m].are = A->mode[m].aim = 0.0;
}
/* 光子数の検出: コヒーレントはポアソン分布、Fock は射影 / photon counting: Poisson for coherent states, projection for Fock */
static uint32_t host_o_detect(host_acc_arena *A, uint32_t m) {
    if (A->mode[m].kind == 0u) return 0u;
    if (A->mode[m].kind == 1u) {
        const double mean = A->mode[m].are * A->mode[m].are + A->mode[m].aim * A->mode[m].aim;
        A->mode[m].kind = 0u;
        A->mode[m].are = A->mode[m].aim = 0.0;
        if (mean > 64.0) {
            /* 正規近似 / the normal approximation */
            const double v = mean + host_acc_sqrt(mean) * host_acc_gauss(&A->rng);
            return v > 0.0 ? (uint32_t)(v + 0.5) : 0u;
        }
        double p = host_acc_exp(-mean), cdf = p;
        const double u = host_acc_uniform(&A->rng);
        uint32_t n = 0u;
        while (u > cdf && n < 1000u) {
            n++;
            p *= mean / (double)n;
            cdf += p;
        }
        return n;
    }
    const uint32_t D = host_opt_cut();
    host_ocell *C = &A->oc[A->cell_of[m]];
    const uint64_t len = host_o_pow(D, C->nm), w = host_o_pow(D, A->pos_of[m]);
    double pn[16], tot = 0.0;
    for (uint32_t n = 0u; n < D; n++) pn[n] = 0.0;
    for (uint64_t i = 0u; i < len; i++) {
        const double x = C->re[i] * C->re[i] + C->im[i] * C->im[i];
        pn[(i / w) % D] += x;
        tot += x;
    }
    double u = host_acc_uniform(&A->rng) * tot;
    uint32_t n = 0u;
    while (n + 1u < D && u >= pn[n]) {
        u -= pn[n];
        n++;
    }
    host_o_remove(A, m, n, pn[n] > 0.0 ? 1.0 / host_acc_sqrt(pn[n]) : 0.0);
    return n;
}
/* 調和振動子の固有関数 ψ_0..ψ_(D-1)（x で） / the harmonic-oscillator eigenfunctions ψ_0..ψ_(D-1) at x */
static void host_o_psi(double x, uint32_t D, double *psi) {
    psi[0] = 0.7511255444649425 * host_acc_exp(-0.5 * x * x); /* π^(-1/4) e^(-x²/2) */
    if (D > 1u) psi[1] = 1.4142135623730951 * x * psi[0];
    for (uint32_t n = 1u; n + 1u < D; n++) psi[n + 1u] = host_acc_sqrt(2.0 / (double)(n + 1u)) * x * psi[n] - host_acc_sqrt((double)n / (double)(n + 1u)) * psi[n - 1u];
}
/* ホモダイン: 角度 θ の直交位相 x_θ = (a e^(-iθ) + a† e^(iθ)) / √2（真空の分散 1/2）。コヒーレントは正規分布、Fock は格子の
 * 累積分布から引いて残りを射影する / homodyne: the quadrature x_θ (vacuum variance 1/2); Gaussian for coherent states, for
 * Fock a sample from the cumulative distribution on a grid, then the rest is projected */
static double host_o_homodyne(host_acc_arena *A, uint32_t m, double th) {
    if (A->mode[m].kind != 2u) {
        double s, c;
        host_acc_sincos(th, &s, &c);
        const double mean = 1.4142135623730951 * (A->mode[m].are * c + A->mode[m].aim * s);
        A->mode[m].kind = 0u;
        A->mode[m].are = A->mode[m].aim = 0.0;
        return mean + 0.7071067811865476 * host_acc_gauss(&A->rng);
    }
    const uint32_t D = host_opt_cut();
    host_ocell *C = &A->oc[A->cell_of[m]];
    const uint64_t len = host_o_pow(D, C->nm), w = host_o_pow(D, A->pos_of[m]);
    double rr[256], ri[256]; /* 縮約した密度行列 ρ_ab / the reduced density matrix */
    for (uint32_t k = 0u; k < D * D; k++) rr[k] = ri[k] = 0.0;
    for (uint64_t i = 0u; i < len; i++) {
        if ((i / w) % D != 0u) continue;
        for (uint32_t a = 0u; a < D; a++) {
            for (uint32_t b = 0u; b < D; b++) {
                const uint64_t ia = i + a * w, ib = i + b * w;
                rr[a * D + b] += C->re[ia] * C->re[ib] + C->im[ia] * C->im[ib];
                ri[a * D + b] += C->im[ia] * C->re[ib] - C->re[ia] * C->im[ib];
            }
        }
    }
    enum { G = 1601 };
    const double lim = 6.0 + host_acc_sqrt(2.0 * (double)D);
    double cdf[G], psi[16], prev = 0.0, tot = 0.0;
    for (int g = 0; g < G; g++) {
        const double x = -lim + 2.0 * lim * (double)g / (double)(G - 1);
        host_o_psi(x, D, psi);
        double p = 0.0;
        for (uint32_t a = 0u; a < D; a++) {
            for (uint32_t b = 0u; b < D; b++) {
                double s, c;
                host_acc_sincos(-th * ((double)a - (double)b), &s, &c);
                p += (rr[a * D + b] * c - ri[a * D + b] * s) * psi[a] * psi[b];
            }
        }
        if (p < 0.0) p = 0.0;
        if (g > 0) tot += 0.5 * (p + prev);
        cdf[g] = tot;
        prev = p;
    }
    const double u = host_acc_uniform(&A->rng) * tot;
    int g = 1;
    while (g < G - 1 && cdf[g] < u) g++;
    const double x0 = -lim + 2.0 * lim * (double)(g - 1) / (double)(G - 1), x1 = -lim + 2.0 * lim * (double)g / (double)(G - 1);
    const double t = cdf[g] > cdf[g - 1] ? (u - cdf[g - 1]) / (cdf[g] - cdf[g - 1]) : 0.5;
    const double x = x0 + (x1 - x0) * t;
    if (C->nm == 1u) {
        host_o_remove(A, m, 0u, 1.0);
        return x;
    }
    /* 残りのモードの状態 ∝ Σ_n e^(-iθn) ψ_n(x) c_(n, 残り) / the rest ∝ Σ_n e^(-iθn) ψ_n(x) c_(n, rest) */
    host_o_psi(x, D, psi);
    double norm = 0.0;
    for (uint64_t i = 0u; i < len; i++) {
        if ((i / w) % D != 0u) continue;
        double ar = 0.0, ai = 0.0;
        for (uint32_t n = 0u; n < D; n++) {
            double s, c;
            host_acc_sincos(-th * (double)n, &s, &c);
            const double kr = c * psi[n], ki = s * psi[n];
            ar += kr * C->re[i + n * w] - ki * C->im[i + n * w];
            ai += kr * C->im[i + n * w] + ki * C->re[i + n * w];
        }
        C->re[i] = ar;
        C->im[i] = ai;
        norm += ar * ar + ai * ai;
    }
    host_o_remove(A, m, 0u, norm > 0.0 ? 1.0 / host_acc_sqrt(norm) : 0.0);
    return x;
}
/* 遮断（返却）: Fock のセルの一員なら光子数で崩してから外す。モードは真空へ / quench (giving back): a member of a Fock cell is
 * collapsed by photon counting and taken out; the mode returns to the vacuum */
static void host_o_quench(host_acc_arena *A, uint32_t m) {
    if (A->mode[m].kind == 2u) (void)host_o_detect(A, m);
    A->mode[m].kind = 0u;
    A->mode[m].are = A->mode[m].aim = 0.0;
    A->cell_of[m] = HOST_ACC_NONE;
}
static void host_o_bs(host_acc_arena *A, uint32_t a, uint32_t b, double th, double ph) {
    if (a == b) fascon_plat_kernel_panic(FASCON_PANIC_PHOTONIC_SELF, "photonic: a two-mode element on a single mode");
    const uint8_t ka = A->mode[a].kind, kb = A->mode[b].kind;
    if (ka == 0u && kb == 0u) return; /* 真空 × 真空 = 真空 / vacuum x vacuum = vacuum */
    if (ka != 2u && kb != 2u) {
        /* コヒーレントどうし: α を写すだけ（積の状態のまま）。α_a' = c α_a - r* α_b、α_b' = r α_a + c α_b / coherent states:
         * only α maps (still a product state) */
        double s, c, sp, cp;
        host_acc_sincos(th, &s, &c);
        host_acc_sincos(ph, &sp, &cp);
        const double xr = A->mode[a].are, xi = A->mode[a].aim, yr = A->mode[b].are, yi = A->mode[b].aim;
        A->mode[a].are = c * xr - s * (cp * yr + sp * yi);
        A->mode[a].aim = c * xi - s * (cp * yi - sp * yr);
        A->mode[b].are = s * (cp * xr - sp * xi) + c * yr;
        A->mode[b].aim = s * (cp * xi + sp * xr) + c * yi;
        A->mode[a].kind = 1u;
        A->mode[b].kind = 1u;
        return;
    }
    uint32_t ca = host_o_fock(A, a);
    const uint32_t cb = host_o_fock(A, b);
    if (ca != cb) ca = host_o_merge(A, ca < cb ? ca : cb, ca < cb ? cb : ca);
    host_o_bs_fock(A, ca, A->pos_of[a], A->pos_of[b], th, ph);
}
/* マッハツェンダー干渉計（Clements のセル）: PS(φ) → BS(π/4) → PS(θ) → BS(π/4) / the Mach-Zehnder interferometer (the
 * Clements cell) */
static void host_o_mzi(host_acc_arena *A, uint32_t a, uint32_t b, double th, double ph) {
    host_o_phase(A, a, ph);
    host_o_bs(A, a, b, 0.7853981633974483, 0.0);
    host_o_phase(A, a, th);
    host_o_bs(A, a, b, 0.7853981633974483, 0.0);
}
static void host_o_flush(host_acc_arena *A, const f20_accel_cmd_t *cmds, uint32_t len, double *out) {
    for (uint32_t k = 0u; k < len; k++) {
        const f20_accel_cmd_t *x = &cmds[k];
        const uint32_t kind = FASCON_ACCEL_OP_KIND(x->op), id = FASCON_ACCEL_OP_ID(x->op);
        out[k] = 0.0;
        if (kind != FASCON_ACCEL_OP_TILE && (x->ch0 >= A->capacity || (kind == FASCON_ACCEL_OP_ELEM2 && x->ch1 >= A->capacity))) fascon_plat_kernel_panic(FASCON_PANIC_ACCEL, "photonic: a channel outside the table");
        switch (kind) {
        case FASCON_ACCEL_OP_ELEM1:
            switch (id) {
            case FASCON_OPT_PHASE_SHIFT: host_o_phase(A, x->ch0, x->param0); break;
            case FASCON_OPT_DISPLACE: host_o_displace(A, x->ch0, x->param0, x->param1); break;
            case FASCON_OPT_SINGLE_PHOTON: {
                host_o_quench(A, x->ch0);
                const uint32_t c = host_o_fock(A, x->ch0);
                A->oc[c].re[0] = 0.0;
                A->oc[c].re[1] = 1.0;
                break;
            }
            default: fascon_plat_kernel_panic(FASCON_PANIC_ACCEL, "photonic: an unknown one-mode element (elem1 numbers of the built-in engine are 1 to 3)");
            }
            break;
        case FASCON_ACCEL_OP_ELEM2:
            switch (id) {
            case FASCON_OPT_BEAM_SPLITTER: host_o_bs(A, x->ch0, x->ch1, x->param0, x->param1); break;
            case FASCON_OPT_MZI:
                if (x->ch0 == x->ch1) fascon_plat_kernel_panic(FASCON_PANIC_PHOTONIC_SELF, "photonic: a two-mode element on a single mode");
                host_o_mzi(A, x->ch0, x->ch1, x->param0, x->param1);
                break;
            default: fascon_plat_kernel_panic(FASCON_PANIC_ACCEL, "photonic: an unknown two-mode element (elem2 numbers of the built-in engine are 1 and 2)");
            }
            break;
        case FASCON_ACCEL_OP_DETECT: out[k] = (double)host_o_detect(A, x->ch0); break;
        case FASCON_ACCEL_OP_HOMODYNE: out[k] = host_o_homodyne(A, x->ch0, x->param0); break;
        case FASCON_ACCEL_OP_RESET: host_o_quench(A, x->ch0); break;
        case FASCON_ACCEL_OP_TILE:
            A->tile = 1;
            A->tile_ls = (uint32_t)x->param0;
            A->tile_lanes = (uint32_t)x->param1;
            A->tile_spe = (uint32_t)x->ch0;
            break;
        default: fascon_plat_kernel_panic(FASCON_PANIC_ACCEL, "photonic: an unknown command in the batch");
        }
    }
}

void fascon_plat_accel_flush_batch(uint16_t domain, uint32_t arena_id, const f20_accel_cmd_t *cmds, uint32_t len, double *out_vals) {
    if ((domain == FASCON_ACCEL_DOMAIN_PHOTONIC || domain == FASCON_ACCEL_DOMAIN_QUANTUM) && host_acc_be[domain - 1u].on) {
        host_acc_be[domain - 1u].flush_batch(domain, arena_id, cmds, len, out_vals);
        return;
    }
    host_acc_arena *A = host_acc_get(domain, arena_id);
    A->flushes++;
    A->cmds += len;
    if (domain == FASCON_ACCEL_DOMAIN_QUANTUM) {
        host_q_flush(A, cmds, len, out_vals);
    } else {
        host_o_flush(A, cmds, len, out_vals);
    }
}
void fascon_plat_accel_release_range(uint16_t domain, uint32_t arena_id, uint32_t base_ch, uint32_t count) {
    if ((domain == FASCON_ACCEL_DOMAIN_PHOTONIC || domain == FASCON_ACCEL_DOMAIN_QUANTUM) && host_acc_be[domain - 1u].on) {
        host_acc_be[domain - 1u].release_range(domain, arena_id, base_ch, count);
        return;
    }
    host_acc_arena *A = host_acc_get(domain, arena_id);
    for (uint32_t c = base_ch; c < base_ch + count && c < A->capacity; c++) {
        if (domain == FASCON_ACCEL_DOMAIN_QUANTUM) {
            host_q_reset(A, c);
        } else {
            host_o_quench(A, c);
        }
    }
}

/* ═══════ バッチ実行（回路・メッシュ）: 1 本の仕事のスレッドが FIFO から順に。仕事の中のチャネルは仕事のスレッドだけが触る
 *         自前の表（64 本。回路はショットごとに |0..0> から）/ batch runs (circuits, meshes): one job thread takes them from a
 *         FIFO in order; channels inside a job live in tables of the job thread's own (64 channels; circuits start every
 *         shot from |0..0>) ═══════ */
typedef struct {
    uint16_t domain;
    uint32_t arena, kernel, batch;
    int tile;
    uint32_t tile_ls, tile_lanes, tile_spe;
} host_acc_job;
#define HOST_ACC_JOBQ 256u
static host_acc_job host_acc_jq[HOST_ACC_JOBQ];
static uint64_t host_acc_j_issued, host_acc_j_done;
static int host_acc_j_started;
#if defined(_WIN32)
static CONDITION_VARIABLE host_acc_j_cv = CONDITION_VARIABLE_INIT;
#else
static pthread_cond_t host_acc_j_cv = PTHREAD_COND_INITIALIZER;
#endif
typedef struct {
    host_acc_arena A;
    f20_accel_cmd_t buf[HOST_ACC_JOBBUF]; /* 仕事の中のコマンドの列（読み出しで送る） / the command queue inside a job (sent at reads) */
    double out[HOST_ACC_JOBBUF];
    uint32_t len;
} host_acc_jobctx;
static host_acc_jobctx host_acc_jobs[2]; /* [domain - 1] */
static void host_acc_job_send(host_acc_jobctx *J) {
    if (J->len == 0u) return;
    if (J->A.domain == FASCON_ACCEL_DOMAIN_QUANTUM) {
        host_q_flush(&J->A, J->buf, J->len, J->out);
    } else {
        host_o_flush(&J->A, J->buf, J->len, J->out);
    }
    J->A.flushes++;
    J->A.cmds += J->len;
    J->len = 0u;
}
/* 仕事の表を |0..0> / 真空へ戻す / put the job table back to |0..0> / the vacuum */
static void host_acc_job_clear(host_acc_jobctx *J) {
    host_acc_arena *A = &J->A;
    J->len = 0u;
    for (uint32_t c = 0u; c < A->capacity; c++) {
        if (A->domain == FASCON_ACCEL_DOMAIN_QUANTUM) {
            if (A->cell_of[c] != HOST_ACC_NONE) {
                const uint32_t cell = A->cell_of[c];
                for (uint32_t k = 0u; k < A->qc[cell].nq; k++) A->cell_of[A->qc[cell].qubit[k]] = HOST_ACC_NONE;
                host_q_free_cell(A, cell);
            }
        } else {
            if (A->mode[c].kind == 2u && A->cell_of[c] != HOST_ACC_NONE) {
                const uint32_t cell = A->cell_of[c];
                for (uint32_t k = 0u; k < A->oc[cell].nm; k++) {
                    A->mode[A->oc[cell].mode[k]].kind = 0u;
                    A->cell_of[A->oc[cell].mode[k]] = HOST_ACC_NONE;
                }
                host_o_free_cell(A, cell);
            }
            A->mode[c].kind = 0u;
            A->mode[c].are = A->mode[c].aim = 0.0;
            A->cell_of[c] = HOST_ACC_NONE;
        }
    }
    A->ncells = 0u;
}
static void host_acc_run_job(const host_acc_job *j) {
    const fascon_accel_kernel_fn fn = fascon_accel_kernel_lookup(j->domain, j->kernel);
    if (fn == NULL) {
        fprintf(stderr, "[host] accel: no %s registered with id %u (FASCON_%s(%u) in <name>.accel.c)\n", j->domain == FASCON_ACCEL_DOMAIN_QUANTUM ? "circuit" : "mesh", (unsigned)j->kernel, j->domain == FASCON_ACCEL_DOMAIN_QUANTUM ? "QUANTUM_CIRCUIT" : "OPT_MESH", (unsigned)j->kernel);
        return;
    }
    host_acc_jobctx *J = &host_acc_jobs[j->domain - 1u];
    if (!J->A.used) host_acc_arena_open(&J->A, j->domain, 64u, host_acc_seed_of(j->domain == FASCON_ACCEL_DOMAIN_PHOTONIC ? "FASCON_PHOTONIC_SEED" : "FASCON_QPU_SEED") ^ 0xA5A5A5A55A5A5A5Aull);
    J->A.tile = j->tile;
    J->A.tile_ls = j->tile_ls;
    J->A.tile_lanes = j->tile_lanes;
    J->A.tile_spe = j->tile_spe;
    FasconAccelJob job = { j->domain, 0u, j->arena, 0u, j->batch, J };
    if (j->domain == FASCON_ACCEL_DOMAIN_QUANTUM) {
        for (uint32_t k = 0u; k < j->batch; k++) {
            host_acc_job_clear(J);
            job.index = k;
            fn(&job);
            host_acc_job_send(J);
        }
    } else {
        host_acc_job_clear(J);
        fn(&job);
        host_acc_job_send(J);
    }
}
#if defined(_WIN32)
static DWORD WINAPI host_acc_job_thread(LPVOID p)
#else
static void *host_acc_job_thread(void *p)
#endif
{
    (void)p;
    for (;;) {
        HOST_ACC_LOCK();
        while (host_acc_j_done == host_acc_j_issued) HOST_ACC_WAIT(host_acc_j_cv);
        const host_acc_job j = host_acc_jq[host_acc_j_done % HOST_ACC_JOBQ];
        HOST_ACC_UNLOCK();
        host_acc_busy = 1;
        host_acc_run_job(&j);
        host_acc_busy = 0;
        HOST_ACC_LOCK();
        __atomic_store_n(&host_acc_j_done, host_acc_j_done + 1u, __ATOMIC_RELEASE);
        HOST_ACC_BROADCAST(host_acc_done);
        HOST_ACC_UNLOCK();
    }
#if defined(_WIN32)
    return 0;
#else
    return NULL;
#endif
}
/* 終了時: 積んだ回路・メッシュを終えてから（仕事の中からの終了・パニックなら待たない） / at exit: finish the queued circuits
 * and meshes first (no wait when the exit or panic comes from inside a job) */
static void host_acc_job_drain(void) {
    if (host_acc_busy) return;
    HOST_ACC_LOCK();
    while (host_acc_j_done != host_acc_j_issued) HOST_ACC_WAIT(host_acc_done);
    HOST_ACC_UNLOCK();
}
int fascon_plat_accel_dispatch(uint16_t domain, uint32_t arena_id, uint32_t kernel_id, uint32_t batch_size, uint64_t *out_fence) {
    if (domain != FASCON_ACCEL_DOMAIN_PHOTONIC && domain != FASCON_ACCEL_DOMAIN_QUANTUM) return -1;
    if (fascon_accel_kernel_lookup(domain, kernel_id) == NULL) {
        fprintf(stderr, "[host] accel: no %s registered with id %u (FASCON_%s(%u) in <name>.accel.c)\n", domain == FASCON_ACCEL_DOMAIN_QUANTUM ? "circuit" : "mesh", (unsigned)kernel_id, domain == FASCON_ACCEL_DOMAIN_QUANTUM ? "QUANTUM_CIRCUIT" : "OPT_MESH", (unsigned)kernel_id);
        return -1;
    }
    /* タイルの設定は出した時点の表のもの（同じスレッドが持つ表なので錠は要らない） / the tile settings are the table's at the
     * moment of dispatch (the table belongs to this thread, so no lock is needed) */
    host_acc_job j = { domain, arena_id, kernel_id, batch_size, 0, 0u, 0u, 0u };
    if (arena_id < HOST_ACC_ARENAS && host_acc_tab[domain - 1u][arena_id].used) {
        const host_acc_arena *src = &host_acc_tab[domain - 1u][arena_id];
        j.tile = src->tile;
        j.tile_ls = src->tile_ls;
        j.tile_lanes = src->tile_lanes;
        j.tile_spe = src->tile_spe;
    }
    HOST_ACC_LOCK();
    if (!host_acc_j_started) {
#if defined(_WIN32)
        HANDLE th = CreateThread(NULL, 0, host_acc_job_thread, NULL, 0, NULL);
        if (th == NULL) {
            HOST_ACC_UNLOCK();
            return -1;
        }
        CloseHandle(th);
#else
        pthread_t th;
        if (pthread_create(&th, NULL, host_acc_job_thread, NULL) != 0) {
            HOST_ACC_UNLOCK();
            return -1;
        }
        pthread_detach(th);
#endif
        host_acc_j_started = 1;
        atexit(host_acc_job_drain);
    }
    while (host_acc_j_issued - host_acc_j_done >= HOST_ACC_JOBQ) HOST_ACC_WAIT(host_acc_done);
    host_acc_jq[host_acc_j_issued % HOST_ACC_JOBQ] = j;
    const uint64_t seq = ++host_acc_j_issued;
    HOST_ACC_BROADCAST(host_acc_j_cv);
    HOST_ACC_UNLOCK();
    *out_fence = seq;
    return 0;
}
int fascon_plat_accel_poll(uint64_t fence) { return __atomic_load_n(&host_acc_j_done, __ATOMIC_ACQUIRE) >= fence; }
void fascon_plat_accel_wait(uint64_t fence) {
    if (fascon_plat_accel_poll(fence)) return;
    HOST_ACC_LOCK();
    while (__atomic_load_n(&host_acc_j_done, __ATOMIC_ACQUIRE) < fence) HOST_ACC_WAIT(host_acc_done);
    HOST_ACC_UNLOCK();
}

/* ── 仕事の操作（回路・メッシュの中から） / job operations (from inside circuits and meshes) ── */
uint32_t fascon_accel_job_index(FasconAccelJob *job) { return job->index; }
uint32_t fascon_accel_job_size(FasconAccelJob *job) { return job->size; }
static host_acc_jobctx *host_acc_job_ctx(FasconAccelJob *job) {
    if (job == NULL || job->engine == NULL) fascon_plat_kernel_panic(FASCON_PANIC_ACCEL, "accel: a job operation outside a running job");
    return (host_acc_jobctx *)job->engine;
}
/* 素子・ゲートは仕事の列に積み、読み出しで送る / elements and gates are queued in the job, sent at reads */
static double host_acc_job_cmd(FasconAccelJob *job, uint32_t op, uint32_t c0, uint32_t c1, double p0, double p1, double p2, int read) {
    if (job->stub) return 0.0;
    host_acc_jobctx *J = host_acc_job_ctx(job);
    if (c0 >= J->A.capacity || c1 >= J->A.capacity) fascon_plat_kernel_panic(FASCON_PANIC_ACCEL, "accel: a job used a channel outside 0..63");
    if (J->len == HOST_ACC_JOBBUF) host_acc_job_send(J);
    const uint32_t k = J->len++;
    const f20_accel_cmd_t c = { job->domain, (uint16_t)op, (uint16_t)c0, (uint16_t)c1, p0, p1, p2 };
    J->buf[k] = c;
    if (!read) return 0.0;
    host_acc_job_send(J);
    return J->out[k];
}
void fascon_accel_job_op1(FasconAccelJob *job, uint32_t id, uint32_t ch, double p0, double p1, double p2) { (void)host_acc_job_cmd(job, FASCON_ACCEL_OP_ELEM1 | (id & 0xFFu), ch, 0u, p0, p1, p2, 0); }
void fascon_accel_job_op2(FasconAccelJob *job, uint32_t id, uint32_t c0, uint32_t c1, double p0, double p1, double p2) {
    if (!job->stub && c0 == c1) fascon_plat_kernel_panic(job->domain == FASCON_ACCEL_DOMAIN_QUANTUM ? FASCON_PANIC_QUANTUM_SELF : FASCON_PANIC_PHOTONIC_SELF, "accel: a two-channel element or gate on a single channel inside a job");
    (void)host_acc_job_cmd(job, FASCON_ACCEL_OP_ELEM2 | (id & 0xFFu), c0, c1, p0, p1, p2, 0);
}
double fascon_accel_job_read(FasconAccelJob *job, uint32_t kind, uint32_t ch, double param) {
    if (kind == FASCON_ACCEL_OP_RESET) return host_acc_job_cmd(job, kind, ch, 0u, 0.0, 0.0, 0.0, 0);
    if (kind != FASCON_ACCEL_OP_MEASURE && kind != FASCON_ACCEL_OP_DETECT && kind != FASCON_ACCEL_OP_HOMODYNE) fascon_plat_kernel_panic(FASCON_PANIC_ACCEL, "accel: fascon_accel_job_read takes FASCON_ACCEL_OP_MEASURE, _DETECT, _HOMODYNE or _RESET");
    return host_acc_job_cmd(job, kind, ch, 0u, param, 0.0, 0.0, 1);
}

/* ── 光 NPU: Clements メッシュの行列ベクトル積（WDM のバッチ） / the optical NPU: Clements-mesh matrix-vector products (a WDM
 *    batch) ──
 * modes 本・深さ modes 列のメッシュ。列 d は組 (i, i + 1)（i ≡ d (mod 2)）に MZI(θ, φ) を掛ける。θ / φ は列ごとに modes / 2 個
 * （添字 d * (modes / 2) + i / 2）。入力・出力は [batch][modes] の複素数（光の場）。bind_spe のときは、深さ T 列のタイルごとに
 * 場を 2 面（読む面・書く面）で持ち、空間モードの区画 B 本（両側に光錐の T 本を重ねる）× 波長 W 本のチャンクをワーカーの
 * ローカルストアへ写して（get）T 列をまとめて流し、内側の B 本だけを書く面へ戻す（put）。重ねた分は 2 回計算するが、どの
 * 区画もほかの区画を待たない
 * a mesh of `modes` modes and depth `modes` columns; column d applies MZI(θ, φ) to pairs (i, i + 1) with i ≡ d (mod 2);
 * θ / φ hold modes / 2 values per column (index d * (modes / 2) + i / 2). Inputs and outputs are [batch][modes] complex
 * numbers (optical fields). With bind_spe the fields are held in two planes (read, write) per depth tile of T columns;
 * spatial blocks of B modes (overlapped by a light cone of T modes on both sides) x chunks of W wavelengths are copied into
 * a worker's local store (get), run through T columns in one go, and only the inner B modes go back to the write plane
 * (put); the overlap is computed twice, but no block waits for another */
typedef struct {
    uint32_t modes, batch, B, T, W, d0, d1, nblocks;
    uint32_t dbase; /* theta / phi の最初の列（この機械では 0。クラスタのタイルは d0 の列から持つ） / the first column held in theta /
                     * phi (0 on this machine; a cluster tile holds them from column d0) */
    const double *theta, *phi;
    const double *src_re, *src_im; /* 読む面 / the read plane */
    double *dst_re, *dst_im;       /* 書く面 / the write plane */
} host_mvm;
static void host_mzi_apply(double *xr, double *xi, double *yr, double *yi, double th, double ph) {
    /* host_o_mzi と同じ MZI（光の場の上で） / the same MZI as host_o_mzi (on optical fields) */
    const double h = 0.70710678118654752440;
    double s, c;
    host_acc_sincos(ph, &s, &c);
    double ar = *xr * c - *xi * s, ai = *xr * s + *xi * c, br = *yr, bi = *yi;
    const double nar = h * (ar - br), nai = h * (ai - bi), nbr = h * (ar + br), nbi = h * (ai + bi);
    host_acc_sincos(th, &s, &c);
    ar = nar * c - nai * s;
    ai = nar * s + nai * c;
    br = nbr;
    bi = nbi;
    *xr = h * (ar - br);
    *xi = h * (ai - bi);
    *yr = h * (ar + br);
    *yi = h * (ai + bi);
}
/* 窓（モード lo..hi、[nb][stride]）の上で列 d0..d1-1 を流す。窓に収まる組だけを掛ける / run columns d0..d1-1 on a window
 * (modes lo..hi, [nb][stride]); only pairs inside the window are applied */
static void host_mvm_columns(const host_mvm *M, double *re, double *im, uint32_t lo, uint32_t hi, uint32_t nb, uint32_t stride, uint32_t d0, uint32_t d1) {
    const uint32_t per = M->modes / 2u;
    for (uint32_t d = d0; d < d1; d++) {
        for (uint32_t i = (d & 1u); i + 1u < M->modes; i += 2u) {
            if (i < lo || i + 1u >= hi) continue;
            const uint32_t k = (d - M->dbase) * per + i / 2u;
            for (uint32_t v = 0u; v < nb; v++) {
                double *x = re + (size_t)v * stride, *y = im + (size_t)v * stride;
                host_mzi_apply(&x[i - lo], &y[i - lo], &x[i + 1u - lo], &y[i + 1u - lo], M->theta[k], M->phi[k]);
            }
        }
    }
}
static void host_mvm_window(const host_mvm *M, uint64_t item, uint32_t *v0, uint32_t *nb, uint32_t *lo_in, uint32_t *hi_in, uint32_t *lo, uint32_t *hi) {
    const uint32_t blk = (uint32_t)(item % M->nblocks), chunk = (uint32_t)(item / M->nblocks);
    *v0 = chunk * M->W;
    *nb = (*v0 + M->W <= M->batch) ? M->W : M->batch - *v0;
    *lo_in = blk * M->B;
    *hi_in = (*lo_in + M->B < M->modes) ? *lo_in + M->B : M->modes;
    *lo = *lo_in > M->T ? *lo_in - M->T : 0u;
    *hi = (*hi_in + M->T < M->modes) ? *hi_in + M->T : M->modes;
}
static void host_mvm_get(void *ctx, unsigned char *ls, uint64_t item) {
    const host_mvm *M = (const host_mvm *)ctx;
    uint32_t v0, nb, lo_in, hi_in, lo, hi;
    host_mvm_window(M, item, &v0, &nb, &lo_in, &hi_in, &lo, &hi);
    const uint32_t w = hi - lo;
    double *re = (double *)(void *)ls, *im = re + (size_t)nb * w;
    for (uint32_t v = 0u; v < nb; v++) {
        memcpy(re + (size_t)v * w, M->src_re + (size_t)(v0 + v) * M->modes + lo, (size_t)w * sizeof(double));
        memcpy(im + (size_t)v * w, M->src_im + (size_t)(v0 + v) * M->modes + lo, (size_t)w * sizeof(double));
    }
}
static FASCON_MAYBE_UNUSED void host_mvm_run(void *ctx, unsigned char *ls, uint64_t item) {
    const host_mvm *M = (const host_mvm *)ctx;
    uint32_t v0, nb, lo_in, hi_in, lo, hi;
    host_mvm_window(M, item, &v0, &nb, &lo_in, &hi_in, &lo, &hi);
    const uint32_t w = hi - lo;
    double *re = (double *)(void *)ls, *im = re + (size_t)nb * w;
    host_mvm_columns(M, re, im, lo, hi, nb, w, M->d0, M->d1);
}
static void host_mvm_put(void *ctx, unsigned char *ls, uint64_t item) {
    const host_mvm *M = (const host_mvm *)ctx;
    uint32_t v0, nb, lo_in, hi_in, lo, hi;
    host_mvm_window(M, item, &v0, &nb, &lo_in, &hi_in, &lo, &hi);
    const uint32_t w = hi - lo;
    const double *re = (const double *)(const void *)ls, *im = re + (size_t)nb * w;
    for (uint32_t v = 0u; v < nb; v++) {
        memcpy(M->dst_re + (size_t)(v0 + v) * M->modes + lo_in, re + (size_t)v * w + (lo_in - lo), (size_t)(hi_in - lo_in) * sizeof(double));
        memcpy(M->dst_im + (size_t)(v0 + v) * M->modes + lo_in, im + (size_t)v * w + (lo_in - lo), (size_t)(hi_in - lo_in) * sizeof(double));
    }
}
#if defined(HOST_CL_ON)
/* --target cluster: メッシュのタイル = [見出し 48 B | θ と φ（d0..d1 の列だけ） | 場の切れ端（区画 + 光錐 × 波長、実部・虚部）]。
 * ノードは host_mvm_run と同じ窓・同じ列を流すので、内側の区画の値はこの機械と同じ / --target cluster: a mesh tile =
 * [48-byte header | θ and φ (columns d0..d1 only) | field slices (block + light cone × wavelengths, real and imaginary)].
 * A node runs the same window and the same columns as host_mvm_run, so the inner block matches this machine */
typedef struct {
    uint32_t magic, modes, batch, B, T, W, d0, d1, nblocks, pad;
    uint64_t item;
} host_cl_mhdr;
#define HOST_CL_MMAGIC 0x4D564D46u /* "FMVM" */
static size_t host_cl_m_need(const host_mvm *M, uint64_t item, size_t *field_off) {
    uint32_t v0, nb, lo_in, hi_in, lo, hi;
    host_mvm_window(M, item, &v0, &nb, &lo_in, &hi_in, &lo, &hi);
    const size_t cols = (size_t)(M->d1 - M->d0) * (M->modes / 2u);
    *field_off = sizeof(host_cl_mhdr) + 2u * cols * sizeof(double);
    return *field_off + 2u * (size_t)nb * (size_t)(hi - lo) * sizeof(double);
}
static size_t host_cl_m_pack(void *ctx, uint64_t item, unsigned char *buf, size_t cap) {
    const host_mvm *M = (const host_mvm *)ctx;
    size_t off;
    const size_t need = host_cl_m_need(M, item, &off);
    if (need > cap) fascon_plat_kernel_panic(FASCON_PANIC_SPE, "cluster: a mesh tile larger than the tile buffer");
    host_cl_mhdr h = { HOST_CL_MMAGIC, M->modes, M->batch, M->B, M->T, M->W, M->d0, M->d1, M->nblocks, 0u, item };
    memcpy(buf, &h, sizeof h);
    const size_t per = M->modes / 2u, cols = (size_t)(M->d1 - M->d0) * per;
    memcpy(buf + sizeof h, M->theta + (size_t)M->d0 * per, cols * sizeof(double));
    memcpy(buf + sizeof h + cols * sizeof(double), M->phi + (size_t)M->d0 * per, cols * sizeof(double));
    host_mvm_get(ctx, buf + off, item);
    return need;
}
static void host_cl_m_unpack(void *ctx, uint64_t item, const unsigned char *buf) {
    const host_mvm *M = (const host_mvm *)ctx;
    host_cl_mhdr h;
    memcpy(&h, buf, sizeof h);
    if (h.magic != HOST_CL_MMAGIC || h.item != item || h.d0 != M->d0 || h.d1 != M->d1) fascon_plat_kernel_panic(FASCON_PANIC_SPE, "cluster: a node refused a mesh tile");
    size_t off;
    (void)host_cl_m_need(M, item, &off);
    host_mvm_put(ctx, (unsigned char *)(uintptr_t)(buf + off), item);
}
static void host_cl_mvm_tile(void *tile, uint64_t arg) {
    unsigned char *b = (unsigned char *)tile;
    host_cl_mhdr h;
    memcpy(&h, b, sizeof h);
    host_mvm M;
    memset(&M, 0, sizeof M);
    M.modes = h.modes;
    M.batch = h.batch;
    M.B = h.B;
    M.T = h.T;
    M.W = h.W;
    M.d0 = h.d0;
    M.d1 = h.d1;
    M.nblocks = h.nblocks;
    M.dbase = h.d0;
    const int sane = h.magic == HOST_CL_MMAGIC && h.modes >= 2u && h.modes <= 65536u && h.B >= 1u && h.W >= 1u && h.nblocks >= 1u && h.d0 < h.d1 && h.d1 <= h.modes && h.batch >= 1u && h.item < (uint64_t)h.nblocks * ((h.batch + h.W - 1u) / h.W);
    size_t off;
    if (!sane || host_cl_m_need(&M, h.item, &off) > arg) {
        memset(b, 0, sizeof h);
        return;
    }
    const size_t cols = (size_t)(h.d1 - h.d0) * (h.modes / 2u);
    M.theta = (const double *)(const void *)(b + sizeof h);
    M.phi = M.theta + cols;
    uint32_t v0, nb, lo_in, hi_in, lo, hi;
    host_mvm_window(&M, h.item, &v0, &nb, &lo_in, &hi_in, &lo, &hi);
    const uint32_t w = hi - lo;
    double *re = (double *)(void *)(b + off), *im = re + (size_t)nb * w;
    host_mvm_columns(&M, re, im, lo, hi, nb, w, M.d0, M.d1);
}
static const host_cl_tiler host_cl_m_tiler = { HOST_CL_HOST_BASE + 1u, host_cl_m_pack, host_cl_m_unpack };
#endif
void fascon_accel_job_mvm(FasconAccelJob *job, uint32_t modes, const double *theta, const double *phi, const double *in_re, const double *in_im, double *out_re, double *out_im, uint32_t batch) {
    const size_t total = (size_t)modes * batch;
    for (size_t k = 0u; k < total; k++) {
        out_re[k] = job->stub ? 0.0 : in_re[k];
        out_im[k] = job->stub ? 0.0 : in_im[k];
    }
    if (job->stub || modes < 2u || batch == 0u) return;
    host_acc_jobctx *J = host_acc_job_ctx(job);
    host_acc_arena *A = &J->A;
    host_mvm M;
    memset(&M, 0, sizeof M);
    M.modes = modes;
    M.batch = batch;
    M.theta = theta;
    M.phi = phi;
    A->mvms++;
    if (!A->tile || A->tile_ls == 0u) {
        host_mvm_columns(&M, out_re, out_im, 0u, modes, batch, modes, 0u, modes);
        return;
    }
    /* タイルの形: (B + 2T) モード × W 波長 × 16 バイトがローカルストア 1 面（PC は 256 KiB まで）に入り、項目の数がワーカーの
     * 数より少なくならないように / the tile shape: (B + 2T) modes x W wavelengths x 16 bytes fit in one local store (256 KiB at
     * most on the PC), with at least as many items as workers where possible */
    const uint64_t amps = (A->tile_ls > HOST_ACC_LS_MAX ? HOST_ACC_LS_MAX : A->tile_ls) / 16u;
#if defined(HOST_CL_ON)
    /* --target cluster: 分け方はノードの数に合わせる（内側の区画の値は分け方によらず同じ） / --target cluster: the split follows
     * the number of nodes (the inner blocks get the same values whatever the split) */
    const uint32_t workers = host_cl_env_nodes();
#else
    host_acc_pool_start();
    const uint32_t workers = host_acc_nworkers;
#endif
    uint32_t T = modes < 8u ? modes : 8u, B = modes;
    while (B > 2u * T && (uint64_t)(B + 2u * T) > amps) B = (B + 1u) / 2u;
    while ((uint64_t)(B + 2u * T) > amps && T > 1u) T /= 2u;
    if ((uint64_t)(B + 2u * T) > amps) B = (uint32_t)(amps > 2u * T ? amps - 2u * T : 1u);
    uint32_t W = (uint32_t)(amps / (B + 2u * T));
    if (W < 1u) W = 1u;
    if (W > batch) W = batch;
    if (W > (batch + workers - 1u) / workers) W = (batch + workers - 1u) / workers;
    uint32_t nchunks = (batch + W - 1u) / W;
    if (nchunks < workers && B >= 4u * T) {
        /* 波長だけでは足りない: 空間でも分ける（区画は光錐の 2 倍より細くしない） / wavelengths alone are not enough: split
         * spatially too (blocks no thinner than twice the light cone) */
        const uint32_t want = (workers + nchunks - 1u) / nchunks;
        uint32_t nb = (modes + want - 1u) / want;
        if (nb < 2u * T) nb = 2u * T;
        if (nb < B) B = nb;
    }
    M.B = B;
    M.T = T;
    M.W = W;
    M.nblocks = (modes + B - 1u) / B;
    nchunks = (batch + W - 1u) / W;
    double *tmp_re = (double *)host_acc_calloc(total, sizeof(double)), *tmp_im = (double *)host_acc_calloc(total, sizeof(double));
    double *a_re = out_re, *a_im = out_im, *b_re = tmp_re, *b_im = tmp_im;
    uint32_t tiles = 0u;
    for (uint32_t d0 = 0u; d0 < modes; d0 += T) {
        M.d0 = d0;
        M.d1 = d0 + T < modes ? d0 + T : modes;
        M.src_re = a_re;
        M.src_im = a_im;
        M.dst_re = b_re;
        M.dst_im = b_im;
#if defined(HOST_CL_ON)
        host_cl_parallel((uint64_t)M.nblocks * nchunks, &host_cl_m_tiler, &M, A->tile_spe);
#else
        host_acc_parallel((uint64_t)M.nblocks * nchunks, host_mvm_get, host_mvm_run, host_mvm_put, &M);
#endif
        double *t = a_re;
        a_re = b_re;
        b_re = t;
        t = a_im;
        a_im = b_im;
        b_im = t;
        tiles++;
        A->runs++;
        A->chunks += (uint64_t)M.nblocks * nchunks;
    }
    if (a_re != out_re) {
        memcpy(out_re, a_re, total * sizeof(double));
        memcpy(out_im, a_im, total * sizeof(double));
    }
    free(tmp_re);
    free(tmp_im);
    A->mvm_b = B;
    A->mvm_t = T;
    A->mvm_w = W;
    A->mvm_modes = modes;
    if (host_acc_stats()) fprintf(stderr, "[host] photonic mvm (bind_spe): %u modes x %u wavelengths -> %u depth tile(s) of %u column(s), each %u spatial block(s) of %u modes (+%u light cone per side) x %u WDM chunk(s) of %u wavelength(s), local store %u B\n", (unsigned)modes, (unsigned)batch, (unsigned)tiles, (unsigned)T, (unsigned)M.nblocks, (unsigned)B, (unsigned)T, (unsigned)nchunks, (unsigned)W, (unsigned)(A->tile_ls > HOST_ACC_LS_MAX ? HOST_ACC_LS_MAX : A->tile_ls));
}

/* ── FASCON_ACCEL_STATS=1: 終了時の数 / the counts at exit ── */
static void host_acc_report(const host_acc_arena *A, const char *what) {
    if (!A->used) return;
    if (A->domain == FASCON_ACCEL_DOMAIN_QUANTUM) {
        fprintf(stderr, "[host] quantum %s: %llu flush(es), %llu command(s); cells: %llu merge(s), %llu split(s), largest %llu qubit(s); tiling %s", what, (unsigned long long)A->flushes, (unsigned long long)A->cmds, (unsigned long long)A->merges, (unsigned long long)A->splits, (unsigned long long)A->maxcell, A->tile ? "on" : "off");
        if (A->tile) fprintf(stderr, " (chunks of 2^%u amplitudes = the low %u qubits of a cell, local store %u B): %llu fused gate(s) in %llu run(s) over %llu chunk(s)", (unsigned)host_q_tile_bits(A), (unsigned)host_q_tile_bits(A), (unsigned)A->tile_ls, (unsigned long long)A->fused, (unsigned long long)A->runs, (unsigned long long)A->chunks);
        fprintf(stderr, "\n");
    } else {
        fprintf(stderr, "[host] photonic %s: %llu flush(es), %llu command(s); Fock cells: %llu merge(s), %llu split(s), largest %llu mode(s); tiling %s", what, (unsigned long long)A->flushes, (unsigned long long)A->cmds, (unsigned long long)A->merges, (unsigned long long)A->splits, (unsigned long long)A->maxcell, A->tile ? "on" : "off");
        if (A->mvms != 0u) fprintf(stderr, "; %llu mvm(s), last tiled as %u-mode blocks x %u-column depth tiles x %u-wavelength chunks (%llu chunk run(s))", (unsigned long long)A->mvms, (unsigned)A->mvm_b, (unsigned)A->mvm_t, (unsigned)A->mvm_w, (unsigned long long)A->chunks);
        fprintf(stderr, "\n");
    }
}
static void host_acc_report_all(void) {
    char what[48];
    for (uint32_t d = 0u; d < 2u; d++) {
        for (uint32_t i = 0u; i < HOST_ACC_ARENAS; i++) {
            snprintf(what, sizeof what, "table %u", (unsigned)i);
            host_acc_report(&host_acc_tab[d][i], what);
        }
    }
    HOST_ACC_LOCK();
    for (uint32_t d = 0u; d < 2u; d++) host_acc_report(&host_acc_jobs[d].A, "batch runs");
    HOST_ACC_UNLOCK();
}
#endif /* F20_ACCEL_LIVE */
#endif /* (FASCON2_SPE && !F20_SPE_STUB) || F20_ACCEL_LIVE */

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
#if defined(HOST_CL_ON)
    /* --target cluster: FASCON_SPE_NODE 付きで起動したノードのプロセスは、プログラムを走らせずにタイルを受けて返す
     * --target cluster: a node process started with FASCON_SPE_NODE serves tiles and never runs the program */
    host_cl_node_check();
#endif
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
