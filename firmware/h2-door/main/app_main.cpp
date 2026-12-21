// H2 firmware: the dog door over Thread, as a Matter Closure (tagged Door) plus an occupancy sensor for "dog in the
// doorway", and the same door again as a Window Covering (a sliding shutter) for controllers that don't know Closure
// yet (Apple Home in 2026). It calls itself "Pet Door" by "WAL" (main/CHIPProjectConfig.h). The H2 owns no door logic and moves nothing: the C5 runs the door and sends its state here as a console
// line on every change and every 5 s; Matter commands go back to the C5 as one line each, which it checks and
// carries out like an HTTP API command.
//
// Started from esp-matter's light example (public domain / CC0).
//
// From the C5 (typed into this console):
//   matter esp door set pos=<closed|open|partial|unknown> main=<stopped|moving|calibrating|error|disengaged>
//                       dir=<open|close|-> dog=<0|1> acc=<o c k, or -> err=<blocked|internal|->
//   acc: what the C5 would accept now: o open, c close, k calibrate. A command it won't accept is refused here.
// To the C5 (printed): "door cmd: open|close|stop|calibrate", "door: hello" at start, and on each change
//   door: pos=<...> main=<...> dog=<0|1>
// If the C5 goes quiet for 15 s, the position becomes unknown: no state is reported that can't be proven fresh.
//
// Pairing (firmware/matter-door/pairing.h): this door's own code, not Matter's test code. From the C5:
//   matter esp door pairing        -> door: pairing qr=MT:... manual=<11 digits> window=open|closed fabrics=<n>
//   matter esp door pairing open   -> pairing open for 15 minutes (then the line above)
//   matter esp door pairing reset  -> forget the code and every pairing (factory reset); a new code on restart
// The pairing line is also printed at start, and whenever a window opens or closes or a fabric comes or goes.

#include <esp_err.h>
#include <esp_log.h>
#include <nvs_flash.h>

#include <esp_matter.h>
#include <esp_matter_console.h>
#include <esp_matter_providers.h>
#include <setup_payload/OnboardingCodesUtil.h>
#include "pairing.h"
#if CHIP_DEVICE_CONFIG_ENABLE_THREAD
#include <platform/ESP32/OpenthreadLauncher.h>
#endif

#include <app/server/CommissioningWindowManager.h>
#include <app/server/Server.h>
#include <clusters/closure_control/integration.h>
#include <clusters/occupancy_sensing/integration.h>
#include <app/clusters/window-covering-server/window-covering-server.h>
#include <app-common/zap-generated/attributes/Accessors.h>
#include <platform/CHIPDeviceLayer.h>

#include <algorithm>
#include <lwip/netif.h>
#include <nvs.h>
#include <esp_ieee802154.h>
#include <app/clusters/basic-information/CodegenIntegration.h>
#include <app/data-model-provider/OperationTypes.h>
#include <lib/core/TLV.h>
#include <esp_timer.h>
#include <cstring>

static const char *TAG = "door";

using namespace esp_matter;
using namespace chip::app::Clusters;
using namespace chip::app::Clusters::ClosureControl;
using chip::Protocols::InteractionModel::Status;

namespace {

constexpr uint8_t kNamespaceClosure = 0x44;  // Matter 1.5 semantic tag namespace "Closure"
constexpr uint8_t kTagDoor = 6;
constexpr uint32_t kStaleMs = 15000;

uint16_t door_ep = 0, dog_ep = 0, cover_ep = 0;

// The C5's last word. pos/main/dir as sent; acc: what it would accept.
struct Mirror {
    char pos[10] = "unknown", main[12] = "stopped", dir[6] = "-", acc[4] = "", err[10] = "-";
    bool dog = false;
    bool heard = false;      // anything since start
    int64_t at_ms = 0;       // when
    bool stale = true;
} m;

int64_t now_ms() { return esp_timer_get_time() / 1000; }

DoorPairing pairing;
bool pairing_ok = false;

// On the Matter thread.
void say_pairing()
{
    char qr[64] = "", manual[24] = "";
    chip::MutableCharSpan q(qr, sizeof qr - 1), mc(manual, sizeof manual - 1);
    chip::RendezvousInformationFlags how(chip::RendezvousInformationFlag::kBLE);
    bool ok = pairing_ok && GetQRCode(q, how) == CHIP_NO_ERROR && GetManualPairingCode(mc, how) == CHIP_NO_ERROR;
    if (ok) qr[q.size()] = 0, manual[mc.size()] = 0;
    auto &server = chip::Server::GetInstance();
    printf("door: pairing qr=%s manual=%s window=%s fabrics=%u\n", ok ? qr : "-", ok ? manual : "-",
           server.GetCommissioningWindowManager().IsCommissioningWindowOpen() ? "open" : "closed",
           (unsigned)server.GetFabricTable().FabricCount());
}
ClosureControlCluster *cluster() { return GetClusterInstance(door_ep); }

const char *main_name(MainStateEnum s)
{
    switch (s) {
    case MainStateEnum::kStopped: return "stopped";
    case MainStateEnum::kMoving: return "moving";
    case MainStateEnum::kWaitingForMotion: return "waiting";
    case MainStateEnum::kCalibrating: return "calibrating";
    case MainStateEnum::kError: return "error";
    case MainStateEnum::kDisengaged: return "disengaged";
    default: return "other";
    }
}

// The Window Covering view: 0 % is open, 100 % closed. Only fully open or fully closed is a known position; anything
// else (partway, unknown, not heard from) is null, never a guess.
void apply_cover(bool known)
{
    if (!cover_ep) return;
    namespace WC = WindowCovering;
    using P = chip::app::DataModel::Nullable<chip::Percent100ths>;
    P cur;
    if (known && !strcmp(m.pos, "closed")) cur.SetNonNull(10000);
    else if (known && !strcmp(m.pos, "open")) cur.SetNonNull(0);
    const bool moving = !m.stale && !strcmp(m.main, "moving") && strcmp(m.dir, "-");
    const bool opening = moving && !strcmp(m.dir, "open");
    P target = cur;
    if (moving) target.SetNonNull(opening ? 0 : 10000);
    const WC::OperationalState op = !moving ? WC::OperationalState::Stall
                                  : opening ? WC::OperationalState::MovingUpOrOpen : WC::OperationalState::MovingDownOrClose;
    chip::BitMask<WC::SafetyStatus> safety;
    if (m.stale) safety.Set(WC::SafetyStatus::kFailedCommunication);
    else if (!strcmp(m.main, "error")) safety.Set(!strcmp(m.err, "blocked") ? WC::SafetyStatus::kObstacleDetected : WC::SafetyStatus::kHardwareFailure);
    else if (!strcmp(m.main, "disengaged")) safety.Set(WC::SafetyStatus::kManualOperation);

    static bool first = true;
    static P last_cur, last_target;
    static WC::OperationalState last_op;
    static uint16_t last_safety;
    if (first || cur != last_cur) WC::LiftPositionSet(cover_ep, cur);
    if (first || target != last_target) (void)WC::Attributes::TargetPositionLiftPercent100ths::Set(cover_ep, target);
    if (first || op != last_op) {
        WC::OperationalStateSet(cover_ep, WC::OperationalStatus::kLift, op);
        WC::OperationalStateSet(cover_ep, WC::OperationalStatus::kGlobal, op);
    }
    if (first || safety.Raw() != last_safety) (void)WC::Attributes::SafetyStatus::Set(cover_ep, safety);
    first = false, last_cur = cur, last_target = target, last_op = op, last_safety = safety.Raw();
}

// Push the mirror into the clusters, and log the line the C5 reads (only when something changed).
void apply()
{
    ClosureControlCluster *c = cluster();
    if (!c) return;
    const bool known = !m.stale && strcmp(m.pos, "unknown");
    GenericOverallCurrentState st;
    if (!known) {
        // The struct is present (so commands are accepted) but the position is null: "unknown".
        st.Set(chip::MakeOptional(chip::app::DataModel::Nullable<CurrentPositionEnum>()));
    } else {
        CurrentPositionEnum p = !strcmp(m.pos, "closed") ? CurrentPositionEnum::kFullyClosed
                              : !strcmp(m.pos, "open")   ? CurrentPositionEnum::kFullyOpened
                                                         : CurrentPositionEnum::kPartiallyOpened;
        st.Set(chip::MakeOptional(chip::app::DataModel::MakeNullable(p)));
    }
    (void)c->SetOverallCurrentState(chip::app::DataModel::MakeNullable(st));

    MainStateEnum want = m.stale ? MainStateEnum::kStopped
                       : !strcmp(m.main, "moving")      ? MainStateEnum::kMoving
                       : !strcmp(m.main, "calibrating") ? MainStateEnum::kCalibrating
                       : !strcmp(m.main, "error")       ? MainStateEnum::kError
                       : !strcmp(m.main, "disengaged")  ? MainStateEnum::kDisengaged
                                                        : MainStateEnum::kStopped;
    const MainStateEnum was = c->GetMainState();
    if (want == MainStateEnum::kMoving && strcmp(m.dir, "-")) {
        // A move the door started itself (a dog, the button, the API): say where it's going.
        GenericOverallTargetState t;
        t.position.SetValue(chip::app::DataModel::MakeNullable(!strcmp(m.dir, "open") ? TargetPositionEnum::kMoveToFullyOpen
                                                                                      : TargetPositionEnum::kMoveToFullyClosed));
        (void)c->SetOverallTargetState(chip::app::DataModel::MakeNullable(t));
    }
    if (want == MainStateEnum::kError && was != MainStateEnum::kError) {
        ClosureErrorEnum e = !strcmp(m.err, "blocked") ? ClosureErrorEnum::kPhysicallyBlocked : ClosureErrorEnum::kInternalInterference;
        (void)c->AddErrorToCurrentErrorList(e);
        ClosureErrorEnum errs[] = {e};
        (void)c->GenerateOperationalErrorEvent(chip::app::DataModel::List<const ClosureErrorEnum>(errs));
    } else if (want != was) {
        if (was == MainStateEnum::kError) c->ClearCurrentErrorList();
        (void)c->SetMainState(want);
        if ((was == MainStateEnum::kMoving || was == MainStateEnum::kCalibrating) && want == MainStateEnum::kStopped)
            (void)c->GenerateMovementCompletedEvent();
    }
    if (auto *occ = OccupancySensing::FindClusterOnEndpoint(dog_ep)) occ->SetOccupancy(!m.stale && m.dog);
    apply_cover(known);

    static char last[64] = "";
    char ln[64];
    snprintf(ln, sizeof ln, "pos=%s main=%s dog=%d", known ? m.pos : "unknown", main_name(c->GetMainState()), !m.stale && m.dog);
    if (strcmp(ln, last)) {
        strcpy(last, ln);
        printf("door: %s%s\n", ln, m.stale ? (m.heard ? " (no word from the door for 15 s)" : " (no word from the door yet)") : "");
    }
}

void watch(chip::System::Layer *, void *)
{
    if (!m.stale && now_ms() - m.at_ms > kStaleMs) {
        m.stale = true;
        apply();
    }
    chip::DeviceLayer::SystemLayer().StartTimer(chip::System::Clock::Milliseconds32(1000), watch, nullptr);
}

void send(const char *what) { printf("door cmd: %s\n", what); }
bool accepts(char k) { return m.stale || strchr(m.acc, k); }  // not heard from: let the door itself decide

class DoorDelegate : public ClosureControlClusterDelegate {
public:
    Status HandleStopCommand() override
    {
        send("stop");
        return Status::Success;
    }
    Status HandleMoveToCommand(const chip::Optional<TargetPositionEnum> &position, const chip::Optional<bool> &,
                               const chip::Optional<Globals::ThreeLevelAutoEnum> &) override
    {
        if (!position.HasValue()) return Status::Success;
        const bool open = position.Value() == TargetPositionEnum::kMoveToFullyOpen;
        if (!open && position.Value() != TargetPositionEnum::kMoveToFullyClosed) return Status::ConstraintError;
        if (!accepts(open ? 'o' : 'c')) {
            ESP_LOGI(TAG, "move to %s refused: the door won't take it now", open ? "open" : "closed");
            return Status::InvalidInState;
        }
        send(open ? "open" : "close");
        return Status::Success;
    }
    Status HandleCalibrateCommand() override
    {
        if (!accepts('k')) return Status::InvalidInState;
        send("calibrate");
        return Status::Success;
    }
    // Moving at once; the C5's next line (within a fraction of a second) says what really happened, for example a
    // close that waits for the doorway to clear shows as stopped.
    bool IsReadyToMove() override { return true; }
    chip::ElapsedS GetCalibrationCountdownTime() override { return 60; }
    chip::ElapsedS GetMovingCountdownTime() override { return 10; }
    chip::ElapsedS GetWaitingForMotionCountdownTime() override { return 0; }
} delegate;

// Window Covering commands: the server has already set the target (0 % open, 100 % closed). Anything up to half way
// counts as open (the failsafe bias is open); past half way, closed. The door only goes fully one way or the other.
class CoverDelegate : public WindowCovering::WindowCoveringDelegate {
public:
    CHIP_ERROR HandleMovement(WindowCovering::WindowCoveringType type) override
    {
        if (type != WindowCovering::WindowCoveringType::Lift) return CHIP_NO_ERROR;
        chip::app::DataModel::Nullable<chip::Percent100ths> t;
        if (WindowCovering::Attributes::TargetPositionLiftPercent100ths::Get(mEndpoint, t) != Status::Success || t.IsNull())
            return CHIP_NO_ERROR;
        const bool open = t.Value() <= 5000;
        if (!accepts(open ? 'o' : 'c')) {
            ESP_LOGI(TAG, "cover: %s refused: the door won't take it now", open ? "open" : "close");
            chip::app::DataModel::Nullable<chip::Percent100ths> cur;
            (void)WindowCovering::Attributes::CurrentPositionLiftPercent100ths::Get(mEndpoint, cur);
            (void)WindowCovering::Attributes::TargetPositionLiftPercent100ths::Set(mEndpoint, cur);  // the slider goes back
            return CHIP_NO_ERROR;
        }
        send(open ? "open" : "close");
        return CHIP_NO_ERROR;
    }
    CHIP_ERROR HandleStopMotion() override
    {
        send("stop");
        return CHIP_NO_ERROR;
    }
} cover_delegate;


// Diagnostics for pairing over Thread. "door net": the IPv6 addresses the IP stack (lwIP, where Matter listens) holds,
// with their state; an address that isn't valid there drops incoming packets even when OpenThread has it.
void say_net()
{
    struct netif *n;
    NETIF_FOREACH(n) {
        for (int i = 0; i < LWIP_IPV6_NUM_ADDRESSES; i++) {
            const u8_t st = netif_ip6_addr_state(n, i);
            if (ip6_addr_isinvalid(st)) continue;
            printf("door: net %c%c%u %s state=0x%02x%s%s%s\n", n->name[0], n->name[1], n->num, ip6addr_ntoa(netif_ip6_addr(n, i)), st,
                   ip6_addr_istentative(st) ? " tentative" : "", ip6_addr_ispreferred(st) ? " preferred" : ip6_addr_isdeprecated(st) ? " deprecated" : "",
                   ip6_addr_isduplicated(st) ? " duplicated" : "");
        }
    }
}

// The name a controller shows (Apple Home names the tile from the Node Label, not from the product name). Set to
// "Pet Door" once, through the cluster's own write, so it is stored like any write; a rename from a controller then
// stays. A full reset (door pairing reset) clears the flag with the rest of the "doorpair" storage, and the label
// with Matter's own.
// Bluetooth and Thread share the H2's one radio. ESP-IDF's default gives Thread the lowest priority while it is only
// listening (IEEE802154_IDLE), so while a phone holds its Bluetooth link open during pairing, Thread frames that arrive
// unannounced (the commissioner's CASE Sigma1) can be lost while replies to the door's own sends get through. Thread
// listening is raised to LOW; the levels can be changed from the console ("door coex <idle> <txrx> <txrx_at>", each
// 1 high, 2 middle, 3 low, 4 idle) to tune it.
void coex_set(int idle, int txrx, int txrx_at)
{
    esp_ieee802154_coex_config_t c = {};
    c.idle = (ieee802154_coex_event_t)idle;
    c.txrx = (ieee802154_coex_event_t)txrx;
    c.txrx_at = (ieee802154_coex_event_t)txrx_at;
    esp_ieee802154_set_coex_config(c);
    c = esp_ieee802154_get_coex_config();
    printf("door: coex idle=%d txrx=%d txrx_at=%d (1 high, 2 middle, 3 low, 4 idle)\n", c.idle, c.txrx, c.txrx_at);
}

void say_fabrics()
{
    for (const auto &f : chip::Server::GetInstance().GetFabricTable()) {
        printf("door: fabric index=%u id=%016llX node=%016llX vendor=0x%04X\n", f.GetFabricIndex(), (unsigned long long)f.GetFabricId(),
               (unsigned long long)f.GetNodeId(), f.GetVendorId());
    }
}

void name_once()
{
    nvs_handle_t h;
    if (nvs_open("doorpair", NVS_READWRITE, &h) != ESP_OK) return;
    uint8_t done = 0;
    if (nvs_get_u8(h, "named", &done) != ESP_OK || !done) {
        auto *bi = BasicInformation::GetClusterInstance();
        uint8_t buf[48];
        chip::TLV::TLVWriter w;
        w.Init(buf);
        chip::TLV::TLVReader r;
        chip::Access::SubjectDescriptor subject;
        chip::app::DataModel::WriteAttributeRequest req(
            chip::app::ConcreteDataAttributePath(0, BasicInformation::Id, BasicInformation::Attributes::NodeLabel::Id), subject);
        bool ok = bi && w.PutString(chip::TLV::AnonymousTag(), "Pet Door") == CHIP_NO_ERROR && w.Finalize() == CHIP_NO_ERROR;
        if (ok) {
            r.Init(buf, w.GetLengthWritten());
            ok = r.Next() == CHIP_NO_ERROR;
        }
        if (ok) {
            chip::app::AttributeValueDecoder dec(r, subject);
            ok = bi->WriteAttribute(req, dec).IsSuccess();
        }
        if (ok) { nvs_set_u8(h, "named", 1); nvs_commit(h); }
        printf("door: name %s\n", ok ? "set to Pet Door" : "could not be set");
    }
    nvs_close(h);
}

void field(const char *arg, const char *key, char *out, size_t n)
{
    size_t k = strlen(key);
    if (!strncmp(arg, key, k) && arg[k] == '=') strlcpy(out, arg + k + 1, n);
}

esp_err_t door_command(int argc, char **argv)
{
    // The shell runs each line on the Matter thread (MainLoopESP32.cpp: ScheduleWork), so this may touch the clusters.
    if (argc >= 1 && !strcmp(argv[0], "set")) {
        Mirror n = m;
        strcpy(n.acc, "");
        for (int i = 1; i < argc; i++) {
            field(argv[i], "pos", n.pos, sizeof n.pos);
            field(argv[i], "main", n.main, sizeof n.main);
            field(argv[i], "dir", n.dir, sizeof n.dir);
            field(argv[i], "acc", n.acc, sizeof n.acc);
            field(argv[i], "err", n.err, sizeof n.err);
            if (!strncmp(argv[i], "dog=", 4)) n.dog = argv[i][4] == '1';
        }
        if (!strcmp(n.acc, "-")) strcpy(n.acc, "");
        n.heard = true, n.stale = false, n.at_ms = now_ms();
        m = n;
        apply();
    } else if (argc >= 1 && !strcmp(argv[0], "net")) {
        say_net();
    } else if (argc >= 4 && !strcmp(argv[0], "coex")) {
        coex_set(atoi(argv[1]), atoi(argv[2]), atoi(argv[3]));
    } else if (argc >= 1 && !strcmp(argv[0], "fabrics")) {
        if (argc >= 3 && !strcmp(argv[1], "remove")) {
            CHIP_ERROR e = chip::Server::GetInstance().GetFabricTable().Delete((chip::FabricIndex)atoi(argv[2]));
            printf("door: fabric %s: %s\n", argv[2], e == CHIP_NO_ERROR ? "removed" : e.AsString());
        }
        say_fabrics();
        say_pairing();
    } else if (argc >= 1 && !strcmp(argv[0], "pairing")) {
        auto &cw = chip::Server::GetInstance().GetCommissioningWindowManager();
        if (argc >= 2 && !strcmp(argv[1], "open")) {
            // Not paired yet: Bluetooth too, as a phone needs it to hand over the Thread network. Paired: the door is on
            // Thread already, so a second controller finds it there.
            // A controller part way through pairing: leave it be (closing the window would cut that off).
            auto &server = chip::Server::GetInstance();
            bool paired = server.GetFabricTable().FabricCount() > 0;
            if (server.GetFailSafeContext().IsFailSafeArmed()) printf("door: pairing in progress: left as it is\n");
            else {
                if (cw.IsCommissioningWindowOpen()) cw.CloseCommissioningWindow();  // nobody mid-way: restart the 15 minutes
                CHIP_ERROR e = cw.OpenBasicCommissioningWindow(chip::System::Clock::Seconds16(900),
                    paired ? chip::CommissioningWindowAdvertisement::kDnssdOnly : chip::CommissioningWindowAdvertisement::kAllSupported);
                if (e != CHIP_NO_ERROR) printf("door: pairing open failed: %" CHIP_ERROR_FORMAT "\n", e.Format());
            }
        } else if (argc >= 2 && !strcmp(argv[1], "reset")) {
            printf("door: pairing reset: forgetting the code and every pairing, restarting\n");
            DoorPairing::forget();
            esp_matter::factory_reset();
            return ESP_OK;
        }
        say_pairing();
    } else if (argc >= 1 && !strcmp(argv[0], "status")) {
        printf("door: pos=%s main=%s dir=%s dog=%d acc=%s err=%s, %s\n", m.pos, m.main, m.dir, m.dog, m.acc, m.err,
               m.stale ? "stale" : "fresh");
    } else {
        printf("door: set pos=.. main=.. dir=.. dog=.. acc=.. err=.. | status | pairing [open|reset] | net | coex <idle> <txrx> <txrx_at> | fabrics [remove <index>]\n");
    }
    return ESP_OK;
}

void app_event_cb(const ChipDeviceEvent *event, intptr_t)
{
    switch (event->Type) {
    case chip::DeviceLayer::DeviceEventType::kCommissioningComplete: ESP_LOGI(TAG, "Commissioning complete"); say_pairing(); break;
    case chip::DeviceLayer::DeviceEventType::kFailSafeTimerExpired: ESP_LOGI(TAG, "Commissioning failed, fail safe timer expired"); break;
    case chip::DeviceLayer::DeviceEventType::kCommissioningWindowOpened: ESP_LOGI(TAG, "Commissioning window opened"); say_pairing(); break;
    case chip::DeviceLayer::DeviceEventType::kCommissioningWindowClosed: ESP_LOGI(TAG, "Commissioning window closed"); say_pairing(); break;
    case chip::DeviceLayer::DeviceEventType::kFabricCommitted: ESP_LOGI(TAG, "Fabric is committed"); say_pairing(); break;
    case chip::DeviceLayer::DeviceEventType::kFabricRemoved:
        ESP_LOGI(TAG, "Fabric removed");
        say_pairing();
        if (chip::Server::GetInstance().GetFabricTable().FabricCount() == 0) {
            auto &cw = chip::Server::GetInstance().GetCommissioningWindowManager();
            if (!cw.IsCommissioningWindowOpen())
                (void)cw.OpenBasicCommissioningWindow(chip::System::Clock::Seconds16(300),
                                                chip::CommissioningWindowAdvertisement::kDnssdOnly);
        }
        break;
    default: break;
    }
}

esp_err_t identify_cb(identification::callback_type_t type, uint16_t, uint8_t effect, uint8_t, void *)
{
    ESP_LOGI(TAG, "identify: type %u effect %u", type, effect);
    return ESP_OK;
}

esp_err_t attribute_cb(attribute::callback_type_t, uint16_t, uint32_t, uint32_t, esp_matter_attr_val_t *, void *)
{
    return ESP_OK;
}

}  // namespace

extern "C" void app_main()
{
    nvs_flash_init();

    node::config_t node_config;
    node_t *node = node::create(&node_config, attribute_cb, identify_cb);
    if (!node) { ESP_LOGE(TAG, "node create failed"); return; }

    // Endpoint 1: the door, a Closure with Positioning, Calibration and ManuallyOperable, tagged Door.
    endpoint::closure::config_t door_config;
    // ManuallyOperable: the door has a Disengaged state, which is the arm swung up off the panel.
    door_config.closure_control.feature_flags = cluster::closure_control::feature::positioning::get_id() |
                                                cluster::closure_control::feature::calibration::get_id() |
                                                cluster::closure_control::feature::manually_operable::get_id();
    endpoint_t *door_endpoint = endpoint::closure::create(node, &door_config, ENDPOINT_FLAG_NONE, nullptr);
    if (!door_endpoint) { ESP_LOGE(TAG, "closure endpoint create failed"); return; }
    door_ep = endpoint::get_id(door_endpoint);
    cluster::descriptor::feature::tag_list::add(cluster::get(door_endpoint, Descriptor::Id));
    static const chip::app::DataModel::Provider::SemanticTag door_tags[] = {
        {.mfgCode = chip::app::DataModel::NullNullable, .namespaceID = kNamespaceClosure, .tag = kTagDoor},
    };
    endpoint::set_semantic_tags(door_endpoint, door_tags, 1);
    MatterClosureControlSetDelegate(door_ep, delegate);
    GenericOverallCurrentState unknown;
    unknown.Set(chip::MakeOptional(chip::app::DataModel::Nullable<CurrentPositionEnum>()));
    MatterClosureControlSetInitialOverallCurrentState(door_ep, chip::app::DataModel::MakeNullable(unknown));

    // Endpoint 2: dog in the doorway.
    endpoint::occupancy_sensor::config_t dog_config;
    dog_config.occupancy_sensing.feature_flags = cluster::occupancy_sensing::feature::other::get_id();
    dog_config.occupancy_sensing.occupancy_sensor_type = 3;         // PhysicalContact: closest fixed choice; "other" in the bitmap
    dog_config.occupancy_sensing.occupancy_sensor_type_bitmap = 0;
    endpoint_t *dog_endpoint = endpoint::occupancy_sensor::create(node, &dog_config, ENDPOINT_FLAG_NONE, nullptr);
    if (!dog_endpoint) { ESP_LOGE(TAG, "occupancy endpoint create failed"); return; }
    dog_ep = endpoint::get_id(dog_endpoint);

    // Endpoint 3: the same door as a Window Covering (a sliding shutter, lift only, position-aware), for controllers
    // without Closure. Starts unknown (null) until the C5 says.
    endpoint::window_covering::config_t cover_config;
    cover_config.window_covering.type = (uint8_t)WindowCovering::Type::kShutter;
    cover_config.window_covering.config_status = (uint8_t)(WindowCovering::ConfigStatus::kOperational) |
                                                 (uint8_t)(WindowCovering::ConfigStatus::kLiftPositionAware);
    cover_config.window_covering.feature_flags = cluster::window_covering::feature::lift::get_id() |
                                                 cluster::window_covering::feature::position_aware_lift::get_id();
    cover_config.window_covering.delegate = &cover_delegate;
    endpoint_t *cover_endpoint = endpoint::window_covering::create(node, &cover_config, ENDPOINT_FLAG_NONE, nullptr);
    if (!cover_endpoint) { ESP_LOGE(TAG, "window covering endpoint create failed"); return; }
    cover_ep = endpoint::get_id(cover_endpoint);
    cluster::window_covering::attribute::create_safety_status(cluster::get(cover_endpoint, WindowCovering::Id), 0);
    cover_delegate.SetEndpoint(cover_ep);
    WindowCovering::EndProductTypeSet(cover_ep, WindowCovering::EndProductType::kSlidingShutter);
    ESP_LOGI(TAG, "door on endpoint %u, dog sensor on endpoint %u, door as a window covering on endpoint %u", door_ep, dog_ep, cover_ep);

#if CHIP_DEVICE_CONFIG_ENABLE_THREAD
    esp_openthread_platform_config_t ot = {
        .radio_config = {.radio_mode = RADIO_MODE_NATIVE},
        .host_config = {.host_connection_mode = HOST_CONNECTION_MODE_NONE},
        .port_config = {.storage_partition_name = "nvs", .netif_queue_size = 10, .task_queue_size = 10},
    };
    set_openthread_platform_config(&ot);
#endif

    // This door's own pairing code (firmware/matter-door/pairing.h), before Matter starts and reads it.
    pairing_ok = pairing.begin();
    if (pairing_ok) esp_matter::set_custom_commissionable_data_provider(&pairing);
    else ESP_LOGE(TAG, "pairing: no code could be made or read: the door can't be paired");

    if (esp_matter::start(app_event_cb) != ESP_OK) { ESP_LOGE(TAG, "Matter start failed"); return; }
    chip::DeviceLayer::SystemLayer().ScheduleLambda([] {
        WindowCovering::SetDefaultDelegate(cover_ep, &cover_delegate);
        printf("door: hello\n");  // the C5 sends the door's state when it sees this
        name_once();
        coex_set(IEEE802154_LOW, IEEE802154_MIDDLE, IEEE802154_HIGH);
        say_pairing();
        apply();
        watch(nullptr, nullptr);
    });

#if CONFIG_ENABLE_CHIP_SHELL
    esp_matter::console::diagnostics_register_commands();
#if CONFIG_OPENTHREAD_CLI
    esp_matter::console::otcli_register_commands();
#endif
    static const esp_matter::console::command_t door_cmd = {
        .name = "door", .description = "the door's state from the C5: set pos=.. main=.. dir=.. dog=.. acc=.. err=.. | status",
        .handler = door_command};
    esp_matter::console::add_commands(&door_cmd, 1);
    esp_matter::console::init();
#endif
}
