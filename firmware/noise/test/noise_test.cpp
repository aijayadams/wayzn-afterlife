// c++ -std=c++17 -Wall -I firmware/noise firmware/noise/test/noise_test.cpp -lsodium -o /tmp/noise_test && /tmp/noise_test
#include "noise.h"
#include "vectors.h"

#include <stdio.h>
#include <string>
#include <vector>

using namespace noise;
static int bad = 0;
static void check(bool ok, const char *what) { if (!ok) bad++, printf("FAIL %s\n", what); }
static std::vector<uint8_t> bytes(const char *t) {
  std::vector<uint8_t> b(strlen(t) / 2);
  check(unhex(t, strlen(t), b.data()) == (int)b.size(), "hex");
  return b;
}
static bool opens(Talk &t, const std::vector<uint8_t> &m, const char *text) {
  std::vector<uint8_t> to(m.size());
  return t.open(m.data(), m.size(), to.data()) && !strcmp(text, std::string(to.begin(), to.end() - SEAL).c_str());
}

int main() {
  uint8_t key[32], wrong[32] = {}, to[ANSWER];
  crypto_hash_sha256(key, (const uint8_t *)"the key", 7);
  for (int k = 0; k < 4; k++) {
    uint8_t secret[32];
    for (int i = 0; i < 32; i++) secret[i] = 41 + k + i;
    const auto hello = bytes(VECTORS[k][0]);
    Talk t;
    check(answer((Kind)k, key, hello.data(), hello.size(), secret, to, t), "the first message");
    check(!memcmp(to, bytes(VECTORS[k][1]).data(), ANSWER), "the same answer as the other implementation");
    auto first = bytes(VECTORS[k][2]), second = bytes(VECTORS[k][3]);
    check(!opens(t, second, "second"), "not out of order");
    auto changed = first;
    changed[2] ^= 1;
    check(!opens(t, changed, "first"), "not changed");
    check(opens(t, first, "first"), "the first");
    check(!opens(t, first, "first"), "not twice");
    check(opens(t, second, "second"), "the second");
    uint8_t reply[5 + SEAL];
    t.seal((const uint8_t *)"reply", 5, reply);
    check(!memcmp(reply, bytes(VECTORS[k][4]).data(), sizeof reply), "the reply");
    uint8_t nothing[1];
    check(!t.open(reply, 3, nothing), "too short");

    for (int other = 0; other < 4; other++) {
      Talk u;
      const bool ok = answer((Kind)other, key, hello.data(), hello.size(), secret, to, u);
      check(ok == (other == k || (k < 2 && other < 2)), "another kind");
      // Without a key the caller notices it: the answer isn't one to what it said.
      if (ok && other != k) check(memcmp(to + 32, bytes(VECTORS[k][1]).data() + 32, SEAL), "another kind's answer");
    }
    if (k >= 2) {
      Talk u;
      check(!answer((Kind)k, wrong, hello.data(), hello.size(), secret, to, u), "another key");
      check(!answer((Kind)k, nullptr, hello.data(), hello.size(), secret, to, u), "no key");
    }
    for (size_t n = 0; n < hello.size(); n++) {
      Talk u;
      check(!answer((Kind)k, key, hello.data(), n, secret, to, u), "cut short");
    }
    const uint8_t zero[48] = {};  // a "public key" that would make a known secret
    Talk u;
    check(!answer((Kind)k, key, zero, k < 2 ? 32 : 48, secret, to, u), "a zero public key");
  }
  // X25519 against libsodium's: ordinary points, and ones at the edges of what 32 bytes can hold.
  for (int i = 0; i < 3000; i++) {
    uint8_t secret[32], point[32], mine[32], theirs[32];
    randombytes_buf(secret, 32), randombytes_buf(point, 32);
    if (i % 8 == 1) memset(point, 0xFF, 31), point[0] = 0xE0 + i / 8 % 32, point[31] = i / 256 % 2 ? 0x7F : 0xFF;  // around 2^255 - 19
    if (i % 8 == 2) memset(point, 0, 32), point[0] = i / 8 % 256;
    if (i % 8 == 3) memset(secret, i / 8 % 2 ? 0xFF : 0, 32);
    const bool ok = x25519(mine, secret, point), good = !crypto_scalarmult_curve25519(theirs, secret, point);
    if (ok != good || (ok && memcmp(mine, theirs, 32))) { check(false, "X25519 as libsodium's"); break; }
  }
  {  // RFC 7748, 5.2: 1000 times over
    uint8_t k[32] = {9}, u[32] = {9}, next[32];
    for (int i = 0; i < 1000; i++) x25519(next, k, u), memcpy(u, k, 32), memcpy(k, next, 32);
    check(!memcmp(k, bytes("684cf59ba83309552800ef566f2f4d3c1c3887c49360e3875f2eb94d99532c51").data(), 32), "RFC 7748's 1000 rounds");
  }
  uint8_t b[4];
  check(unhex("0g", 2, b) < 0 && unhex("012", 3, b) < 0 && unhex("Af09", 4, b) == 2 && b[0] == 0xAF && b[1] == 9, "hex digits");
  printf(bad ? "%d FAILED\n" : "noise: all ok\n", bad);
  return bad != 0;
}
