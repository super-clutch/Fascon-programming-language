/*
 * fascon_ffi_bearssl.c — crypto::ffi_bridge の C の側を BearSSL（0.6）で書いた例（定数時間の実装 ct64 / ctmul / ct を使う）
 * the C side of crypto::ffi_bridge written with BearSSL (0.6), using its constant-time implementations (ct64 / ctmul / ct)
 *
 *   fascon build app.fsc --out-dir build
 *   cc -std=c11 -O2 -DFASCON2_HOSTED_MMIO -DFASCON2_CRYPTO -Ibuild -Ibsp/ffi build/app.fascon.c \
 *      bsp/host/fascon2_plat_host.c bsp/ffi/fascon_ffi_bearssl.c -lbearssl -o app
 *
 * 作業用の配列は static（小さなマイコンのスタックを使わない。そのため再入はできない）。鍵・平文の一時的な写しは
 * 使い終わったら volatile で消す
 * working arrays are static (no large stack frames on small microcontrollers, which also means no re-entrancy).
 * Temporary copies of keys and plaintexts are wiped with volatile stores after use
 */
#include "fascon_ffi.h"

#include <string.h>

#if defined(__has_include)
#if __has_include(<bearssl/bearssl.h>)
#include <bearssl/bearssl.h>
#else
#include <bearssl.h>
#endif
#else
#include <bearssl.h>
#endif

uint32_t crypto_ffi_bridge__c_sha256(f20_id_t in, f20_id_t out) {
    static uint8_t buf[FASCON_FFI_BUF_MAX];
    uint8_t h[32];
    const uint32_t n = fascon_ffi_in(in, buf, sizeof buf);
    if (n == UINT32_MAX) return 2u;
    br_sha256_context c;
    br_sha256_init(&c);
    br_sha256_update(&c, buf, n);
    br_sha256_out(&c, h);
    return fascon_ffi_out(out, h, 32u) ? 0u : 2u;
}

/* AEAD の共通部分（aes: AES-256-GCM か ChaCha20-Poly1305 か。seal: 暗号化か） / the shared AEAD part (aes: AES-256-GCM
 * or ChaCha20-Poly1305; seal: encrypt or not) */
static uint32_t aead(bool aes, bool seal, f20_id_t key, f20_id_t nonce, f20_id_t aad, f20_id_t in, f20_id_t tag, f20_id_t out) {
    static uint8_t a[FASCON_FFI_BUF_MAX], x[FASCON_FFI_BUF_MAX];
    uint8_t k[FASCON_FFI_KEY_MAX], iv[16], t[16], t2[16];
    uint32_t rc = 2u;
    const uint32_t kn = fascon_ffi_key_in(key, k, sizeof k);
    const uint32_t nn = fascon_ffi_in(nonce, iv, sizeof iv);
    const uint32_t an = fascon_ffi_in(aad, a, sizeof a);
    const uint32_t xn = fascon_ffi_in(in, x, sizeof x);
    const uint32_t tn = seal ? 16u : fascon_ffi_in(tag, t, sizeof t);
    if (kn == 32u && nn == 12u && an != UINT32_MAX && xn != UINT32_MAX && tn == 16u && crypto_ffi_bridge__ffi_len(out) == xn) {
        uint32_t ok = 1u;
        if (aes) {
            br_aes_ct64_ctr_keys bc;
            br_gcm_context g;
            br_aes_ct64_ctr_init(&bc, k, 32u);
            br_gcm_init(&g, &bc.vtable, br_ghash_ctmul64);
            br_gcm_reset(&g, iv, 12u);
            br_gcm_aad_inject(&g, a, an);
            br_gcm_flip(&g);
            br_gcm_run(&g, seal ? 1 : 0, x, xn);
            if (seal) {
                br_gcm_get_tag(&g, t);
            } else {
                ok = br_gcm_check_tag(&g, t);
            }
            fascon_ffi_wipe(&bc, sizeof bc);
            fascon_ffi_wipe(&g, sizeof g);
        } else {
            /* ChaCha20-Poly1305（その場で暗号化 / 復号し、タグを計算する。開くときは定数時間で比べる） / ChaCha20-Poly1305
             * (encrypts / decrypts in place and computes the tag; opening compares it in constant time) */
            br_poly1305_ctmul_run(k, iv, x, xn, a, an, seal ? t : t2, br_chacha20_ct_run, seal ? 1 : 0);
            if (!seal) {
                uint8_t d = 0u;
                for (int i = 0; i < 16; i++) d |= (uint8_t)(t[i] ^ t2[i]);
                ok = d == 0u;
            }
        }
        if (ok) {
            rc = (fascon_ffi_out(out, x, xn) && (!seal || fascon_ffi_out(tag, t, 16u))) ? 0u : 1u;
        } else {
            rc = 2u; /* 認証の失敗（出力は書かない） / authentication failure (nothing is written) */
        }
    }
    fascon_ffi_wipe(k, sizeof k);
    fascon_ffi_wipe(x, sizeof x);
    return rc;
}

uint32_t crypto_ffi_bridge__c_aes256_gcm_seal(f20_id_t key, f20_id_t nonce, f20_id_t aad, f20_id_t pt, f20_id_t ct, f20_id_t tag) {
    return aead(true, true, key, nonce, aad, pt, tag, ct);
}

uint32_t crypto_ffi_bridge__c_aes256_gcm_open(f20_id_t key, f20_id_t nonce, f20_id_t aad, f20_id_t ct, f20_id_t tag, f20_id_t pt) {
    return aead(true, false, key, nonce, aad, ct, tag, pt);
}

uint32_t crypto_ffi_bridge__c_chacha20_poly1305_seal(f20_id_t key, f20_id_t nonce, f20_id_t aad, f20_id_t pt, f20_id_t ct, f20_id_t tag) {
    return aead(false, true, key, nonce, aad, pt, tag, ct);
}

uint32_t crypto_ffi_bridge__c_chacha20_poly1305_open(f20_id_t key, f20_id_t nonce, f20_id_t aad, f20_id_t ct, f20_id_t tag, f20_id_t pt) {
    return aead(false, false, key, nonce, aad, ct, tag, pt);
}

/* X25519（RFC 7748。Curve25519 の乗数は RFC 7748 と同じリトルエンディアンの 32 バイトで渡す（BearSSL 0.6 の
 * ec_c25519 の実装。RFC 7748 6.1 の値で確かめた）。結果が 0 なら 2）
 * X25519 (RFC 7748; the Curve25519 multiplier is passed as the same 32 little-endian bytes as RFC 7748 (how the BearSSL
 * 0.6 ec_c25519 code reads it, checked against the RFC 7748 section 6.1 values); 2 when the result is zero) */
uint32_t crypto_ffi_bridge__c_x25519(f20_id_t out, f20_id_t scalar, f20_id_t point) {
    uint8_t k[FASCON_FFI_KEY_MAX], g[32];
    uint32_t rc = 2u;
    if (fascon_ffi_key_in(scalar, k, sizeof k) == 32u && fascon_ffi_in(point, g, sizeof g) == 32u) {
        k[0] &= 248u;
        k[31] &= 127u;
        k[31] |= 64u;
        g[31] &= 127u;
        if (br_ec_c25519_m31.mul(g, 32u, k, 32u, BR_EC_curve25519) == 1u) {
            uint8_t z = 0u;
            for (int i = 0; i < 32; i++) z |= g[i];
            rc = z == 0u ? 2u : (fascon_ffi_key_out(out, g, 32u) ? 0u : 1u);
        } else {
            rc = 1u;
        }
    }
    fascon_ffi_wipe(k, sizeof k);
    fascon_ffi_wipe(g, sizeof g);
    return rc;
}
