/*
 * fascon_ffi.h — crypto::ffi_bridge の C の側の共通部分（表のバイトと C の配列の写し合い）
 * the shared C side of crypto::ffi_bridge (copying between table bytes and C arrays)
 *
 * crypto::ffi_bridge を取り込んだプログラムの生成 C は、#[stable_abi] の表（公開のバイト列 ffi_bufs・#[secret] の鍵
 * ffi_keys）を読み書きする関数を extern "C" で公開する。C の側へ渡るのは Id（生の整数）だけで、C の側はこの関数で
 * バイトを写す。Id の型は生成 C と同じ f20_id_t（fascon2_rt.h。--target generic-os の 64 ビット Id では
 * -DFASCON2_ID64 をそろえる）。無効な Id（偽造・返した後の Id）は、Fascon の側の検証で長さ 0 として扱われる
 * The generated C of a program that imports crypto::ffi_bridge exports, through extern "C", functions that read and
 * write the #[stable_abi] tables (public bytes in ffi_bufs, #[secret] keys in ffi_keys). Only Ids (raw integers) cross
 * to C, and the C side copies bytes with these functions. The Id type is f20_id_t, as in the generated C (fascon2_rt.h;
 * pass the same -DFASCON2_ID64 for the 64-bit Ids of --target generic-os). Invalid Ids (forged ones, or Ids of returned
 * rows) are seen as length 0 because the Fascon side validates them
 *
 *   C の側で書く関数（0 = 成功、2 = 入力が不正・認証の失敗、ほか = 失敗） / functions the C side writes (0 = success,
 *   2 = invalid input or failed authentication, others = failure):
 *     crypto_ffi_bridge__c_sha256(in, out)
 *     crypto_ffi_bridge__c_aes256_gcm_seal(key, nonce, aad, pt, ct, tag)
 *     crypto_ffi_bridge__c_aes256_gcm_open(key, nonce, aad, ct, tag, pt)
 *     crypto_ffi_bridge__c_chacha20_poly1305_seal(key, nonce, aad, pt, ct, tag)
 *     crypto_ffi_bridge__c_chacha20_poly1305_open(key, nonce, aad, ct, tag, pt)
 *     crypto_ffi_bridge__c_x25519(out_key, scalar_key, point)
 *   実装例: fascon_ffi_mbedtls.c（mbedTLS 2.28 / 3.x）・fascon_ffi_bearssl.c（BearSSL 0.6）
 *   implementations: fascon_ffi_mbedtls.c (mbedTLS 2.28 / 3.x) and fascon_ffi_bearssl.c (BearSSL 0.6)
 */
#ifndef FASCON_FFI_H
#define FASCON_FFI_H

#include "fascon2_rt.h"

/* 表の大きさ（lib/crypto/ffi_bridge.fsc と同じ） / table sizes (the same as lib/crypto/ffi_bridge.fsc) */
#define FASCON_FFI_BUF_MAX 4096u
#define FASCON_FFI_KEY_MAX 64u

/* Fascon の側が公開する関数 / the functions the Fascon side exports */
uint32_t crypto_ffi_bridge__ffi_len(f20_id_t b);
uint32_t crypto_ffi_bridge__ffi_get(f20_id_t b, uint32_t i);
bool crypto_ffi_bridge__ffi_set(f20_id_t b, uint32_t i, uint32_t v);
bool crypto_ffi_bridge__ffi_set_len(f20_id_t b, uint32_t n);
uint32_t crypto_ffi_bridge__ffi_key_len(f20_id_t k);
uint32_t crypto_ffi_bridge__ffi_key_get(f20_id_t k, uint32_t i);
bool crypto_ffi_bridge__ffi_key_set(f20_id_t k, uint32_t i, uint32_t v);

/* C の側で書く関数 / the functions the C side writes */
uint32_t crypto_ffi_bridge__c_sha256(f20_id_t in, f20_id_t out);
uint32_t crypto_ffi_bridge__c_aes256_gcm_seal(f20_id_t key, f20_id_t nonce, f20_id_t aad, f20_id_t pt, f20_id_t ct, f20_id_t tag);
uint32_t crypto_ffi_bridge__c_aes256_gcm_open(f20_id_t key, f20_id_t nonce, f20_id_t aad, f20_id_t ct, f20_id_t tag, f20_id_t pt);
uint32_t crypto_ffi_bridge__c_chacha20_poly1305_seal(f20_id_t key, f20_id_t nonce, f20_id_t aad, f20_id_t pt, f20_id_t ct, f20_id_t tag);
uint32_t crypto_ffi_bridge__c_chacha20_poly1305_open(f20_id_t key, f20_id_t nonce, f20_id_t aad, f20_id_t ct, f20_id_t tag, f20_id_t pt);
uint32_t crypto_ffi_bridge__c_x25519(f20_id_t out, f20_id_t scalar, f20_id_t point);

/* 表 → C の配列（長さ。cap を超えれば UINT32_MAX） / table → C array (the length; UINT32_MAX beyond cap) */
static inline uint32_t fascon_ffi_in(f20_id_t b, uint8_t *dst, uint32_t cap) {
    const uint32_t n = crypto_ffi_bridge__ffi_len(b);
    if (n > cap) return UINT32_MAX;
    for (uint32_t i = 0; i < n; i++) dst[i] = (uint8_t)crypto_ffi_bridge__ffi_get(b, i);
    return n;
}

/* C の配列 → 表（長さがちょうど n の行だけ） / C array → table (only into a row of exactly n bytes) */
static inline bool fascon_ffi_out(f20_id_t b, const uint8_t *src, uint32_t n) {
    if (crypto_ffi_bridge__ffi_len(b) != n) return false;
    for (uint32_t i = 0; i < n; i++) {
        if (!crypto_ffi_bridge__ffi_set(b, i, src[i])) return false;
    }
    return true;
}

static inline uint32_t fascon_ffi_key_in(f20_id_t k, uint8_t *dst, uint32_t cap) {
    const uint32_t n = crypto_ffi_bridge__ffi_key_len(k);
    if (n > cap) return UINT32_MAX;
    for (uint32_t i = 0; i < n; i++) dst[i] = (uint8_t)crypto_ffi_bridge__ffi_key_get(k, i);
    return n;
}

static inline bool fascon_ffi_key_out(f20_id_t k, const uint8_t *src, uint32_t n) {
    if (crypto_ffi_bridge__ffi_key_len(k) != n) return false;
    for (uint32_t i = 0; i < n; i++) {
        if (!crypto_ffi_bridge__ffi_key_set(k, i, src[i])) return false;
    }
    return true;
}

/* C の側の一時的な鍵・平文の消去（volatile で消えない書き込み） / wiping temporary keys and plaintexts on the C side
 * (volatile stores that are not optimised away) */
static inline void fascon_ffi_wipe(void *p, size_t n) {
    volatile uint8_t *q = (volatile uint8_t *)p;
    while (n-- > 0u) *q++ = 0u;
}

#endif /* FASCON_FFI_H */
