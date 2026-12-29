/* spe_cluster_plugin.c — --target cluster の分散バックエンドの雛形（TCP。FASCON_SPE_LIB で読み込む。2026-12）
 * spe_cluster_plugin.c — a template distributed backend for --target cluster (TCP; loaded through FASCON_SPE_LIB;
 * December 2026)
 *
 * コンパイラも実行層も作り直さずに、spe_arena のチャンクと bind_spe のタイルを TCP の先の計算ノードへ送る。RDMA・MPI・独自の
 * バスへ替えるときは、下の「送る / 受ける」の 4 つの関数（node_connect・node_accept・io_read・io_write）を差し替える。
 * sends spe_arena chunks and bind_spe tiles to compute nodes across TCP without rebuilding the compiler or the runtime.
 * To switch to RDMA, MPI or a custom bus, replace the four transport functions below (node_connect, node_accept, io_read,
 * io_write).
 *
 *   Linux / macOS:  cc -shared -fPIC -O2 -pthread -I include examples/spe_cluster_plugin.c -o libspe_cluster.so
 *   Windows:        gcc -shared -O2 -I include examples/spe_cluster_plugin.c -o spe_cluster.dll -lws2_32
 *
 *   同じ機械で試す / try on one machine (the plugin starts FASCON_CLUSTER_NODES node processes, 2 by default):
 *     FASCON_SPE_LIB=./libspe_cluster.so fascon run app.fsc --target cluster
 *   機械をまたぐ / across machines (the same program binary on every node, started first):
 *     node:  FASCON_SPE_NODE=listen:7000 FASCON_SPE_LIB=./libspe_cluster.so ./app
 *     PPE:   FASCON_CLUSTER_PEERS=nodeA:7000,nodeB:7000 FASCON_SPE_LIB=./libspe_cluster.so ./app
 *
 * 決まり（include/fascon_accel_abi.h）/ rules (include/fascon_accel_abi.h):
 *   - タイルは自己完結: kernel_fn(タイル, arg) はタイルのバイト列と arg とプログラムの像だけで決まる。関数は
 *     host->kernel_id(kernel_fn) の番号で送り、ノードは host->kernel_fn(番号) で引く（ポインタはネットワークを通さない）
 *     tiles are self-contained: kernel_fn(tile, arg) depends on the tile bytes, arg and the program image only. Functions
 *     travel as host->kernel_id(kernel_fn) and nodes look them up with host->kernel_fn(number) (no pointer crosses a
 *     network)
 *   - 見出しはリトルエンディアンに固定（ノードの CPU が違ってもよい。チャンクの中身は #[wire] ならバイト順が決まっている）
 *     headers are fixed little-endian (nodes may have another CPU; a #[wire] chunk has a fixed byte order inside too)
 *   - ノードごとに 2 枚まで送っておく（ダブルバッファリング）。ノードは受け取りのスレッドが裏の面へ読む間に表の面を計算する
 *     up to two tiles are sent ahead per node (double buffering); a node computes the front buffer while its receiving
 *     thread reads into the back one
 * MIT OR Apache-2.0 */
#if !defined(_WIN32) && !defined(_POSIX_C_SOURCE)
#define _POSIX_C_SOURCE 200809L
#endif
#if defined(__APPLE__) && !defined(_DARWIN_C_SOURCE)
#define _DARWIN_C_SOURCE 1
#endif
#if defined(_WIN32) && !defined(FASCON_ACCEL_API)
#define FASCON_ACCEL_API __declspec(dllexport) /* 宣言から公開の印を付ける / export from the declarations on */
#endif
#include "fascon_accel_abi.h"

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#if defined(_WIN32)
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
typedef SOCKET sock_t;
#define BAD_SOCK INVALID_SOCKET
#define EXPORT __declspec(dllexport)
typedef SRWLOCK lock_t;
typedef CONDITION_VARIABLE cond_t;
#define LOCK(l) AcquireSRWLockExclusive(&(l))
#define UNLOCK(l) ReleaseSRWLockExclusive(&(l))
#define WAIT(c, l) SleepConditionVariableSRW(&(c), &(l), INFINITE, 0)
#define WAKE(c) WakeAllConditionVariable(&(c))
#define THREAD_RET DWORD WINAPI
#define THREAD_ARG LPVOID
#else
#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <netdb.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <pthread.h>
#include <signal.h>
#include <spawn.h>
#include <sys/socket.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <unistd.h>
extern char **environ;
typedef int sock_t;
#define BAD_SOCK (-1)
#define EXPORT __attribute__((visibility("default")))
typedef pthread_mutex_t lock_t;
typedef pthread_cond_t cond_t;
#define LOCK(l) pthread_mutex_lock(&(l))
#define UNLOCK(l) pthread_mutex_unlock(&(l))
#define WAIT(c, l) pthread_cond_wait(&(c), &(l))
#define WAKE(c) pthread_cond_broadcast(&(c))
#define THREAD_RET void *
#define THREAD_ARG void *
#endif

#ifndef STUB_ABI_VERSION
#define STUB_ABI_VERSION FASCON_ACCEL_ABI_VERSION
#endif
#define NODES_MAX 64u
#define WINDOW 2u   /* ノードごとに送っておくタイル（ダブルバッファリング） / tiles sent ahead per node (double buffering) */
#define QUEUE 256u  /* ノードを待つタイル / tiles waiting for a node */
#define RING 1024u  /* 引換券の輪 / the fence ring */
#define MAGIC 0x50435346u /* "FSCP" */
#define K_TILE 1u
#define K_RESULT 0x81u
#define K_REFUSED 0x82u
#define HDR_BYTES 40u

/* ───── 送る / 受ける（ここを RDMA・MPI・独自のバスへ差し替える） / transport (replace these for RDMA, MPI, a custom bus) ───── */
static int io_read(sock_t s, void *p, size_t n) {
    unsigned char *b = (unsigned char *)p;
    while (n > 0u) {
#if defined(_WIN32)
        const int got = recv(s, (char *)b, n > 0x40000000u ? 0x40000000 : (int)n, 0);
#else
        const ssize_t got = recv(s, b, n, 0);
        if (got < 0 && errno == EINTR) continue;
#endif
        if (got <= 0) return -1;
        b += (size_t)got;
        n -= (size_t)got;
    }
    return 0;
}
static int io_write(sock_t s, const void *p, size_t n) {
    const unsigned char *b = (const unsigned char *)p;
    while (n > 0u) {
#if defined(_WIN32)
        const int put = send(s, (const char *)b, n > 0x40000000u ? 0x40000000 : (int)n, 0);
#elif defined(MSG_NOSIGNAL)
        const ssize_t put = send(s, b, n, MSG_NOSIGNAL);
        if (put < 0 && errno == EINTR) continue;
#else
        const ssize_t put = send(s, b, n, 0);
        if (put < 0 && errno == EINTR) continue;
#endif
        if (put <= 0) return -1;
        b += (size_t)put;
        n -= (size_t)put;
    }
    return 0;
}
static void sock_close(sock_t s) {
#if defined(_WIN32)
    closesocket(s);
#else
    close(s);
#endif
}
static void sock_tune(sock_t s) {
#if !defined(_WIN32)
    (void)fcntl(s, F_SETFD, FD_CLOEXEC); /* ノードのプロセスへ引き継がない / not inherited by node processes */
#endif
    int one = 1;
    (void)setsockopt(s, IPPROTO_TCP, TCP_NODELAY, (const char *)&one, sizeof one);
#if defined(SO_NOSIGPIPE)
    (void)setsockopt(s, SOL_SOCKET, SO_NOSIGPIPE, (const char *)&one, sizeof one);
#endif
}
static void net_init(void) {
#if defined(_WIN32)
    static int done;
    if (!done) {
        WSADATA w;
        (void)WSAStartup(MAKEWORD(2, 2), &w);
        done = 1;
    }
#else
    signal(SIGPIPE, SIG_IGN);
#endif
}
/* "host:port" へつなぐ / connect to "host:port" */
static sock_t node_connect(const char *spec) {
    char host[256];
    const char *colon = strrchr(spec, ':');
    if (colon == NULL || (size_t)(colon - spec) >= sizeof host) return BAD_SOCK;
    memcpy(host, spec, (size_t)(colon - spec));
    host[colon - spec] = '\0';
    struct addrinfo hints, *res = NULL;
    memset(&hints, 0, sizeof hints);
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    if (getaddrinfo(host, colon + 1, &hints, &res) != 0 || res == NULL) return BAD_SOCK;
    sock_t s = BAD_SOCK;
    for (struct addrinfo *a = res; a != NULL && s == BAD_SOCK; a = a->ai_next) {
        s = socket(a->ai_family, a->ai_socktype, a->ai_protocol);
        if (s != BAD_SOCK && connect(s, a->ai_addr, (int)a->ai_addrlen) != 0) {
            sock_close(s);
            s = BAD_SOCK;
        }
    }
    freeaddrinfo(res);
    if (s != BAD_SOCK) sock_tune(s);
    return s;
}
/* 待ち受けて 1 本受ける（port 0 = 空いている番号。*bound に番号） / listen and accept one connection (port 0 = any free port;
 * the port goes to *bound) */
static sock_t node_listen(const char *addr, unsigned port, unsigned *bound) {
    sock_t l = socket(AF_INET, SOCK_STREAM, 0);
    if (l == BAD_SOCK) return BAD_SOCK;
#if !defined(_WIN32)
    (void)fcntl(l, F_SETFD, FD_CLOEXEC);
#endif
    int one = 1;
    (void)setsockopt(l, SOL_SOCKET, SO_REUSEADDR, (const char *)&one, sizeof one);
    struct sockaddr_in sa;
    memset(&sa, 0, sizeof sa);
    sa.sin_family = AF_INET;
    sa.sin_port = htons((unsigned short)port);
    sa.sin_addr.s_addr = inet_addr(addr);
    socklen_t len = sizeof sa;
    if (bind(l, (struct sockaddr *)&sa, sizeof sa) != 0 || listen(l, (int)NODES_MAX) != 0 || getsockname(l, (struct sockaddr *)&sa, &len) != 0) {
        sock_close(l);
        return BAD_SOCK;
    }
    if (bound != NULL) *bound = ntohs(sa.sin_port);
    return l;
}
static sock_t node_accept(sock_t l) {
    sock_t s = accept(l, NULL, NULL);
    if (s != BAD_SOCK) sock_tune(s);
    return s;
}

/* ───── 見出し（リトルエンディアンに固定） / the header (fixed little-endian) ───── */
typedef struct {
    uint32_t magic, kind;
    uint64_t seq, kernel, arg, bytes;
} hdr_t;
static void put32(unsigned char *p, uint32_t v) {
    for (int i = 0; i < 4; i++) p[i] = (unsigned char)(v >> (8 * i));
}
static void put64(unsigned char *p, uint64_t v) {
    for (int i = 0; i < 8; i++) p[i] = (unsigned char)(v >> (8 * i));
}
static uint32_t get32(const unsigned char *p) {
    uint32_t v = 0u;
    for (int i = 3; i >= 0; i--) v = (v << 8) | p[i];
    return v;
}
static uint64_t get64(const unsigned char *p) {
    uint64_t v = 0u;
    for (int i = 7; i >= 0; i--) v = (v << 8) | p[i];
    return v;
}
static int hdr_write(sock_t s, const hdr_t *h) {
    unsigned char b[HDR_BYTES];
    put32(b, h->magic);
    put32(b + 4, h->kind);
    put64(b + 8, h->seq);
    put64(b + 16, h->kernel);
    put64(b + 24, h->arg);
    put64(b + 32, h->bytes);
    return io_write(s, b, sizeof b);
}
static int hdr_read(sock_t s, hdr_t *h) {
    unsigned char b[HDR_BYTES];
    if (io_read(s, b, sizeof b) != 0) return -1;
    h->magic = get32(b);
    h->kind = get32(b + 4);
    h->seq = get64(b + 8);
    h->kernel = get64(b + 16);
    h->arg = get64(b + 24);
    h->bytes = get64(b + 32);
    return h->magic == MAGIC ? 0 : -1;
}

/* ───── PPE の側 / the PPE side ───── */
typedef struct {
    uint64_t seq, kernel, arg, bytes;
    unsigned char *mem;
    int sent;
} job_t;
typedef struct {
    sock_t s;
    job_t fly[WINDOW];
    uint32_t fhead, ftail;
    uint64_t tiles;
} node_t;
static const fascon_spe_host_t *H;
static node_t nodes[NODES_MAX];
static uint32_t nnodes;
static int started, stopping;
static job_t q[QUEUE];
static uint32_t qh, qt;
static uint64_t issued, pending, done_ring[RING];
#if defined(_WIN32)
static lock_t mu = SRWLOCK_INIT;
static cond_t cv = CONDITION_VARIABLE_INIT;
#else
static lock_t mu = PTHREAD_MUTEX_INITIALIZER;
static cond_t cv = PTHREAD_COND_INITIALIZER;
static pid_t pids[NODES_MAX];
#endif

/* 続けられないときは止める。_Exit は終了時の後始末を走らせない（後始末は送りかけのタイルを待つので、ここから走らせると固まる。
 * ノードは接続が切れたのを読んで自分で終わる） / stop when going on is impossible. _Exit skips the clean-up at exit (that
 * clean-up waits for tiles in flight, so running it from here would hang; nodes read the dropped connection and end by
 * themselves) */
static void fail(const char *why) {
    fprintf(stderr, "[spe_cluster_plugin] %s\n", why);
    fflush(stderr);
    _Exit(70);
}
static THREAD_RET sender(THREAD_ARG p) {
    node_t *N = (node_t *)p;
    LOCK(mu);
    for (;;) {
        while (!stopping && !(qh != qt && N->ftail - N->fhead < WINDOW)) WAIT(cv, mu);
        if (stopping) break;
        const uint32_t slot = N->ftail % WINDOW;
        N->fly[slot] = q[qh % QUEUE];
        N->fly[slot].sent = 0;
        qh++;
        N->ftail++;
        const job_t j = N->fly[slot];
        WAKE(cv);
        UNLOCK(mu);
        hdr_t h = { MAGIC, K_TILE, j.seq, j.kernel, j.arg, j.bytes };
        if (hdr_write(N->s, &h) != 0 || io_write(N->s, j.mem, (size_t)j.bytes) != 0) fail("a node does not take tiles any more");
        LOCK(mu);
        N->fly[slot].sent = 1;
        N->tiles++;
        WAKE(cv);
    }
    UNLOCK(mu);
    return 0;
}
static THREAD_RET receiver(THREAD_ARG p) {
    node_t *N = (node_t *)p;
    for (;;) {
        hdr_t h;
        if (hdr_read(N->s, &h) != 0) {
            LOCK(mu);
            const int st = stopping;
            UNLOCK(mu);
            if (st) break;
            fail("a node closed its connection");
        }
        LOCK(mu);
        while (N->fhead != N->ftail && !N->fly[N->fhead % WINDOW].sent) WAIT(cv, mu);
        const int any = N->fhead != N->ftail;
        const job_t j = N->fly[N->fhead % WINDOW];
        UNLOCK(mu);
        if (!any || h.kind != K_RESULT || h.seq != j.seq || h.bytes != j.bytes) fail("a node refused a tile or answered out of order");
        if (io_read(N->s, j.mem, (size_t)j.bytes) != 0) fail("a node closed its connection");
        LOCK(mu);
        N->fhead++;
        done_ring[j.seq % RING] = j.seq;
        pending--;
        WAKE(cv);
        UNLOCK(mu);
    }
    return 0;
}
static void start_thread(THREAD_RET (*fn)(THREAD_ARG), void *arg) {
#if defined(_WIN32)
    HANDLE t = CreateThread(NULL, 0, fn, arg, 0, NULL);
    if (t == NULL) fail("cannot create a thread");
    CloseHandle(t);
#else
    pthread_t t;
    if (pthread_create(&t, NULL, fn, arg) != 0) fail("cannot create a thread");
    pthread_detach(t);
#endif
}
/* 同じプログラムをノードとして起動する（FASCON_SPE_NODE=tcp:127.0.0.1:<番号>） / start the same program as a node
 * (FASCON_SPE_NODE=tcp:127.0.0.1:<port>) */
static void spawn_node(unsigned port, uint32_t k) {
    char node_var[64], index_var[48];
    snprintf(node_var, sizeof node_var, "tcp:127.0.0.1:%u", port);
    snprintf(index_var, sizeof index_var, "%u", (unsigned)k);
#if defined(_WIN32)
    SetEnvironmentVariableA("FASCON_SPE_NODE", node_var);
    SetEnvironmentVariableA("FASCON_SPE_NODE_INDEX", index_var);
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    char cmd[4200];
    snprintf(cmd, sizeof cmd, "\"%s\"", H->program);
    const BOOL ok = CreateProcessA(H->program, cmd, NULL, NULL, FALSE, 0, NULL, NULL, &si, &pi);
    SetEnvironmentVariableA("FASCON_SPE_NODE", NULL);
    SetEnvironmentVariableA("FASCON_SPE_NODE_INDEX", NULL);
    if (!ok) fail("cannot start a node process");
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
#else
    size_t ne = 0u;
    while (environ[ne] != NULL) ne++;
    char **envp = (char **)calloc(ne + 3u, sizeof *envp);
    if (envp == NULL) fail("no memory");
    size_t j = 0u;
    for (size_t i = 0u; i < ne; i++) {
        if (strncmp(environ[i], "FASCON_SPE_NODE=", 16u) != 0 && strncmp(environ[i], "FASCON_SPE_NODE_INDEX=", 22u) != 0) envp[j++] = environ[i];
    }
    char a[96], b[96];
    snprintf(a, sizeof a, "FASCON_SPE_NODE=%s", node_var);
    snprintf(b, sizeof b, "FASCON_SPE_NODE_INDEX=%s", index_var);
    envp[j++] = a;
    envp[j++] = b;
    envp[j] = NULL;
    char *argv[2] = { (char *)H->program, NULL };
    posix_spawn_file_actions_t fa;
    posix_spawn_file_actions_init(&fa);
    posix_spawn_file_actions_addopen(&fa, 0, "/dev/null", O_RDONLY, 0);
    posix_spawn_file_actions_addopen(&fa, 1, "/dev/null", O_WRONLY, 0);
    const int rc = posix_spawn(&pids[k], H->program, &fa, NULL, argv, envp);
    posix_spawn_file_actions_destroy(&fa);
    free(envp);
    if (rc != 0) fail("cannot start a node process");
#endif
}
static void shutdown_nodes(void) {
    LOCK(mu);
    while (pending != 0u) WAIT(cv, mu);
    stopping = 1;
    WAKE(cv);
    UNLOCK(mu);
    /* 先に全部の接続へ終わりを送ってから待つ（受け入れた順とプロセスの順は同じとは限らない） / send the end on every
     * connection first, then wait (the order of accepting need not match the order of the processes) */
    uint64_t total = 0u;
    for (uint32_t i = 0u; i < nnodes; i++) {
#if defined(_WIN32)
        shutdown(nodes[i].s, SD_SEND);
#else
        shutdown(nodes[i].s, SHUT_WR);
#endif
        total += nodes[i].tiles;
    }
#if !defined(_WIN32)
    for (uint32_t i = 0u; i < nnodes; i++) {
        if (pids[i] > 0) {
            int st = 0;
            while (waitpid(pids[i], &st, 0) < 0 && errno == EINTR) {
            }
        }
    }
#endif
    const char *e = getenv("FASCON_ACCEL_STATS");
    if (e != NULL && *e != '\0' && *e != '0') fprintf(stderr, "[spe_cluster_plugin] %u TCP node(s), %llu tile(s) sent (window %u)\n", (unsigned)nnodes, (unsigned long long)total, (unsigned)WINDOW);
}
static void start_nodes(void) {
    if (H == NULL) fail("fascon_spe_cluster_attach was not called (build the program with --target cluster)");
    net_init();
    const char *peers = getenv("FASCON_CLUSTER_PEERS");
    if (peers != NULL && *peers != '\0') {
        /* 先に起動した別の機械のノードへつなぐ / connect to nodes started first on other machines */
        char list[4096];
        snprintf(list, sizeof list, "%s", peers);
        for (char *tok = strtok(list, ","); tok != NULL && nnodes < NODES_MAX; tok = strtok(NULL, ",")) {
            nodes[nnodes].s = node_connect(tok);
            if (nodes[nnodes].s == BAD_SOCK) fail("cannot connect to a peer of FASCON_CLUSTER_PEERS");
            nnodes++;
        }
    } else {
        /* 同じ機械にノードのプロセスを立てる / start node processes on this machine */
        uint32_t n = H->nodes != 0u ? H->nodes : 2u;
        const char *e = getenv("FASCON_CLUSTER_NODES");
        if (e == NULL || *e == '\0') n = 2u;
        if (n > NODES_MAX) n = NODES_MAX;
        unsigned port = 0u;
        sock_t l = node_listen("127.0.0.1", 0u, &port);
        if (l == BAD_SOCK) fail("cannot listen on 127.0.0.1");
        for (uint32_t k = 0u; k < n; k++) spawn_node(port, k);
        for (uint32_t k = 0u; k < n; k++) {
            nodes[k].s = node_accept(l);
            if (nodes[k].s == BAD_SOCK) fail("a node did not connect");
        }
        sock_close(l);
        nnodes = n;
    }
    for (uint32_t k = 0u; k < nnodes; k++) {
        start_thread(sender, &nodes[k]);
        start_thread(receiver, &nodes[k]);
    }
    atexit(shutdown_nodes);
}

EXPORT uint32_t fascon_accel_plugin_abi_version(void) { return STUB_ABI_VERSION; }
EXPORT void fascon_spe_cluster_attach(const fascon_spe_host_t *host) {
    if (host != NULL && host->size >= sizeof *host) H = host;
}
EXPORT int fascon_plat_spe_dispatch(uint32_t arena_id, uint32_t slot_idx, void (*kernel_fn)(void *, uint64_t), void *main_mem_ptr, size_t chunk_bytes, uint64_t arg, uint64_t *out_fence) {
    (void)arena_id;
    (void)slot_idx;
    const uint64_t id = H != NULL ? H->kernel_id(kernel_fn) : FASCON_SPE_NO_KERNEL;
    if (id == FASCON_SPE_NO_KERNEL) {
        /* 番号の無い関数（--target cluster で作っていないプログラム）: この機械でその場で / a function without a number (a program
         * not built with --target cluster): run it here, in place */
        kernel_fn(main_mem_ptr, arg);
        *out_fence = 0u;
        return 0;
    }
    LOCK(mu);
    if (!started) {
        started = 1;
        UNLOCK(mu);
        start_nodes();
        LOCK(mu);
    }
    while (qt - qh >= QUEUE || (issued >= RING && done_ring[(issued + 1u) % RING] + RING < issued + 1u)) WAIT(cv, mu);
    const uint64_t seq = ++issued;
    pending++;
    job_t j = { seq, id, arg, (uint64_t)chunk_bytes, (unsigned char *)main_mem_ptr, 0 };
    q[qt % QUEUE] = j;
    qt++;
    WAKE(cv);
    UNLOCK(mu);
    *out_fence = seq;
    return 0;
}
EXPORT int fascon_plat_spe_poll(uint64_t fence) {
    LOCK(mu);
    const int ok = fence == 0u || done_ring[fence % RING] >= fence;
    UNLOCK(mu);
    return ok;
}
EXPORT void fascon_plat_spe_wait(uint64_t fence) {
    if (fence == 0u) return;
    LOCK(mu);
    while (done_ring[fence % RING] < fence) WAIT(cv, mu);
    UNLOCK(mu);
}

/* ───── ノードの側（FASCON_SPE_NODE が付いたプロセス） / the node side (a process started with FASCON_SPE_NODE) ───── */
typedef struct {
    sock_t s;
    unsigned char *buf[2];
    hdr_t hdr[2];
    int state[2]; /* 0 = 空き、1 = 受けた、2 = 終わり / 0 = free, 1 = received, 2 = the end */
    uint64_t cap;
    lock_t m;
    cond_t c;
} serve_t;
static THREAD_RET node_receiver(THREAD_ARG p) {
    serve_t *S = (serve_t *)p;
    for (uint64_t k = 0u;; k++) {
        const uint32_t b = (uint32_t)(k & 1u);
        LOCK(S->m);
        while (S->state[b] != 0) WAIT(S->c, S->m);
        UNLOCK(S->m);
        hdr_t h;
        int end = hdr_read(S->s, &h) != 0 || h.kind != K_TILE || h.bytes > S->cap;
        if (!end && io_read(S->s, S->buf[b], (size_t)h.bytes) != 0) end = 1;
        LOCK(S->m);
        S->hdr[b] = h;
        S->state[b] = end ? 2 : 1;
        WAKE(S->c);
        UNLOCK(S->m);
        if (end) break;
    }
    return 0;
}
EXPORT int fascon_spe_cluster_node_main(const fascon_spe_host_t *host) {
    net_init();
    const char *spec = host->node;
    sock_t s = BAD_SOCK;
    if (strncmp(spec, "tcp:", 4u) == 0) {
        s = node_connect(spec + 4);
    } else if (strncmp(spec, "listen:", 7u) == 0) {
        sock_t l = node_listen("0.0.0.0", (unsigned)strtoul(spec + 7, NULL, 10), NULL);
        if (l != BAD_SOCK) {
            s = node_accept(l);
            sock_close(l);
        }
    }
    if (s == BAD_SOCK) {
        fprintf(stderr, "[spe_cluster_plugin] node: FASCON_SPE_NODE=%s: cannot reach the PPE (tcp:<host>:<port> or listen:<port>)\n", spec);
        return 2;
    }
    serve_t *S = (serve_t *)calloc(1u, sizeof *S);
    if (S == NULL) return 3;
    S->s = s;
    S->cap = host->tile_bytes_max();
    S->buf[0] = (unsigned char *)malloc((size_t)S->cap + 16u);
    S->buf[1] = (unsigned char *)malloc((size_t)S->cap + 16u);
    if (S->buf[0] == NULL || S->buf[1] == NULL) return 3;
#if defined(_WIN32)
    InitializeSRWLock(&S->m);
    InitializeConditionVariable(&S->c);
    HANDLE th = CreateThread(NULL, 0, node_receiver, S, 0, NULL);
    if (th == NULL) return 3;
#else
    pthread_mutex_init(&S->m, NULL);
    pthread_cond_init(&S->c, NULL);
    pthread_t th;
    if (pthread_create(&th, NULL, node_receiver, S) != 0) return 3;
#endif
    int rc = 0;
    uint64_t served = 0u;
    for (uint64_t k = 0u;; k++) {
        const uint32_t b = (uint32_t)(k & 1u);
        LOCK(S->m);
        while (S->state[b] == 0) WAIT(S->c, S->m);
        const int st = S->state[b];
        hdr_t h = S->hdr[b];
        UNLOCK(S->m);
        if (st == 2) break;
        /* 番号を表で引く（ポインタは受け取らない）。知らない番号は断る / look the number up in the table (no pointer is ever
         * received); refuse unknown numbers */
        const fascon_spe_kernel_fn fn = host->kernel_fn(h.kernel);
        if (fn == NULL) {
            fprintf(stderr, "[spe_cluster_plugin] node: refused kernel number %llu (outside the kernel table)\n", (unsigned long long)h.kernel);
            h.kind = K_REFUSED;
            h.bytes = 0u;
            rc = 4;
        } else {
            fn(S->buf[b], h.arg);
            h.kind = K_RESULT;
            served++;
        }
        if (hdr_write(s, &h) != 0 || (h.bytes > 0u && io_write(s, S->buf[b], (size_t)h.bytes) != 0)) break;
        LOCK(S->m);
        S->state[b] = 0;
        WAKE(S->c);
        UNLOCK(S->m);
        if (rc != 0) break;
    }
    /* 拒んだときは受けのスレッドを待たない（呼び手 = 実行層はすぐにプロセスを終える） / after a refusal, do not wait for the
     * receiving thread (the caller, the runtime, ends the process right away) */
    if (rc != 0) return rc;
#if defined(_WIN32)
    WaitForSingleObject(th, INFINITE);
    CloseHandle(th);
#else
    pthread_join(th, NULL);
#endif
    sock_close(s);
    const char *e = getenv("FASCON_ACCEL_STATS");
    if (e != NULL && *e != '\0' && *e != '0') fprintf(stderr, "[spe_cluster_plugin] node %s: %llu tile(s) served over TCP\n", getenv("FASCON_SPE_NODE_INDEX") != NULL ? getenv("FASCON_SPE_NODE_INDEX") : spec, (unsigned long long)served);
    return rc;
}
