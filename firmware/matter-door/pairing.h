// This door's own Matter pairing code (docs/SETUP-DESIGN.md, docs/PAIRING.md), in place of Matter's public test code.
//
// On the first start (and after a factory reset) the door picks a setup passcode and a discriminator from its hardware
// random number generator, makes the SPAKE2+ verifier from the passcode, and keeps all of it in NVS (namespace
// "doorpair"). The passcode stays on the door: controllers prove they know it through the verifier, and Matter never
// sends it over the air. The QR and manual codes are shown, behind the door's key, in Home Assistant and on the door
// page (on the Board swap the C5 asks the H2 for them over their serial link). Pairings made before keep working: they don't use the code.
#pragma once
#include <esp_log.h>
#include <esp_random.h>
#include <nvs.h>

#include <crypto/CHIPCryptoPAL.h>
#include <lib/support/Span.h>
#include <platform/CommissionableDataProvider.h>
#include <setup_payload/SetupPayload.h>

#include <cstring>

class DoorPairing : public chip::DeviceLayer::CommissionableDataProvider {
public:
    static constexpr uint32_t kIterations = 1000;  // the PBKDF2 count; Matter's minimum, and quick on an ESP32

    // Load this door's code, or make one. Before esp_matter::start().
    bool begin()
    {
        if (load()) return true;
        uint32_t pin = 0;
        do pin = 1 + esp_random() % 99999998;  // 00000001..99999998
        while (!chip::PayloadContents::IsValidSetupPIN(pin));  // not 11111111, 12345678 and the like
        uint16_t disc = esp_random() & 0x0FFF;
        uint8_t salt[32];
        esp_fill_random(salt, sizeof salt);
        chip::Crypto::Spake2pVerifier v;
        if (v.Generate(kIterations, chip::ByteSpan(salt), pin) != CHIP_NO_ERROR) return false;
        chip::Crypto::Spake2pVerifierSerialized ser;
        chip::MutableByteSpan s(ser);
        if (v.Serialize(s) != CHIP_NO_ERROR) return false;
        nvs_handle_t h;
        if (nvs_open("doorpair", NVS_READWRITE, &h) != ESP_OK) return false;
        bool ok = nvs_set_u32(h, "pin", pin) == ESP_OK && nvs_set_u16(h, "disc", disc) == ESP_OK &&
                  nvs_set_blob(h, "salt", salt, sizeof salt) == ESP_OK &&
                  nvs_set_blob(h, "ver", s.data(), s.size()) == ESP_OK && nvs_commit(h) == ESP_OK;
        nvs_close(h);
        ESP_LOGI("door", "pairing: this door's own Matter code made and kept");
        return ok && load();
    }
    // Forget the code: the next start makes a new one (a factory reset).
    static void forget()
    {
        nvs_handle_t h;
        if (nvs_open("doorpair", NVS_READWRITE, &h) != ESP_OK) return;
        nvs_erase_all(h);
        nvs_commit(h);
        nvs_close(h);
    }

    CHIP_ERROR GetSetupDiscriminator(uint16_t &d) override { d = disc_; return CHIP_NO_ERROR; }
    CHIP_ERROR SetSetupDiscriminator(uint16_t) override { return CHIP_ERROR_NOT_IMPLEMENTED; }
    CHIP_ERROR GetSpake2pIterationCount(uint32_t &n) override { n = kIterations; return CHIP_NO_ERROR; }
    CHIP_ERROR GetSpake2pSalt(chip::MutableByteSpan &buf) override { return chip::CopySpanToMutableSpan(chip::ByteSpan(salt_), buf); }
    CHIP_ERROR GetSpake2pVerifier(chip::MutableByteSpan &buf, size_t &len) override
    {
        len = ver_len_;
        return chip::CopySpanToMutableSpan(chip::ByteSpan(ver_, ver_len_), buf);
    }
    CHIP_ERROR GetSetupPasscode(uint32_t &p) override { p = pin_; return CHIP_NO_ERROR; }  // for the QR and manual codes
    CHIP_ERROR SetSetupPasscode(uint32_t) override { return CHIP_ERROR_NOT_IMPLEMENTED; }

private:
    bool load()
    {
        nvs_handle_t h;
        if (nvs_open("doorpair", NVS_READONLY, &h) != ESP_OK) return false;
        size_t sl = sizeof salt_, vl = sizeof ver_;
        bool ok = nvs_get_u32(h, "pin", &pin_) == ESP_OK && nvs_get_u16(h, "disc", &disc_) == ESP_OK &&
                  nvs_get_blob(h, "salt", salt_, &sl) == ESP_OK && sl == sizeof salt_ &&
                  nvs_get_blob(h, "ver", ver_, &vl) == ESP_OK && vl == chip::Crypto::kSpake2p_VerifierSerialized_Length;
        nvs_close(h);
        ver_len_ = vl;
        return ok && chip::PayloadContents::IsValidSetupPIN(pin_);
    }
    uint32_t pin_ = 0;
    uint16_t disc_ = 0;
    uint8_t salt_[32] = {};
    uint8_t ver_[chip::Crypto::kSpake2p_VerifierSerialized_Length] = {};
    size_t ver_len_ = 0;
};
