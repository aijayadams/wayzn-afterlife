// The little of Arduino the door code uses, on the computer, with a clock the test moves (test/door_sim.cpp).
#pragma once
#include <math.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <algorithm>
#include <deque>
#include <string>
using std::max;
using std::min;

namespace sim {
extern uint32_t now_ms;
void tick();                    // one millisecond of the door, the STM32 and the sensor
void logged(const char *line);  // a line the firmware printed
void stmRx(char c);             // a byte from the firmware to the STM32
void stmReset();                // the firmware pulsed NRST
extern std::deque<char> to_esp;  // bytes from the STM32
[[noreturn]] void restartEsp();
}  // namespace sim

#define RTC_NOINIT_ATTR
#define PROGMEM
#define SERIAL_8N1 0
static constexpr uint32_t portMAX_DELAY = 0xFFFFFFFF;
#define MALLOC_CAP_8BIT 0
inline size_t heap_caps_get_free_size(int) { return 80000; }
inline size_t heap_caps_get_minimum_free_size(int) { return 40000; }
inline uint32_t millis() { return sim::now_ms; }
inline void delay(uint32_t ms) { while (ms--) sim::tick(); }
#ifdef __GLIBC__  // (newer ones have it, under the same name)
inline size_t sim_strlcpy(char *d, const char *s, size_t n) {
  size_t l = strlen(s);
  if (n) { size_t k = l < n - 1 ? l : n - 1; memcpy(d, s, k); d[k] = 0; }
  return l;
}
#define strlcpy sim_strlcpy
#endif

class String {
  std::string s;
 public:
  String() {}
  String(const char *c) : s(c ? c : "") {}
  String(const std::string &c) : s(c) {}
  explicit String(char c) : s(1, c) {}
  explicit String(int v) : s(std::to_string(v)) {}
  explicit String(unsigned v) : s(std::to_string(v)) {}
  explicit String(long v) : s(std::to_string(v)) {}
  explicit String(unsigned long v) : s(std::to_string(v)) {}
  explicit String(float v, int d = 2) { char b[40]; snprintf(b, sizeof b, "%.*f", d, (double)v); s = b; }
  const char *c_str() const { return s.c_str(); }
  unsigned length() const { return s.size(); }
  char operator[](unsigned i) const { return i < s.size() ? s[i] : 0; }
  bool operator==(const String &o) const { return s == o.s; }
  bool operator==(const char *o) const { return s == o; }
  bool operator!=(const String &o) const { return s != o.s; }
  bool operator!=(const char *o) const { return s != o; }
  String &operator+=(const String &o) { s += o.s; return *this; }
  String &operator+=(const char *o) { s += o; return *this; }
  String &operator+=(char c) { s += c; return *this; }
  bool startsWith(const char *p) const { return s.rfind(p, 0) == 0; }
  bool endsWith(const char *p) const { size_t n = strlen(p); return s.size() >= n && !s.compare(s.size() - n, n, p); }
  int indexOf(const char *p, int from = 0) const { auto i = s.find(p, from); return i == std::string::npos ? -1 : (int)i; }
  int indexOf(char p, int from = 0) const { auto i = s.find(p, from); return i == std::string::npos ? -1 : (int)i; }
  String substring(int a) const { return a < (int)s.size() ? String(s.substr(a)) : String(); }
  String substring(int a, int b) const { return a < (int)s.size() ? String(s.substr(a, b - a)) : String(); }
  long toInt() const { return atol(s.c_str()); }
  float toFloat() const { return (float)atof(s.c_str()); }
  void trim() {
    size_t a = s.find_first_not_of(" \t\r\n"), b = s.find_last_not_of(" \t\r\n");
    s = a == std::string::npos ? "" : s.substr(a, b - a + 1);
  }
  friend String operator+(String a, const String &b) { a += b; return a; }
  friend String operator+(String a, const char *b) { a += b; return a; }
  friend String operator+(String a, char b) { a += b; return a; }
  template <class T, class = typename std::enable_if<std::is_integral<T>::value && !std::is_same<T, char>::value>::type>
  friend String operator+(String a, T b) { a += String(std::to_string(b)); return a; }
};

class Print {
 public:
  virtual ~Print() {}
  virtual size_t write(uint8_t c) = 0;
  size_t print(const char *t) { size_t n = 0; for (; *t; t++) n += write((uint8_t)*t); return n; }
  size_t print(const String &t) { return print(t.c_str()); }
  size_t print(char c) { return write((uint8_t)c); }
  size_t println(const char *t = "") { return print(t) + print("\n"); }
  size_t println(const String &t) { return println(t.c_str()); }
  size_t printf(const char *f, ...) __attribute__((format(printf, 2, 3))) {
    char b[1024];
    va_list a;
    va_start(a, f);
    vsnprintf(b, sizeof b, f, a);
    va_end(a);
    return print(b);
  }
};

// Port 1 is the STM32; port 0, USB, says and hears nothing.
class HardwareSerial : public Print {
  int port;
 public:
  explicit HardwareSerial(int p) : port(p) {}
  void begin(unsigned long, int = 0, int = -1, int = -1) {}
  void setRxBufferSize(size_t) {}
  int available() { return port ? (int)sim::to_esp.size() : 0; }
  int read() {
    if (!available()) return -1;
    char c = sim::to_esp.front();
    sim::to_esp.pop_front();
    return (uint8_t)c;
  }
  size_t write(uint8_t c) override { if (port) sim::stmRx((char)c); return 1; }
};
static HardwareSerial Serial(0);
