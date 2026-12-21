idf_component_register(SRC_DIRS "." INCLUDE_DIRS "." "../../matter-door")  # pairing.h, shared with the ESP32 Add-on
target_compile_options(${COMPONENT_LIB} PRIVATE "-DCHIP_HAVE_CONFIG_H")
