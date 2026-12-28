// Runs scripts for viewers that aren't there (service/scripts.hpp), as
// agent/src/scripts.rs's own tests do. As whoever runs this, on this PC.

#include "service/scripts.hpp"

#include <windows.h>

#include <algorithm>
#include <chrono>
#include <condition_variable>
#include <cstdio>
#include <format>
#include <map>
#include <mutex>
#include <string>
#include <string_view>
#include <vector>

namespace {

namespace fs = std::filesystem;
namespace op = hawk::service::script_op;
using hawk::service::ChannelMessage;
using hawk::service::Scripts;
using Sender = hawk::service::ViewerHub::ShellOwner;

int failures = 0;

void check(bool ok, const std::string& what) {
    std::printf("%s %s\n", ok ? "ok    " : "FAILED", what.c_str());
    std::fflush(stdout);
    failures += ok ? 0 : 1;
}

bool has(const std::string& text, std::string_view part) {
    return text.find(part) != std::string::npos;
}

constexpr std::uint64_t kOwner = 0;
constexpr std::uint64_t kShare = 1;
constexpr std::uint64_t kOnce = 2;  // a share for one viewing
constexpr std::uint64_t kGone = 9;

// This PC's viewers, and what they've been told.
struct Desk {
    fs::path                folder;
    std::mutex              mutex;
    std::condition_variable told;
    std::map<std::pair<std::uint64_t, std::string>, std::string> states;
    std::map<std::pair<std::uint64_t, std::string>, std::string> outputs;
    std::map<std::pair<std::uint64_t, std::string>, std::string> errors;
    std::string             listed;
    bool                    share_ended = false;
    bool                    acknowledges = true;
    Scripts*                scripts = nullptr;

    static std::string id_of(const std::string& header) {
        const auto from = header.find("\"id\":\"") + 6;
        return header.substr(from, header.find('"', from) - from);
    }

    void send(std::uint64_t viewer, const ChannelMessage& message) {
        const std::string   id = id_of(message.header);
        const std::string   data(reinterpret_cast<const char*>(message.data.data()), message.data.size());
        std::uint64_t       received = 0;
        {
            const std::lock_guard lock(mutex);
            if (message.op == op::state) {
                states[{viewer, id}] = message.header;
            } else if (message.op == op::output) {
                outputs[{viewer, id}] += data;
                const auto offset = message.header.find("\"offset\":") + 9;
                received = std::stoull(message.header.substr(offset)) + data.size();
            } else if (message.op == op::error) {
                errors[{viewer, id}] = message.header;
            } else if (message.op == op::listed) {
                listed += data;
            }
        }
        told.notify_all();
        if (received > 0 && acknowledges) {
            ask(viewer, op::ack, std::format(R"({{"id":"{}","received":{}}})", id, received));
        }
    }

    void ask(std::uint64_t viewer, std::uint8_t what, std::string header, std::string_view data = {}) const {
        const auto     bytes = std::as_bytes(std::span(data));
        ChannelMessage message{.op = what, .header = std::move(header), .data = {}};
        message.data.assign(bytes.begin(), bytes.end());
        scripts->handle(viewer, std::move(message));
    }

    void run(std::uint64_t viewer, const std::string& id, const std::string& language, const std::string& script,
             const std::string& more = "") const {
        ask(viewer, op::run,
            std::format(R"({{"id":"{}","name":"a test","language":"{}","minutes":1,"length":{}{}}})", id, language,
                        script.size(), more),
            script);
    }

    template <typename Predicate>
    bool wait(Predicate predicate, int seconds = 30) {
        std::unique_lock lock(mutex);
        return told.wait_for(lock, std::chrono::seconds(seconds), predicate);
    }

    // Its last state, once it's `state`.
    std::string until(std::uint64_t viewer, const std::string& id, std::string_view state) {
        const std::string wanted = std::format(R"("state":"{}")", state);
        const bool        came = wait([&] { return has(states[{viewer, id}], wanted); });
        const std::lock_guard lock(mutex);
        return came ? states[{viewer, id}] : std::string{};
    }

    std::string printed(std::uint64_t viewer, const std::string& id) {
        const std::lock_guard lock(mutex);
        return outputs[{viewer, id}];
    }

    std::string refused(std::uint64_t viewer, const std::string& id) {
        wait([&] { return errors.contains({viewer, id}); }, 5);
        const std::lock_guard lock(mutex);
        return errors[{viewer, id}];
    }

    void open(Scripts& opened) {
        scripts = &opened;
        opened.connect({
            .sender = [](std::uint64_t viewer) -> std::optional<Sender> {
                if (viewer == kGone) {
                    return std::nullopt;
                }
                return Sender{.key = viewer == kOwner ? "owner" : "share",
                              .grant_issued = viewer == kOwner ? 0 : 1,
                              .not_after = std::nullopt,
                              .single_view = viewer == kOnce};
            },
            .is_owner = [](std::uint64_t viewer) { return viewer == kOwner; },
            .may_keep = [this](const Sender& sender) {
                const std::lock_guard lock(mutex);
                return sender.key == "owner" || !share_ended;
            },
            .send = [this](std::uint64_t viewer, const ChannelMessage& message) { send(viewer, message); },
        });
    }
};

void batch(Desk& desk) {
    desk.run(kOwner, "hello", "cmd", "echo hello\necho oops 1>&2\ngoto end\necho no\n:end\nexit /b 3\n");
    const auto state = desk.until(kOwner, "hello", "done");
    const auto printed = desk.printed(kOwner, "hello");
    check(has(state, R"("code":3)"), "a batch file's exit code: " + state);
    check(has(printed, "hello") && has(printed, "oops") && !has(printed, "no") && !has(printed, "echo"),
          "what it printed, and errors with it: " + printed);
    check(has(state, R"("mine":true)") && has(state, R"("from":0)"), "whose it is, and where its output starts");

    // Sent twice, it runs once.
    desk.run(kOwner, "hello", "cmd", "echo again\n");
    desk.ask(kOwner, op::watch, R"({"id":"hello","offset":0})");
    Sleep(300);
    check(!has(desk.printed(kOwner, "hello"), "again"), "sent twice, it runs once");
}

void powershell(Desk& desk, const std::string& language) {
    desk.run(kOwner, language, language,
             "# \xC3\xA9t\xC3\xA9\nWrite-Output \"caf\xC3\xA9 $((1..3) -join ',')\"\n"
             "[Console]::Error.WriteLine('it''s wrong')\nexit 7\n");
    const auto state = desk.until(kOwner, language, "done");
    const auto printed = desk.printed(kOwner, language);
    check(has(state, R"("code":7)"), language + "'s exit code: " + state);
    check(has(printed, "caf\xC3\xA9 1,2,3") && has(printed, "it's wrong"), "what it printed, in UTF-8: " + printed);

    desk.run(kOwner, language + "-throws", language, "Write-Output one\nthrow 'no good'\nWrite-Output two\n");
    const auto thrown = desk.until(kOwner, language + "-throws", "done");
    check(has(thrown, R"("code":1)") && has(desk.printed(kOwner, language + "-throws"), "no good") &&
              !has(desk.printed(kOwner, language + "-throws"), "two"),
          "an error that ends it: " + thrown);

    desk.run(kOwner, language + "-broken", language, "if (1 {\n");
    const auto broken = desk.until(kOwner, language + "-broken", "done");
    check(has(broken, R"("code":1)") && !desk.printed(kOwner, language + "-broken").empty(),
          "one that doesn't parse says why: " + desk.printed(kOwner, language + "-broken"));

    desk.run(kOwner, language + "-native", language, "cmd /c exit 5\n");
    check(has(desk.until(kOwner, language + "-native", "done"), R"("code":5)"), "the exit code of the last program");
}

void stopping(Desk& desk) {
    // It starts another, which has to go with it.
    const std::string marker = (desk.folder.parent_path() / "still-here.txt").string();
    desk.run(kOwner, "long", "cmd",
             "echo started\nstart /b cmd /c \"ping -n 4 127.0.0.1 >nul & echo x>" + marker +
                 "\"\nping -n 60 127.0.0.1 >nul\n");
    check(desk.wait([&] { return has(desk.outputs[{kOwner, "long"}], "started"); }), "output comes as it's printed");
    desk.run(kOwner, "next", "cmd", "echo next\n");
    check(!desk.until(kOwner, "next", "waiting").empty(), "the next one waits");
    desk.ask(kOwner, op::stop, R"({"id":"long"})");
    check(!desk.until(kOwner, "long", "stopped").empty(), "it's stopped");
    check(!desk.until(kOwner, "next", "done").empty(), "and the next one runs");
    Sleep(4500);
    check(!fs::exists(marker), "with everything it started");
}

void who_may(Desk& desk) {
    desk.run(kOnce, "once", "cmd", "echo hi\n");
    check(has(desk.refused(kOnce, "once"), "one viewing"), "not a share for one viewing");
    desk.run(kGone, "gone", "cmd", "echo hi\n");
    desk.run(kOwner, "linux", "shell", "echo hi\n");
    check(has(desk.refused(kOwner, "linux"), "that kind"), "not a kind it doesn't run");
    desk.run(kOwner, "system", "cmd", "echo hi\n", R"(,"account":"system")");
    check(has(desk.refused(kOwner, "system"), "SYSTEM"), "not as SYSTEM unless the config says so");
    desk.ask(kShare, op::watch, R"({"id":"hello","offset":0})");
    check(has(desk.refused(kShare, "hello"), "doesn't have"), "a share doesn't see the owner's");

    desk.run(kShare, "theirs", "cmd", "echo mine\nping -n 60 127.0.0.1 >nul\n");
    desk.until(kShare, "theirs", "running");
    desk.ask(kOwner, op::watch, R"({"id":"theirs","offset":0})");
    check(has(desk.until(kOwner, "theirs", "running"), R"("mine":false)"), "the owner sees a share's");
    {
        const std::lock_guard lock(desk.mutex);
        desk.share_ended = true;
    }
    check(has(desk.until(kShare, "theirs", "stopped"), "access"), "which ends with the share");
}

void a_lot(Desk& desk) {
    desk.acknowledges = false;
    desk.run(kOwner, "lots", "cmd", "for /l %%i in (1,1,12000) do echo %%i ........................................\n");
    desk.until(kOwner, "lots", "done");
    const auto behind = desk.printed(kOwner, "lots").size();
    check(behind > 0 && behind <= 160 * 1024, std::format("no more than was asked for: {} bytes", behind));
    desk.acknowledges = true;
    desk.scripts->drop_viewer(kOwner);
    {
        const std::lock_guard lock(desk.mutex);
        desk.outputs.clear();
    }
    desk.ask(kOwner, op::watch, R"({"id":"lots","offset":0})");
    check(desk.wait([&] { return has(desk.outputs[{kOwner, "lots"}], "12000 ..."); }, 10), "the end of it is kept");
    const auto kept = desk.printed(kOwner, "lots").size();
    check(kept == 256 * 1024, std::format("and no more than that: {} bytes", kept));
}

}  // namespace

int main() {
    std::array<wchar_t, MAX_PATH> temporary{};
    GetTempPathW(static_cast<DWORD>(temporary.size()), temporary.data());
    const fs::path place = fs::path(temporary.data()) / std::format("hawk-scripts-{}", GetCurrentProcessId());
    fs::create_directories(place);
    const auto started = std::chrono::steady_clock::now();

    Desk desk;
    desk.folder = place / "scripts";
    const auto languages = hawk::service::script_languages();
    // Wine has one that does nothing.
    const bool wine = GetProcAddress(GetModuleHandleW(L"ntdll.dll"), "wine_get_version") != nullptr;
    {
        Scripts scripts({.folder = desk.folder, .as_self = true});
        desk.open(scripts);
        batch(desk);
        check(wine || std::ranges::find(languages, "powershell") != languages.end(), "PowerShell is found");
        for (const auto& language : languages) {
            if (language != "cmd" && !wine) {
                powershell(desk, language);
            }
        }
        stopping(desk);
        who_may(desk);
        a_lot(desk);
        for (const auto& entry : fs::directory_iterator(desk.folder)) {
            check(!entry.is_directory(), "no script is left behind");
        }
        desk.run(kOwner, "cut-short", "cmd", "echo started\nping -n 60 127.0.0.1 >nul\n");
        desk.wait([&] { return has(desk.outputs[{kOwner, "cut-short"}], "started"); });
        scripts.disconnect();
    }
    {
        // Another service, later.
        Scripts scripts({.folder = desk.folder, .as_self = true});
        desk.open(scripts);
        desk.ask(kOwner, op::watch, R"({"id":"cut-short","offset":0})");
        check(!desk.until(kOwner, "cut-short", "interrupted").empty(), "one that was running was interrupted");
        desk.ask(kOwner, op::watch, R"({"id":"hello","offset":0})");
        check(has(desk.until(kOwner, "hello", "done"), R"("code":3)"), "and the rest are remembered");
        desk.ask(kOwner, op::runs, R"({"id":"list"})");
        check(desk.wait([&] { return has(desk.listed, "\"hello\"") && has(desk.listed, "\"theirs\""); }, 5), "and listed");
        scripts.disconnect();
    }
    std::error_code ignored;
    fs::remove_all(place, ignored);
    const auto took = std::chrono::duration_cast<std::chrono::seconds>(std::chrono::steady_clock::now() - started);
    std::printf("%d failed, in %lld s\n", failures, static_cast<long long>(took.count()));
    return failures == 0 ? 0 : 1;
}
