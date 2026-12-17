/*
 * fascon_ffi_mbedtls.c — crypto::ffi_bridge の C の側を mbedTLS（2.28 / 3.x）で書いた例
 * the C side of crypto::ffi_bridge written with mbedTLS (2.28 / 3.x)
 *
 *   fascon build app.fsc --out-dir build
 *   cc -std=c11 -O2 -DFASCON2_HOSTED_MMIO -DFASCON2_CRYPTO -Ibuild -Ibsp/ffi build/app.fascon.c \
 *      bsp/host/fascon2_plat_host.c bsp/ffi/fascon_ffi_mbedtls.c -lmbedcrypto -o app
 *
 * 作業用の配列は static（小さなマイコンのスタックを使わない。そのため再入はできない）。鍵・平文の一時的な写しは
 * 使い終わったら volatile で消す。X25519 の座標の乱数化には fascon_plat_csprng_fill（プラットフォーム層の CSPRNG）を使う
 * working arrays are static (no large stack frames on small microcontrollers, which also means no re-entrancy).
 * Temporary copies of keys and plaintexts are wiped with volatile stores after use. X25519 coordinate randomisation uses
 * fascon_plat_csprng_fill (the platform layer CSPRNG)
 */
#include "fascon_ffi.h"

#include <string.h>

#include <mbedtls/chachapoly.h>
#include <mbedtls/ecp.h>
#include <mbedtls/gcm.h>
#include <mbedtls/sha256.h>
#include <mbedtls/version.h>

int fascon_plat_csprng_fill(uint8_t *buf, size_t len);

uint32_t crypto_ffi_bridge__c_sha256(f20_id_t in, f20_id_t out) {
    static uint8_t buf[FASCON_FFI_BUF_MAX];
    uint8_t h[32];
    const uint32_t n = fascon_ffi_in(in, buf, sizeof buf);
    if (n == UINT32_MAX) return 2u;
#if MBEDTLS_VERSION_MAJOR >= 3
    const int rc = mbedtls_sha256(buf, n, h, 0);
#else
    const int rc = mbedtls_sha256_ret(buf, n, h, 0);
#endif
    if (rc != 0) return 1u;
    return fascon_ffi_out(out, h, 32u) ? 0u : 2u;
}

/* AEAD の共通部分（aes: AES-256-GCM か ChaCha20-Poly1305 か。seal: 暗号化か） / the shared AEAD part (aes: AES-256-GCM
 * or ChaCha20-Poly1305; seal: encrypt or not) */
static uint32_t aead(bool aes, bool seal, f20_id_t key, f20_id_t nonce, f20_id_t aad, f20_id_t in, f20_id_t tag, f20_id_t out) {
    static uint8_t a[FASCON_FFI_BUF_MAX], x[FASCON_FFI_BUF_MAX], y[FASCON_FFI_BUF_MAX];
    uint8_t k[FASCON_FFI_KEY_MAX], iv[16], t[16];
    uint32_t rc = 2u;
    const uint32_t kn = fascon_ffi_key_in(key, k, sizeof k);
    const uint32_t nn = fascon_ffi_in(nonce, iv, sizeof iv);
    const uint32_t an = fascon_ffi_in(aad, a, sizeof a);
    const uint32_t xn = fascon_ffi_in(in, x, sizeof x);
    const uint32_t tn = seal ? 16u : fascon_ffi_in(tag, t, sizeof t);
    if (kn == 32u && nn == 12u && an != UINT32_MAX && xn != UINT32_MAX && tn == 16u && crypto_ffi_bridge__ffi_len(out) == xn) {
        int r;
        if (aes) {
            mbedtls_gcm_context g;
            mbedtls_gcm_init(&g);
            r = mbedtls_gcm_setkey(&g, MBEDTLS_CIPHER_ID_AES, k, 256);
            if (r == 0) {
                r = seal ? mbedtls_gcm_crypt_and_tag(&g, MBEDTLS_GCM_ENCRYPT, xn, iv, 12u, a, an, x, y, 16u, t)
                         : mbedtls_gcm_auth_decrypt(&g, xn, iv, 12u, a, an, t, 16u, x, y);
            }
            mbedtls_gcm_free(&g);
        } else {
            mbedtls_chachapoly_context c;
            mbedtls_chachapoly_init(&c);
            r = mbedtls_chachapoly_setkey(&c, k);
            if (r == 0) {
                r = seal ? mbedtls_chachapoly_encrypt_and_tag(&c, xn, iv, a, an, x, y, t)
                         : mbedtls_chachapoly_auth_decrypt(&c, xn, iv, a, an, t, x, y);
            }
            mbedtls_chachapoly_free(&c);
        }
        if (r == 0) {
            rc = (fascon_ffi_out(out, y, xn) && (!seal || fascon_ffi_out(tag, t, 16u))) ? 0u : 1u;
        } else {
            rc = seal ? 1u : 2u; /* 開けない = 認証の失敗 / cannot open = authentication failure */
        }
    }
    fascon_ffi_wipe(k, sizeof k);
    fascon_ffi_wipe(x, sizeof x);
    fascon_ffi_wipe(y, sizeof y);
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

static int rng(void *ctx, unsigned char *p, size_t n) {
    (void)ctx;
    return fascon_plat_csprng_fill(p, n) == 0 ? 0 : -1;
}

/* X25519（RFC 7748: スカラーを切り詰め、点の最上位ビットを捨てる。結果が 0 なら 2） / X25519 (RFC 7748: the scalar is
 * clamped and the top bit of the point is dropped; 2 when the result is zero) */
uint32_t crypto_ffi_bridge__c_x25519(f20_id_t out, f20_id_t scalar, f20_id_t point) {
    uint8_t k[FASCON_FFI_KEY_MAX], u[32], r[32];
    uint32_t rc = 2u;
    if (fascon_ffi_key_in(scalar, k, sizeof k) == 32u && fascon_ffi_in(point, u, sizeof u) == 32u) {
        mbedtls_ecp_group g;
        mbedtls_ecp_point p, q;
        mbedtls_mpi d;
        mbedtls_ecp_group_init(&g);
        mbedtls_ecp_point_init(&p);
        mbedtls_ecp_point_init(&q);
        mbedtls_mpi_init(&d);
        k[0] &= 248u;
        k[31] &= 127u;
        k[31] |= 64u;
        u[31] &= 127u;
        int e = mbedtls_ecp_group_load(&g, MBEDTLS_ECP_DP_CURVE25519);
        if (e == 0) e = mbedtls_mpi_read_binary_le(&d, k, 32u);
        if (e == 0) e = mbedtls_mpi_read_binary_le(&p.X, u, 32u);
        if (e == 0) e = mbedtls_mpi_lset(&p.Z, 1);
        if (e == 0) e = mbedtls_ecp_mul(&g, &q, &d, &p, rng, NULL);
        if (e == 0) e = mbedtls_mpi_write_binary_le(&q.X, r, 32u);
        if (e == 0) {
            uint8_t z = 0u;
            for (int i = 0; i < 32; i++) z |= r[i];
            rc = z == 0u ? 2u : (fascon_ffi_key_out(out, r, 32u) ? 0u : 1u);
        } else {
            rc = 1u;
        }
        mbedtls_mpi_free(&d);
        mbedtls_ecp_point_free(&q);
        mbedtls_ecp_point_free(&p);
        mbedtls_ecp_group_free(&g);
    }
    fascon_ffi_wipe(k, sizeof k);
    fascon_ffi_wipe(r, sizeof r);
    return rc;
}
