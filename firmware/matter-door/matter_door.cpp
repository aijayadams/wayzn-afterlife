// The dog door as a Matter device: see matter_door.h. Started from esp-matter's light example (public domain / CC0).
#include "matter_door.h"
#include "pairing.h"

#include <esp_log.h>
#include <esp_timer.h>
#include <nvs.h>

#include <app-common/zap-generated/attributes/Accessors.h>
#include <app/clusters/basic-information/CodegenIntegration.h>
#include <app/clusters/window-covering-server/window-covering-server.h>
#include <app/data-model-provider/OperationTypes.h>
#include <app/server/CommissioningWindowManager.h>
#include <app/server/Server.h>
#include <clusters/closure_control/integration.h>
#include <clusters/occupancy_sensing/integration.h>
#include <esp_matter_providers.h>
#include <lib/core/TLV.h>
#include <platform/CHIPDeviceLayer.h>
#include <setup_payload/OnboardingCodesUtil.h>

#include <cstdarg>
#include <cstdio>
#include <cstring>

using namespace esp_matter;
using namespace chip::app::Clusters;
using namespace chip::app::Clusters::ClosureControl;
using chip::Protocols::InteractionModel::Status;

namespace matter_door {
namespace {

const char *TAG = "door";
constexpr uint8_t kNamespaceClosure = 0x44;  // Matter 1.5 semantic tag namespace "Closure"
constexpr uint8_t kTagDoor = 6;
constexpr uint32_t kStaleMs = 15000;

Hooks hooks{};
bool use_ble = false;
uint16_t door_ep = 0, dog_ep = 0, cover_ep = 0;

void say(const char *fmt, ...)
{
    char ln[200];
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(ln, sizeof ln, fmt, ap);
    va_end(ap);
    if (hooks.out) hooks.out(ln);
}
void send(const char *what)
{
    say("door cmd: %s", what);
    if (hooks.cmd) hooks.cmd(what);
}

// The door code's last word. pos/main/dir as sent; acc: what it would accept.
struct Mirror {
    char pos[10] = "unknown", main[12] = "stopped", dir[6] = "-", acc[4] = "", err[10] = "-";
    bool dog = false;
    bool heard = false;  // anything since start
    int64_t at_ms = 0;   // when
    bool stale = true;
} m;

int64_t now_ms() { return esp_timer_get_time() / 1000; }

DoorPairing pairing;
bool pairing_ok = false;

portMUX_TYPE info_mux = portMUX_INITIALIZER_UNLOCKED;
PairingInfo info{"", "", false, -1};

chip::RendezvousInformationFlags rendezvous()
{
    return chip::RendezvousInformationFlags(use_ble ? chip::RendezvousInformationFlag::kBLE
                                                    : chip::RendezvousInformationFlag::kOnNetwork);
}

// On the Matter thread.
void say_pairing()
{
    char qr[64] = "", manual[24] = "";
    chip::MutableCharSpan q(qr, sizeof qr - 1), mc(manual, sizeof manual - 1);
    bool ok = pairing_ok && GetQRCode(q, rendezvous()) == CHIP_NO_ERROR && GetManualPairingCode(mc, rendezvous()) == CHIP_NO_ERROR;
    if (ok) qr[q.size()] = 0, manual[mc.size()] = 0;
    auto &server = chip::Server::GetInstance();
    const bool window = server.GetCommissioningWindowManager().IsCommissioningWindowOpen();
    const int fabrics = (int)server.GetFabricTable().FabricCount();
    portENTER_CRITICAL(&info_mux);
    strlcpy(info.qr, ok ? qr : "", sizeof info.qr);
    strlcpy(info.manual, ok ? manual : "", sizeof info.manual);
    info.window = window, info.fabrics = fabrics;
    portEXIT_CRITICAL(&info_mux);
    say("door: pairing qr=%s manual=%s window=%s fabrics=%d", ok ? qr : "-", ok ? manual : "-", window ? "open" : "closed",
        fabrics);
}

// Open pairing for `seconds`. Not paired yet, on a board with Bluetooth: Bluetooth too, as a phone needs it to hand
// over the network. Otherwise the door is on its network already and a controller finds it there. A controller part
// way through pairing is left alone (closing the window would cut that off).
void open_window(uint16_t seconds)
{
    auto &server = chip::Server::GetInstance();
    auto &cw = server.GetCommissioningWindowManager();
    const bool paired = server.GetFabricTable().FabricCount() > 0;
    if (server.GetFailSafeContext().IsFailSafeArmed()) {
        say("door: pairing in progress: left as it is");
        return;
    }
    if (cw.IsCommissioningWindowOpen()) cw.CloseCommissioningWindow();  // nobody mid-way: restart the time
    CHIP_ERROR e = cw.OpenBasicCommissioningWindow(chip::System::Clock::Seconds16(seconds),
                                                   use_ble && !paired ? chip::CommissioningWindowAdvertisement::kAllSupported
                                                                      : chip::CommissioningWindowAdvertisement::kDnssdOnly);
    if (e != CHIP_NO_ERROR) say("door: pairing open failed: %" CHIP_ERROR_FORMAT, e.Format());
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

// Push the mirror into the clusters, and log a line (only when something changed).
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
        say("door: %s%s", ln, m.stale ? (m.heard ? " (no word from the door for 15 s)" : " (no word from the door yet)") : "");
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
    // Moving at once; the door code's next line (within a fraction of a second) says what really happened, for
    // example a close that waits for the doorway to clear shows as stopped.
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

void say_fabrics()
{
    for (const auto &f : chip::Server::GetInstance().GetFabricTable()) {
        say("door: fabric index=%u id=%016llX node=%016llX vendor=0x%04X", f.GetFabricIndex(), (unsigned long long)f.GetFabricId(),
            (unsigned long long)f.GetNodeId(), f.GetVendorId());
    }
}

// The name a controller shows (Apple Home names the tile from the Node Label, not from the product name). Set to
// "Pet Door" once, through the cluster's own write, so it is stored like any write; a rename from a controller then
// stays. A full reset (pairing reset) clears the flag with the rest of the "doorpair" storage, and the label with
// Matter's own.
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
        if (ok) {
            nvs_set_u8(h, "named", 1);
            nvs_commit(h);
        }
        say("door: name %s", ok ? "set to Pet Door" : "could not be set");
    }
    nvs_close(h);
}

void field(const char *arg, const char *key, char *out, size_t n)
{
    size_t k = strlen(key);
    if (!strncmp(arg, key, k) && arg[k] == '=') strlcpy(out, arg + k + 1, n);
}

#ifdef DOOR_AS_BRIDGE
// The same endpoints behind a Matter bridge, each with its own name. Apple Home names a directly paired device from
// Matter's registry of certified products, so ours is always "Matter Accessory"; it does take a bridged device's own
// name (matter.js docs/KNOWN_ISSUES.md). Unproven:
// off everywhere. The one try, on the ESP32 Add-on, didn't pair (cause not found) and left too little memory; the Board
// swap is where to try it next.
bool bridged(endpoint_t *ep, endpoint_t *bridge, const char *name, const char *id)
{
    endpoint::bridged_node::config_t c;
    strlcpy(c.bridged_device_basic_information.unique_id, id, sizeof c.bridged_device_basic_information.unique_id);
    if (endpoint::bridged_node::add(ep, &c) != ESP_OK) return false;
    cluster_t *info = cluster::get(ep, BridgedDeviceBasicInformation::Id);
    if (!info) return false;
    namespace attr = cluster::bridged_device_basic_information::attribute;
    char label[33], vendor[] = "WAL";
    strlcpy(label, name, sizeof label);
    return attr::create_node_label(info, label, strlen(label)) && attr::create_vendor_name(info, vendor, strlen(vendor)) &&
           attr::create_product_name(info, label, strlen(label)) && endpoint::set_parent_endpoint(ep, bridge) == ESP_OK;
}
bool as_bridge(node_t *node, endpoint_t *door, endpoint_t *dog, endpoint_t *cover)
{
    endpoint::aggregator::config_t c;
    endpoint_t *bridge = endpoint::aggregator::create(node, &c, ENDPOINT_FLAG_NONE, nullptr);  // last: 1-3 keep their numbers
    return bridge && bridged(door, bridge, "Pet Door", "wal-door") && bridged(dog, bridge, "Dog in Doorway", "wal-dog") &&
           bridged(cover, bridge, "Pet Door", "wal-cover");
}
#endif

}  // namespace

bool create(node_t *node, const Hooks &h, bool ble)
{
    hooks = h;
    use_ble = ble;

    // Endpoint 1: the door, a Closure with Positioning, Calibration and ManuallyOperable, tagged Door.
    endpoint::closure::config_t door_config;
    // ManuallyOperable: the door has a Disengaged state (on the Board swap, the arm swung up off the panel).
    door_config.closure_control.feature_flags = cluster::closure_control::feature::positioning::get_id() |
                                                cluster::closure_control::feature::calibration::get_id() |
                                                cluster::closure_control::feature::manually_operable::get_id();
    endpoint_t *door_endpoint = endpoint::closure::create(node, &door_config, ENDPOINT_FLAG_NONE, nullptr);
    if (!door_endpoint) { ESP_LOGE(TAG, "closure endpoint create failed"); return false; }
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
    dog_config.occupancy_sensing.occupancy_sensor_type = 3;  // PhysicalContact: closest fixed choice; "other" in the bitmap
    dog_config.occupancy_sensing.occupancy_sensor_type_bitmap = 0;
    endpoint_t *dog_endpoint = endpoint::occupancy_sensor::create(node, &dog_config, ENDPOINT_FLAG_NONE, nullptr);
    if (!dog_endpoint) { ESP_LOGE(TAG, "occupancy endpoint create failed"); return false; }
    dog_ep = endpoint::get_id(dog_endpoint);

    // Endpoint 3: the same door as a Window Covering (a sliding shutter, lift only, position-aware), for controllers
    // without Closure. Starts unknown (null) until the door code says.
    endpoint::window_covering::config_t cover_config;
    cover_config.window_covering.type = (uint8_t)WindowCovering::Type::kShutter;
    cover_config.window_covering.config_status = (uint8_t)(WindowCovering::ConfigStatus::kOperational) |
                                                 (uint8_t)(WindowCovering::ConfigStatus::kLiftPositionAware);
    cover_config.window_covering.feature_flags = cluster::window_covering::feature::lift::get_id() |
                                                 cluster::window_covering::feature::position_aware_lift::get_id();
    cover_config.window_covering.delegate = &cover_delegate;
    endpoint_t *cover_endpoint = endpoint::window_covering::create(node, &cover_config, ENDPOINT_FLAG_NONE, nullptr);
    if (!cover_endpoint) { ESP_LOGE(TAG, "window covering endpoint create failed"); return false; }
    cover_ep = endpoint::get_id(cover_endpoint);
    cluster::window_covering::attribute::create_safety_status(cluster::get(cover_endpoint, WindowCovering::Id), 0);
    cover_delegate.SetEndpoint(cover_ep);
    WindowCovering::EndProductTypeSet(cover_ep, WindowCovering::EndProductType::kSlidingShutter);
    ESP_LOGI(TAG, "door on endpoint %u, dog sensor on endpoint %u, door as a window covering on endpoint %u", door_ep, dog_ep, cover_ep);

#ifdef DOOR_AS_BRIDGE
    if (!as_bridge(node, door_endpoint, dog_endpoint, cover_endpoint)) { ESP_LOGE(TAG, "bridge create failed"); return false; }
#endif

    // This door's own pairing code (pairing.h), before Matter starts and reads it.
    pairing_ok = pairing.begin();
#if CONFIG_CUSTOM_COMMISSIONABLE_DATA_PROVIDER
    if (pairing_ok) esp_matter::set_custom_commissionable_data_provider(&pairing);
#endif
    if (!pairing_ok) ESP_LOGE(TAG, "pairing: no code could be made or read: the door can't be paired");
    return true;
}

void started()
{
    WindowCovering::SetDefaultDelegate(cover_ep, &cover_delegate);
    // This door's code, again: a build whose esp-matter uses its example provider (Arduino's prebuilt core) ignores
    // set_custom_commissionable_data_provider() and installs its own at start. The window opened below reads ours.
    if (pairing_ok) chip::DeviceLayer::SetCommissionableDataProvider(&pairing);
    name_once();
    auto &server = chip::Server::GetInstance();
    if (!use_ble && server.GetFabricTable().FabricCount() == 0) open_window(900);  // on the network only, not Bluetooth
    say_pairing();
    apply();
    watch(nullptr, nullptr);
}

void on_event(const chip::DeviceLayer::ChipDeviceEvent *event)
{
    switch (event->Type) {
    case chip::DeviceLayer::DeviceEventType::kCommissioningComplete: ESP_LOGI(TAG, "Commissioning complete"); say_pairing(); break;
    case chip::DeviceLayer::DeviceEventType::kFailSafeTimerExpired: ESP_LOGI(TAG, "Commissioning failed, fail safe timer expired"); break;
    case chip::DeviceLayer::DeviceEventType::kCommissioningWindowOpened: ESP_LOGI(TAG, "Commissioning window opened"); say_pairing(); break;
    case chip::DeviceLayer::DeviceEventType::kCommissioningWindowClosed: ESP_LOGI(TAG, "Commissioning window closed"); say_pairing(); break;
    case chip::DeviceLayer::DeviceEventType::kFabricCommitted: ESP_LOGI(TAG, "Fabric is committed"); say_pairing(); break;
    case chip::DeviceLayer::DeviceEventType::kFabricRemoved: {
        ESP_LOGI(TAG, "Fabric removed");
        say_pairing();
        auto &server = chip::Server::GetInstance();
        if (server.GetFabricTable().FabricCount() == 0 && !server.GetCommissioningWindowManager().IsCommissioningWindowOpen())
            (void)server.GetCommissioningWindowManager().OpenBasicCommissioningWindow(chip::System::Clock::Seconds16(300),
                                                                                    chip::CommissioningWindowAdvertisement::kDnssdOnly);
        break;
    }
    default: break;
    }
}

bool command(int argc, char **argv)
{
    // Runs on the Matter thread, so it may touch the clusters.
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
    } else if (argc >= 1 && !strcmp(argv[0], "fabrics")) {
        if (argc >= 3 && !strcmp(argv[1], "remove")) {
            CHIP_ERROR e = chip::Server::GetInstance().GetFabricTable().Delete((chip::FabricIndex)atoi(argv[2]));
            say("door: fabric %s: %s", argv[2], e == CHIP_NO_ERROR ? "removed" : e.AsString());
        }
        say_fabrics();
        say_pairing();
    } else if (argc >= 1 && !strcmp(argv[0], "pairing")) {
        if (argc >= 2 && !strcmp(argv[1], "open")) {
            open_window(900);
        } else if (argc >= 2 && !strcmp(argv[1], "reset")) {
            say("door: pairing reset: forgetting the code and every pairing, restarting");
            DoorPairing::forget();
            esp_matter::factory_reset();
            return true;
        }
        say_pairing();
    } else if (argc >= 1 && !strcmp(argv[0], "status")) {
        say("door: pos=%s main=%s dir=%s dog=%d acc=%s err=%s, %s", m.pos, m.main, m.dir, m.dog, m.acc, m.err,
            m.stale ? "stale" : "fresh");
    } else {
        return false;
    }
    return true;
}

PairingInfo pairing_info()
{
    portENTER_CRITICAL(&info_mux);
    PairingInfo p = info;
    portEXIT_CRITICAL(&info_mux);
    return p;
}

}  // namespace matter_door
