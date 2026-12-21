// Matter (CHIP) settings for this door, read by the Matter library itself (CONFIG_CHIP_PROJECT_CONFIG).
#pragma once

// Basic Information names, in place of Matter's TEST_VENDOR / TEST_PRODUCT. The vendor and product IDs are still
// Matter's test IDs (0xFFF1 / 0x8000), so controllers call the door uncertified.
#define CHIP_DEVICE_CONFIG_DEVICE_VENDOR_NAME "WAL"
#define CHIP_DEVICE_CONFIG_DEVICE_PRODUCT_NAME "Pet Door"
