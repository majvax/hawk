#pragma once

#include "fleet.hpp"

#include <algorithm>
#include <array>
#include <format>
#include <optional>
#include <string>
#include <string_view>

// The permissions there are on a machine, by name. What each allows is in
// docs/roadmap/024-fleets-and-permissions.md. The same as client/src/may.rs:
// change them together.
//
// Those done as one of the computer's accounts end with it when they're given
// (Permissions); here is only what comes before.
namespace hawk::service {

// As whom something is asked for, in the words of the protocol and of
// permissions: `user`, `account:NAME` or `system`.
struct As {
    enum class Kind : unsigned char { user, named, system };

    Kind        kind = Kind::user;  // whoever is signed in at the screen
    std::string name;               // `named` only

    [[nodiscard]] static As named(std::string_view name) { return {.kind = Kind::named, .name = std::string(name)}; }
    [[nodiscard]] static As system() { return {.kind = Kind::system, .name = {}}; }

    // Nothing said is the signed-in user. None for what isn't one of these.
    [[nodiscard]] static std::optional<As> parse(const std::optional<std::string>& asked) {
        constexpr std::string_view account = "account:";
        if (!asked.has_value() || *asked == "user") {
            return As{};
        }
        if (*asked == "system") {
            return system();
        }
        return asked->starts_with(account) && asked->size() > account.size()
                   ? std::optional(named(std::string_view(*asked).substr(account.size())))
                   : std::nullopt;
    }
    [[nodiscard]] std::string text() const {
        return kind == Kind::user ? "user" : kind == Kind::system ? "system" : "account:" + name;
    }
    [[nodiscard]] bool is_user() const { return kind == Kind::user; }
    [[nodiscard]] bool is_system() const { return kind == Kind::system; }
};

}  // namespace hawk::service

namespace hawk::service::may {

inline constexpr std::string_view watch = "screen.watch";
inline constexpr std::string_view sound = "screen.sound";
inline constexpr std::string_view control = "screen.control";
inline constexpr std::string_view sas = "screen.sas";  // Ctrl+Alt+Del
inline constexpr std::string_view clipboard_read = "clipboard.read";
inline constexpr std::string_view clipboard_paste = "clipboard.paste";

// As an account, the first three: in its drop folder.
inline constexpr std::string_view files_see = "files.see";
inline constexpr std::string_view files_get = "files.get";
inline constexpr std::string_view files_send = "files.send";
inline constexpr std::string_view files_drop = "files.drop";  // on the screen, where the pointer is

inline constexpr std::string_view terminal = "terminal.open";  // as an account
inline constexpr std::string_view terminal_keep = "terminal.keep";
inline constexpr std::string_view scripts = "scripts.run";  // as an account
inline constexpr std::string_view scripts_wait = "scripts.wait";
inline constexpr std::string_view scripts_schedule = "scripts.schedule";

inline constexpr std::string_view numbers = "health.numbers";
inline constexpr std::string_view history = "health.history";
inline constexpr std::string_view processes = "health.processes";
inline constexpr std::string_view end_processes = "health.end";  // as an account: those of it
inline constexpr std::string_view hardware = "health.hardware";
inline constexpr std::string_view programs = "health.programs";
inline constexpr std::string_view alerts_see = "alerts.see";

inline constexpr std::string_view lock = "power.lock";
inline constexpr std::string_view sign_out = "power.sign-out";
inline constexpr std::string_view restart = "power.restart";
inline constexpr std::string_view sleep = "power.sleep";
inline constexpr std::string_view shut_down = "power.shut-down";

inline constexpr std::string_view config_see = "config.see";
inline constexpr std::string_view config_change = "config.change";
// To let people do more: turn terminals on, or files.
inline constexpr std::string_view config_loosen = "config.loosen";
inline constexpr std::string_view alerts_change = "alerts.change";

// A permission that's as one of the computer's accounts.
[[nodiscard]] inline std::string as_account(std::string_view permission, const As& account) {
    return std::format("{}@{}", permission, account.text());
}

template <typename... Names>
[[nodiscard]] bool has_any(const Permissions& permissions, Names... names) {
    return (permissions.has(names) || ...);
}

// Whether there's anything on the channel of terminals and scripts for them.
[[nodiscard]] inline bool has_shells(const Permissions& permissions) {
    return permissions.has_as_any(terminal) || permissions.has_as_any(scripts);
}

[[nodiscard]] inline bool has_files(const Permissions& permissions) {
    return permissions.has_as_any(files_see) || permissions.has_as_any(files_get) ||
           permissions.has_as_any(files_send) || permissions.has(files_drop);
}

[[nodiscard]] inline bool has_health(const Permissions& permissions) {
    return has_any(permissions, numbers, history, processes, hardware, programs, alerts_see);
}

}  // namespace hawk::service::may
