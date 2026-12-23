// Encryption between a door and whoever talks to it (https://noiseprotocol.org), the door's side: one handshake message
// in, one out, and then messages both ways. docs/API.md, "Encrypted", has what they are used for. Header-only, with
// libsodium for the rest of the cryptography (x25519.h). The Rust firmware's version is ../control-rs/noise.
#pragma once
#include <sodium.h>
#include <stdint.h>
#include <string.h>

#include "x25519.h"

namespace noise {

constexpr size_t SEAL = 16;    // how much longer a message gets
constexpr size_t ANSWER = 48;  // the door's handshake message

// What a conversation is for. A message of one kind means nothing in another.
enum Kind : uint8_t {
  SETUP,  // the home network's password, on the door's own network
  CLAIM,  // the door gives out its key
  KEY,    // requests to the door, from somebody with its key
  LINE,   // one long connection with the key: the console, the log, updates
};

// One direction. Each message can be opened once, and only in order.
struct Cipher {
  uint8_t key[32];
  uint64_t n = 0;
  void nonce(uint8_t to[12]) const {
    memset(to, 0, 4);
    for (int i = 0; i < 8; i++) to[4 + i] = (uint8_t)(n >> (8 * i));
  }
};

class Talk {
 public:
  Cipher in, out;
  // to: len + SEAL bytes. May be the same place as text.
  void seal(const uint8_t *text, size_t len, uint8_t *to) {
    uint8_t nonce[12];
    out.nonce(nonce);
    crypto_aead_chacha20poly1305_ietf_encrypt(to, nullptr, text, len, nullptr, 0, nullptr, nonce, out.key);
    out.n++;
  }
  // to: len - SEAL bytes. False (and nothing has changed) = not the next message of the other side.
  bool open(const uint8_t *message, size_t len, uint8_t *to) {
    uint8_t nonce[12];
    in.nonce(nonce);
    if (len < SEAL || crypto_aead_chacha20poly1305_ietf_decrypt(to, nullptr, nullptr, message, len, nullptr, 0, nonce, in.key)) return false;
    in.n++;
    return true;
  }
  ~Talk() { sodium_memzero(this, sizeof *this); }
};

namespace detail {
static void hmac(const uint8_t key[32], const uint8_t *a, size_t an, const uint8_t *b, size_t bn, uint8_t to[32]) {
  crypto_auth_hmacsha256_state s;
  crypto_auth_hmacsha256_init(&s, key, 32);
  crypto_auth_hmacsha256_update(&s, a, an);
  crypto_auth_hmacsha256_update(&s, b, bn);
  crypto_auth_hmacsha256_final(&s, to);
}

// The state both sides build up during the handshake (the specification's SymmetricState).
struct State {
  uint8_t ck[32], h[32];
  Cipher c;

  explicit State(const char *name) {
    const size_t n = strlen(name);
    memset(h, 0, sizeof h);
    if (n <= sizeof h) memcpy(h, name, n);
    else crypto_hash_sha256(h, (const uint8_t *)name, n);
    memcpy(ck, h, sizeof ck);
  }
  ~State() { sodium_memzero(this, sizeof *this); }
  void mixHash(const uint8_t *data, size_t n) {
    crypto_hash_sha256_state s;
    crypto_hash_sha256_init(&s);
    crypto_hash_sha256_update(&s, h, sizeof h);
    crypto_hash_sha256_update(&s, data, n);
    crypto_hash_sha256_final(&s, h);
  }
  // Two or three new secrets from the present one and what is new.
  void hkdf(const uint8_t *with, size_t n, uint8_t a[32], uint8_t b[32], uint8_t *c3) const {
    uint8_t t[32], k;
    hmac(ck, with, n, nullptr, 0, t);
    uint8_t first[32], second[32];
    k = 1, hmac(t, &k, 1, nullptr, 0, first);
    k = 2, hmac(t, first, 32, &k, 1, second);
    if (c3) k = 3, hmac(t, second, 32, &k, 1, c3);
    memcpy(a, first, 32), memcpy(b, second, 32);
    sodium_memzero(t, 32), sodium_memzero(first, 32), sodium_memzero(second, 32);
  }
  void mixKey(const uint8_t with[32]) {
    uint8_t next[32];
    hkdf(with, 32, next, c.key, nullptr);
    memcpy(ck, next, 32);
    c.n = 0;
  }
  void mixKeyAndHash(const uint8_t with[32]) {
    uint8_t next[32], more[32];
    hkdf(with, 32, next, more, c.key);
    memcpy(ck, next, 32);
    c.n = 0;
    mixHash(more, 32);
  }
};
}  // namespace detail

// The door's answer (ANSWER bytes) to a first message. False = broken, of another kind, or from somebody with another key.
// key: SHA-256 of the door's key, for KEY and LINE. secret: 32 random bytes, new for each call.
static bool answer(Kind kind, const uint8_t *key, const uint8_t *hello, size_t len, const uint8_t secret[32],
                   uint8_t *to, Talk &talk) {
  static const char *const prologue[] = {"wayzn door setup 1", "wayzn door claim 1", "wayzn door key 1", "wayzn door line 1"};
  const bool keyed = kind == KEY || kind == LINE;
  // No sodium_init(): it only picks faster implementations for some processors, and brings in 50 KB that nothing uses here.
  if (len != (keyed ? 48 : 32) || (keyed && !key)) return false;
  detail::State s(keyed ? "Noise_NNpsk0_25519_ChaChaPoly_SHA256" : "Noise_NN_25519_ChaChaPoly_SHA256");
  s.mixHash((const uint8_t *)prologue[kind], strlen(prologue[kind]));

  // -> (psk,) e
  if (keyed) s.mixKeyAndHash(key);
  s.mixHash(hello, 32);
  if (keyed) {
    s.mixKey(hello);
    uint8_t nonce[12], nothing;
    s.c.nonce(nonce);
    if (crypto_aead_chacha20poly1305_ietf_decrypt(&nothing, nullptr, nullptr, hello + 32, SEAL, s.h, 32, nonce, s.c.key)) return false;
    s.mixHash(hello + 32, SEAL);
  } else {
    s.mixHash(nullptr, 0);
  }

  // <- e, ee
  uint8_t shared[32], nonce[12];
  static const uint8_t base[32] = {9};
  if (!x25519(to, secret, base)) return false;
  s.mixHash(to, 32);
  if (keyed) s.mixKey(to);
  if (!x25519(shared, secret, hello)) return false;
  s.mixKey(shared);
  sodium_memzero(shared, sizeof shared);
  s.c.nonce(nonce);
  crypto_aead_chacha20poly1305_ietf_encrypt(to + 32, nullptr, nullptr, 0, s.h, 32, nullptr, nonce, s.c.key);

  s.hkdf(nullptr, 0, talk.in.key, talk.out.key, nullptr);
  talk.in.n = talk.out.n = 0;
  return true;
}

static int digit(char c) {
  return c >= '0' && c <= '9' ? c - '0' : c >= 'a' && c <= 'f' ? c - 'a' + 10 : c >= 'A' && c <= 'F' ? c - 'A' + 10 : -1;
}
// Hexadecimal text to bytes, in place or not: how many, or -1.
static int unhex(const char *text, size_t len, uint8_t *to) {
  if (len % 2) return -1;
  for (size_t i = 0; i < len; i += 2) {
    const int a = digit(text[i]), b = digit(text[i + 1]);
    if (a < 0 || b < 0) return -1;
    to[i / 2] = (uint8_t)(a << 4 | b);
  }
  return len / 2;
}
// to: 2 * n + 1 characters.
static inline void hex(const uint8_t *bytes, size_t n, char *to) { sodium_bin2hex(to, 2 * n + 1, bytes, n); }

}  // namespace noise
