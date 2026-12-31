// Shells, scripts and files as other accounts of this PC, and ending their
// processes (service/accounts.hpp). Signing them in takes SYSTEM, and accounts
// to sign in: scripts/test-accounts.ps1 has both, and names a user, one who is
// an administrator, and one that's turned off. Without them it only looks at
// what's refused.

#include "home.hpp"

#include "service/accounts.hpp"
#include "service/crypto.hpp"
#include "service/e2e.hpp"
#include "service/files.hpp"
#include "service/machine_key.hpp"
#include "service/process_control.hpp"
#include "service/scripts.hpp"
#include "service/shell.hpp"
#include "service/sign_in.hpp"

#include <windows.h>

#include <array>
#include <chrono>
#include <condition_variable>
#include <cstdio>
#include <filesystem>
#include <format>
#include <functional>
#include <mutex>
#include <span>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

namespace {

namespace fs = std::filesystem;
namespace svc = hawk::service;
namespace win = hawk::service::win;
namespace crypto = hawk::crypto;
using hawk::test::Account;
using hawk::test::Home;

int failures = 0;

void check(bool ok, const std::string& what, const std::string& seen = {}) {
    std::printf("%s %s\n", ok ? "ok    " : "FAILED", what.c_str());
    if (!ok && !seen.empty()) {
        std::printf("       %s\n", seen.c_str());
    }
    std::fflush(stdout);
    failures += ok ? 0 : 1;
}

bool has(std::string_view text, std::string_view part) { return text.contains(part); }

struct Told {
    std::uint8_t op = 0;
    std::string  header;
    std::string  data;
};

// The one viewer there is, and what it's told.
struct Desk {
    std::mutex              mutex;
    std::condition_variable wake;
    std::vector<Told>       told;
    svc::Admission          who;

    bool tell(const svc::ChannelMessage& message) {
        const std::lock_guard lock(mutex);
        told.push_back({.op = message.op,
                        .header = message.header,
                        .data = std::string(reinterpret_cast<const char*>(message.data.data()), message.data.size())});
        wake.notify_all();
        return true;
    }

    // What's said about `id` until it's enough, or for half a minute: the last
    // op, and all the data and headers.
    std::pair<std::uint8_t, std::string> until(const std::string& id, const std::function<bool(std::uint8_t, const std::string&)>& enough) {
        const auto       deadline = std::chrono::steady_clock::now() + std::chrono::seconds(30);
        std::unique_lock lock(mutex);
        std::string      all;
        std::uint8_t     op = 0;
        std::size_t      next = 0;
        for (;;) {
            for (; next < told.size(); ++next) {
                if (id.empty() || has(told[next].header, std::format(R"("id":"{}")", id))) {
                    op = told[next].op;
                    all += told[next].header + told[next].data;
                    if (enough(op, all)) {
                        return {op, all};
                    }
                }
            }
            if (wake.wait_until(lock, deadline) == std::cv_status::timeout) {
                return {op, all};
            }
        }
    }

    void clear() {
        const std::lock_guard lock(mutex);
        told.clear();
    }
};

Desk& desk() {
    static Desk one;
    return one;
}

svc::ChannelMessage message(std::uint8_t op, std::string header, std::string_view data = {}) {
    const auto          bytes = std::as_bytes(std::span(data));
    svc::ChannelMessage made{.op = op, .header = std::move(header), .data = {}};
    made.data.assign(bytes.begin(), bytes.end());
    return made;
}

}  // namespace

// As much of the hub as shells and files ask of it, without a relay.
namespace hawk::service {

struct ViewerHub::Impl {};
ViewerHub::ViewerHub(const MachineKey&, std::string, Access&, const MachineConfig&, Sender) {}
ViewerHub::~ViewerHub() = default;
std::optional<Admission> ViewerHub::who(std::uint64_t) { return desk().who; }
bool ViewerHub::may(std::uint64_t, std::string_view permission) { return desk().who.may(permission); }
bool ViewerHub::send_file(std::uint64_t, const ChannelMessage& message) { return desk().tell(message); }
bool ViewerHub::send_shell(std::uint64_t, const ChannelMessage& message) { return desk().tell(message); }
void ViewerHub::signed_in(std::uint64_t, const std::string&, const std::string& name, std::shared_ptr<void> token) {
    desk().who.signed_in.insert_or_assign(name, std::move(token));
}
std::string ViewerHub::fingerprint_of(std::uint64_t) { return "TEST"; }

}  // namespace hawk::service

namespace {

// What a line typed in a new Command Prompt comes to, or why there's none.
std::string typed(svc::ShellSessions& shells, const std::string& id, const std::string& account, const std::string& line) {
    shells.handle(1, message(svc::shell_op::open,
                             std::format(R"({{"id":"{}","cols":250,"rows":50,"shell":"cmd","account":"{}"}})", id, account)));
    const auto [op, said] = desk().until(id, [](auto, const auto&) { return true; });
    if (op != svc::shell_op::opened) {
        return said;
    }
    shells.handle(1, message(svc::shell_op::input, std::format(R"({{"id":"{}"}})", id), line + " & echo the-e^nd\r\n"));
    auto seen = desk().until(id, [](auto, const auto& all) { return has(all, "the-end"); }).second;
    shells.handle(1, message(svc::shell_op::close, std::format(R"({{"id":"{}"}})", id)));
    return seen;
}

void what_is_refused(svc::ShellSessions& shells) {
    for (const std::string name : {"SYSTEM", "NT AUTHORITY\\\\SYSTEM", "NETWORK SERVICE", "NT AUTHORITY\\\\LOCAL SERVICE",
                                   "Administrators", "Guest", "DefaultAccount", "nobody is called this"}) {
        const auto said = typed(shells, "not-" + std::to_string(name.size()), "account:" + name, "whoami");
        check(has(said, "no account of that name"), name + " isn't to be had by name", said);
        desk().clear();
    }
    check(has(typed(shells, "what", "password", "whoami"), "doesn't know that account"), "nor what isn't an account");
}

struct Names {
    std::string user;
    std::string administrator;
    std::string off;
    std::string password;  // the user's
};

void shells_as(svc::ShellSessions& shells, const Names& names) {
    shells.handle(1, message(svc::shell_op::list, R"({"id":"list"})"));
    const auto choices = desk().until("list", [](auto, const auto&) { return true; }).second;
    const auto offers = [&](const std::string& name) { return has(choices, std::format(R"("id":"account:{}")", name)); };
    check(offers(names.user) && offers(names.administrator), "both are offered", choices);
    check(!offers(names.off) && !offers("Guest") && !has(choices, R"("id":"system")"), "and nobody they shouldn't be", choices);

    auto seen = typed(shells, "user", "account:" + names.user, "whoami & cd & whoami /groups");
    check(has(seen, "\\" + names.user) && has(seen, "Users\\" + names.user), "a shell is the user's, in their folder", seen);
    check(has(seen, "Medium Mandatory Level"), "with a user's rights", seen);
    seen = typed(shells, "admin", "account:" + names.administrator,
                 "whoami & whoami /groups | findstr S-1-5-32-544 & whoami /groups & mkdir C:\\Windows\\hawk-try");
    check(has(seen, "\\" + names.administrator) && has(seen, "deny only") && has(seen, "Medium Mandatory Level") &&
              has(seen, "denied"),
          "an administrator's isn't elevated", seen);
    check(!fs::exists("C:\\Windows\\hawk-try"), "and changes nothing of Windows'");
    seen = typed(shells, "off", "account:" + names.off, "whoami");
    check(has(seen, "didn't sign"), "one that's turned off gets none", seen);
}

void scripts_as(svc::Access& access, const Names& names, const fs::path& folder) {
    svc::Scripts scripts({.folder = folder}, access);
    scripts.connect({.sender = [](std::uint64_t) { return std::optional(desk().who); },
                     .send = [](std::uint64_t, const svc::ChannelMessage& said) { desk().tell(said); }});
    const auto ran = [&](const std::string& id, const std::string& language, const std::string& script) {
        desk().clear();
        scripts.handle(1, message(svc::script_op::run,
                                  std::format(R"({{"id":"{}","name":"Try","language":"{}","minutes":1,"length":{},"account":"account:{}"}})",
                                              id, language, script.size(), names.user),
                                  script));
        return desk().until(id, [](auto op, const auto& all) {
                         return op == svc::script_op::error || has(all, R"("ended":)");
                     }).second;
    };
    auto seen = ran("cmd", "cmd", "@whoami\r\n@echo %USERPROFILE%\r\n");
    check(has(seen, "\\" + names.user) && has(seen, "Users\\" + names.user) && has(seen, R"("code":0)"),
          "a script is the user's", seen);
    seen = ran("powershell", "powershell", "Get-Item HKCU:\\Environment | Out-Null; \"$env:USERNAME, $HOME\"");
    check(has(seen, names.user + ", C:\\Users\\" + names.user), "and has their settings", seen);
    scripts.disconnect();
}

void files_as(svc::ViewerHub& hub, const Names& names) {
    desk().clear();
    svc::FileTransfers files({.enabled = true}, hub);
    const std::string  account = std::format(R"("account":"account:{}")", names.user);
    const std::string  note = "hello";
    const auto         hash = crypto::base64_encode(crypto::sha256(crypto::as_bytes(note)));
    files.handle(1, message(svc::file_op::offer,
                            std::format(R"({{"id":"f","name":"a note.txt","size":5,"sha256":"{}",{}}})", hash, account)));
    desk().until("f", [](auto, const auto&) { return true; });
    files.handle(1, message(svc::file_op::chunk, std::format(R"({{"id":"f","offset":0,{}}})", account), note));
    auto seen = desk().until("f", [](auto op, const auto&) {
                         return op == svc::file_op::done || op == svc::file_op::error;
                     }).second;
    const fs::path place = fs::path("C:\\Users") / names.user / "Downloads" / "Hawk" / "a note.txt";
    check(fs::exists(place), "a file lands in the user's downloads", seen);
    desk().clear();
    files.handle(1, message(svc::file_op::list, std::format("{{{}}}", account)));
    seen = desk().until("", [](auto op, const auto&) { return op == svc::file_op::listing; }).second;
    check(has(seen, "a note.txt") && has(seen, R"("accounts":[)") && has(seen, names.user), "and is listed", seen);
    desk().clear();
    files.handle(1, message(svc::file_op::list, R"({"account":"system"})"));
    seen = desk().until("", [](auto, const auto&) { return true; }).second;
    check(has(seen, "never SYSTEM"), "SYSTEM has none", seen);
}

// By someone who may only use what they know the password of.
void with_a_password(svc::Access& access, svc::ViewerHub& hub, svc::ShellSessions& shells, const Names& names,
                     const fs::path& folder) {
    const std::string mine = "account:" + names.user;
    svc::SignIns      sign_ins;
    sign_ins.connect(hub);
    int        tries = 0;
    const auto problem = [&](const std::string& account, const std::string& password) {
        const auto id = "try-" + std::to_string(++tries);
        sign_ins.handle(1, svc::SignIns::Channel::shell,
                        message(svc::sign_in_op::sign_in, std::format(R"({{"id":"{}","account":"{}"}})", id, account), password));
        return desk().until(id, [](auto, const auto&) { return true; }).second;
    };
    check(has(typed(shells, "early", mine, "whoami"), "may not open"), "not without the password");
    const auto started = std::chrono::steady_clock::now();
    auto       seen = problem(mine, "not " + names.password);
    check(has(seen, "password is wrong") && std::chrono::steady_clock::now() - started >= std::chrono::seconds(3),
          "a wrong one is refused, after a while", seen);
    seen = problem("account:nobody is called this", names.password);
    check(has(seen, "password is wrong"), "and so is a name there isn't, in the same words", seen);
    check(has(problem("system", names.password), "by its name"), "SYSTEM has none");
    check(has(typed(shells, "still", mine, "whoami"), "may not open"), "none of that opens anything");
    seen = problem(mine, names.password);
    check(has(seen, std::format(R"("account":"{}")", mine)) && !has(seen, "problem"), "the right one is taken", seen);
    seen = typed(shells, "with", mine, "whoami & cd & whoami /groups");
    check(has(seen, "\\" + names.user) && has(seen, "Users\\" + names.user) && has(seen, "Medium Mandatory Level"),
          "and opens a shell of theirs", seen);
    check(has(typed(shells, "other", "account:" + names.administrator, "whoami"), "may not open"), "of nobody else's");
    shells.handle(1, message(svc::shell_op::list, R"({"id":"mine"})"));
    seen = desk().until("mine", [](auto, const auto&) { return true; }).second;
    check(has(seen, std::format(R"("id":"{}")", mine)) && !has(seen, names.administrator), "it's offered now, alone", seen);

    svc::Scripts scripts({.folder = folder}, access);
    scripts.connect({.sender = [](std::uint64_t) { return std::optional(desk().who); },
                     .send = [](std::uint64_t, const svc::ChannelMessage& said) { desk().tell(said); }});
    const std::string script = "@whoami\r\n";
    const auto        header = [&](const std::string& id, const std::string& more) {
        return std::format(R"({{"id":"{}","name":"Try","language":"cmd","minutes":1,"length":{},"account":"{}"{}}})", id,
                                  script.size(), mine, more);
    };
    scripts.handle(1, message(svc::script_op::run, header("run", ""), script));
    seen = desk().until("run", [](auto op, const auto& all) {
                     return op == svc::script_op::error || has(all, R"("ended":)");
                 }).second;
    check(has(seen, "\\" + names.user) && has(seen, R"("code":0)"), "a script runs as them too", seen);
    scripts.handle(1, message(svc::script_op::schedule, header("later", R"(,"when":{"every":"days","days":[1],"hour":3,"minute":0})"), script));
    seen = desk().until("later", [](auto, const auto&) { return true; }).second;
    check(has(seen, "takes its password"), "but not on a schedule", seen);
    scripts.disconnect();

    // With the two above, that's five.
    for (int n = 0; n < 3; ++n) {
        static_cast<void>(problem(mine, "wrong"));
    }
    seen = problem(mine, names.password);
    check(has(seen, "too many"), "after five wrong ones, the right one doesn't help", seen);
    sign_ins.disconnect();
}

void processes_of(const Names& names) {
    auto account = win::account_of(svc::As::named(names.user));
    if (!account.has_value()) {
        check(false, "the user can be signed in", account.error());
        return;
    }
    std::wstring        command = L"cmd.exe /c ping -n 60 127.0.0.1 >nul";
    STARTUPINFOW        startup{};
    PROCESS_INFORMATION process{};
    startup.cb = sizeof(startup);
    startup.lpDesktop = const_cast<wchar_t*>(win::desktop_for(*account, false));
    const BOOL started = CreateProcessAsUserW(account->token.get(), nullptr, command.data(), nullptr, nullptr, FALSE,
                                              CREATE_NO_WINDOW, nullptr, L"C:\\", &startup, &process);
    check(started != FALSE, std::format("a program starts as them ({})", GetLastError()));
    const win::UniqueHandle thread(process.hThread);
    const win::UniqueHandle handle(process.hProcess);
    FILETIME                created{};
    FILETIME                other{};
    GetProcessTimes(handle.get(), &created, &other, &other, &other);
    const auto ticks = (static_cast<std::int64_t>(created.dwHighDateTime) << 32) | created.dwLowDateTime;
    const svc::ProcessTarget target{.pid = process.dwProcessId, .started = (ticks - 116444736000000000LL) / 10000};
    const auto end = [&](const std::string& whose) {
        return svc::end_process(target, svc::Permissions({"health.end@account:" + whose}));
    };
    check(win::plain_owner(handle.get()) == names.user, "it's known whose it is");
    check(!end(names.administrator).ended, "others may not end it");
    const auto ended = end(names.user);
    check(ended.ended, "who may end theirs does", ended.error);
}

}  // namespace

int main(int count, char** given) {
    Home    home;
    Account guest;
    home.share(guest, "terminal.open@any,scripts.run@any,files.see@any,files.send@any");
    desk().who = home.access.who(guest.name).value();

    // The stand-in never looks at a key.
    alignas(svc::MachineKey) std::array<std::byte, sizeof(svc::MachineKey)> no_key{};
    svc::ViewerHub     hub(reinterpret_cast<const svc::MachineKey&>(no_key), "m1", home.access, {}, {});
    svc::ShellSessions shells({.enabled = true}, home.access);
    shells.connect(hub);
    what_is_refused(shells);
    if (count == 5 && win::system_account().token) {
        const Names names{.user = given[1], .administrator = given[2], .off = given[3], .password = given[4]};
        const auto  place = fs::temp_directory_path() / std::format("hawk-accounts-{}", GetCurrentProcessId());
        shells_as(shells, names);
        fs::create_directories(place);
        scripts_as(home.access, names, place / "scripts");
        files_as(hub, names);
        processes_of(names);
        Account other;
        home.share(other, "terminal.open@password,scripts.run@password,scripts.schedule");
        desk().clear();
        desk().who = home.access.who(other.name).value();
        with_a_password(home.access, hub, shells, names, place / "more");
        std::error_code ignored;
        fs::remove_all(place, ignored);
    } else {
        std::printf("skipped: signing accounts in takes SYSTEM, and three of them\n");
    }
    shells.disconnect();
    std::printf("%d failed\n", failures);
    return failures == 0 ? 0 : 1;
}
