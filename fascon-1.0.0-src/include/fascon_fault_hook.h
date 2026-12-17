/* fascon_fault_hook.h — catch_fault の局所回復の監視フック（Fascon 1.0、2026-12）
 * fascon_fault_hook.h — the monitoring hook of catch_fault local recovery (Fascon 1.0, December 2026)
 *
 * 巻き戻しを出した catch_fault の区間が異常の道を通るたびに、実行層は fascon_plat_fault_recovered を 1 回呼ぶ。既定は
 * 実行層（runtime/fascon2_rt.h の実装）の弱シンボルで、何もしない。BSP（fascon_plat_* の層）かアプリの C が同じ名前の
 * 関数を定義すると、リンカがそちらを使う。エラーの計数・テレメトリ・ログをコンパイラを改造せずに差し込める。
 * `fascon run` はソースの隣の <名前>.fault.c を一緒にビルドする（例: examples/fault_telemetry.fault.c）。
 * each time a catch_fault section that emitted a rollback takes the error path, the runtime calls
 * fascon_plat_fault_recovered once. Its default is a weak symbol of the runtime (the implementation in
 * runtime/fascon2_rt.h) that does nothing; when the BSP (the fascon_plat_* layer) or the app's C defines a function of the
 * same name, the linker takes that one. Error counting, telemetry and logging plug in without changing the compiler.
 * `fascon run` builds <name>.fault.c next to the source along with it (example: examples/fault_telemetry.fault.c).
 *
 * 決まり / rules:
 *   - info は呼び出しの間だけ有効。site は静的な文字列（"ファイル:行:桁"） / info is valid during the call only; site is a
 *     static string ("file:line:column")
 *   - フックが呼ばれる時点で、区間の own・ハンドルは解放済み、bump_arena とフレームリージョンの先頭は入口の印へ戻っている
 *     when the hook runs, the owns and handles of the section are already dropped and the bump-arena and frame-region tops
 *     are back at their entry marks
 *   - フックの中で Fascon の関数を呼ばない・異常を起こさない（区間の外のラッチはまだ戻していない） / do not call Fascon
 *     functions or fault inside the hook (the latch outside the section is not restored yet)
 *   - 強いシンボルは 1 つだけ（BSP とアプリの両方では定義しない） / one strong symbol only (not in both the BSP and the app)
 * MIT OR Apache-2.0 */
#ifndef FASCON_FAULT_HOOK_H
#define FASCON_FAULT_HOOK_H
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define FASCON_RECOVER_BUMP 1u  /* バンプアリーナの先頭を戻した / bump-arena tops were put back */
#define FASCON_RECOVER_FRAME 2u /* フレームリージョンの先頭を戻した / the frame-region top was put back */
#define FASCON_RECOVER_DROPS 4u /* 区間の own・ハンドルを解放した / owns and handles of the section were dropped */

/* フックへ渡す記録（呼び出しの間だけ有効。後ろにだけ伸びる: size で確かめる） / the record handed to the hook (valid during
 * the call only; it only grows at the end: check size) */
typedef struct fascon_fault_recovery {
    uint32_t size;       /* sizeof(fascon_fault_recovery_t) */
    uint32_t flags;      /* FASCON_RECOVER_* */
    int64_t err;         /* FaultError の番号（ESTALE など） / the FaultError code (ESTALE, ...) */
    const char *site;    /* catch_fault の場所 "ファイル:行:桁" / where the catch_fault is ("file:line:column") */
    uint32_t flt;        /* ラッチのビット / the latch bits */
    uint32_t bump_slots; /* 巻き戻したバンプのスロットの数 / bump slots rolled back */
} fascon_fault_recovery_t;

void fascon_plat_fault_recovered(const fascon_fault_recovery_t *info);

#ifdef __cplusplus
}
#endif

#endif /* FASCON_FAULT_HOOK_H */
