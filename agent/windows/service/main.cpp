#include "capture_host.hpp"
#include "config.hpp"
#include "config_sync.hpp"
#include "crypto.hpp"
#include "e2e.hpp"
#include "clipboard_images.hpp"
#include "files.hpp"
#include "scripts.hpp"
#include "shell.hpp"
#include "sign_in.hpp"
#include "machine_identity.hpp"
#include "machine_key.hpp"
#include "metrics.hpp"
#include "audio_devices.hpp"
#include "power.hpp"
#include "process_control.hpp"
#include "quality.hpp"
#include "sas.hpp"
#include "setup_key.hpp"
#include "updater.hpp"
#include "websocket/websocket.hpp"

#include <hawk/version.hpp>

#include <windows.h>

#include <glaze/glaze.hpp>
#include <spdlog/sinks/basic_file_sink.h>
#include <spdlog/spdlog.h>

#include <algorithm>
#include <array>
#include <atomic>
#include <chrono>
#include <cstddef>
#include <cstdint>
#include <cstdio>
#include <expected>
#include <filesystem>
#include <format>
#include <fstream>
#include <memory>
#include <mutex>
#include <optional>
#include <span>
#include <stop_token>
#include <string>
#include <string_view>
#include <thread>
#include <type_traits>
#include <variant>
#include <vector>

namespace ipc = hawk::ipc;
namespace net = hawk::net;
namespace svc = hawk::service;

namespace {

// The relay's address comes from config.toml ([[relay]] url), which the
// installer writes. WinHTTP validates the relay's certificate against the
// Windows trust store like any other wss:// client, and the pins in
// relay-pins.txt on top of that.
constexpr std::chrono::seconds kReconnectDelay{5};
// Must match PROTOCOL_VERSION in relay/src/protocol.rs.
constexpr std::uint32_t kProtocolVersion = 13;
// After the relay refuses this machine (unknown machine, bad code, failed
// key proof), or while there's nothing to identify with, retry less eagerly.
constexpr std::chrono::seconds kRejectedRetryDelay{30};
// RFC 6455 "policy violation": the relay's answer to an unknown machine.
constexpr std::uint16_t kPolicyViolationCode = 1008;
// And "internal error": what it was asked may be done or not.
constexpr std::uint16_t kServerErrorCode = 1011;
constexpr std::wstring_view kServiceName = L"HawkAgent";

namespace crypto = hawk::crypto;

// What the machine signs to answer the relay's challenge; must match
// machine_auth_message() in relay/src/protocol.rs.
constexpr std::string_view kMachineAuthContext{"hawk-machine-auth-v1\0", 21};

// Opens every connection. An enrolled machine sends `machine`; a new one
// sends the hash of its enrollment code (never the code, which keys the
// bindings), `public_key`, `key_storage` and `binding`. One with an enrolment
// key sends its public half and the `fleet` it's for, instead of the code's
// hash and the binding. Unset members are left out of the JSON.
struct HelloMessage {
    std::string                type = "hello";
    std::string                machine_id;  // the hostname, shown to the owner
    std::optional<std::string> machine;
    std::int64_t               fleet_number = 0;  // the newest change to its fleet that it knows
    std::optional<std::string> enroll_code_hash;
    std::optional<std::string> enroll_key;  // base64
    std::optional<std::string> fleet;
    std::optional<std::string> public_key;  // base64 uncompressed P-256 point
    std::optional<std::string> key_storage;  // "tpm" or "software"
    std::optional<std::string> binding;      // base64 HMAC of public_key under the code
    std::string                version{internal::version::full_version};
    std::uint32_t              protocol = kProtocolVersion;
    // What the Power menu may offer besides restart and shut down.
    bool                       sleep = false;
    bool                       hibernate = false;
    // The kinds of script it runs (scripts.hpp).
    std::vector<std::string>   scripts;
};

// The update this machine's updater is holding for the owner, if any.
struct UpdateStatusMessage {
    std::string                type = "update_status";
    std::optional<std::string> available;
};

// The changes to this machine's fleet that let people do more here and don't
// count yet, all of them each time.
struct WaitingMessage {
    std::string                         type = "waiting";
    std::vector<svc::Access::Told> changes;
};

// Tells the relay this machine is about to restart or shut down, so the
// dashboards show it as restarting rather than just gone. Only ever sent
// once Windows has accepted the shutdown.
struct GoingDownMessage {
    std::string type = "going_down";
    bool        restart = false;
};

// The echo of a viewer's ping, for the round trip its stats show. Nothing
// in it is secret, so it isn't sealed.
struct PongMessage {
    std::string   type = "pong";
    std::uint64_t viewer = 0;
    std::string   nonce;
};

// What the stream is encoded at now, for the relay (Auto's controller
// runs there) and the stats of everyone watching. Nothing in it is
// secret: the relay sees about as much from the frames' sizes.
struct QualityMessage {
    std::string   type = "quality";
    std::string   preset;
    std::uint32_t bitrate = 0;
    std::uint32_t fps = 0;
};

// The displays the machine shares and the one its stream shows, for
// everyone watching to choose from. Not sealed: only sizes and places.
struct DisplayEntry {
    std::string  id;
    std::int32_t x = 0;
    std::int32_t y = 0;
    std::int32_t width = 0;
    std::int32_t height = 0;
    bool         primary = false;
};

struct DisplaysMessage {
    std::string               type = "displays";
    std::vector<DisplayEntry> displays;
    std::string               current;
};

// The header of the audio channel's one message: the machine's output
// devices, and which one the stream captures (empty for the default).
struct AudioDeviceEntry {
    std::string id;
    std::string name;
    bool        is_default = false;
};

struct AudioDevicesReply {
    std::vector<AudioDeviceEntry> devices;
    std::string                   selected;
    // Whether sound goes with the stream at all ([[audio]] and the relay).
    bool                          sound = false;
    std::string                   error;
};

// Answers the relay's challenge.
struct ProofMessage {
    std::string type = "proof";
    std::string signature;  // base64 r || s
    // The same by the enrolment key, with one.
    std::optional<std::string> key_signature;
};

// The change that adds this PC to its fleet, signed with the enrolment key.
struct JoinMessage {
    std::string type = "join";
    std::string statement;
    std::string signature;
};

// Where scripts for this PC can be left while it's off (waiting.hpp).
struct MailboxMessage {
    std::string type = "mailbox";
    std::string statement;
    std::string signature;
};

// A message from the relay. Unknown fields are ignored, so commands can grow
// parameters without breaking this parser. See DeviceCommand in
// relay/src/protocol.rs for which command carries what. Viewers' requests
// and input arrive signed or sealed for this machine; the relay can't read
// or forge them, and ViewerHub checks them.
struct RelayCommand {
    std::string                                  type;
    std::string                                  nonce;          // challenge, ping
    std::string                                  machine_id;     // enrolled, join
    svc::SignedStatement                         fleet;          // enrolled: the first change to its fleet
    std::string                                  binding;        // enrolled: base64 HMAC of that under the code
    std::int64_t                                 time = 0;       // join: the relay's, unix seconds
    std::uint64_t                                viewer = 0;     // viewer_join, viewer_left, input, clipboard*, file, shell, metrics, audio_*, config_*, quality, sas, end_process, ping
    std::string                                  statement;      // viewer_join, waiting_script
    std::string                                  signature;      // viewer_join, waiting_script
    std::string                                  sealed;         // input, clipboard*, file, shell, metrics, power, audio_*, config_*, quality, sas, end_process, waiting_script
    std::vector<svc::SignedStatement>            changes;        // fleet_changes
    bool                                         more = false;   // fleet_changes: others follow at once
    bool                                         audio = false;  // start_capture: the relay passes sound on
    std::uint32_t                                bitrate = 0;    // bitrate: Auto's next step, bits per second
    std::string                                  run;            // script_result_kept, waiting_script*
    std::string                                  by;             // waiting_script_withdrawn: an identity key
};

}  // namespace

template <>
struct glz::meta<HelloMessage> {
    using T                     = HelloMessage;
    static constexpr auto value =
        object("type", &T::type, "machine_id", &T::machine_id, "machine", &T::machine, "fleet_number",
               &T::fleet_number, "enroll_code_hash", &T::enroll_code_hash, "enroll_key", &T::enroll_key, "fleet", &T::fleet, "public_key", &T::public_key, "key_storage", &T::key_storage, "binding",
               &T::binding, "version", &T::version, "protocol", &T::protocol, "sleep", &T::sleep,
               "hibernate", &T::hibernate, "scripts", &T::scripts);
};

template <>
struct glz::meta<AudioDeviceEntry> {
    using T                     = AudioDeviceEntry;
    static constexpr auto value = object("id", &T::id, "name", &T::name, "default", &T::is_default);
};

template <>
struct glz::meta<AudioDevicesReply> {
    using T                     = AudioDevicesReply;
    static constexpr auto value =
        object("devices", &T::devices, "selected", &T::selected, "sound", &T::sound, "error", &T::error);
};

template <>
struct glz::meta<GoingDownMessage> {
    using T                     = GoingDownMessage;
    static constexpr auto value = object("type", &T::type, "restart", &T::restart);
};

template <>
struct glz::meta<QualityMessage> {
    using T                     = QualityMessage;
    static constexpr auto value = object("type", &T::type, "preset", &T::preset, "bitrate", &T::bitrate, "fps", &T::fps);
};

template <>
struct glz::meta<DisplayEntry> {
    using T                     = DisplayEntry;
    static constexpr auto value = object("id", &T::id, "x", &T::x, "y", &T::y, "width", &T::width, "height", &T::height,
                                         "primary", &T::primary);
};

template <>
struct glz::meta<DisplaysMessage> {
    using T                     = DisplaysMessage;
    static constexpr auto value = object("type", &T::type, "displays", &T::displays, "current", &T::current);
};

template <>
struct glz::meta<PongMessage> {
    using T                     = PongMessage;
    static constexpr auto value = object("type", &T::type, "viewer", &T::viewer, "nonce", &T::nonce);
};

template <>
struct glz::meta<ProofMessage> {
    using T                     = ProofMessage;
    static constexpr auto value = object("type", &T::type, "signature", &T::signature,
                                         "key_signature", &T::key_signature);
};

template <>
struct glz::meta<RelayCommand> {
    using T                     = RelayCommand;
    static constexpr auto value =
        object("type", &T::type, "nonce", &T::nonce, "machine_id", &T::machine_id, "fleet", &T::fleet,
               "binding", &T::binding, "time", &T::time, "viewer", &T::viewer, "statement", &T::statement, "signature",
               &T::signature, "sealed", &T::sealed, "changes", &T::changes, "more", &T::more, "audio",
               &T::audio, "bitrate", &T::bitrate, "run", &T::run, "by", &T::by);
};

template <>
struct glz::meta<MailboxMessage> {
    using T                     = MailboxMessage;
    static constexpr auto value = object("type", &T::type, "statement", &T::statement, "signature", &T::signature);
};

template <>
struct glz::meta<UpdateStatusMessage> {
    using T                     = UpdateStatusMessage;
    static constexpr auto value = object("type", &T::type, "available", &T::available);
};

namespace {

// A field that's missing above is left out of the message without a word.
template <typename T>
constexpr bool kAllThere = glz::reflect<T>::size == glz::detail::count_members<T>;
static_assert(kAllThere<HelloMessage> &&
              kAllThere<AudioDeviceEntry> &&
              kAllThere<AudioDevicesReply> &&
              kAllThere<GoingDownMessage> &&
              kAllThere<QualityMessage> &&
              kAllThere<DisplayEntry> &&
              kAllThere<DisplaysMessage> &&
              kAllThere<PongMessage> &&
              kAllThere<ProofMessage> &&
              kAllThere<RelayCommand> &&
              kAllThere<MailboxMessage> &&
              kAllThere<UpdateStatusMessage>);

// Bundles everything ServiceCtrlHandlerEx needs so it can be reached through
// RegisterServiceCtrlHandlerExW's lpContext parameter instead of through
// module-level globals. Owned by ServiceMain's stack frame, which outlives
// every possible invocation of the handler (registration happens first;
// ServiceMain doesn't return until after the service has fully stopped).
struct ServiceContext {
    SERVICE_STATUS        status{};
    SERVICE_STATUS_HANDLE status_handle = nullptr;
    HANDLE                stop_event = nullptr;
    std::stop_source      stop_source;

    // Published by RelayLoop() while connected so the control handler,
    // running on a different thread, can call close() to cancel a blocked
    // receive() immediately on stop/shutdown rather than waiting on it.
    std::atomic<net::WebSocketClient*> active_client{nullptr};

    // The PC is going to sleep, or hasn't said it's awake again.
    std::atomic<bool> suspended{false};
};

void InitLogging() {
    constexpr const char* kLogDirectory = R"(C:\ProgramData\HawkAgent)";
    constexpr const char* kLogPath = R"(C:\ProgramData\HawkAgent\hawk-agent.log)";

    CreateDirectoryA(kLogDirectory, nullptr);  // best-effort; ignored if it already exists.
    try {
        auto logger = spdlog::basic_logger_mt("hawk-agent", kLogPath);
        spdlog::set_default_logger(logger);
        spdlog::flush_on(spdlog::level::info);
    } catch (const spdlog::spdlog_ex& ex) {
        // Logging is best-effort: the service must still run without it
        // (e.g. if C:\ProgramData isn't writable for some reason). Surface
        // the failure to a debugger/DebugView instead of swallowing it.
        OutputDebugStringA(ex.what());
    }
}

// What the service is doing, for hawk-setup: it shows enrollment live while
// installing, and after an update waits for "connected" before calling the
// update good. Replaced whole each time.
struct ServiceStatus {
    std::string  state;
    std::string  detail;
    std::string  version;
    std::int64_t at = 0;
};

const std::filesystem::path kStatusPath = R"(C:\ProgramData\HawkAgent\status.json)";
const std::filesystem::path kByFleetPath = R"(C:\ProgramData\HawkAgent\by-fleet.json)";

// All of it or none: hawk-setup may be reading it.
bool ReplaceText(const std::filesystem::path& path, std::string_view text) {
    auto temporary = path;
    temporary += L".tmp";
    {
        std::ofstream file(temporary, std::ios::binary | std::ios::trunc);
        if (!file || !(file << text) || !file.flush()) {
            return false;
        }
    }
    return MoveFileExW(temporary.c_str(), path.c_str(), MOVEFILE_REPLACE_EXISTING) != FALSE;
}

// Says what the fleets decide here, for whoever is at this PC.
void KeepByFleets(const svc::MachineConfig& config) {
    static std::string kept;
    auto               said = svc::by_fleets(config);
    if (said != kept && ReplaceText(kByFleetPath, said)) {
        kept = std::move(said);
    }
}

void WriteStatus(std::string_view state, std::string_view detail = {}) {
    const ServiceStatus status{.state = std::string(state),
                               .detail = std::string(detail),
                               .version = std::string(internal::version::full_version),
                               .at = std::chrono::duration_cast<std::chrono::seconds>(
                                         std::chrono::system_clock::now().time_since_epoch())
                                         .count()};
    auto json = glz::write_json(status);
    if (!json.has_value()) {
        return;
    }
    static_cast<void>(ReplaceText(kStatusPath, *json));
}

// What one connection authenticates with. A pending enrollment code wins
// over the stored identity (that's how a machine is re-enrolled): it gets a
// brand-new key under a fresh name, so a rejected code never disturbs the
// key the machine already has.
//
// An enrolment key can be used on a PC again. One that's in its fleet already
// connects as it is, and only if the relay doesn't have it any more it's
// enrolled anew.
struct Session {
    svc::MachineKey            key;
    std::wstring               key_name;
    std::optional<std::string> machine_id;   // set when already enrolled
    std::optional<std::string> enroll_code;  // set while enrolling
    // Instead of a code, and until it's known that this PC is in the fleet.
    std::optional<svc::SetupKey> setup_key;
    // While it adds itself with that: the fleet's list so far, and what the
    // relay calls this PC, once it was sent the change that adds it.
    std::vector<svc::SignedStatement> list;
    std::string                       joined_as;

    [[nodiscard]] bool enrolling() const { return !machine_id.has_value(); }
};

enum class SessionProblem : std::uint8_t {
    not_enrolled,  // nothing to identify with yet
    failed,        // logged already
};

// `gone` if the relay doesn't have the machine this PC was.
[[nodiscard]] std::expected<Session, SessionProblem> PrepareSession(const svc::Access& access, bool gone) {
    auto                         code = svc::load_enroll_code();
    std::optional<svc::SetupKey> setup_key;
    if (code.has_value() && svc::SetupKey::is(*code)) {
        setup_key = svc::SetupKey::parse(*code);
        if (!setup_key.has_value()) {
            svc::delete_enroll_code();
            WriteStatus("rejected", "the setup file is damaged");
            spdlog::error("relay: the setup file's key is damaged; make a new one in the dashboard");
            return std::unexpected(SessionProblem::failed);
        }
        const auto first = access.first();
        if (!gone && first.has_value() && setup_key->is_for(*first) && svc::load_machine_identity().has_value()) {
            code.reset();
        }
    }
    if (code.has_value()) {
        std::wstring name = svc::new_machine_key_name();
        auto         key = svc::MachineKey::create(name);
        if (!key.has_value()) {
            spdlog::error("relay: {}", key.error());
            return std::unexpected(SessionProblem::failed);
        }
        spdlog::info("relay: enrolling with a new {} key", key->storage());
        return Session{.key = std::move(*key),
                       .key_name = std::move(name),
                       .machine_id = std::nullopt,
                       .enroll_code = setup_key.has_value() ? std::nullopt : std::move(code),
                       .setup_key = std::move(setup_key),
                       .list = {},
                       .joined_as = {}};
    }
    if (auto identity = svc::load_machine_identity(); identity.has_value()) {
        auto key = svc::MachineKey::open(identity->key_name);
        if (!key.has_value()) {
            spdlog::error("relay: this machine's key is missing ({}); remove it in the dashboard and enroll it again",
                          key.error());
            return std::unexpected(SessionProblem::failed);
        }
        return Session{.key = std::move(*key),
                       .key_name = std::move(identity->key_name),
                       .machine_id = std::move(identity->machine_id),
                       .enroll_code = std::nullopt,
                       .setup_key = std::move(setup_key),
                       .list = {},
                       .joined_as = {}};
    }
    return std::unexpected(SessionProblem::not_enrolled);
}

// If `session` was enrolling and didn't get through, deletes the key it
// created for that attempt. The session (and its open key handle) is
// released first: the TPM provider won't delete a key that's still open.
// Returns whether it was an enrollment attempt.
bool DiscardFailedEnrollment(std::expected<Session, SessionProblem>& session) {
    if (!session.has_value() || !session->enrolling()) {
        return false;
    }
    const std::wstring key_name = session->key_name;
    session = std::unexpected(SessionProblem::failed);
    if (auto destroyed = svc::MachineKey::destroy(key_name); !destroyed.has_value()) {
        spdlog::warn("relay: couldn't delete the unused enrollment key: {}", destroyed.error());
    }
    return true;
}

[[nodiscard]] std::string BuildHelloMessage(const Session& session, const svc::Access& access, bool scripts) {
    std::array<char, MAX_COMPUTERNAME_LENGTH + 1> name_buffer{};
    auto name_length = static_cast<DWORD>(name_buffer.size());
    GetComputerNameA(name_buffer.data(), &name_length);

    const auto   states = svc::sleep_states();
    HelloMessage hello{
        .machine_id = std::string(name_buffer.data(), name_length),
        .machine = session.machine_id,
        .fleet_number = session.machine_id.has_value() ? access.number() : 0,
        .enroll_code_hash = std::nullopt,
        .enroll_key = std::nullopt,
        .fleet = std::nullopt,
        .public_key = std::nullopt,
        .key_storage = std::nullopt,
        .binding = std::nullopt,
        .sleep = states.sleep,
        .hibernate = states.hibernate,
        .scripts = scripts ? svc::script_languages() : std::vector<std::string>{},
    };
    if (session.enrolling()) {
        auto public_key = session.key.public_key();
        if (!public_key.has_value()) {
            spdlog::error("relay: exporting the public key failed: {}", public_key.error());
            return {};
        }
        hello.public_key = crypto::base64_encode(*public_key);
        hello.key_storage = std::string(session.key.storage());
        if (session.setup_key.has_value()) {
            hello.enroll_key = session.setup_key->public_key();
            hello.fleet = session.setup_key->fleet();
        } else if (session.enroll_code.has_value()) {
            const auto binding = svc::enroll_binding(*session.enroll_code, "hawk-enroll-machine-v1", *public_key);
            hello.enroll_code_hash = svc::enroll_code_hash(*session.enroll_code);
            hello.binding = crypto::base64_encode(binding);
        }
    }
    if (auto json = glz::write_json(hello); json.has_value()) {
        return *json;
    }
    spdlog::error("relay: failed to serialize hello message");
    return {};
}

// This PC's signature of a statement, base64; empty if there's none.
[[nodiscard]] std::string SignStatement(const svc::MachineKey& key, const std::string& statement) {
    const auto signature = key.sign(std::as_bytes(std::span(statement)));
    if (!signature.has_value()) {
        spdlog::error("relay: signing a statement failed: {}", signature.error());
        return {};
    }
    return crypto::base64_encode(*signature);
}

// Signs the relay's challenge with the machine key.
[[nodiscard]] std::string BuildProofMessage(const Session& session, std::string_view nonce_base64) {
    const auto nonce = crypto::base64_decode(nonce_base64);
    if (!nonce.has_value()) {
        spdlog::error("relay: received an unreadable challenge");
        return {};
    }
    std::vector<std::byte> message(kMachineAuthContext.size());
    std::ranges::transform(kMachineAuthContext, message.begin(), [](char c) { return static_cast<std::byte>(c); });
    message.insert(message.end(), nonce->begin(), nonce->end());

    auto signature = session.key.sign(message);
    if (!signature.has_value()) {
        spdlog::error("relay: signing the challenge failed: {}", signature.error());
        return {};
    }
    ProofMessage proof{.signature = crypto::base64_encode(*signature), .key_signature = std::nullopt};
    if (session.enrolling() && session.setup_key.has_value()) {
        proof.key_signature = session.setup_key->sign(message);
    }
    if (auto json = glz::write_json(proof); json.has_value()) {
        return *json;
    }
    return {};
}

// Hands input to hawk-capture, which replays it in the user's session.
// Whether it landed is CaptureHost's business to log: one lost input event
// is never worth more than a line in the log.
void ForwardInput(svc::CaptureHost& capture, const ipc::InputPacket& packet) {
    if (capture.is_running()) {
        static_cast<void>(capture.send_input(packet));
    }
}

// This machine's public key as its fleet's list has it; empty if it can't be
// read.
[[nodiscard]] std::string PublicKeyText(const svc::MachineKey& key) {
    const auto public_key = key.public_key();
    return public_key.has_value() ? crypto::base64_encode(*public_key) : std::string{};
}

// Makes this session's key and `machine_id` this PC's identity, in the fleet
// that starts with `first`, and retires what it had before. Returns false,
// with everything as it was, if that can't be kept.
bool BecomeMachine(Session& session, svc::Access& access, const std::string& machine_id,
                   const svc::SignedStatement& first) {
    if (const auto kept = access.enroll(machine_id, PublicKeyText(session.key), first); !kept.has_value()) {
        spdlog::error("relay: {}; enroll this machine again", kept.error());
        return false;
    }
    const auto previous = svc::load_machine_identity();
    if (!svc::save_machine_identity({.machine_id = machine_id, .key_name = session.key_name})) {
        spdlog::error("relay: enrolled as machine {}, but couldn't save that; remove the machine in the dashboard "
                      "and enroll it again",
                      machine_id);
        return false;
    }
    if (previous.has_value() && previous->key_name != session.key_name) {
        if (auto destroyed = svc::MachineKey::destroy(previous->key_name); !destroyed.has_value()) {
            spdlog::warn("relay: couldn't delete the previous machine key: {}", destroyed.error());
        }
    }
    session.machine_id = machine_id;
    session.enroll_code.reset();
    return true;
}

// Whether the relay's word is about the fleet that this PC was to be added to:
// the code vouches for its first change, and an enrolment key says which it is.
[[nodiscard]] bool IsRightFleet(const Session& session, const RelayCommand& command) {
    if (session.setup_key.has_value()) {
        return session.setup_key->is_for(command.fleet) && !session.joined_as.empty() &&
               command.machine_id == session.joined_as;
    }
    const auto binding = crypto::base64_decode(command.binding);
    const auto first = crypto::sha256(crypto::as_bytes(command.fleet.statement));
    return session.enroll_code.has_value() && binding.has_value() &&
           crypto::equal(svc::enroll_binding(*session.enroll_code, "hawk-enroll-fleet-v1", first), *binding);
}

// The relay accepted this connection's enrollment. Returns false if the fleet
// doesn't check out, leaving everything as it was.
bool CompleteEnrollment(Session& session, svc::Access& access, const RelayCommand& command) {
    if (!session.enrolling() || !IsRightFleet(session, command)) {
        // Whoever answered doesn't know the code: not the owner who made it.
        spdlog::error("relay: the fleet the relay named doesn't match the enrollment code; refusing to enroll. "
                      "Remove the machine in the dashboard and enroll it again with a new code");
        return false;
    }
    if (!BecomeMachine(session, access, command.machine_id, command.fleet)) {
        return false;
    }
    svc::delete_enroll_code();
    session.setup_key.reset();
    session.list.clear();
    spdlog::info("relay: enrolled as machine {} ({} key)", command.machine_id, session.key.storage());
    return true;
}

// The relay asks for the change that adds this PC to its fleet, whose list it
// sent. Returns why there's none.
[[nodiscard]] std::expected<std::string, std::string> BuildJoinMessage(Session& session, const RelayCommand& command) {
    const auto change = session.setup_key->join(session.list, command.machine_id, PublicKeyText(session.key), command.time);
    if (!change.has_value()) {
        return std::unexpected(change.error());
    }
    auto json = glz::write_json(JoinMessage{.statement = change->statement, .signature = change->signature});
    if (!json.has_value()) {
        return std::unexpected(std::string("it couldn't be written"));
    }
    session.joined_as = command.machine_id;
    return *json;
}

// What hawk-capture encodes the picture at.
struct Encoding {
    svc::QualityPreset preset = svc::QualityPreset::automatic;
    std::uint32_t      bitrate_bps = 0;
    std::uint32_t      fps = 0;

    bool operator==(const Encoding&) const = default;
};

// Everything one relay connection works with.
struct Connection {
    net::WebSocketClient&                client;
    svc::CaptureHost&                    capture;
    Session&                             session;
    svc::Access&                         access;  // outlives the connection
    std::unique_ptr<svc::ViewerHub>&     hub;
    std::unique_ptr<svc::FileTransfers>& files;
    std::unique_ptr<svc::ClipboardImages>& images;
    svc::SignIns&                        sign_ins;  // outlives the connection
    svc::ShellSessions*                  shells;  // null with [[shell]] off; outlives the connection
    svc::Scripts*                        scripts;  // null with [[scripts]] or [[shell]] off; likewise
    std::unique_ptr<svc::MetricsChannel>& metrics;
    svc::MetricsRecorder*                recorder;  // null with [[metrics]] off
    // As the file has it.
    svc::MachineConfig&                  file;
    // What it goes by: with what its fleets say (Settle).
    svc::MachineConfig&                  config;
    svc::Updater&                        updater;
    // A viewer asked for the stream (start_capture) and hasn't stopped it:
    // CaptureSupervisor keeps hawk-capture running until then.
    bool capture_wanted = false;
    // And the machine's sound with it: the relay passes it on, and the
    // config allows it.
    bool capture_audio = false;
    // Whether the relay passes sound on, as it said at start_capture: sound
    // turned on in the config mid-stream goes out only if it does.
    bool relay_audio = false;
    // The output device a viewer chose for this stream (an endpoint id),
    // empty for the default. Forgotten when the stream stops.
    std::string audio_device;
    // The quality preset a viewer with control chose for this stream;
    // without one, the config's. Forgotten when the stream stops.
    std::optional<svc::QualityPreset> quality_choice;
    // Auto's bitrate, as the relay's controller last steered it.
    std::uint32_t auto_bitrate = svc::level(svc::QualityPreset::automatic).bitrate_bps;
    // What hawk-capture was last started with or told, and whether telling
    // it failed (its input pipe wasn't open yet) and should be tried again.
    Encoding encoding;
    bool     encoder_pending = false;
    // The display a viewer with control chose for this stream, empty for the
    // primary one, and whether telling hawk-capture failed likewise.
    // Forgotten when the stream stops.
    std::string display_choice;
    bool        display_pending = false;
    // Something was turned on or off that this connection was made with, or
    // without: the next one has it right (RelayLoop).
    bool settled = true;
    // The relay has passed on what's new in the fleet, so it knows this PC.
    bool known = false;
    // What it was told doesn't count yet.
    std::vector<svc::Access::Told> waiting{};
    // With scripts off, whether the relay was told that none can be left.
    bool mailbox_closed = false;
};

// What the stream should be encoded at now.
[[nodiscard]] Encoding CurrentEncoding(const Connection& connection) {
    const auto  preset = connection.quality_choice.value_or(connection.config.stream.quality);
    const auto& level = svc::level(preset);
    const auto  bitrate =
        preset == svc::QualityPreset::automatic ? svc::clamp_auto_bitrate(connection.auto_bitrate) : level.bitrate_bps;
    return {.preset = preset, .bitrate_bps = bitrate, .fps = level.fps};
}

// Tells the relay, and through it everyone watching, what the stream is
// encoded at.
void ReportQuality(net::WebSocketClient& client, const Encoding& encoding) {
    const QualityMessage message{.preset = std::string(svc::to_string(encoding.preset)),
                                 .bitrate = encoding.bitrate_bps,
                                 .fps = encoding.fps};
    if (auto json = glz::write_json(message); json.has_value()) {
        if (auto sent = client.send_text(*json); !sent.has_value()) {
            spdlog::warn("relay: failed to say what the stream is encoded at: {}", net::to_string(sent.error()));
        }
    }
}

// Passes on what hawk-capture says of the displays. It comes as JSON, read
// and written again here so that only what the relay expects goes out.
void ReportDisplays(net::WebSocketClient& client, std::string_view json) {
    DisplaysMessage message;
    if (auto error = glz::read<glz::opts{.error_on_unknown_keys = false}>(message, json); error) {
        spdlog::warn("displays: hawk-capture sent a list that doesn't parse");
        return;
    }
    message.type = "displays";
    spdlog::info("displays: {} there, showing {}", message.displays.size(), message.current);
    if (auto text = glz::write_json(message); text.has_value()) {
        if (auto sent = client.send_text(*text); !sent.has_value()) {
            spdlog::warn("relay: failed to say which displays there are: {}", net::to_string(sent.error()));
        }
    }
}

[[nodiscard]] bool OnlyPrimaryShared(const Connection& connection) {
    return connection.config.displays.shareable == svc::ShareableDisplays::primary;
}

// Launches hawk-capture in the console session (the sign-in screen when
// nobody is signed in) and forwards every
// packet it produces to the relay, sealed for the machine's viewers. With
// the clipboard allowed, what hawk-capture reads off it goes to the viewers
// that asked (or, in sync mode, everyone who may read it): text through the
// hub, pictures through ClipboardImages. The stream starts
// at the quality it should have now, which the relay is told.
void StartCapture(Connection& connection) {
    auto&       client = connection.client;
    auto&       capture = connection.capture;
    auto&       hub = *connection.hub;
    const auto& clipboard = connection.config.clipboard;
    const bool  audio = connection.capture_audio;
    const auto& audio_device = connection.audio_device;
    if (capture.is_running()) {
        spdlog::info("relay: start_capture ignored, capture already running");
        return;
    }

    const auto                encoding = CurrentEncoding(connection);
    const svc::CaptureOptions options{.clipboard = clipboard.mode != svc::ClipboardMode::off,
                                      .clipboard_listen = clipboard.mode == svc::ClipboardMode::sync,
                                      .clipboard_images = clipboard.images,
                                      .audio = audio,
                                      // plausible_device_id() let only ASCII through.
                                      .audio_device = std::wstring(audio_device.begin(), audio_device.end()),
                                      .bitrate_bps = encoding.bitrate_bps,
                                      .fps = encoding.fps,
                                      .display = connection.display_choice,
                                      .primary_only = OnlyPrimaryShared(connection)};
    auto on_clipboard = [&hub, images = connection.images.get()](ipc::ClipboardKind kind, std::string_view payload) {
        if (!ipc::is_image(kind)) {
            hub.deliver_clipboard(payload, kind == ipc::ClipboardKind::changed);
            return;
        }
        const bool pushed = kind == ipc::ClipboardKind::image_changed;
        if (auto viewers = hub.deliver_clipboard_image(pushed); !viewers.empty() && images != nullptr) {
            images->send(std::move(viewers), payload, pushed);
        }
    };
    auto started = capture.start([&client, &hub](const svc::CapturePacket& packet) {
        hub.check_access();
        const auto frame = hub.seal_frame(packet.data, packet.is_keyframe, packet.timestamp, packet.is_audio);
        if (frame.empty()) {
            return;
        }
        if (auto sent = client.send_binary(frame); !sent.has_value()) {
            spdlog::warn("relay: failed to forward video packet: {}", net::to_string(sent.error()));
        }
    }, options, on_clipboard, [&client](std::string_view json) { ReportDisplays(client, json); });
    if (!started.has_value()) {
        spdlog::error("relay: failed to start capture: {}", svc::to_string(started.error()));
        return;
    }
    connection.encoding = encoding;
    connection.encoder_pending = false;
    connection.display_pending = false;
    ReportQuality(connection.client, encoding);
}

// Moves the stream to the quality it should have now (a viewer's choice,
// the config's default, Auto's latest step) if it isn't there already, and
// tells the relay. hawk-capture takes it without starting over; one that
// hasn't opened its input pipe yet is told again by CaptureSupervisor.
void ApplyQuality(Connection& connection) {
    const auto encoding = CurrentEncoding(connection);
    const bool changed = encoding != connection.encoding;
    if (connection.capture.is_running() && (changed || connection.encoder_pending)) {
        const ipc::InputPacket packet{.kind = static_cast<std::uint8_t>(ipc::InputKind::encoder),
                                      .bitrate_bps = encoding.bitrate_bps,
                                      .fps = encoding.fps};
        connection.encoder_pending = !connection.capture.send_input(packet);
    }
    if (changed && connection.capture.is_running()) {
        connection.encoding = encoding;
        ReportQuality(connection.client, encoding);
    }
}

// Has hawk-capture show the display chosen; one that isn't there (or isn't
// shared) leaves it on the primary one. Told again by CaptureSupervisor, as
// with the quality.
void ApplyDisplay(Connection& connection) {
    if (!connection.capture.is_running()) {
        return;
    }
    ipc::InputPacket packet{.kind = static_cast<std::uint8_t>(ipc::InputKind::display)};
    std::ranges::copy(connection.display_choice, packet.code.begin());  // is_display_id() kept it short
    connection.display_pending = !connection.capture.send_input(packet);
}

// Sends one viewer the machine's output devices, and which one is captured.
void SendAudioDevices(svc::ViewerHub& hub, std::uint64_t viewer, const Connection& connection) {
    AudioDevicesReply reply;
    reply.selected = connection.audio_device;
    reply.sound = connection.capture_audio;
    if (auto devices = svc::list_audio_devices(); devices.has_value()) {
        for (auto& device : *devices) {
            reply.devices.push_back({.id = std::move(device.id), .name = std::move(device.name), .is_default = device.is_default});
        }
    } else {
        spdlog::warn("audio: couldn't list the output devices: {}", devices.error());
        reply.error = devices.error();
    }
    auto header = glz::write_json(reply);
    if (!header.has_value() || !hub.send_audio(viewer, {.op = 0, .header = std::move(*header), .data = {}})) {
        spdlog::info("audio: couldn't send viewer {} the output devices", viewer);
    }
}

// Captures from the output device a viewer chose ("" for the default), by
// starting hawk-capture over with it: the picture pauses for a moment.
// A device that isn't there is refused.
void SelectAudioDevice(Connection& connection, const std::string& id) {
    if (!id.empty()) {
        const auto devices = svc::list_audio_devices();
        const bool present = svc::plausible_device_id(id) && devices.has_value() &&
                             std::ranges::any_of(*devices, [&id](const svc::AudioDevice& device) { return device.id == id; });
        if (!present) {
            spdlog::warn("audio: no output device {}; keeping the current one", id);
            return;
        }
    }
    if (id == connection.audio_device) {
        return;
    }
    connection.audio_device = id;
    if (connection.capture_audio && connection.capture.is_running()) {
        connection.capture.stop();
        StartCapture(connection);
    }
}

// Sends one viewer the machine's config, its schema, and whether they may
// change it; `error` says why a change it asked for wasn't made.
void SendConfig(Connection& connection, std::uint64_t viewer, bool saved = false, std::string_view error = {}) {
    auto&      hub = *connection.hub;
    const auto snapshot = svc::read_config_snapshot();
    if (error.empty() && !snapshot.has_value()) {
        error = snapshot.error();
    }
    auto header = svc::config_reply(snapshot.has_value() ? &*snapshot : nullptr, connection.access.above(),
                                    hub.may(viewer, svc::may::config_change), hub.may(viewer, svc::may::config_loosen),
                                    saved, error);
    if (!hub.send_config(viewer, {.op = 0, .header = std::move(header), .data = {}})) {
        spdlog::info("config: couldn't send viewer {} the config", viewer);
    }
}

// Whether the service has to have something else running for `after` than for
// `before`: ApplyConfig can't change these.
[[nodiscard]] bool RunsOtherwise(const svc::MachineConfig& before, const svc::MachineConfig& after) {
    const auto parts = [](const svc::MachineConfig& c) {
        return std::tuple(c.shell.enabled, c.shell.enabled && c.scripts.enabled, c.files.enabled, c.files.drop_dir,
                          c.files.max_size, c.metrics.enabled, c.metrics.history_days);
    };
    return parts(before) != parts(after);
}

// Takes what a change to the config makes live at once: the clipboard rules,
// whether sound goes with the stream, its default quality, which displays are
// shared. Most of them are hawk-capture's options, so a stream that's running
// starts over with them; the quality it takes as it runs, unless a viewer
// chose one.
void ApplyConfig(Connection& connection, const svc::MachineConfig& saved) {
    auto&      config = connection.config;
    const bool restart_capture = saved.clipboard.mode != config.clipboard.mode ||
                                 saved.clipboard.images != config.clipboard.images ||
                                 saved.audio.enabled != config.audio.enabled ||
                                 saved.displays.shareable != config.displays.shareable;
    const bool was_auto = CurrentEncoding(connection).preset == svc::QualityPreset::automatic;
    config.clipboard = saved.clipboard;
    config.audio = saved.audio;
    config.stream = saved.stream;
    config.displays = saved.displays;
    // Back on Auto from a fixed preset: it starts over from its start.
    if (!was_auto && CurrentEncoding(connection).preset == svc::QualityPreset::automatic) {
        connection.auto_bitrate = svc::level(svc::QualityPreset::automatic).bitrate_bps;
    }
    connection.hub->set_clipboard(config.clipboard);
    if (connection.files != nullptr) {
        connection.files->set_primary_only(OnlyPrimaryShared(connection));
    }
    connection.capture_audio = connection.relay_audio && config.audio.enabled;
    if (restart_capture && connection.capture.is_running()) {
        connection.capture.stop();
        StartCapture(connection);
    } else {
        ApplyQuality(connection);
    }
}

// A viewer with control chose a preset for the stream. Auto picks up from
// the bitrate the stream has now.
void ChooseQuality(Connection& connection, svc::QualityPreset preset) {
    if (preset == svc::QualityPreset::automatic && CurrentEncoding(connection).preset != preset) {
        connection.auto_bitrate = svc::clamp_auto_bitrate(CurrentEncoding(connection).bitrate_bps);
    }
    connection.quality_choice = preset;
    ApplyQuality(connection);
}

// Writes down what the machine's fleets closed for good, before anything opens
// it again.
void Tighten(svc::MachineConfig& file, const svc::Above& above) {
    const auto changes = svc::onwards(file, above);
    if (changes.empty()) {
        return;
    }
    const auto kept = svc::read_config_snapshot()
                          .and_then([&](const svc::ConfigSnapshot& now) {
                              return svc::edit_config_text(now.text, changes, nullptr);
                          })
                          .and_then([](const std::string& text) { return svc::save_config_text(text); });
    if (!kept.has_value()) {
        spdlog::error("config: couldn't keep what this machine's fleet closed for good: {}", kept.error());
    }
    svc::hold(file, changes);
    for (const auto& change : changes) {
        spdlog::info("config: {} is stricter from now on, as this machine's fleet says; only someone here can set it back",
                     change.first);
    }
}

// Tells the relay what doesn't count yet, for those who can stop it.
void ReportWaiting(Connection& connection) {
    auto waiting = connection.access.waiting();
    if (waiting == connection.waiting) {
        return;
    }
    connection.waiting = std::move(waiting);
    if (auto json = glz::write_json(WaitingMessage{.changes = connection.waiting}); json.has_value()) {
        if (auto sent = connection.client.send_text(*json); !sent.has_value()) {
            spdlog::warn("relay: failed to say what's waiting here: {}", net::to_string(sent.error()));
        }
    }
}

// Goes by the file and the fleets as they are now. That's a new connection if
// something else has to run, which viewers have to be told.
void Settle(Connection& connection) {
    connection.access.go_by(svc::terms(connection.file));
    connection.access.settle();
    ReportWaiting(connection);
    const auto next = svc::within(connection.file, connection.access.above());
    KeepByFleets(next);
    connection.updater.follow(next.update);
    if (RunsOtherwise(connection.config, next)) {
        connection.settled = false;
        return;
    }
    if (connection.shells != nullptr) {
        connection.shells->follow(next.shell);
    }
    if (connection.scripts != nullptr) {
        connection.scripts->follow(next.shell.system);
    }
    ApplyConfig(connection, next);
}

// Makes the change a viewer asked for, if it's still against the file as
// it is and its rules allow it, and answers with the config as it now
// stands (or why not).
void ChangeConfig(Connection& connection, std::uint64_t viewer, std::string_view json) {
    auto&      hub = *connection.hub;
    const auto change = svc::parse_config_change(json);
    if (!change.has_value()) {
        SendConfig(connection, viewer, false, "the change couldn't be read");
        return;
    }
    const auto snapshot = svc::read_config_snapshot();
    if (!snapshot.has_value()) {
        SendConfig(connection, viewer);
        return;
    }
    if (change->version != snapshot->version) {
        SendConfig(connection, viewer, false, "the config changed on the machine since you loaded it; here it is as it is now");
        return;
    }
    const svc::Editor by{.may_loosen = hub.may(viewer, svc::may::config_loosen), .running = connection.config};
    const auto        edited = svc::edit_config_text(snapshot->text, change->changes, &by);
    if (!edited.has_value()) {
        spdlog::info("config: refused viewer {}'s change: {}", viewer, edited.error());
        SendConfig(connection, viewer, false, edited.error());
        return;
    }
    if (const auto saved = svc::save_config_text(*edited); !saved.has_value()) {
        spdlog::error("config: {}", saved.error());
        SendConfig(connection, viewer, false, saved.error());
        return;
    }
    std::string keys;
    for (const auto& [key, value] : change->changes) {
        keys += keys.empty() ? key : ", " + key;
    }
    spdlog::info("config: viewer {} ({}) changed {}", viewer, hub.fingerprint_of(viewer), keys);
    // First, as this connection may be over because of it.
    SendConfig(connection, viewer, true);
    if (const auto written = svc::read_config_snapshot(); written.has_value()) {
        connection.file = written->config;
        Settle(connection);
    }
}

// Carries out a power action a viewer asked for, and for a restart or shut
// down tells the relay before the connection drops.
void RunPowerAction(net::WebSocketClient& client, svc::PowerAction action) {
    if (auto done = svc::perform(action); !done.has_value()) {
        spdlog::error("power: couldn't {}: {}", svc::to_string(action), done.error());
        return;
    }
    if (!svc::goes_down(action)) {
        return;
    }
    const GoingDownMessage message{.restart = action == svc::PowerAction::restart};
    if (auto json = glz::write_json(message); json.has_value()) {
        if (auto sent = client.send_text(*json); !sent.has_value()) {
            spdlog::warn("relay: failed to say the machine is going down: {}", net::to_string(sent.error()));
        }
    }
}

// Presses Ctrl+Alt+Del for a viewer, and tells it whether that worked:
// SendSAS itself says nothing, so mostly whether the policy allows it.
void PressCtrlAltDel(svc::ViewerHub& hub, std::uint64_t viewer) {
    const auto done = svc::send_sas();
    if (!done.has_value()) {
        spdlog::warn("sas: couldn't press Ctrl+Alt+Del: {}", done.error());
    }
    hub.send_sas_result(viewer, done.has_value() ? std::string_view{} : std::string_view(done.error()));
}

// Ends a process for a viewer, if it's of an account they may do that as
// (process_control.hpp), and tells it whether that worked.
void EndProcess(svc::ViewerHub& hub, std::uint64_t viewer, const svc::EndProcessRequest& request) {
    const auto outcome = svc::end_process(request.target, request.permissions);
    hub.send_end_process_result(viewer, request.target, outcome);
}

// The longest nonce echoed back; the dashboard sends a counter.
constexpr std::size_t kMaxPingNonce = 32;

// Echoes a viewer's ping straight back.
void SendPong(net::WebSocketClient& client, std::uint64_t viewer, const std::string& nonce) {
    if (nonce.size() > kMaxPingNonce) {
        return;
    }
    const PongMessage message{.viewer = viewer, .nonce = nonce};
    if (auto json = glz::write_json(message); json.has_value()) {
        if (auto sent = client.send_text(*json); !sent.has_value()) {
            spdlog::debug("relay: failed to answer a ping: {}", net::to_string(sent.error()));
        }
    }
}

// The connection's viewers, once the machine knows its id.
void OpenViewerHub(Connection& connection) {
    if (connection.hub != nullptr || !connection.session.machine_id.has_value()) {
        return;
    }
    auto& client = connection.client;
    connection.hub = std::make_unique<svc::ViewerHub>(
        connection.session.key, *connection.session.machine_id, connection.access, connection.config,
        [&client](const std::string& text) {
            if (text.empty()) {
                return;
            }
            if (auto sent = client.send_text(text); !sent.has_value()) {
                spdlog::warn("relay: failed to answer a viewer: {}", net::to_string(sent.error()));
            }
        });
    connection.sign_ins.connect(*connection.hub);
    if (connection.config.files.enabled) {
        connection.files = std::make_unique<svc::FileTransfers>(connection.config.files, *connection.hub);
        connection.files->set_primary_only(OnlyPrimaryShared(connection));
    }
    // Whatever the config says now: the owner can turn pictures on live.
    connection.images = std::make_unique<svc::ClipboardImages>(*connection.hub);
    if (connection.shells != nullptr) {
        connection.shells->connect(*connection.hub);
    }
    if (connection.scripts != nullptr) {
        svc::ViewerHub& hub = *connection.hub;
        connection.scripts->connect({
            .sender = [&hub](std::uint64_t viewer) { return hub.who(viewer); },
            .send = [&hub](std::uint64_t viewer, const svc::ChannelMessage& message) { hub.send_shell(viewer, message); },
            .tell_relay = [&client](const std::string& text) { return client.send_text(text).has_value(); },
            .machine = connection.session.machine_id.value_or(""),
            .sign = [&key = connection.session.key](const std::string& text) { return SignStatement(key, text); },
        });
    }
    if (connection.recorder != nullptr) {
        connection.metrics = std::make_unique<svc::MetricsChannel>(
            *connection.recorder, *connection.hub,
            [&client](const std::string& text) { return client.send_text(text).has_value(); });
    }
}

void HandleRelayCommand(std::string_view text, Connection& connection) {
    RelayCommand command;
    if (auto error = glz::read<glz::opts{.error_on_unknown_keys = false}>(command, text); error) {
        spdlog::warn("relay: received unparseable message: {}", text);
        return;
    }
    auto& [client, capture, session, access, hub, files, images, sign_ins, shells, scripts, metrics, recorder, file, config, updater, capture_wanted,
           capture_audio, relay_audio, audio_device, quality_choice, auto_bitrate, encoding, encoder_pending,
           display_choice, display_pending, settled, known, waiting, mailbox_closed] =
        connection;

    if (command.type == "challenge") {
        if (auto sent = client.send_text(BuildProofMessage(session, command.nonce)); !sent.has_value()) {
            spdlog::warn("relay: failed to send key proof: {}", net::to_string(sent.error()));
        }
    } else if (command.type == "enrolled") {
        if (CompleteEnrollment(session, access, command)) {
            WriteStatus("enrolled", session.machine_id.value_or(""));
            if (connection.recorder != nullptr) {
                connection.recorder->forget_alerts();  // whoever had it before
            }
            OpenViewerHub(connection);
        } else {
            WriteStatus("rejected", "the fleet didn't match the enrollment code");
        }
    } else if (hub == nullptr && session.setup_key.has_value() && command.type == "fleet_changes") {
        session.list.insert(session.list.end(), command.changes.begin(), command.changes.end());
    } else if (hub == nullptr && session.setup_key.has_value() && command.type == "join") {
        const auto answer = BuildJoinMessage(session, command);
        if (!answer.has_value()) {
            // It won't be right the next time either.
            svc::delete_enroll_code();
            WriteStatus("rejected", answer.error());
            spdlog::error("relay: {}", answer.error());
            client.close();
        } else if (auto sent = client.send_text(*answer); !sent.has_value()) {
            spdlog::warn("relay: failed to answer the relay: {}", net::to_string(sent.error()));
        }
    } else if (command.type == "install_update") {
        // The relay says who may, and hawk-setup checks the release's
        // signature whoever asked.
        updater.install_now();
    } else if (hub == nullptr) {
        // Not enrolled, or the fleet didn't check out: nothing to serve.
        spdlog::debug("relay: ignoring \"{}\" before enrollment", command.type);
    } else if (command.type == "start_capture") {
        // A new stream: Auto starts from its start, whatever came before.
        if (!capture.is_running()) {
            auto_bitrate = svc::level(svc::QualityPreset::automatic).bitrate_bps;
        }
        capture_wanted = true;
        // A relay too old to pass sound on doesn't ask for it.
        relay_audio = command.audio;
        capture_audio = relay_audio && config.audio.enabled;
        StartCapture(connection);
    } else if (command.type == "stop_capture") {
        capture_wanted = false;
        audio_device.clear();
        quality_choice.reset();
        display_choice.clear();
        display_pending = false;
        auto_bitrate = svc::level(svc::QualityPreset::automatic).bitrate_bps;
        encoding = {};
        capture.stop();
    } else if (command.type == "viewer_join") {
        hub->join(command.viewer, {.statement = command.statement, .signature = command.signature});
    } else if (command.type == "viewer_left") {
        // It may have keys or buttons held down: let go of them.
        for (const auto& release : hub->leave(command.viewer)) {
            ForwardInput(capture, release);
        }
        if (files != nullptr) {
            files->drop_viewer(command.viewer);
        }
        if (images != nullptr) {
            images->drop_viewer(command.viewer);
        }
        if (shells != nullptr) {
            shells->drop_viewer(command.viewer);
        }
        if (scripts != nullptr) {
            scripts->drop_viewer(command.viewer);
        }
        if (metrics != nullptr) {
            metrics->drop_viewer(command.viewer);
        }
    } else if (command.type == "input") {
        if (const auto packet = hub->input(command.viewer, command.sealed); packet.has_value()) {
            ForwardInput(capture, *packet);
        }
    } else if (command.type == "clipboard") {
        if (const auto request = hub->clipboard(command.viewer, command.sealed); request.has_value()) {
            const auto kind = request->op == svc::ClipboardRequest::Op::set ? ipc::ClipboardKind::set
                                                                             : ipc::ClipboardKind::get;
            if (!capture.is_running() || !capture.send_clipboard(kind, request->text)) {
                spdlog::info("relay: the clipboard request from viewer {} couldn't reach hawk-capture",
                             command.viewer);
            }
        }
    } else if (command.type == "clipboard_image") {
        if (auto message = hub->clipboard_image(command.viewer, command.sealed); message.has_value() && images != nullptr) {
            images->handle(command.viewer, std::move(*message));
        }
    } else if (command.type == "clipboard_image_put") {
        std::string refusal;
        if (const auto message = hub->clipboard_image_put(command.viewer, command.sealed, refusal);
            message.has_value() && images != nullptr) {
            if (!refusal.empty()) {
                images->refuse(command.viewer, *message, refusal);
            } else if (const auto pasted = images->receive(command.viewer, *message); pasted.has_value()) {
                const bool set = capture.is_running() && capture.send_clipboard(ipc::ClipboardKind::set_image, pasted->png);
                images->finished(command.viewer, pasted->id, set ? "" : "the machine's clipboard isn't reachable right now");
            }
        }
    } else if (command.type == "file") {
        if (auto message = hub->file(command.viewer, command.sealed); message.has_value() && files != nullptr) {
            if (message->op == svc::sign_in_op::sign_in) {
                sign_ins.handle(command.viewer, svc::SignIns::Channel::file, std::move(*message));
            } else {
                files->handle(command.viewer, std::move(*message));
            }
        }
    } else if (command.type == "shell") {
        if (auto message = hub->shell(command.viewer, command.sealed); message.has_value()) {
            if (svc::script_op::is_request(message->op)) {
                if (scripts != nullptr) {
                    scripts->handle(command.viewer, std::move(*message));
                }
            } else if (message->op == svc::sign_in_op::sign_in) {
                sign_ins.handle(command.viewer, svc::SignIns::Channel::shell, std::move(*message));
            } else if (shells != nullptr) {
                shells->handle(command.viewer, std::move(*message));
            }
        }
    } else if (command.type == "metrics") {
        if (auto message = hub->metrics(command.viewer, command.sealed); message.has_value() && metrics != nullptr) {
            metrics->handle(command.viewer, std::move(*message));
        }
    } else if (command.type == "power") {
        if (const auto action = hub->power(command.viewer, command.sealed); action.has_value()) {
            RunPowerAction(client, *action);
        }
    } else if (command.type == "audio_devices") {
        if (hub->audio_devices(command.viewer, command.sealed)) {
            SendAudioDevices(*hub, command.viewer, connection);
        }
    } else if (command.type == "audio_select") {
        if (const auto id = hub->audio_select(command.viewer, command.sealed); id.has_value()) {
            SelectAudioDevice(connection, *id);
            SendAudioDevices(*hub, command.viewer, connection);
        }
    } else if (command.type == "config_get") {
        if (hub->config_get(command.viewer, command.sealed)) {
            SendConfig(connection, command.viewer);
        }
    } else if (command.type == "config_set") {
        if (const auto json = hub->config_set(command.viewer, command.sealed); json.has_value()) {
            ChangeConfig(connection, command.viewer, *json);
        }
    } else if (command.type == "quality") {
        if (const auto preset = hub->quality(command.viewer, command.sealed); preset.has_value()) {
            ChooseQuality(connection, *preset);
        }
    } else if (command.type == "display") {
        if (auto id = hub->display(command.viewer, command.sealed); id.has_value()) {
            display_choice = std::move(*id);
            ApplyDisplay(connection);
        }
    } else if (command.type == "sas") {
        if (hub->sas(command.viewer, command.sealed)) {
            PressCtrlAltDel(*hub, command.viewer);
        }
    } else if (command.type == "end_process") {
        if (const auto request = hub->end_process(command.viewer, command.sealed); request.has_value()) {
            EndProcess(*hub, command.viewer, *request);
        }
    } else if (command.type == "bitrate") {
        // Only ever from the relay, whose controller runs Auto: anything
        // else ignores it, and Auto keeps it in range (quality.hpp).
        // A late one, after the stream stopped, would set where the next
        // stream starts: only a running stream takes it.
        if (command.bitrate != 0 && capture_wanted && capture.is_running() &&
            CurrentEncoding(connection).preset == svc::QualityPreset::automatic) {
            auto_bitrate = svc::clamp_auto_bitrate(command.bitrate);
            ApplyQuality(connection);
        }
    } else if (command.type == "ping") {
        SendPong(client, command.viewer, command.nonce);
    } else if (command.type == "fleet_changes") {
        hub->take_changes(command.changes, command.more, [&file](const svc::Above& above) {
            Tighten(file, above);
            return svc::terms(file);
        });
        // The first thing a relay says once it knows this PC.
        if (command.more) {
            return;
        }
        if (session.setup_key.has_value()) {
            svc::delete_enroll_code();
            session.setup_key.reset();
            WriteStatus("connected", session.machine_id.value_or(""));
            spdlog::info("relay: this PC is in the setup file's fleet already");
        }
        known = true;
        Settle(connection);
        if (!settled) {
            return;
        }
        if (metrics != nullptr) {
            metrics->relay_ready();
        }
        if (scripts != nullptr) {
            scripts->relay_ready();
        } else if (!std::exchange(mailbox_closed, true)) {
            const std::string statement = svc::mailbox_statement(
                session.machine_id.value_or(""), {}, {},
                std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::system_clock::now().time_since_epoch())
                    .count());
            const auto        json = glz::write_json(
                MailboxMessage{.statement = statement, .signature = SignStatement(session.key, statement)});
            if (!json.has_value() || !client.send_text(*json).has_value()) {
                spdlog::warn("relay: couldn't say that this PC takes no scripts");
            }
        }
    } else if (command.type == "script_result_kept") {
        if (scripts != nullptr) {
            scripts->copied(command.run);
        }
    } else if (command.type == "waiting_script") {
        if (scripts != nullptr) {
            scripts->left({.run = command.run,
                           .order = {.statement = command.statement, .signature = command.signature},
                           .sealed = command.sealed});
        }
    } else if (command.type == "waiting_script_withdrawn") {
        if (scripts != nullptr) {
            scripts->withdrawn(command.run, command.by);
        }
    } else {
        spdlog::info("relay: ignoring unknown command \"{}\"", command.type);
    }
}

// Handles one received message. Returns the close code once the relay has
// closed the connection, nullopt while it stays open.
[[nodiscard]] std::optional<std::uint16_t> HandleRelayMessage(const net::WebSocketMessage& message,
                                                              Connection& connection) {
    return std::visit(
        [&]<typename T>(const T& payload) -> std::optional<std::uint16_t> {
            if constexpr (std::is_same_v<T, std::string>) {
                HandleRelayCommand(payload, connection);
                return std::nullopt;
            } else if constexpr (std::is_same_v<T, std::vector<std::byte>>) {
                spdlog::info("relay: received binary message ({} bytes)", payload.size());
                return std::nullopt;
            } else {
                spdlog::info("relay: server closed the connection (code={}, reason=\"{}\")", payload.code,
                             payload.reason);
                return payload.code;
            }
        },
        message);
}

// How often CaptureSupervisor looks at hawk-capture, and how long it waits
// before relaunching one that keeps failing.
constexpr std::chrono::seconds kCaptureCheckInterval{1};
constexpr std::chrono::seconds kCaptureRetryMax{30};

// Keeps hawk-capture running for as long as a viewer wants the stream, and
// notices shares that run out while there's none, and what has waited for long
// enough or was accepted here.
// Signing in, signing out or switching user moves the console to another
// session or ends the one hawk-capture ran in; this relaunches it there, so
// the view goes from the sign-in screen into the session that opens without
// the viewer doing anything. A helper that keeps failing is retried less
// and less often. Everything it touches is the relay thread's, so it holds
// `lock` while it works, which the relay thread holds around each command.
void CaptureSupervisor(const std::stop_token& stop_token, std::mutex& lock, Connection& connection) {
    auto retry_delay = kCaptureCheckInterval;
    auto next_attempt = std::chrono::steady_clock::now();
    auto started_at = std::chrono::steady_clock::now();
    while (!stop_token.stop_requested()) {
        std::this_thread::sleep_for(std::chrono::milliseconds(250));
        const auto now = std::chrono::steady_clock::now();
        const std::scoped_lock guard(lock);
        if (connection.known && connection.settled && connection.access.settle()) {
            Settle(connection);
            if (!connection.settled) {
                connection.client.close();  // RelayLoop is waiting for a message
            }
        }
        if (connection.hub != nullptr) {
            connection.hub->check_access();
        }
        if (!connection.capture_wanted || connection.hub == nullptr) {
            retry_delay = kCaptureCheckInterval;
            continue;
        }
        const DWORD console = WTSGetActiveConsoleSessionId();
        auto&       capture = connection.capture;
        if (capture.is_running() && capture.session() == console) {
            if (now - started_at > kCaptureRetryMax) {
                retry_delay = kCaptureCheckInterval;  // it ran fine; a later failure starts the backoff over
            }
            if (connection.encoder_pending) {
                ApplyQuality(connection);  // hawk-capture's input pipe wasn't open the last time
            }
            if (connection.display_pending) {
                ApplyDisplay(connection);
            }
            continue;
        }
        if (now < next_attempt) {
            continue;
        }
        if (capture.is_running()) {
            spdlog::info("capture: the console moved to session {}, following it", console);
        } else {
            spdlog::info("capture: hawk-capture isn't running, starting it again");
        }
        capture.stop();
        StartCapture(connection);
        started_at = now;
        next_attempt = now + retry_delay;
        retry_delay = std::min(retry_delay * 2, kCaptureRetryMax);
    }
}

// Sleeps for `duration`, waking early if the service is stopping.
void SleepUnlessStopped(const std::stop_token& stop_token, std::chrono::seconds duration) {
    const auto deadline = std::chrono::steady_clock::now() + duration;
    while (!stop_token.stop_requested() && std::chrono::steady_clock::now() < deadline) {
        std::this_thread::sleep_for(std::chrono::milliseconds(250));
    }
}

// While the PC goes to sleep: a connection made now would be dead when it
// wakes. A minute at most, should Windows never say it's awake.
void WaitWhileSuspended(const std::stop_token& stop_token, const std::atomic<bool>& suspended) {
    for (int waited = 0; waited < 240 && suspended.load() && !stop_token.stop_requested(); ++waited) {
        std::this_thread::sleep_for(std::chrono::milliseconds(250));
    }
}

void SendUpdateStatus(net::WebSocketClient& client, const std::optional<std::string>& available) {
    if (auto json = glz::write_json(UpdateStatusMessage{.available = available}); json.has_value()) {
        static_cast<void>(client.send_text(*json));
    }
}

void RelayLoop(const std::stop_token& stop_token, std::atomic<net::WebSocketClient*>& active_client,
               const std::atomic<bool>& suspended, svc::MachineConfig& file, svc::Updater& updater) {
    net::WebSocketClient client;
    // Declared after `client` so it's destroyed (stopped) first: its reader
    // thread sends through `client`.
    svc::CaptureHost capture;
    // Before what asks it.
    svc::Access access(R"(C:\ProgramData\HawkAgent)");
    // What it goes by: the file, with what its fleets say.
    svc::MachineConfig config = file;
    // These outlive a connection, so the history has no hole where the relay
    // was unreachable, and a shell goes on for its viewer to come back to.
    std::unique_ptr<svc::MetricsRecorder> recorder;
    std::unique_ptr<svc::ShellSessions>   shells;
    std::unique_ptr<svc::Scripts>         scripts;
    bool                                  built = false;
    const auto                            build = [&] {
        access.go_by(svc::terms(file));
        Tighten(file, access.above());
        access.go_by(svc::terms(file));
        auto       next = svc::within(file, access.above());
        KeepByFleets(next);
        const bool same = built && next.metrics.enabled == config.metrics.enabled &&
                          next.metrics.history_days == config.metrics.history_days;
        built = true;
        config = std::move(next);
        updater.follow(config.update);
        if (!same) {
            recorder.reset();  // it lets go of the history first
            if (config.metrics.enabled) {
                recorder = std::make_unique<svc::MetricsRecorder>(config.metrics);
            }
        }
        if (!config.shell.enabled || !config.scripts.enabled) {
            scripts.reset();
        } else if (scripts == nullptr) {
            scripts = std::make_unique<svc::Scripts>(svc::ScriptsOptions{.folder = R"(C:\ProgramData\HawkAgent\scripts)",
                                                                         .system = config.shell.system},
                                                     access);
        } else {
            scripts->follow(config.shell.system);
        }
        if (!config.shell.enabled) {
            shells.reset();
        } else if (shells == nullptr) {
            shells = std::make_unique<svc::ShellSessions>(config.shell, access);
        } else {
            shells->follow(config.shell);
        }
    };

    svc::SignIns sign_ins;

    const std::string relay_url = file.relay.url;
    if (relay_url.empty()) {
        WriteStatus("misconfigured", "no relay address");
        spdlog::error("relay: no relay to connect to; set [[relay]] url in the config, or run hawk-setup again");
        return;
    }

    bool warned_not_enrolled = false;
    bool warned_unpinned = false;
    // The relay doesn't have the machine this PC was, and there's an enrolment
    // key to add it with.
    bool gone = false;
    while (!stop_token.stop_requested()) {
        auto session = PrepareSession(access, std::exchange(gone, false));
        if (!session.has_value()) {
            if (session.error() == SessionProblem::not_enrolled && !warned_not_enrolled) {
                WriteStatus("not_enrolled");
                spdlog::warn("relay: this machine isn't enrolled. Create an enrollment code in the dashboard "
                             "(Machines > Add machine) and run hawk-setup again with it");
                warned_not_enrolled = true;
            }
            SleepUnlessStopped(stop_token, kRejectedRetryDelay);
            continue;
        }
        warned_not_enrolled = false;
        if (session->machine_id.has_value()) {
            if (const auto opened = access.open(*session->machine_id, PublicKeyText(session->key)); !opened.has_value()) {
                spdlog::error("relay: nobody is let in, as what's kept of this machine's fleet can't be used ({}); "
                              "enroll it again",
                              opened.error());
            }
        }
        build();

        net::WebSocketClient::ConnectOptions options;
        options.pinned_keys = svc::load_relay_pins();
        if (options.pinned_keys.empty() && !warned_unpinned) {
            spdlog::warn("relay: no relay key pinned; only the certificate chain is checked. Run hawk-setup "
                         "again with the relay's pin (shown with the enrollment code) to pin it");
            warned_unpinned = true;
        }

        WaitWhileSuspended(stop_token, suspended);
        WriteStatus("connecting", relay_url);
        if (auto connected = client.connect(relay_url, options); !connected.has_value()) {
            DiscardFailedEnrollment(session);  // a fresh key is made next attempt
            if (connected.error().code == net::WebSocketError::Code::pin_mismatch) {
                // Either the relay's key changed or someone is in the middle:
                // either way, nothing is sent until a pinned key shows up.
                WriteStatus("pin_mismatch", connected.error().message);
                spdlog::error("relay: refusing {}: {}. If the relay's TLS key really changed, run hawk-setup "
                              "again with the new pin",
                              relay_url, connected.error().message);
                SleepUnlessStopped(stop_token, kRejectedRetryDelay);
            } else {
                WriteStatus("unreachable", net::to_string(connected.error()));
                spdlog::error("relay: connect failed: {}", net::to_string(connected.error()));
                SleepUnlessStopped(stop_token, kReconnectDelay);
            }
            continue;
        }

        spdlog::info("relay: connected to {}", relay_url);
        active_client.store(&client);
        // For the owner to compare with the dashboard when verifying the
        // machine from a browser that didn't make its enrollment code.
        if (auto public_key = session->key.public_key(); public_key.has_value()) {
            spdlog::info("relay: machine key fingerprint {}", svc::fingerprint(*public_key));
        }

        if (auto sent = client.send_text(BuildHelloMessage(*session, access, scripts != nullptr)); !sent.has_value()) {
            spdlog::warn("relay: failed to send hello message: {}", net::to_string(sent.error()));
        }

        std::unique_ptr<svc::ViewerHub>     hub;
        std::unique_ptr<svc::FileTransfers> files;
        std::unique_ptr<svc::ClipboardImages> images;
        std::unique_ptr<svc::MetricsChannel> metrics;
        Connection                          connection{.client = client,
                                                       .capture = capture,
                                                       .session = *session,
                                                       .access = access,
                                                       .hub = hub,
                                                       .files = files,
                                                       .images = images,
                                                       .sign_ins = sign_ins,
                                                       .shells = shells.get(),
                                                       .scripts = scripts.get(),
                                                       .metrics = metrics,
                                                       .recorder = recorder.get(),
                                                       .file = file,
                                                       .config = config,
                                                       .updater = updater};
        OpenViewerHub(connection);
        // With a setup file for a fleet it's in, once the relay said so.
        if (session->machine_id.has_value() && !session->setup_key.has_value()) {
            WriteStatus("connected", *session->machine_id);
        }
        if (auto available = updater.available(); available.has_value()) {
            SendUpdateStatus(client, available);
        }

        std::mutex   capture_lock;
        std::jthread supervisor([&capture_lock, &connection](const std::stop_token& token) {
            CaptureSupervisor(token, capture_lock, connection);
        });

        std::optional<std::uint16_t> close_code;
        while (!stop_token.stop_requested()) {
            auto message = client.receive();
            if (!message.has_value()) {
                spdlog::warn("relay: receive failed: {}", net::to_string(message.error()));
                break;
            }
            const std::scoped_lock guard(capture_lock);
            close_code = HandleRelayMessage(*message, connection);
            if (close_code.has_value() || !connection.settled) {
                break;
            }
        }
        supervisor.request_stop();
        supervisor.join();

        // Capture only runs on behalf of a viewer reached through this
        // connection; stop it before the socket it forwards to goes away,
        // and before the viewers it seals frames for.
        capture.stop();
        sign_ins.disconnect();
        files.reset();  // these answer through the hub
        images.reset();
        if (shells != nullptr) {
            shells->disconnect();
        }
        if (scripts != nullptr) {
            scripts->disconnect();
        }
        metrics.reset();
        hub.reset();
        active_client.store(nullptr);
        client.close();

        const bool with_key = session->setup_key.has_value();
        if (with_key && session->enrolling() && !session->joined_as.empty() &&
            (!close_code.has_value() || close_code == kServerErrorCode)) {
            // It may have been added, and the answer lost. The next try starts
            // with asking whether it was.
            static_cast<void>(BecomeMachine(*session, access, session->joined_as, session->list.front()));
        }
        gone = with_key && !session->enrolling() && close_code == kPolicyViolationCode;
        // An enrollment that didn't go through leaves no key behind.
        const bool enrollment_failed = DiscardFailedEnrollment(session);

        if (gone) {
            spdlog::info("relay: this PC was taken out of its fleet; adding it again");
        } else if (close_code == kPolicyViolationCode && enrollment_failed) {
            // A wrong or expired code never becomes right; stop retrying it.
            svc::delete_enroll_code();
            const auto why = with_key ? "the setup file is over, was stopped or has added as many machines as it's for, "
                                        "or the relay takes no more"
                                      : "the enrollment code was wrong, expired or already used";
            WriteStatus("rejected", why);
            spdlog::error("relay: refused: {}. Make a new one in the dashboard and run hawk-setup again with it", why);
            SleepUnlessStopped(stop_token, kRejectedRetryDelay);
        } else if (close_code == kPolicyViolationCode) {
            WriteStatus("refused", "removed, owner disabled, or the key proof failed");
            spdlog::warn("relay: the relay refused this machine (removed, owner disabled, or the key proof "
                         "failed); retrying in {}s",
                         kRejectedRetryDelay.count());
            SleepUnlessStopped(stop_token, kRejectedRetryDelay);
        } else if (!connection.settled) {
            spdlog::info("relay: what this machine allows changed; connecting again");
        } else if (!close_code.has_value() || enrollment_failed) {
            SleepUnlessStopped(stop_token, kReconnectDelay);
        }
    }

    spdlog::info("relay: loop stopped");
}

DWORD WINAPI ServiceCtrlHandlerEx(DWORD ctrl, DWORD event_type,
                                   [[maybe_unused]] LPVOID event_data, LPVOID context) {
    auto* service = static_cast<ServiceContext*>(context);

    if (ctrl == SERVICE_CONTROL_STOP || ctrl == SERVICE_CONTROL_SHUTDOWN) {
        service->status.dwCurrentState = SERVICE_STOP_PENDING;
        SetServiceStatus(service->status_handle, &service->status);

        service->stop_source.request_stop();
        if (net::WebSocketClient* client = service->active_client.load(); client != nullptr) {
            client->close();
        }
        SetEvent(service->stop_event);
    } else if (ctrl == SERVICE_CONTROL_POWEREVENT && event_type == PBT_APMSUSPEND) {
        // Asleep, the PC can't say it's gone, and awake again, its old
        // connection is dead without either end knowing. End it now: the
        // dashboards show the PC as offline, and it connects anew.
        spdlog::info("service: the PC is going to sleep");
        service->suspended.store(true);
        if (net::WebSocketClient* client = service->active_client.load(); client != nullptr) {
            client->close();
        }
    } else if (ctrl == SERVICE_CONTROL_POWEREVENT &&
               (event_type == PBT_APMRESUMEAUTOMATIC || event_type == PBT_APMRESUMESUSPEND)) {
        spdlog::info("service: the PC is awake");
        service->suspended.store(false);
    }
    return NO_ERROR;
}

[[nodiscard]] std::string_view to_string(svc::ClipboardMode mode) {
    switch (mode) {
        case svc::ClipboardMode::off:
            return "off";
        case svc::ClipboardMode::pull:
            return "pull";
        case svc::ClipboardMode::sync:
            return "sync";
    }
    return "unknown";
}

void WINAPI ServiceMain([[maybe_unused]] DWORD argc, [[maybe_unused]] LPWSTR* argv) {
    InitLogging();
    spdlog::info("service: hawk-agent {} starting", internal::version::full_version);
    svc::MachineConfig config = svc::load_machine_config();
    spdlog::info("config: as the file has it, before what the machine's fleet says:");
    spdlog::info("config: clipboard {}{}", to_string(config.clipboard.mode),
                 config.clipboard.images ? ", pictures too" : ", text only");
    spdlog::info("config: file transfer {}", config.files.enabled ? "on" : "off");
    spdlog::info("config: shell {}{}", config.shell.enabled ? std::format("on (\"{}\")", config.shell.command) : "off",
                 config.shell.enabled && config.shell.system ? ", as SYSTEM too" : "");
    spdlog::info("config: sound {}", config.audio.enabled ? "on" : "off");
    spdlog::info("config: stream quality {}", svc::to_string(config.stream.quality));
    spdlog::info("config: {} shared", config.displays.shareable == svc::ShareableDisplays::all ? "every display"
                                                                                                : "only the primary display");

    ServiceContext service;
    service.status.dwServiceType = SERVICE_WIN32_OWN_PROCESS;
    service.status.dwControlsAccepted = SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN | SERVICE_ACCEPT_POWEREVENT;
    service.status.dwCurrentState = SERVICE_START_PENDING;

    // kServiceName's view is constructed directly from a string literal, whose
    // storage is guaranteed null-terminated, so .data() is safe here even
    // though std::string_view doesn't promise that in general.
    // NOLINTNEXTLINE(bugprone-suspicious-stringview-data-usage)
    service.status_handle = RegisterServiceCtrlHandlerExW(kServiceName.data(), ServiceCtrlHandlerEx, &service);
    SetServiceStatus(service.status_handle, &service.status);

    service.stop_event = CreateEventW(nullptr, TRUE, FALSE, nullptr);

    service.status.dwCurrentState = SERVICE_RUNNING;
    SetServiceStatus(service.status_handle, &service.status);

    // Tells the owner's dashboards about an update waiting for them, through
    // whichever connection is up.
    svc::Updater updater(config.update, [&service](const std::optional<std::string>& available) {
        if (net::WebSocketClient* client = service.active_client.load(); client != nullptr) {
            SendUpdateStatus(*client, available);
        }
    });

    std::jthread relay_thread([&service, &config, &updater] {
        RelayLoop(service.stop_source.get_token(), service.active_client, service.suspended, config, updater);
    });

    WaitForSingleObject(service.stop_event, INFINITE);
    relay_thread.join();

    spdlog::info("service: stopped");
    spdlog::shutdown();

    service.status.dwCurrentState = SERVICE_STOPPED;
    SetServiceStatus(service.status_handle, &service.status);
}

// Forgets this machine: deletes its key (from the TPM or the software key
// store) and everything it pinned, so a reinstall starts over. For
// hawk-setup's uninstall, run as an administrator with the service stopped.
// Returns the process exit code.
int RemoveIdentity() {
    int result = 0;
    if (auto identity = svc::load_machine_identity(); identity.has_value()) {
        if (auto destroyed = svc::MachineKey::destroy(identity->key_name); !destroyed.has_value()) {
            std::fprintf(stderr, "couldn't delete the machine key: %s\n", destroyed.error().c_str());
            result = 1;
        }
    }
    static constexpr std::array kFiles{L"machine.txt",    L"fleet.jsonl",    L"access.json", L"accepted", L"enroll-code.txt",
                                       L"relay-pins.txt", L"credential.bin", L"status.json",
                                       L"by-fleet.json", L"alerts.json"};
    const std::filesystem::path data = R"(C:\ProgramData\HawkAgent)";
    for (const auto* file : kFiles) {
        std::error_code ignored;
        std::filesystem::remove(data / file, ignored);
    }
    std::error_code ignored;
    std::filesystem::remove_all(data / "scripts", ignored);
    return result;
}

}  // namespace

int wmain(int argc, wchar_t** argv) {
    const std::span<wchar_t*> args(argv, static_cast<std::size_t>(argc));
    if (args.size() > 1) {
        const std::wstring_view command = args[1];
        if (command == L"--version") {
            std::printf("hawk-agent %s (protocol %u)\n", std::string(internal::version::full_version).c_str(),
                        kProtocolVersion);
            return 0;
        }
        if (command == L"--remove-identity") {
            return RemoveIdentity();
        }
        std::fprintf(stderr,
                     "hawk-agent runs as a Windows service; install it with hawk-setup.\n"
                     "  --version            print the version\n"
                     "  --remove-identity    delete this machine's key and enrollment\n");
        return 2;
    }

    // SERVICE_TABLE_ENTRYW::lpServiceName is LPWSTR (non-const) even though
    // the SCM only ever reads it; a mutable local avoids a const_cast.
    std::array<wchar_t, kServiceName.size() + 1> service_name{};
    std::ranges::copy(kServiceName, service_name.begin());

    std::array<SERVICE_TABLE_ENTRYW, 2> table{
        SERVICE_TABLE_ENTRYW{.lpServiceName = service_name.data(), .lpServiceProc = ServiceMain},
        SERVICE_TABLE_ENTRYW{.lpServiceName = nullptr, .lpServiceProc = nullptr},
    };
    StartServiceCtrlDispatcherW(table.data());
    return 0;
}
