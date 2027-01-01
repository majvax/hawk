#include "config.hpp"

#include "common/clipboard_pipe.hpp"
#include "win_util.hpp"

#include <glaze/json.hpp>
#include <glaze/toml.hpp>
#include <spdlog/spdlog.h>

#include <algorithm>
#include <array>
#include <charconv>
#include <cstdint>
#include <filesystem>
#include <format>
#include <optional>
#include <set>
#include <span>
#include <string>
#include <vector>

namespace hawk::service {

namespace {

const std::filesystem::path kConfigPath = R"(C:\ProgramData\HawkAgent\config.toml)";

// One [[clipboard]] table as it's written. Optional members keep the
// defaults for whatever the table leaves out.
struct ClipboardTable {
    std::optional<std::string>   mode;
    std::optional<std::uint32_t> max_size;
    std::optional<bool>          images;
};

struct FilesTable {
    std::optional<bool>          enabled;
    std::optional<std::string>   drop_dir;
    std::optional<std::uint64_t> max_size;
};

struct ShellTable {
    std::optional<bool>        enabled;
    std::optional<std::string> command;
    std::optional<bool>        system;
    std::optional<std::uint32_t> keep_minutes;
};

struct ScriptsTable {
    std::optional<bool> enabled;
};

struct RelayTable {
    std::optional<std::string> url;
};

struct UpdateTable {
    std::optional<std::string>   policy;
    std::optional<std::uint32_t> check_hours;
    std::optional<std::string>   channel;
    std::optional<std::string>   manifest_url;
    std::optional<std::string>   public_key;
};

struct MetricsTable {
    std::optional<bool>          enabled;
    std::optional<std::uint32_t> history_days;
};

struct AudioTable {
    std::optional<bool> enabled;
};

struct StreamTable {
    std::optional<std::string> quality;
};

struct DisplaysTable {
    std::optional<std::string> shareable;
};

struct RemoteTable {
    std::optional<std::string>   loosen;
    std::optional<std::string>   access;
    std::optional<std::uint32_t> wait_hours;
};

struct LockedTable {
    std::optional<std::vector<std::string>> keys;
};

struct ConfigFile {
    std::vector<ClipboardTable> clipboard;
    std::vector<FilesTable>     files;
    std::vector<ShellTable>     shell;
    std::vector<ScriptsTable>      scripts;
    std::vector<RelayTable>     relay;
    std::vector<UpdateTable>    update;
    std::vector<MetricsTable>   metrics;
    std::vector<AudioTable>     audio;
    std::vector<StreamTable>    stream;
    std::vector<DisplaysTable>  displays;
    std::vector<RemoteTable>    remote;
    std::vector<LockedTable>    locked;
};

}  // namespace

}  // namespace hawk::service

template <>
struct glz::meta<hawk::service::ClipboardTable> {
    using T                     = hawk::service::ClipboardTable;
    static constexpr auto value = object("mode", &T::mode, "max_size", &T::max_size,
                                         "images", &T::images);
};

template <>
struct glz::meta<hawk::service::FilesTable> {
    using T                     = hawk::service::FilesTable;
    static constexpr auto value = object("enabled", &T::enabled, "drop_dir", &T::drop_dir, "max_size", &T::max_size);
};

template <>
struct glz::meta<hawk::service::ScriptsTable> {
    using T                     = hawk::service::ScriptsTable;
    static constexpr auto value = object("enabled", &T::enabled);
};

template <>
struct glz::meta<hawk::service::ShellTable> {
    using T                     = hawk::service::ShellTable;
    static constexpr auto value = object("enabled", &T::enabled, "command", &T::command, "system", &T::system,
                                         "keep_minutes", &T::keep_minutes);
};

template <>
struct glz::meta<hawk::service::RelayTable> {
    using T                     = hawk::service::RelayTable;
    static constexpr auto value = object("url", &T::url);
};

template <>
struct glz::meta<hawk::service::UpdateTable> {
    using T                     = hawk::service::UpdateTable;
    static constexpr auto value = object("policy", &T::policy, "check_hours", &T::check_hours, "channel", &T::channel,
                                         "manifest_url", &T::manifest_url, "public_key", &T::public_key);
};

template <>
struct glz::meta<hawk::service::MetricsTable> {
    using T                     = hawk::service::MetricsTable;
    static constexpr auto value = object("enabled", &T::enabled, "history_days", &T::history_days);
};

template <>
struct glz::meta<hawk::service::AudioTable> {
    using T                     = hawk::service::AudioTable;
    static constexpr auto value = object("enabled", &T::enabled);
};

template <>
struct glz::meta<hawk::service::StreamTable> {
    using T                     = hawk::service::StreamTable;
    static constexpr auto value = object("quality", &T::quality);
};

template <>
struct glz::meta<hawk::service::DisplaysTable> {
    using T                     = hawk::service::DisplaysTable;
    static constexpr auto value = object("shareable", &T::shareable);
};

template <>
struct glz::meta<hawk::service::RemoteTable> {
    using T                     = hawk::service::RemoteTable;
    static constexpr auto value = object("loosen", &T::loosen, "access", &T::access, "wait_hours", &T::wait_hours);
};

template <>
struct glz::meta<hawk::service::LockedTable> {
    using T                     = hawk::service::LockedTable;
    static constexpr auto value = object("keys", &T::keys);
};

template <>
struct glz::meta<hawk::service::ConfigFile> {
    using T                     = hawk::service::ConfigFile;
    static constexpr auto value = object("clipboard", &T::clipboard, "files", &T::files, "shell", &T::shell, "scripts", &T::scripts, "relay",
                                         &T::relay, "update", &T::update, "metrics", &T::metrics, "audio", &T::audio,
                                         "stream", &T::stream, "displays", &T::displays, "remote", &T::remote, "locked", &T::locked);
};

namespace hawk::service {

namespace {

// Each table's rules. A table that breaks one says which, for the log or
// for the dashboard that asked for the change.
template <typename T>
using Checked = std::expected<T, std::string>;

[[nodiscard]] std::string more_than_one(std::string_view table) {
    return std::format("{} has more than one [[{}]] table", kConfigPath.string(), table);
}

[[nodiscard]] Checked<ClipboardConfig> clipboard_config(const std::vector<ClipboardTable>& tables) {
    ClipboardConfig config;
    if (tables.empty()) {
        return config;
    }
    if (tables.size() > 1) {
        return std::unexpected(more_than_one("clipboard"));
    }
    const auto& table = tables.front();
    if (table.mode.has_value()) {
        if (*table.mode == "off") {
            config.mode = ClipboardMode::off;
        } else if (*table.mode == "pull") {
            config.mode = ClipboardMode::pull;
        } else if (*table.mode == "sync") {
            config.mode = ClipboardMode::sync;
        } else {
            return std::unexpected(std::format("clipboard mode \"{}\" isn't one of off, pull or sync", *table.mode));
        }
    }
    if (table.max_size.has_value()) {
        if (*table.max_size == 0 || *table.max_size > ipc::max_clipboard_size) {
            return std::unexpected(std::format("clipboard max_size must be between 1 and {}", ipc::max_clipboard_size));
        }
        config.max_size = *table.max_size;
    }
    config.images = table.images.value_or(config.images);
    return config;
}

[[nodiscard]] Checked<FilesConfig> files_config(const std::vector<FilesTable>& tables) {
    FilesConfig config;
    if (tables.empty()) {
        return config;
    }
    if (tables.size() > 1) {
        return std::unexpected(more_than_one("files"));
    }
    const auto& table = tables.front();
    if (table.max_size.has_value()) {
        if (*table.max_size == 0 || *table.max_size > max_file_size_limit) {
            return std::unexpected(std::format("files max_size must be between 1 and {}", max_file_size_limit));
        }
        config.max_size = *table.max_size;
    }
    if (table.drop_dir.has_value()) {
        // A path the machine's own user can name, never one relative to
        // wherever the service happens to run.
        const std::filesystem::path dir = std::filesystem::path(
            std::u8string(reinterpret_cast<const char8_t*>(table.drop_dir->data()), table.drop_dir->size()));
        if (!table.drop_dir->empty() && !dir.is_absolute() && !table.drop_dir->starts_with('%')) {
            return std::unexpected(std::format("files drop_dir \"{}\" isn't an absolute path", *table.drop_dir));
        }
        config.drop_dir = *table.drop_dir;
    }
    config.enabled = table.enabled.value_or(config.enabled);
    return config;
}

[[nodiscard]] Checked<ShellConfig> shell_config(const std::vector<ShellTable>& tables) {
    ShellConfig config;
    if (tables.empty()) {
        return config;
    }
    if (tables.size() > 1) {
        return std::unexpected(more_than_one("shell"));
    }
    const auto& table = tables.front();
    if (table.command.has_value()) {
        if (table.command->find_first_not_of(" \t") == std::string::npos) {
            return std::unexpected(std::string("shell command is empty"));
        }
        config.command = *table.command;
    }
    config.enabled = table.enabled.value_or(config.enabled);
    config.system = table.system.value_or(config.system);
    config.keep_minutes = table.keep_minutes.value_or(config.keep_minutes);
    if (config.keep_minutes > max_shell_keep_minutes) {
        return std::unexpected(std::format("shell keep_minutes must be at most {}", max_shell_keep_minutes));
    }
    return config;
}

[[nodiscard]] Checked<ScriptsConfig> scripts_config(const std::vector<ScriptsTable>& tables) {
    ScriptsConfig config;
    if (tables.size() > 1) {
        return std::unexpected(more_than_one("scripts"));
    }
    if (!tables.empty()) {
        config.enabled = tables.front().enabled.value_or(config.enabled);
    }
    return config;
}

[[nodiscard]] Checked<RelayConfig> relay_config(const std::vector<RelayTable>& tables) {
    RelayConfig config;
    if (tables.empty()) {
        return config;
    }
    if (tables.size() > 1) {
        return std::unexpected(more_than_one("relay"));
    }
    if (const auto& url = tables.front().url; url.has_value()) {
        if (!url->starts_with("wss://") && !url->starts_with("ws://")) {
            return std::unexpected(std::format("relay url \"{}\" doesn't start with wss://", *url));
        }
        config.url = *url;
    }
    return config;
}

[[nodiscard]] Checked<UpdateConfig> update_config(const std::vector<UpdateTable>& tables) {
    UpdateConfig config;
    if (tables.empty()) {
        return config;
    }
    if (tables.size() > 1) {
        return std::unexpected(more_than_one("update"));
    }
    const auto& table = tables.front();
    if (table.policy.has_value()) {
        if (*table.policy == "off") {
            config.policy = UpdatePolicy::off;
        } else if (*table.policy == "notify") {
            config.policy = UpdatePolicy::notify;
        } else if (*table.policy == "auto") {
            config.policy = UpdatePolicy::automatic;
        } else {
            return std::unexpected(std::format("update policy \"{}\" isn't one of off, notify or auto", *table.policy));
        }
    }
    if (table.check_hours.has_value()) {
        if (*table.check_hours == 0 || *table.check_hours > 24 * 30) {
            return std::unexpected(std::string("update check_hours must be between 1 and 720"));
        }
        config.check_hours = *table.check_hours;
    }
    if (table.channel.has_value() && *table.channel != "stable" && *table.channel != "beta") {
        return std::unexpected(std::format("update channel \"{}\" isn't stable or beta", *table.channel));
    }
    config.channel = table.channel.value_or("");
    config.manifest_url = table.manifest_url.value_or("");
    config.public_key = table.public_key.value_or("");
    return config;
}

[[nodiscard]] Checked<AudioConfig> audio_config(const std::vector<AudioTable>& tables) {
    AudioConfig config;
    if (tables.empty()) {
        return config;
    }
    if (tables.size() > 1) {
        return std::unexpected(more_than_one("audio"));
    }
    config.enabled = tables.front().enabled.value_or(config.enabled);
    return config;
}

[[nodiscard]] Checked<StreamConfig> stream_config(const std::vector<StreamTable>& tables) {
    StreamConfig config;
    if (tables.empty()) {
        return config;
    }
    if (tables.size() > 1) {
        return std::unexpected(more_than_one("stream"));
    }
    if (const auto& quality = tables.front().quality; quality.has_value()) {
        const auto preset = parse_quality(*quality);
        if (!preset.has_value()) {
            return std::unexpected(
                std::format("stream quality \"{}\" isn't one of auto, low, balanced, high or max", *quality));
        }
        config.quality = *preset;
    }
    return config;
}

[[nodiscard]] Checked<DisplaysConfig> displays_config(const std::vector<DisplaysTable>& tables) {
    DisplaysConfig config;
    if (tables.empty()) {
        return config;
    }
    if (tables.size() > 1) {
        return std::unexpected(more_than_one("displays"));
    }
    if (const auto& shareable = tables.front().shareable; shareable.has_value()) {
        if (*shareable != "all" && *shareable != "primary") {
            return std::unexpected(std::format("displays shareable \"{}\" isn't all or primary", *shareable));
        }
        config.shareable = *shareable == "all" ? ShareableDisplays::all : ShareableDisplays::primary;
    }
    return config;
}

[[nodiscard]] Checked<MetricsConfig> metrics_config(const std::vector<MetricsTable>& tables) {
    MetricsConfig config;
    if (tables.empty()) {
        return config;
    }
    if (tables.size() > 1) {
        return std::unexpected(more_than_one("metrics"));
    }
    const auto& table = tables.front();
    if (table.history_days.has_value()) {
        if (*table.history_days == 0 || *table.history_days > max_metrics_history_days) {
            return std::unexpected(
                std::format("metrics history_days must be between 1 and {}", max_metrics_history_days));
        }
        config.history_days = *table.history_days;
    }
    config.enabled = table.enabled.value_or(config.enabled);
    return config;
}

// In the order of Takes.
constexpr std::array<std::string_view, 3> kLoosen{"auto", "wait", "machine"};
constexpr std::array<std::string_view, 3> kNewAccess{"auto", "wait", "accept"};

[[nodiscard]] Checked<RemoteConfig> remote_config(const std::vector<RemoteTable>& tables) {
    RemoteConfig config;
    if (tables.size() > 1) {
        return std::unexpected(more_than_one("remote"));
    }
    if (tables.empty()) {
        return config;
    }
    const auto& table = tables.front();
    // In the order of Takes.
    const auto takes = [](const std::optional<std::string>& said, std::span<const std::string_view> choices, Takes& into) {
        const auto found = std::ranges::find(choices, said.value_or(std::string(choices[static_cast<std::size_t>(into)])));
        into = static_cast<Takes>(found - choices.begin());
        return found != choices.end();
    };
    if (!takes(table.loosen, kLoosen, config.loosen)) {
        return std::unexpected(std::format("remote loosen \"{}\" isn't one of auto, wait or machine", *table.loosen));
    }
    if (!takes(table.access, kNewAccess, config.access)) {
        return std::unexpected(std::format("remote access \"{}\" isn't one of auto, wait or accept", *table.access));
    }
    config.wait_hours = table.wait_hours.value_or(config.wait_hours);
    if (config.wait_hours == 0 || config.wait_hours > max_wait_hours) {
        return std::unexpected(std::format("remote wait_hours must be between 1 and {}", max_wait_hours));
    }
    return config;
}

// Only names of settings: a typo would otherwise unlock what it meant to
// lock, unnoticed.
[[nodiscard]] Checked<std::optional<std::vector<std::string>>> locked_keys(const std::vector<LockedTable>& tables) {
    if (tables.empty()) {
        return std::nullopt;
    }
    if (tables.size() > 1) {
        return std::unexpected(more_than_one("locked"));
    }
    const auto& keys = tables.front().keys;
    for (const auto& key : keys.value_or(std::vector<std::string>{})) {
        if (find_setting(key) == nullptr) {
            return std::unexpected(std::format("locked names \"{}\", which isn't a setting", key));
        }
    }
    return keys;
}

// Every setting locked: what a [[locked]] list that doesn't make sense means.
[[nodiscard]] std::vector<std::string> all_keys() {
    std::vector<std::string> keys;
    for (const auto& setting : settings()) {
        keys.emplace_back(setting.key);
    }
    return keys;
}

[[nodiscard]] bool blank(std::string_view text) {
    return text.find_first_not_of(" \t\r\n") == std::string_view::npos;
}

}  // namespace

const std::filesystem::path& machine_config_path() {
    return kConfigPath;
}

MachineConfig load_machine_config() {
    MachineConfig config;
    const auto    read = win::read_protected_file(kConfigPath);
    if (!read.has_value()) {
        // Someone else's file could name its own update feed and key, or
        // turn the shell on: trust none of it.
        spdlog::error("config: ignoring {} ({}); the clipboard, file transfer, shell and relay connection are off",
                      kConfigPath.string(), read.error());
        config.clipboard.mode = ClipboardMode::off;
        config.files.enabled = false;
        config.shell.enabled = false;
        config.relay.url.clear();
        config.remote.access = Takes::here;
        config.locked = all_keys();
        config.mistaken = true;
        return config;
    }
    if (!read->has_value()) {
        spdlog::info("config: no {}; using the defaults", kConfigPath.string());
        return config;
    }
    const std::string& text = **read;
    // glaze reads an empty buffer as an error; an empty file says nothing.
    if (blank(text)) {
        return config;
    }

    ConfigFile parsed;
    if (const auto error = glz::read_toml(parsed, text); error) {
        spdlog::error("config: {} doesn't parse ({}); the clipboard, file transfer, shell and relay connection are off", kConfigPath.string(),
                      glz::format_error(error, text));
        config.clipboard.mode = ClipboardMode::off;
        config.files.enabled = false;
        config.shell.enabled = false;
        config.relay.url.clear();
        config.remote.access = Takes::here;
        config.locked = all_keys();
        config.mistaken = true;
        return config;
    }
    if (auto clipboard = clipboard_config(parsed.clipboard); clipboard.has_value()) {
        config.clipboard = *clipboard;
    } else {
        config.mistaken = true;
        spdlog::error("config: {}; the clipboard is off until {} is fixed", clipboard.error(), kConfigPath.string());
        config.clipboard.mode = ClipboardMode::off;
    }
    if (auto files = files_config(parsed.files); files.has_value()) {
        config.files = *files;
    } else {
        config.mistaken = true;
        spdlog::error("config: {}; file transfer is off until {} is fixed", files.error(), kConfigPath.string());
        config.files.enabled = false;
    }
    if (auto shell = shell_config(parsed.shell); shell.has_value()) {
        config.shell = *shell;
    } else {
        config.mistaken = true;
        spdlog::error("config: {}; the shell is off until {} is fixed", shell.error(), kConfigPath.string());
        config.shell.enabled = false;
    }
    if (auto scripts = scripts_config(parsed.scripts); scripts.has_value()) {
        config.scripts = *scripts;
    } else {
        config.mistaken = true;
        spdlog::error("config: {}; scripts are off until {} is fixed", scripts.error(), kConfigPath.string());
        config.scripts.enabled = false;
    }
    if (auto relay = relay_config(parsed.relay); relay.has_value()) {
        config.relay = *relay;
    } else {
        config.mistaken = true;
        spdlog::error("config: {}; not connecting to any relay until {} is fixed", relay.error(), kConfigPath.string());
        config.relay.url.clear();
    }
    if (auto update = update_config(parsed.update); update.has_value()) {
        config.update = *update;
    } else {
        config.mistaken = true;
        spdlog::error("config: {}; updates only notify until {} is fixed", update.error(), kConfigPath.string());
    }
    if (auto metrics = metrics_config(parsed.metrics); metrics.has_value()) {
        config.metrics = *metrics;
    } else {
        config.mistaken = true;
        spdlog::error("config: {}; analytics use the defaults until {} is fixed", metrics.error(), kConfigPath.string());
    }
    if (auto audio = audio_config(parsed.audio); audio.has_value()) {
        config.audio = *audio;
    } else {
        config.mistaken = true;
        spdlog::error("config: {}; sound is off until {} is fixed", audio.error(), kConfigPath.string());
        config.audio.enabled = false;
    }
    if (auto stream = stream_config(parsed.stream); stream.has_value()) {
        config.stream = *stream;
    } else {
        config.mistaken = true;
        spdlog::error("config: {}; the stream is on auto until {} is fixed", stream.error(), kConfigPath.string());
    }
    if (auto displays = displays_config(parsed.displays); displays.has_value()) {
        config.displays = *displays;
    } else {
        config.mistaken = true;
        spdlog::error("config: {}; only the primary display is shared until {} is fixed", displays.error(),
                      kConfigPath.string());
        config.displays.shareable = ShareableDisplays::primary;
    }
    if (auto remote = remote_config(parsed.remote); remote.has_value()) {
        config.remote = *remote;
    } else {
        config.mistaken = true;
        spdlog::error("config: {}; nothing can be loosened from afar, and new access has to be accepted here, until "
                      "{} is fixed",
                      remote.error(), kConfigPath.string());
        config.remote.access = Takes::here;
    }
    if (auto locked = locked_keys(parsed.locked); locked.has_value()) {
        config.locked = *locked;
    } else {
        config.mistaken = true;
        spdlog::error("config: {}; every setting is locked until {} is fixed", locked.error(), kConfigPath.string());
        config.locked = all_keys();
    }
    return config;
}

std::expected<MachineConfig, std::string> parse_machine_config(std::string_view text) {
    MachineConfig config;
    if (blank(text)) {
        return config;
    }
    ConfigFile parsed;
    const std::string buffer(text);
    if (const auto error = glz::read_toml(parsed, buffer); error) {
        return std::unexpected(std::format("the config doesn't parse ({})", glz::format_error(error, buffer)));
    }
    auto clipboard = clipboard_config(parsed.clipboard);
    auto files = files_config(parsed.files);
    auto shell = shell_config(parsed.shell);
    auto scripts = scripts_config(parsed.scripts);
    auto relay = relay_config(parsed.relay);
    auto update = update_config(parsed.update);
    auto metrics = metrics_config(parsed.metrics);
    auto audio = audio_config(parsed.audio);
    auto stream = stream_config(parsed.stream);
    auto displays = displays_config(parsed.displays);
    auto remote = remote_config(parsed.remote);
    auto locked = locked_keys(parsed.locked);
    for (const std::string* error :
         {clipboard ? nullptr : &clipboard.error(), files ? nullptr : &files.error(), shell ? nullptr : &shell.error(),
          scripts ? nullptr : &scripts.error(), relay ? nullptr : &relay.error(), update ? nullptr : &update.error(), metrics ? nullptr : &metrics.error(),
          audio ? nullptr : &audio.error(), stream ? nullptr : &stream.error(),
          displays ? nullptr : &displays.error(), remote ? nullptr : &remote.error(), locked ? nullptr : &locked.error()}) {
        if (error != nullptr) {
            return std::unexpected(*error);
        }
    }
    config.clipboard = *clipboard;
    config.files = *files;
    config.shell = *shell;
    config.scripts = *scripts;
    config.relay = *relay;
    config.update = *update;
    config.metrics = *metrics;
    config.audio = *audio;
    config.stream = *stream;
    config.displays = *displays;
    config.remote = *remote;
    config.locked = *locked;
    return config;
}

namespace {

constexpr std::array<std::string_view, 3> kClipboardModes{"off", "pull", "sync"};
constexpr std::array<std::string_view, 2> kShareableDisplays{"all", "primary"};
// The other way around than UpdatePolicy: further on is stricter.
constexpr std::array<std::string_view, 3> kUpdatePolicies{"auto", "notify", "off"};
constexpr std::array<std::string_view, 2> kUpdateChannels{"stable", "beta"};

[[nodiscard]] std::string_view to_string(ClipboardMode mode) {
    return kClipboardModes.at(static_cast<std::size_t>(mode));
}

[[nodiscard]] std::string_view to_string(UpdatePolicy policy) {
    return kUpdatePolicies.at(kUpdatePolicies.size() - 1 - static_cast<std::size_t>(policy));
}

// Which of its choices a checked value is.
[[nodiscard]] std::size_t place(std::span<const std::string_view> choices, const SettingValue& value) {
    const auto* text = std::get_if<std::string>(&value);
    return text == nullptr ? choices.size()
                           : static_cast<std::size_t>(std::ranges::find(choices, *text) - choices.begin());
}

// In the order the dashboard shows them, a table at a time.
constexpr std::array kSettings{
    Setting{.key = "clipboard.mode",
            .type = SettingType::choice,
            .description = "What viewers may do with this PC's clipboard: off, pull (paste in, and read it when "
                           "asked) or sync (pull, plus every copy here is sent to them).",
            .choices = kClipboardModes,
            .value = [](const MachineConfig& c) -> SettingValue { return std::string(to_string(c.clipboard.mode)); },
            .set = [](MachineConfig& c, const SettingValue& v) { c.clipboard.mode = static_cast<ClipboardMode>(place(kClipboardModes, v)); }},
    Setting{.key = "clipboard.max_size",
            .type = SettingType::integer,
            .description = "The most text taken or sent at once.",
            .min = 1,
            .max = ipc::max_clipboard_size,
            .unit = "bytes",
            .value = [](const MachineConfig& c) -> SettingValue { return std::uint64_t{c.clipboard.max_size}; },
            .set = [](MachineConfig& c, const SettingValue& v) { c.clipboard.max_size = static_cast<std::uint32_t>(std::get<std::uint64_t>(v)); }},
    Setting{.key = "clipboard.images",
            .type = SettingType::boolean,
            .description = "Pictures too, not only text: copied images go as PNG, up to 8 MB each, the same ways "
                           "text does.",
            .value = [](const MachineConfig& c) -> SettingValue { return c.clipboard.images; },
            .set = [](MachineConfig& c, const SettingValue& v) { c.clipboard.images = std::get<bool>(v); }},
    Setting{.key = "audio.enabled",
            .type = SettingType::boolean,
            .description = "Send what this PC plays to everyone watching, with the picture.",
            .value = [](const MachineConfig& c) -> SettingValue { return c.audio.enabled; },
            .set = [](MachineConfig& c, const SettingValue& v) { c.audio.enabled = std::get<bool>(v); }},
    Setting{.key = "stream.quality",
            .type = SettingType::choice,
            .description = "How the picture is encoded until a viewer with control picks otherwise: auto (follows "
                           "the connection), low (1 Mbps, 30 fps), balanced (4 Mbps), high (8 Mbps) or max (16 Mbps).",
            .choices = kQualityNames,
            .value = [](const MachineConfig& c) -> SettingValue { return std::string(to_string(c.stream.quality)); },
            .set = [](MachineConfig& c, const SettingValue& v) { c.stream.quality = static_cast<QualityPreset>(place(kQualityNames, v)); }},
    Setting{.key = "displays.shareable",
            .type = SettingType::choice,
            .description = "Which screens viewers can see and choose from: all, or only the primary one. The others "
                           "aren't even listed.",
            .choices = kShareableDisplays,
            .afar = Afar::stricter,
            .value = [](const MachineConfig& c) -> SettingValue {
                return std::string(kShareableDisplays.at(static_cast<std::size_t>(c.displays.shareable)));
            },
            .set = [](MachineConfig& c, const SettingValue& v) { c.displays.shareable = static_cast<ShareableDisplays>(place(kShareableDisplays, v)); }},
    Setting{.key = "files.enabled",
            .type = SettingType::boolean,
            .description = "File transfer into and out of the drop folder, for those who may.",
            .afar = Afar::stricter,
            .value = [](const MachineConfig& c) -> SettingValue { return c.files.enabled; },
            .set = [](MachineConfig& c, const SettingValue& v) { c.files.enabled = std::get<bool>(v); }},
    Setting{.key = "files.drop_dir",
            .type = SettingType::text,
            .description = "Where files land and are fetched from. Empty: Downloads\\Hawk of the account it's done as.",
            .afar = Afar::none,
            .value = [](const MachineConfig& c) -> SettingValue { return c.files.drop_dir; }},
    Setting{.key = "files.max_size",
            .type = SettingType::integer,
            .description = "The largest file sent either way.",
            .min = 1,
            .max = max_file_size_limit,
            .unit = "bytes",
            .value = [](const MachineConfig& c) -> SettingValue { return c.files.max_size; },
            .set = [](MachineConfig& c, const SettingValue& v) { c.files.max_size = std::get<std::uint64_t>(v); }},
    Setting{.key = "shell.enabled",
            .type = SettingType::boolean,
            .description = "Terminals as the signed-in user, for those who may open them.",
            .afar = Afar::stricter,
            .value = [](const MachineConfig& c) -> SettingValue { return c.shell.enabled; },
            .set = [](MachineConfig& c, const SettingValue& v) { c.shell.enabled = std::get<bool>(v); }},
    Setting{.key = "shell.command",
            .type = SettingType::text,
            .description = "What a shell runs when none of the installed ones is chosen.",
            .afar = Afar::none,
            .value = [](const MachineConfig& c) -> SettingValue { return c.shell.command; }},
    Setting{.key = "shell.system",
            .type = SettingType::boolean,
            .description = "Terminals and scripts as SYSTEM too, for those who may: full control of this PC, even with nobody signed in.",
            .afar = Afar::stricter,
            .value = [](const MachineConfig& c) -> SettingValue { return c.shell.system; },
            .set = [](MachineConfig& c, const SettingValue& v) { c.shell.system = std::get<bool>(v); }},
    Setting{.key = "shell.keep_minutes",
            .type = SettingType::integer,
            .description = "How long a shell keeps running after its viewer leaves, to come back to. 0 ends it at once.",
            .min = 0,
            .max = max_shell_keep_minutes,
            .unit = "minutes",
            .value = [](const MachineConfig& c) -> SettingValue { return std::uint64_t{c.shell.keep_minutes}; },
            .set = [](MachineConfig& c, const SettingValue& v) { c.shell.keep_minutes = static_cast<std::uint32_t>(std::get<std::uint64_t>(v)); }},
    Setting{.key = "scripts.enabled",
            .type = SettingType::boolean,
            .description = "Scripts sent from the dashboard, for those who may run them. Off wherever "
                           "shell.enabled is.",
            .afar = Afar::stricter,
            .value = [](const MachineConfig& c) -> SettingValue { return c.scripts.enabled; },
            .set = [](MachineConfig& c, const SettingValue& v) { c.scripts.enabled = std::get<bool>(v); }},
    Setting{.key = "metrics.enabled",
            .type = SettingType::boolean,
            .description = "Sample this PC's health and keep its history here, for the Analytics tab.",
            .value = [](const MachineConfig& c) -> SettingValue { return c.metrics.enabled; },
            .set = [](MachineConfig& c, const SettingValue& v) { c.metrics.enabled = std::get<bool>(v); }},
    Setting{.key = "metrics.history_days",
            .type = SettingType::integer,
            .description = "How long the history is kept.",
            .min = 1,
            .max = max_metrics_history_days,
            .unit = "days",
            .value = [](const MachineConfig& c) -> SettingValue { return std::uint64_t{c.metrics.history_days}; },
            .set = [](MachineConfig& c, const SettingValue& v) { c.metrics.history_days = static_cast<std::uint32_t>(std::get<std::uint64_t>(v)); }},
    Setting{.key = "update.policy",
            .type = SettingType::choice,
            .description = "New versions of Hawk: auto (installed as they come), notify (whoever may installs them from "
                           "the dashboard) or off. Only someone at this PC can set it back.",
            .choices = kUpdatePolicies,
            .afar = Afar::onwards,
            .value = [](const MachineConfig& c) -> SettingValue { return std::string(to_string(c.update.policy)); },
            .set = [](MachineConfig& c, const SettingValue& v) { 
                c.update.policy = static_cast<UpdatePolicy>(kUpdatePolicies.size() - 1 - place(kUpdatePolicies, v));
            }},
    Setting{.key = "update.check_hours",
            .type = SettingType::integer,
            .description = "How often to look for one.",
            .min = 1,
            .max = 24 * 30,
            .unit = "hours",
            .value = [](const MachineConfig& c) -> SettingValue { return std::uint64_t{c.update.check_hours}; },
            .set = [](MachineConfig& c, const SettingValue& v) { c.update.check_hours = static_cast<std::uint32_t>(std::get<std::uint64_t>(v)); }},
    Setting{.key = "update.channel",
            .type = SettingType::choice,
            .description = "Stable or beta releases. Unset: the channel this build came from.",
            .choices = kUpdateChannels,
            .value = [](const MachineConfig& c) -> SettingValue { return c.update.channel; }},
    Setting{.key = "update.manifest_url",
            .type = SettingType::text,
            .description = "Where releases are announced. Empty: the feed this build came from.",
            .afar = Afar::none,
            .value = [](const MachineConfig& c) -> SettingValue { return c.update.manifest_url; }},
    Setting{.key = "update.public_key",
            .type = SettingType::text,
            .description = "The key releases are signed with. Empty: the one this build trusts.",
            .afar = Afar::none,
            .value = [](const MachineConfig& c) -> SettingValue { return c.update.public_key; }},
    Setting{.key = "relay.url",
            .type = SettingType::text,
            .description = "The relay this PC connects to.",
            .apply = SettingApply::restart,
            .afar = Afar::none,
            .value = [](const MachineConfig& c) -> SettingValue { return c.relay.url; }},
    Setting{.key = "remote.loosen",
            .type = SettingType::choice,
            .description = "Whether what lets people do more (terminals, files, every screen) can be turned on from "
                           "afar too: auto, wait (only by its fleet, and after wait_hours) or only at the machine. "
                           "Only someone at the machine can set it back.",
            .choices = kLoosen,
            .afar = Afar::onwards,
            .value = [](const MachineConfig& c) -> SettingValue {
                return std::string(kLoosen.at(static_cast<std::size_t>(c.remote.loosen)));
            },
            .set = [](MachineConfig& c, const SettingValue& v) { c.remote.loosen = static_cast<Takes>(place(kLoosen, v)); }},
    Setting{.key = "remote.access",
            .type = SettingType::choice,
            .description = "When someone who is given access here, or more of it, has it: auto (at once), wait (after "
                           "wait_hours) or accept (once someone at the machine accepts it). Only someone at the "
                           "machine can set it back.",
            .choices = kNewAccess,
            .afar = Afar::onwards,
            .value = [](const MachineConfig& c) -> SettingValue {
                return std::string(kNewAccess.at(static_cast<std::size_t>(c.remote.access)));
            },
            .set = [](MachineConfig& c, const SettingValue& v) { c.remote.access = static_cast<Takes>(place(kNewAccess, v)); }},
    Setting{.key = "remote.wait_hours",
            .type = SettingType::integer,
            .description = "How long that is. Only someone at the machine can make it shorter.",
            .min = 1,
            .max = max_wait_hours,
            .unit = "hours",
            .afar = Afar::onwards,
            .value = [](const MachineConfig& c) -> SettingValue { return std::uint64_t{c.remote.wait_hours}; },
            .set = [](MachineConfig& c, const SettingValue& v) {
                c.remote.wait_hours = static_cast<std::uint32_t>(std::get<std::uint64_t>(v));
            }},
};

// How far on a choice is, or a number.
// See by_fleets().
struct ByFleet {
    std::string value;
    std::string by;
    bool        looser = false;
};

[[nodiscard]] std::string in_words(const SettingValue& value) {
    if (const auto* on = std::get_if<bool>(&value)) {
        return *on ? "true" : "false";
    }
    if (const auto* number = std::get_if<std::uint64_t>(&value)) {
        return std::to_string(*number);
    }
    return std::get<std::string>(value);
}

[[nodiscard]] std::uint64_t how_far(const Setting& setting, const SettingValue& value) {
    const auto* number = std::get_if<std::uint64_t>(&value);
    return number != nullptr ? *number : place(setting.choices, value);
}

// For Afar::stricter, whose choices have the loosest first and the strictest
// last.
[[nodiscard]] SettingValue loosest(const Setting& setting) {
    return setting.type == SettingType::choice ? SettingValue(std::string(setting.choices.front())) : SettingValue(true);
}

[[nodiscard]] SettingValue strictest(const Setting& setting) {
    return setting.type == SettingType::choice ? SettingValue(std::string(setting.choices.back())) : SettingValue(false);
}

// As a fleet's list has it; none if that makes no sense.
[[nodiscard]] std::optional<SettingValue> read_value(const Setting& setting, const std::string& said) {
    switch (setting.type) {
        case SettingType::boolean:
            return said == "true" || said == "false" ? std::optional<SettingValue>(said == "true") : std::nullopt;
        case SettingType::integer: {
            std::uint64_t number = 0;
            const auto [end, error] = std::from_chars(said.data(), said.data() + said.size(), number);
            return error == std::errc{} && end == said.data() + said.size() && number >= setting.min &&
                           number <= setting.max
                       ? std::optional<SettingValue>(number)
                       : std::nullopt;
        }
        case SettingType::choice:
            return std::ranges::contains(setting.choices, said) ? std::optional<SettingValue>(said) : std::nullopt;
        case SettingType::text:
            return std::nullopt;
    }
    return std::nullopt;
}

}  // namespace

std::span<const Setting> settings() {
    return kSettings;
}

const Setting* find_setting(std::string_view key) {
    const auto found = std::ranges::find(kSettings, key, &Setting::key);
    return found == kSettings.end() ? nullptr : &*found;
}

bool is_locked(const MachineConfig& config, std::string_view key) {
    const Setting* setting = find_setting(key);
    if (setting == nullptr) {
        return true;
    }
    if (!config.locked.has_value()) {
        return setting->afar == Afar::none;
    }
    const auto listed = [&](std::string_view name) {
        return std::ranges::find(*config.locked, name) != config.locked->end();
    };
    return listed(key) || (key == "shell.system" && (listed("shell.enabled") || listed("shell.command"))) ||
           (key == "scripts.enabled" && listed("shell.enabled"));
}

Terms terms(const MachineConfig& config) {
    return {.access = config.remote.access,
            .looser = config.mistaken ? Takes::here : config.remote.loosen,
            .wait = std::int64_t{config.remote.wait_hours} * 3600};
}

bool refuses(const MachineConfig& config, const Setting& setting, bool may_loosen, const SettingValue& value) {
    switch (setting.afar) {
        case Afar::stricter:
            return value == loosest(setting) && !(may_loosen && terms(config).looser == Takes::now);
        case Afar::onwards:
            return how_far(setting, value) < how_far(setting, setting.value(config));
        case Afar::any:
        case Afar::none:
            return false;
    }
    return true;
}

std::vector<SettingValue> refused_values(const MachineConfig& config, const Setting& setting, bool may_loosen) {
    std::vector<SettingValue> values;
    if (setting.type == SettingType::boolean) {
        values = {true, false};
    }
    for (const auto choice : setting.choices) {
        values.emplace_back(std::string(choice));
    }
    std::erase_if(values, [&](const SettingValue& value) { return !refuses(config, setting, may_loosen, value); });
    return values;
}

MachineConfig within(const MachineConfig& file, const Above& above) {
    MachineConfig                      config = file;
    std::set<std::string, std::less<>> decided;
    for (const auto& fleet : above.fleets) {
        for (const auto& [key, said] : fleet.settings) {
            const Setting* setting = find_setting(key);
            if (setting == nullptr || setting->set == nullptr || setting->afar == Afar::onwards ||
                (!file.mistaken && is_locked(file, key)) || decided.contains(key)) {
                continue;
            }
            const bool stricter = setting->afar == Afar::stricter;
            auto       value = read_value(*setting, said.value);
            if (stricter && (!value.has_value() || (*value == loosest(*setting) && !said.looser))) {
                value = strictest(*setting);
            }
            if (!value.has_value()) {
                continue;
            }
            decided.insert(key);
            // Where it isn't taken from afar the file's stands, and what's
            // further up has no say.
            const auto looser = terms(file).looser;
            if (!stricter || *value != loosest(*setting) || looser == Takes::now ||
                (looser == Takes::later && !above.fresh.contains(key))) {
                setting->set(config, *value);
                config.fleets.insert_or_assign(key, fleet.name);
            }
        }
    }
    return config;
}

std::string by_fleets(const MachineConfig& config) {
    std::map<std::string, ByFleet> said;
    for (const auto& [key, fleet] : config.fleets) {
        const Setting* setting = find_setting(key);
        if (setting == nullptr) {
            continue;
        }
        const auto value = setting->value(config);
        said.emplace(key, ByFleet{.value = in_words(value),
                                  .by = fleet,
                                  .looser = setting->afar == Afar::stricter && value == loosest(*setting)});
    }
    return glz::write_json(said).value_or("{}");
}

ConfigChanges onwards(const MachineConfig& file, const Above& above) {
    ConfigChanges changes;
    for (const auto& fleet : above.fleets) {
        for (const auto& [key, said] : fleet.settings) {
            const Setting* setting = find_setting(key);
            if (setting == nullptr || setting->afar != Afar::onwards || is_locked(file, key)) {
                continue;
            }
            const auto value = read_value(*setting, said.value);
            const auto known = changes.find(key);
            const auto now = known != changes.end() ? known->second : setting->value(file);
            if (value.has_value() && how_far(*setting, *value) > how_far(*setting, now)) {
                changes.insert_or_assign(key, *value);
            }
        }
    }
    return changes;
}

void hold(MachineConfig& file, const ConfigChanges& changes) {
    for (const auto& [key, value] : changes) {
        if (const Setting* setting = find_setting(key); setting != nullptr && setting->set != nullptr) {
            setting->set(file, value);
        }
    }
}

}  // namespace hawk::service
