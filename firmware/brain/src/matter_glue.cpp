// Matter over Wi-Fi for the ESP32 Add-on: see matter_glue.h. Arduino's Matter class runs the stack (it starts Wi-Fi
// for Matter, and with Bluetooth pairing off it shuts Bluetooth down and returns its memory to the heap); the door
// itself is the shared ../../matter-door module, the same as on the Board swap's Thread radio.
#ifdef WAYZN_MATTER
#include "matter_glue.h"

#include <Arduino.h>
#include <Matter.h>
#include <WiFi.h>
#include <esp_wifi.h>
#include <platform/CHIPDeviceLayer.h>

#include "matter_door.h"

namespace mglue {
namespace {

constexpr size_t kLine = 120;
volatile bool running = false;
QueueHandle_t cmdq = nullptr;   // Matter thread -> door loop: char[12] words
QueueHandle_t lineq = nullptr;  // Matter thread -> door loop: char[kLine] lines (the console isn't for two tasks)

void on_out(const char *line)
{
    char b[kLine];
    strlcpy(b, line, sizeof b);
    if (lineq) xQueueSend(lineq, b, 0);  // full: dropped, it's only the log
}
void on_cmd(const char *what)
{
    char w[12];
    strlcpy(w, what, sizeof w);
    if (cmdq) xQueueSend(cmdq, w, 0);
}

// Splits a copy of `line` into words and runs it on the Matter thread.
void run(const char *line)
{
    if (!running) return;
    char *copy = strdup(line);
    if (!copy) return;
    chip::DeviceLayer::SystemLayer().ScheduleLambda([copy] {
        char *argv[12];
        int argc = 0;
        for (char *save = nullptr, *t = strtok_r(copy, " ", &save); t && argc < 12; t = strtok_r(nullptr, " ", &save))
            argv[argc++] = t;
        if (argc && !matter_door::command(argc, argv)) on_out("door: unknown Matter command");
        free(copy);
    });
}

void start_task(void *)
{
    while (WiFi.status() != WL_CONNECTED) vTaskDelay(pdMS_TO_TICKS(500));
    char b[80];
    snprintf(b, sizeof b, "# matter: starting (heap free %u)", (unsigned)heap_caps_get_free_size(MALLOC_CAP_8BIT)  /* not ESP.getFreeHeap(): that counts code-only memory too */);
    on_out(b);
    Matter.setBLECommissioningEnabled(false);  // on your Wi-Fi already: pair over the network, no Bluetooth
    Matter.setVendorName("WAL");
    Matter.setProductName("Pet Door");
    Matter.onEvent([](matterEvent_t, const chip::DeviceLayer::ChipDeviceEvent *e) {
        if (e) matter_door::on_event(e);
    });
    if (!Matter.initNode() || !matter_door::create(esp_matter::node::get(), matter_door::Hooks{on_out, on_cmd}, false)) {
        on_out("# matter: the door could not be set up; Matter stays off");
        vTaskDelete(nullptr);
    }
    Matter.begin();
    if (!Matter.isStackStarted()) {
        on_out("# matter: the stack did not start; Matter stays off");
        vTaskDelete(nullptr);
    }
    chip::DeviceLayer::SystemLayer().ScheduleLambda([] {
        matter_door::started();
        running = true;
    });
    vTaskDelay(pdMS_TO_TICKS(3000));
    snprintf(b, sizeof b, "# matter: running (heap free %u, lowest %u)", (unsigned)heap_caps_get_free_size(MALLOC_CAP_8BIT), (unsigned)heap_caps_get_minimum_free_size(MALLOC_CAP_8BIT));
    on_out(b);
    vTaskDelete(nullptr);
}

}  // namespace

void begin()
{
    cmdq = xQueueCreate(4, 12);
    lineq = xQueueCreate(8, kLine);
    xTaskCreate(start_task, "matter_start", 6144, nullptr, 1, nullptr);
}

void set(const char *line)
{
    char b[140];
    snprintf(b, sizeof b, "set %s", line);
    run(b);
}

bool next(char *what, size_t n)
{
    char w[12];
    if (!cmdq || xQueueReceive(cmdq, w, 0) != pdTRUE) return false;
    strlcpy(what, w, n);
    return true;
}

bool said(char *line, size_t n)
{
    char b[kLine];
    if (!lineq || xQueueReceive(lineq, b, 0) != pdTRUE) return false;
    strlcpy(line, b, n);
    return true;
}

bool pairing(char *qr, size_t qn, char *manual, size_t mn, bool *window, int *fabrics)
{
    if (!running) return false;
    matter_door::PairingInfo p = matter_door::pairing_info();
    if (!p.qr[0]) return false;
    strlcpy(qr, p.qr, qn);
    strlcpy(manual, p.manual, mn);
    *window = p.window;
    *fabrics = p.fabrics;
    return true;
}

void command(const char *line) { run(line); }

}  // namespace mglue

// Wi-Fi with Matter's small buffers, whoever starts it (the build links every esp_wifi_init call here:
// -Wl,--wrap=esp_wifi_init). Arduino's defaults (up to 32 receive buffers of 1.6 KB) let a phone's pairing traffic take
// the whole heap; Arduino's Matter shrinks them only when it starts Wi-Fi itself, and here the door's code starts it.
extern "C" esp_err_t __real_esp_wifi_init(const wifi_init_config_t *config);
extern "C" esp_err_t __wrap_esp_wifi_init(const wifi_init_config_t *config)
{
    wifi_init_config_t cfg = *config;
    cfg.static_rx_buf_num = 4;  // Arduino Matter's own numbers (libraries/Matter/src/Matter.cpp)
    cfg.dynamic_rx_buf_num = 8;
    cfg.tx_buf_type = 1;
    cfg.static_tx_buf_num = 0;
    cfg.dynamic_tx_buf_num = 8;
    if (cfg.cache_tx_buf_num < 4) cfg.cache_tx_buf_num = 4;
    cfg.rx_ba_win = 6;
    return __real_esp_wifi_init(&cfg);
}
#endif  // WAYZN_MATTER
