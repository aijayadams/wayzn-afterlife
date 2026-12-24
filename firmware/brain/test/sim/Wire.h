// The Grid-EYE on the sensor bus: `sim::ge_px` as its pixel registers, or silence.
#pragma once
#include "Arduino.h"
namespace sim { extern bool ge_there; int geByte(int reg); }
struct TwoWire {
  int reg = 0, left = 0;
  void begin(int, int, uint32_t) {}
  void setTimeOut(int) {}
  void beginTransmission(uint8_t) {}
  void write(int r) { reg = r; }
  int endTransmission(bool = true) { return sim::ge_there ? 0 : 2; }
  int requestFrom(int, int n) { left = sim::ge_there ? n : 0; return left; }
  int read() { return left-- > 0 ? sim::geByte(reg++) : -1; }
};
static TwoWire Wire;
