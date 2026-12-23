// X25519 (RFC 7748), as in TweetNaCl (https://tweetnacl.cr.yp.to, public domain): small, and it takes the same time for
// every secret. libsodium's brings a table of 30 KB, and ESP-IDF's 25 KB of code: too much for the ESP32 Add-on.
#pragma once
#include <stdint.h>
#include <string.h>

namespace noise {
namespace curve {

typedef int64_t Num[16];  // a number modulo 2^255 - 19, 16 bits in each

static void carry(Num o) {
  for (int i = 0; i < 16; i++) {
    o[i] += 1LL << 16;
    const int64_t c = o[i] >> 16;
    o[(i + 1) * (i < 15)] += c - 1 + 37 * (c - 1) * (i == 15);
    o[i] -= c * 65536;
  }
}
// Swaps p and q if b is 1.
static void swap(Num p, Num q, int b) {
  const int64_t c = ~((int64_t)b - 1);
  for (int i = 0; i < 16; i++) {
    const int64_t t = c & (p[i] ^ q[i]);
    p[i] ^= t;
    q[i] ^= t;
  }
}
static void pack(uint8_t o[32], const Num n) {
  Num m, t;
  memcpy(t, n, sizeof t);
  carry(t), carry(t), carry(t);
  for (int j = 0; j < 2; j++) {
    m[0] = t[0] - 0xffed;
    for (int i = 1; i < 15; i++) {
      m[i] = t[i] - 0xffff - ((m[i - 1] >> 16) & 1);
      m[i - 1] &= 0xffff;
    }
    m[15] = t[15] - 0x7fff - ((m[14] >> 16) & 1);
    const int b = (m[15] >> 16) & 1;
    m[14] &= 0xffff;
    swap(t, m, 1 - b);
  }
  for (int i = 0; i < 16; i++) o[2 * i] = t[i] & 0xff, o[2 * i + 1] = t[i] >> 8;
}
static void add(Num o, const Num a, const Num b) { for (int i = 0; i < 16; i++) o[i] = a[i] + b[i]; }
static void sub(Num o, const Num a, const Num b) { for (int i = 0; i < 16; i++) o[i] = a[i] - b[i]; }
#ifdef ARDUINO
__attribute__((optimize("O3")))  // nearly all the time goes here; the rest is built to be small
#endif
static void mul(Num o, const Num a, const Num b) {
  int64_t t[31] = {};
  // Every factor here fits in 32 bits, so each product is one instruction or two.
  for (int i = 0; i < 16; i++)
    for (int j = 0; j < 16; j++) t[i + j] += (int64_t)(int32_t)a[i] * (int32_t)b[j];
  for (int i = 0; i < 15; i++) t[i] += 38 * t[i + 16];
  memcpy(o, t, sizeof(Num));
  carry(o), carry(o);
}

}  // namespace curve

// This secret times that point. False for a point that would give a known result.
static bool x25519(uint8_t to[32], const uint8_t secret[32], const uint8_t point[32]) {
  using namespace curve;
  static const Num k121665 = {0xDB41, 1};
  uint8_t z[32];
  Num x, a = {1}, b, c = {}, d = {1}, e, f;
  memcpy(z, secret, 32);
  z[31] = (z[31] & 127) | 64;
  z[0] &= 248;
  for (int i = 0; i < 16; i++) x[i] = point[2 * i] + ((int64_t)point[2 * i + 1] << 8);
  x[15] &= 0x7fff;
  memcpy(b, x, sizeof b);
  for (int i = 254; i >= 0; i--) {
    const int r = (z[i >> 3] >> (i & 7)) & 1;
    swap(a, b, r), swap(c, d, r);
    add(e, a, c), sub(a, a, c);
    add(c, b, d), sub(b, b, d);
    mul(d, e, e), mul(f, a, a);
    mul(a, c, a), mul(c, b, e);
    add(e, a, c), sub(a, a, c);
    mul(b, a, a);
    sub(c, d, f);
    mul(a, c, k121665);
    add(a, a, d);
    mul(c, c, a), mul(a, d, f);
    mul(d, b, x), mul(b, e, e);
    swap(a, b, r), swap(c, d, r);
  }
  // a / c, with 1 / c = c^(2^255 - 21).
  memcpy(e, c, sizeof e);
  for (int i = 253; i >= 0; i--) {
    mul(e, e, e);
    if (i != 2 && i != 4) mul(e, e, c);
  }
  mul(a, a, e);
  pack(to, a);
  volatile uint8_t *wipe = z;
  uint8_t any = 0;
  for (int i = 0; i < 32; i++) any |= to[i], wipe[i] = 0;
  return any;
}

}  // namespace noise
