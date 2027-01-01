#pragma once

#include "common/clipboard_pipe.hpp"
#include "fleet.hpp"
#include "quality.hpp"

#include <cstdint>
#include <expected>
#include <filesystem>
#include <map>
#include <optional>
#include <set>
#include <span>
#include <string>
#include <string_view>
#include <variant>
#include <vector>

// The machine's own settings, from C:\ProgramData\HawkAgent\config.toml.
// Read at startup. Those who may can change most of them from the dashboard
// too (config_sync.hpp), sealed end to end, or for the whole fleet it's in,
// whose signed list says so (fleet.hpp). What the fleet says counts more than
// the file.
//
// From afar they can always be made stricter. What lets people do more is for
// the machine to allow: [[remote]] loosen, which only someone here can turn
// on. [[locked]] keeps a setting to the machine altogether. Every rule here is
// agent/linux/src/config.rs's too: change them together.
namespace hawk::service {

// What viewers may do with the machine's clipboard.
enum class ClipboardMode : std::uint8_t {
    off,   // nothing, in either direction
    pull,  // paste into the machine; read it only when a viewer asks
    sync,  // pull, plus every copy on the machine is pushed to viewers
};

struct ClipboardConfig {
    ClipboardMode mode = ClipboardMode::pull;
    // Most UTF-8 bytes of text taken or sent at once; capped at
    // ipc::max_clipboard_size.
    std::uint32_t max_size = ipc::max_clipboard_size;
    // Pictures too, as PNG, the same ways text goes; each at most
    // ipc::max_clipboard_image_size.
    bool images = true;
};

// The most a single file may be, either way, unless the config says less.
inline constexpr std::uint64_t default_max_file_size = 1024ULL * 1024 * 1024;  // 1 GiB
// What the config may raise it to.
inline constexpr std::uint64_t max_file_size_limit = 64ULL * 1024 * 1024 * 1024;

struct FilesConfig {
    // Off unless the machine's owner turns it on.
    bool enabled = false;
    // Where uploads land and downloads come from. Empty means the logged-on
    // user's Downloads\Hawk; otherwise a path, in which that user's
    // environment variables (%USERPROFILE%) are expanded.
    std::string drop_dir;
    std::uint64_t max_size = default_max_file_size;
};

inline constexpr std::uint32_t max_shell_keep_minutes = 7 * 24 * 60;

struct ShellConfig {
    // Off unless the machine's owner turns it on.
    bool enabled = false;
    // What a shell runs, as the logged-on user, when the viewer doesn't
    // choose one of the installed shells.
    std::string command = "powershell.exe -NoLogo";
    // Whether those who may can open one as SYSTEM, too.
    bool system = false;
    // How long a shell goes on once its viewer is gone, for them to come
    // back to. 0 ends it as they leave.
    std::uint32_t keep_minutes = 8 * 60;
};

struct ScriptsConfig {
    // Scripts sent from the dashboard, for whoever may open a shell here:
    // nobody, while shell.enabled is off.
    bool enabled = true;
};

struct RelayConfig {
    // Where the relay is. The installer writes it; the default is a relay
    // on this same PC, for development.
    std::string url = "wss://127.0.0.1:8080/v1/ws";
};

// What the updater (hawk-setup.exe beside the service) may do on its own.
enum class UpdatePolicy : std::uint8_t {
    off,        // never look
    notify,     // look, and tell the owner in the dashboard; install when they say
    automatic,  // look, and install
};

struct UpdateConfig {
    UpdatePolicy  policy = UpdatePolicy::notify;
    std::uint32_t check_hours = 24;
    // Read by hawk-setup, not the service: where releases are announced,
    // the key they're signed with, and stable or beta. Empty means what
    // the build was made with.
    std::string manifest_url;
    std::string public_key;
    std::string channel;
};

// [[metrics]]: the machine samples its own health (CPU, memory, disks,
// network, GPU) and keeps the history here, never on the relay; viewers who
// may see it read it over the end-to-end encrypted channel. On by default: nothing leaves the machine unless asked for.
inline constexpr std::uint32_t default_metrics_history_days = 7;
inline constexpr std::uint32_t max_metrics_history_days = 90;

struct MetricsConfig {
    bool          enabled = true;
    std::uint32_t history_days = default_metrics_history_days;
};

// [[audio]]: what the machine plays goes to its viewers with the picture,
// for anyone who may watch. On by default; off keeps the room's sound in it.
struct AudioConfig {
    bool enabled = true;
};

// [[stream]]: how the picture is encoded, until a viewer with control picks
// another preset for the stream (quality.hpp).
struct StreamConfig {
    QualityPreset quality = QualityPreset::automatic;
};

// [[displays]]: which screens viewers can see and choose from. The others
// aren't captured or listed, for anyone, the owner included.
enum class ShareableDisplays : std::uint8_t { all, primary };

struct DisplaysConfig {
    ShareableDisplays shareable = ShareableDisplays::all;
};

// When something new from afar counts: at once; once it's been here for a
// while, for whoever could stop it; or once someone at the machine says so.
enum class Takes : std::uint8_t { now, later, here };

inline constexpr std::uint32_t max_wait_hours = 30 * 24;

// [[remote]]: whether what lets people do more can be turned on from afar, and
// when people who are given something new here have it.
struct RemoteConfig {
    Takes         loosen = Takes::here;
    Takes         access = Takes::now;
    std::uint32_t wait_hours = 24;
};

struct MachineConfig {
    StreamConfig    stream;
    DisplaysConfig  displays;
    AudioConfig     audio;
    ClipboardConfig clipboard;
    FilesConfig     files;
    ShellConfig     shell;
    ScriptsConfig      scripts;
    RelayConfig     relay;
    UpdateConfig    update;
    MetricsConfig   metrics;
    RemoteConfig    remote;
    // [[locked]] keys: the settings the dashboard may only read. nullopt
    // means those that are the machine's own anyway (Afar::none).
    std::optional<std::vector<std::string>> locked;
    // Something is wrong with the file, so nothing in it can be loosened. What
    // its fleet makes stricter still holds.
    bool mistaken = false;
    // The settings its fleet decides, each with the name of the one that says
    // it (within).
    std::map<std::string, std::string, std::less<>> fleets;
};

// The config, with defaults for what it leaves out (or for a missing file).
// A file that doesn't parse, or says something that makes no sense, is
// logged and turns the clipboard off: a typo should never open up more
// than the defaults would.
//
//   [[stream]]
//   quality = "auto"     # auto | low | balanced | high | max
//
//   [[displays]]
//   shareable = "all"    # all | primary
//
//   [[audio]]
//   enabled = true
//
//   [[clipboard]]
//   mode = "pull"        # off | pull | sync
//   max_size = 262144    # bytes, at most 262144
//   images = true        # pictures too, as PNG
//
//   [[files]]
//   enabled = false
//   drop_dir = ""        # empty: %USERPROFILE%\Downloads\Hawk
//   max_size = 1073741824
//
//   [[shell]]
//   enabled = false
//   command = "powershell.exe -NoLogo"
//   system = false       # shells as SYSTEM too, for those who may
//   keep_minutes = 480   # how long one goes on without its viewer; 0: not
//
//   [[scripts]]
//   enabled = true       # scripts, where shells are enabled
//
//   [[relay]]
//   url = "wss://relay.example.com/v1/ws"
//
//   [[update]]
//   policy = "notify"    # off | notify | auto
//   check_hours = 24
//   channel = "stable"   # stable | beta
//   manifest_url = ""    # empty: the release feed this build came from
//   public_key = ""      # empty: the key this build trusts
//
//   [[remote]]
//   loosen = "machine"   # auto | wait | machine: whether what lets people do
//                        # more can be turned on from the dashboard and the
//                        # fleet too; wait: only by the fleet, and later
//   access = "auto"      # auto | wait | accept: when people who are given
//                        # something new here have it
//   wait_hours = 24      # how long those wait
//
//   [[locked]]
//   keys = ["shell.enabled", "relay.url"]   # replaces the default list
//
// A relay url that doesn't parse leaves the service unconnected rather
// than guessing; an [[update]] table that doesn't parse falls back to
// notify, which never installs anything by itself.
[[nodiscard]] MachineConfig load_machine_config();

// Where it is.
[[nodiscard]] const std::filesystem::path& machine_config_path();

// The same rules, strictly: the first thing wrong with `text`, rather than
// the defaults for that part. For checking a change before it's written.
[[nodiscard]] std::expected<MachineConfig, std::string> parse_machine_config(std::string_view text);

// --- Schema ------------------------------------------------------------------
//
// Every setting the dashboard shows, described so it can render a form
// without knowing any of them: a new setting is its struct member, its
// table's parser above, and one entry in settings().

enum class SettingType : std::uint8_t { boolean, integer, choice, text };

// When a change takes effect: at once, or when the service next starts.
enum class SettingApply : std::uint8_t { live, restart };

// A setting's value, as the dashboard sends and sees it.
using SettingValue = std::variant<bool, std::uint64_t, std::string>;

// Who can change a setting from afar, and to what.
enum class Afar : std::uint8_t {
    any,       // whoever may change the config
    stricter,  // except to its loosest value, which lets people do more: that
               // takes [[remote]] loosen, and that they may
    onwards,   // only to a choice further on or a higher number, and never back
    none,      // nobody, unless [[locked]] leaves it out
};

struct Setting {
    std::string_view                  key{};  // "clipboard.mode": the table, a dot, the key
    SettingType                       type = SettingType::text;
    std::string_view                  description{};
    std::span<const std::string_view> choices{};  // choice: as written in the file
    std::uint64_t                     min = 0;  // integer
    std::uint64_t                     max = 0;
    std::string_view                  unit{};     // integer: "bytes", "days", "hours"
    SettingApply                      apply = SettingApply::live;
    Afar                              afar = Afar::any;
    SettingValue (*value)(const MachineConfig&) = nullptr;
    // Takes a value that was checked. None for what a fleet can't say.
    void (*set)(MachineConfig&, const SettingValue&) = nullptr;
};

[[nodiscard]] std::span<const Setting> settings();
[[nodiscard]] const Setting*           find_setting(std::string_view key);

// Whether the dashboard may only read `key` under `config`'s [[locked]]
// list. True for a key that isn't a setting. A list that locks another
// shell setting locks shell.system too, named or not, and one that locks
// shell.enabled locks scripts.enabled: a list written before those existed
// can't have left them out on purpose.
[[nodiscard]] bool is_locked(const MachineConfig& config, std::string_view key);

// Whether someone from afar can't make it this, as `config` is.
[[nodiscard]] bool refuses(const MachineConfig& config, const Setting& setting, bool may_loosen,
                           const SettingValue& value);
// Those of a few that it does, to say so beforehand.
[[nodiscard]] std::vector<SettingValue> refused_values(const MachineConfig& config, const Setting& setting,
                                                       bool may_loosen);

// --- What the fleet says -----------------------------------------------------

using ConfigChanges = std::map<std::string, SettingValue, std::less<>>;

// What a machine's fleets say of its settings.
struct Above {
    // The one it's in first, then the one that's in, and so on.
    std::vector<Fleet::Inner>          fleets{};
    // The looser settings that haven't been here for long.
    std::set<std::string, std::less<>> fresh{};
};

// When what's new from afar counts, for each thing it's about.
struct Terms {
    Takes        access = Takes::now;
    // `here` is never, for those: they're this machine's own to say then.
    Takes        looser = Takes::here;
    std::int64_t wait = 24 * 3600;  // how long later is (s)
};

[[nodiscard]] Terms terms(const MachineConfig& config);

// What the machine goes by, with what its fleets say.
[[nodiscard]] MachineConfig within(const MachineConfig& file, const Above& above);

// What the fleets decide of that, for whoever is at the machine, as JSON by
// setting: {"value": "true", "by": "Paris", "looser": true}. What's looser
// counts only while the machine takes that from afar. hawk-setup reads it
// (setup/src/agent.rs).
[[nodiscard]] std::string by_fleets(const MachineConfig& config);

// What they make stricter for good: see Afar::onwards.
[[nodiscard]] ConfigChanges onwards(const MachineConfig& file, const Above& above);

// Goes by these from now on, whatever the file says.
void hold(MachineConfig& file, const ConfigChanges& changes);

}  // namespace hawk::service
