// H2 test firmware: a simulated dog door, exposed over Thread as a Matter Closure (tagged Door) plus an
// occupancy sensor for "dog in the doorway". No motor: the door is a timer. It exists to settle the
// Matter semantics, pairing and recovery before the real door logic moves to the control board.
//
// Started from esp-matter's light example (public domain / CC0).
//
// State is logged as one line per change, which the C5 reads off the H2's UART and shows on the status LED:
//   door: pos=<closed|open|partial|unknown> pct=<0-100|-> main=<stopped|moving|waiting|calibrating|error> dog=<0|1>
//
// Console (on the H2's UART; from the C5: "h2 send matter esp door ..."):
//   matter esp door status | dog on|off | fault stall|clear | travel <s> | forget

#include <esp_err.h>
#include <esp_log.h>
#include <nvs_flash.h>

#include <esp_matter.h>
#include <esp_matter_console.h>
#if CHIP_DEVICE_CONFIG_ENABLE_THREAD
#include <platform/ESP32/OpenthreadLauncher.h>
#endif

#include <app/server/CommissioningWindowManager.h>
#include <app/server/Server.h>
#include <clusters/closure_control/integration.h>
#include <clusters/occupancy_sensing/integration.h>
#include <platform/CHIPDeviceLayer.h>

#include <algorithm>
#include <cstring>

static const char *TAG = "door";

using namespace esp_matter;
using namespace chip::app::Clusters;
using namespace chip::app::Clusters::ClosureControl;
using chip::Protocols::InteractionModel::Status;

namespace {

constexpr uint32_t kTickMs = 200;
int travel_ms = 6000;  // full travel, closed to open ("door travel <s>" slows it for tests)
int step_pct() { return travel_ms > 0 ? std::max(1, (int)(100 * kTickMs / travel_ms)) : 100; }
constexpr uint8_t kNamespaceClosure = 0x44;  // Matter 1.5 semantic tag namespace "Closure"
constexpr uint8_t kTagDoor = 6;

uint16_t door_ep = 0, dog_ep = 0;

// The simulated door. pct: 0 closed .. 100 open; known false until a move or a calibration ends.
struct Door {
    bool known = false;
    int pct = 50;
    int target = -1;       // 0 or 100 while a move is wanted, -1 otherwise
    bool calibrating = false;
    bool dog = false;
    bool fault = false;
    bool ticking = false;
} door;

ClosureControlCluster *cluster() { return GetClusterInstance(door_ep); }

const char *main_name(MainStateEnum s)
{
    switch (s) {
    case MainStateEnum::kStopped: return "stopped";
    case MainStateEnum::kMoving: return "moving";
    case MainStateEnum::kWaitingForMotion: return "waiting";
    case MainStateEnum::kCalibrating: return "calibrating";
    case MainStateEnum::kError: return "error";
    default: return "other";
    }
}

// Push the door's position to the cluster, and log the line the C5 reads.
void publish()
{
    ClosureControlCluster *c = cluster();
    if (!c) return;
    GenericOverallCurrentState st;
    if (!door.known) {
        // The struct is present (so commands are accepted) but the position is null: "unknown".
        st.Set(chip::MakeOptional(chip::app::DataModel::Nullable<CurrentPositionEnum>()));
    } else {
        CurrentPositionEnum p = door.pct <= 0 ? CurrentPositionEnum::kFullyClosed
                              : door.pct >= 100 ? CurrentPositionEnum::kFullyOpened
                              : CurrentPositionEnum::kPartiallyOpened;
        st.Set(chip::MakeOptional(chip::app::DataModel::MakeNullable(p)));
    }
    (void)c->SetOverallCurrentState(chip::app::DataModel::MakeNullable(st));
    const char *pos = !door.known ? "unknown" : door.pct <= 0 ? "closed" : door.pct >= 100 ? "open" : "partial";
    char pct[8];
    if (door.known) snprintf(pct, sizeof pct, "%d", door.pct); else strcpy(pct, "-");
    // printf, not ESP_LOG: one plain line, no colour codes.
    printf("door: pos=%s pct=%s main=%s dog=%d\n", pos, pct, main_name(c->GetMainState()), door.dog ? 1 : 0);
}

void set_main(MainStateEnum s)
{
    if (ClosureControlCluster *c = cluster()) (void)c->SetMainState(s);
}

void tick(chip::System::Layer *, void *);

void start_ticking()
{
    if (door.ticking) return;
    door.ticking = true;
    chip::DeviceLayer::SystemLayer().StartTimer(chip::System::Clock::Milliseconds32(kTickMs), tick, nullptr);
}

void arrive()
{
    door.known = true;
    door.target = -1;
    door.calibrating = false;
    set_main(MainStateEnum::kStopped);
    if (ClosureControlCluster *c = cluster()) (void)c->GenerateMovementCompletedEvent();
}

void tick(chip::System::Layer *, void *)
{
    door.ticking = false;
    ClosureControlCluster *c = cluster();
    if (!c || door.fault) return;
    MainStateEnum s = c->GetMainState();

    if (s == MainStateEnum::kWaitingForMotion && !(door.target == 0 && door.dog)) {
        set_main(MainStateEnum::kMoving);  // the doorway cleared: the close can go ahead
        s = MainStateEnum::kMoving;
    }
    if (s == MainStateEnum::kMoving && door.target == 0 && door.dog) {
        // A dog came into the doorway while closing: open again (never lock a dog out).
        door.target = 100;
        GenericOverallTargetState t;
        t.position.SetValue(chip::app::DataModel::MakeNullable(TargetPositionEnum::kMoveToFullyOpen));
        (void)c->SetOverallTargetState(chip::app::DataModel::MakeNullable(t));
        printf("door: reversing, dog in the doorway\n");
    }
    if (s == MainStateEnum::kMoving && door.target >= 0) {
        if (!door.known) door.known = true;  // the simulation starts from wherever pct is
        door.pct += door.target > door.pct ? step_pct() : -step_pct();
        if (door.pct >= 100 || door.pct <= 0) {
            door.pct = door.target;
            arrive();
        }
        publish();
    } else if (s == MainStateEnum::kCalibrating) {
        // Calibration: run to the closed stop, then the position is measured.
        door.pct -= step_pct();
        if (door.pct <= 0) {
            door.pct = 0;
            arrive();
        }
        publish();
    }
    s = c->GetMainState();
    if (s == MainStateEnum::kMoving || s == MainStateEnum::kWaitingForMotion || s == MainStateEnum::kCalibrating)
        start_ticking();
}

class DoorDelegate : public ClosureControlClusterDelegate {
public:
    Status HandleStopCommand() override
    {
        door.target = -1;
        door.calibrating = false;
        chip::DeviceLayer::SystemLayer().ScheduleLambda([] { publish(); });
        return Status::Success;
    }
    Status HandleMoveToCommand(const chip::Optional<TargetPositionEnum> &position, const chip::Optional<bool> &,
                               const chip::Optional<Globals::ThreeLevelAutoEnum> &) override
    {
        if (!position.HasValue()) return Status::Success;
        if (position.Value() == TargetPositionEnum::kMoveToFullyOpen) door.target = 100;
        else if (position.Value() == TargetPositionEnum::kMoveToFullyClosed) door.target = 0;
        else return Status::ConstraintError;
        ESP_LOGI(TAG, "move to %s", door.target ? "open" : "closed");
        // The cluster sets Moving or WaitingForMotion after this returns; tick from the next turn.
        chip::DeviceLayer::SystemLayer().ScheduleLambda([] { start_ticking(); publish(); });
        return Status::Success;
    }
    Status HandleCalibrateCommand() override
    {
        door.calibrating = true;
        door.target = -1;
        chip::DeviceLayer::SystemLayer().ScheduleLambda([] { start_ticking(); publish(); });
        return Status::Success;
    }
    // A close waits while a dog is in the doorway; an open never waits.
    bool IsReadyToMove() override { return !(door.target == 0 && door.dog); }
    chip::ElapsedS GetCalibrationCountdownTime() override { return travel_ms / 1000; }
    chip::ElapsedS GetMovingCountdownTime() override { return travel_ms / 1000; }
    chip::ElapsedS GetWaitingForMotionCountdownTime() override { return 0; }
} delegate;

void set_dog(bool on)
{
    door.dog = on;
    // The code-driven cluster owns the Occupancy attribute (attribute::update is refused).
    if (auto *occ = OccupancySensing::FindClusterOnEndpoint(dog_ep)) occ->SetOccupancy(on);
    publish();
    start_ticking();  // a waiting close may go ahead, a closing door may reverse
}

void set_fault(bool on)
{
    ClosureControlCluster *c = cluster();
    if (!c) return;
    door.fault = on;
    if (on) {
        // A stall: stop where it is, position no longer trusted.
        door.target = -1;
        door.known = false;
        (void)c->AddErrorToCurrentErrorList(ClosureErrorEnum::kPhysicallyBlocked);
        ClosureErrorEnum errs[] = {ClosureErrorEnum::kPhysicallyBlocked};
        (void)c->GenerateOperationalErrorEvent(chip::app::DataModel::List<const ClosureErrorEnum>(errs));
    } else {
        c->ClearCurrentErrorList();
        set_main(MainStateEnum::kStopped);
    }
    publish();
}

esp_err_t door_command(int argc, char **argv)
{
    // Runs on the console task: hand the work to the Matter thread.
    if (argc >= 1 && !strcmp(argv[0], "status")) {
        chip::DeviceLayer::SystemLayer().ScheduleLambda([] { publish(); });
    } else if (argc >= 2 && !strcmp(argv[0], "dog")) {
        bool on = !strcmp(argv[1], "on");
        chip::DeviceLayer::SystemLayer().ScheduleLambda([on] { set_dog(on); });
    } else if (argc >= 2 && !strcmp(argv[0], "fault")) {
        bool on = strcmp(argv[1], "clear") != 0;
        chip::DeviceLayer::SystemLayer().ScheduleLambda([on] { set_fault(on); });
    } else if (argc >= 2 && !strcmp(argv[0], "travel")) {
        int ms = atoi(argv[1]) * 1000;
        chip::DeviceLayer::SystemLayer().ScheduleLambda([ms] { travel_ms = std::max(1000, ms); printf("door: travel %d s\n", travel_ms / 1000); });
    } else if (argc >= 1 && !strcmp(argv[0], "forget")) {
        chip::DeviceLayer::SystemLayer().ScheduleLambda([] { door.known = false; publish(); });
    } else {
        printf("door: status | dog on|off | fault stall|clear | travel <s> | forget\n");
    }
    return ESP_OK;
}

void app_event_cb(const ChipDeviceEvent *event, intptr_t)
{
    switch (event->Type) {
    case chip::DeviceLayer::DeviceEventType::kCommissioningComplete: ESP_LOGI(TAG, "Commissioning complete"); break;
    case chip::DeviceLayer::DeviceEventType::kFailSafeTimerExpired: ESP_LOGI(TAG, "Commissioning failed, fail safe timer expired"); break;
    case chip::DeviceLayer::DeviceEventType::kCommissioningWindowOpened: ESP_LOGI(TAG, "Commissioning window opened"); break;
    case chip::DeviceLayer::DeviceEventType::kCommissioningWindowClosed: ESP_LOGI(TAG, "Commissioning window closed"); break;
    case chip::DeviceLayer::DeviceEventType::kFabricCommitted: ESP_LOGI(TAG, "Fabric is committed"); break;
    case chip::DeviceLayer::DeviceEventType::kFabricRemoved:
        ESP_LOGI(TAG, "Fabric removed");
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

    // Endpoint 1: the door, a Closure with Positioning and Calibration, tagged Door.
    endpoint::closure::config_t door_config;
    door_config.closure_control.feature_flags = cluster::closure_control::feature::positioning::get_id() |
                                                cluster::closure_control::feature::calibration::get_id();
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
    ESP_LOGI(TAG, "door on endpoint %u, dog sensor on endpoint %u", door_ep, dog_ep);

#if CHIP_DEVICE_CONFIG_ENABLE_THREAD
    esp_openthread_platform_config_t ot = {
        .radio_config = {.radio_mode = RADIO_MODE_NATIVE},
        .host_config = {.host_connection_mode = HOST_CONNECTION_MODE_NONE},
        .port_config = {.storage_partition_name = "nvs", .netif_queue_size = 10, .task_queue_size = 10},
    };
    set_openthread_platform_config(&ot);
#endif

    if (esp_matter::start(app_event_cb) != ESP_OK) { ESP_LOGE(TAG, "Matter start failed"); return; }
    chip::DeviceLayer::SystemLayer().ScheduleLambda([] { publish(); });

#if CONFIG_ENABLE_CHIP_SHELL
    esp_matter::console::diagnostics_register_commands();
#if CONFIG_OPENTHREAD_CLI
    esp_matter::console::otcli_register_commands();
#endif
    static const esp_matter::console::command_t door_cmd = {
        .name = "door", .description = "simulated door: status | dog on|off | fault stall|clear | travel <s> | forget",
        .handler = door_command};
    esp_matter::console::add_commands(&door_cmd, 1);
    esp_matter::console::init();
#endif
}
