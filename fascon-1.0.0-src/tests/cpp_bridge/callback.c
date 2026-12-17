/* tests/cpp_bridge/callback_view.fsc と callback_value.fsc の C の側: 公開の関数 release_job を呼び戻す（正誤表 6）
 * the C side of tests/cpp_bridge/callback_view.fsc and callback_value.fsc: calls back the exported release_job (errata
 * item 6) */
#include <stdint.h>

uint32_t release_job(uint32_t id);

/* ビューに書いてから呼び戻す / writes through the view, then calls back */
uint32_t c_with_view(uint32_t id, uint32_t *v) {
    *v += 1u;
    return release_job(id);
}

/* 値だけを受け取って呼び戻す / takes values only and calls back */
uint32_t c_call_back(uint32_t id) {
    return release_job(id);
}
