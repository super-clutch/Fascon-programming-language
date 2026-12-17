/* fault_recovery.fault.c — catch_fault の監視フックの例（エラーの計数とテレメトリ。2026-12）
 * fault_recovery.fault.c — an example of the catch_fault monitoring hook (error counting and telemetry; December 2026)
 *
 * fascon run は、ソースの隣の <名前>.fault.c をプログラムと一緒にビルドする。実行層の既定の fascon_plat_fault_recovered は
 * 何もしない弱シンボルなので、ここの強い定義が使われる。BSP に置くときも同じ関数を 1 回だけ定義する。
 * fascon run builds <name>.fault.c next to the source along with the program. The default fascon_plat_fault_recovered of
 * the runtime is a weak symbol that does nothing, so the strong definition here is used. In a BSP, define the same
 * function once.
 *
 * フックは巻き戻しと解放のあとに呼ばれる。info は呼び出しの間だけ有効で、フックの中で異常を起こさないこと。
 * The hook is called after the rollback and the drops. info is valid during the call only; do not fault inside the hook.
 * MIT OR Apache-2.0 */
#include <stdio.h>
#include <stdlib.h>

/* fascon run は出力のフォルダの fascon2_rt.h と、生成 C と同じ FASCON2_* の印でこのファイルを翻訳する。ほかの C（BSP など）は
 * 公開ヘッダ include/fascon_fault_hook.h でもよい（同じ型・同じ印。どちらを先に取り込んでもよい）
 * fascon run compiles this file with fascon2_rt.h of the output folder and the FASCON2_* markers of the generated C. Other C
 * (a BSP, for example) may use the public header include/fascon_fault_hook.h instead (the same types and flags; either
 * may come first) */
#include "fascon2_rt.h"

static unsigned long recoveries, stale, overflow, other, slots;
static unsigned flags_seen;
static const char *last_site = "";

static void telemetry(void) {
    fprintf(stderr, "[telemetry] %lu local recoveries (ESTALE %lu, EOVERFLOW %lu, other %lu), %lu bump slots given back, flags 0x%x, last at %s\n", recoveries, stale, overflow, other, slots, flags_seen, last_site);
}

void fascon_plat_fault_recovered(const fascon_fault_recovery_t *info) {
    if (recoveries++ == 0u) atexit(telemetry);
    if (info->size < sizeof *info) return; /* an older, shorter record: count it only */
    if (info->err == 116) {
        stale++;
    } else if (info->err == 75) {
        overflow++;
    } else {
        other++;
    }
    slots += info->bump_slots;
    flags_seen |= info->flags;
    last_site = info->site;
}
