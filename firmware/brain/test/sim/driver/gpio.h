#pragma once
#include "../Arduino.h"
typedef int gpio_num_t;
enum { GPIO_MODE_OUTPUT, GPIO_MODE_INPUT_OUTPUT_OD };
inline void gpio_set_direction(gpio_num_t, int) {}
inline void gpio_set_level(gpio_num_t pin, int level) {  // 27: the STM32's reset
  static int was = 1;
  if (pin != 27) return;
  if (!was && level) sim::stmReset();
  was = level;
}
