// The ESP32's settings store, kept by the test across restarts.
#pragma once
#include "Arduino.h"
#include <map>
#include <vector>
namespace sim { extern std::map<std::string, std::vector<uint8_t>> nvs; }
class Preferences {
  template <class T> T get(const char *k, T d) {
    auto i = sim::nvs.find(k);
    if (i != sim::nvs.end() && i->second.size() == sizeof d) memcpy(&d, i->second.data(), sizeof d);
    return d;
  }
  template <class T> void put(const char *k, T v) { putBytes(k, &v, sizeof v); }
 public:
  bool begin(const char *, bool) { return true; }
  bool isKey(const char *k) { return sim::nvs.count(k); }
  void remove(const char *k) { sim::nvs.erase(k); }
  bool getBool(const char *k, bool d) { return get(k, d); }
  int32_t getInt(const char *k, int32_t d) { return get(k, d); }
  uint32_t getUInt(const char *k, uint32_t d) { return get(k, d); }
  float getFloat(const char *k, float d) { return get(k, d); }
  void putBool(const char *k, bool v) { put(k, v); }
  void putInt(const char *k, int32_t v) { put(k, v); }
  void putUInt(const char *k, uint32_t v) { put(k, v); }
  void putFloat(const char *k, float v) { put(k, v); }
  size_t getBytes(const char *k, void *b, size_t n) {
    auto i = sim::nvs.find(k);
    if (i == sim::nvs.end() || i->second.size() > n) return 0;
    memcpy(b, i->second.data(), i->second.size());
    return i->second.size();
  }
  void putBytes(const char *k, const void *b, size_t n) { sim::nvs[k].assign((const uint8_t *)b, (const uint8_t *)b + n); }
};
