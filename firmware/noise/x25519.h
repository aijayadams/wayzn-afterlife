// X25519 (RFC 7748). The steps are TweetNaCl's (https://tweetnacl.cr.yp.to, public domain), the numbers those of ref10 in
// SUPERCOP (public domain): made for 32-bit processors. It takes the same time for every secret. libsodium's brings a
// table of 30 KB, and ESP-IDF's 25 KB of code and takes 0.3 s: too much for the ESP32 Add-on.
#pragma once
#include <stdint.h>
#include <string.h>

namespace noise {
namespace curve {

// A number modulo 2^255 - 19: limb i counts 2^(25.5 i), rounded up, and they may be negative. mul() leaves every even limb
// within 1.01 * 2^25 and every odd one within 1.01 * 2^24, and takes up to 1.65 times 2^26 and 2^25: so the sum or
// difference of two results may go into it without a carry.
typedef int32_t Num[10];

static constexpr int bits(int i) { return 26 - (i & 1); }

// Swaps p and q if b is 1.
static void swap(Num p, Num q, int b) {
  const int32_t c = -b;
  for (int i = 0; i < 10; i++) {
    const int32_t t = c & (p[i] ^ q[i]);
    p[i] ^= t;
    q[i] ^= t;
  }
}
static void add(Num o, const Num a, const Num b) { for (int i = 0; i < 10; i++) o[i] = a[i] + b[i]; }
static void sub(Num o, const Num a, const Num b) { for (int i = 0; i < 10; i++) o[i] = a[i] - b[i]; }

#ifdef ARDUINO
__attribute__((optimize("O3")))  // nearly all the time goes here; the rest is built to be small
#endif
static void mul(Num o, const Num a, const Num b) {
  // Limbs i and j meet in limb i + j, twice if both are odd (their exponents were rounded up); past the end, 2^255 = 19.
  int32_t twice[10], y[20];
  int64_t t[10];
  for (int i = 0; i < 10; i++) twice[i] = a[i] * (1 + (i & 1)), y[i] = 19 * b[i], y[i + 10] = b[i];
  for (int k = 0; k < 10; k++) {
    const int32_t *p = k & 1 ? a : twice, *q = y + 10 + k;
    int64_t sum = 0;
    for (int i = 0; i < 10; i++) sum += (int64_t)p[i] * q[-i];
    t[k] = sum;
  }
  static const uint8_t order[] = {0, 4, 1, 5, 2, 6, 3, 7, 4, 8, 9, 0};
  for (const uint8_t i : order) {
    const int64_t c = (t[i] + (1LL << (bits(i) - 1))) >> bits(i);
    t[i] -= c * (1LL << bits(i));
    if (i == 9) t[0] += 19 * c;
    else t[i + 1] += c;
  }
  for (int i = 0; i < 10; i++) o[i] = t[i];
}

static void unpack(Num o, const uint8_t b[32]) {
  for (int i = 0; i < 10; i++) {
    const int at = (51 * i + 1) / 2;
    uint64_t v = 0;
    for (int j = 0; j < 5 && at / 8 + j < 32; j++) v |= (uint64_t)b[at / 8 + j] << (8 * j);
    o[i] = (v >> (at % 8)) & ((1 << bits(i)) - 1);  // the highest bit of all is ignored, as the RFC says
  }
}
static void pack(uint8_t o[32], const Num n) {
  Num h;
  memcpy(h, n, sizeof h);
  // How often 2^255 - 19 is in it, then without that.
  int32_t q = (19 * h[9] + (1 << 24)) >> 25;
  for (int i = 0; i < 10; i++) q = (h[i] + q) >> bits(i);
  h[0] += 19 * q;
  memset(o, 0, 32);
  for (int i = 0; i < 10; i++) {
    const int32_t c = h[i] >> bits(i);
    if (i < 9) h[i + 1] += c;
    h[i] -= c * (1 << bits(i));
    const int at = (51 * i + 1) / 2;
    const uint64_t v = (uint64_t)h[i] << (at % 8);
    for (int j = 0; j < 5 && at / 8 + j < 32; j++) o[at / 8 + j] |= v >> (8 * j);
  }
}

}  // namespace curve

// This secret times that point. False for a point that would give a known result.
static bool x25519(uint8_t to[32], const uint8_t secret[32], const uint8_t point[32]) {
  using namespace curve;
  static const Num k121665 = {121665};
  uint8_t z[32];
  Num x, a = {1}, b, c = {}, d = {1}, e, f;
  memcpy(z, secret, 32);
  z[31] = (z[31] & 127) | 64;
  z[0] &= 248;
  unpack(x, point);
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
