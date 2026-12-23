#include "shell.hpp"

// The pseudoconsole API (Windows 10 1809) is only declared for that target
// or later; set it before any Windows header is included.
#undef _WIN32_WINNT
#define _WIN32_WINNT 0x0A00  // NOLINT
#undef NTDDI_VERSION
#define NTDDI_VERSION 0x0A000006  // NTDDI_WIN10_RS5

#include "shell_history.hpp"
#include "win_util.hpp"

#include <windows.h>
#include <shlobj.h>
#include <userenv.h>

#include <glaze/glaze.hpp>
#include <spdlog/spdlog.h>

#include <algorithm>
#include <array>
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstdint>
#include <deque>
#include <expected>
#include <format>
#include <future>
#include <map>
#include <memory>
#include <mutex>
#include <optional>
#include <span>
#include <string>
#include <string_view>
#include <thread>
#include <utility>
#include <variant>
#include <vector>

#ifndef PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE
#define PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE 0x00020016
#endif

namespace hawk::service {

namespace {

using win::UniqueHandle;
using win::to_utf8;
using win::to_wide;
using win::user_token;

// The most terminal bytes in one message, and how much output may be
// unacknowledged before the shell's output stops being read.
constexpr std::size_t kChunkSize = 16 * 1024;
constexpr std::uint64_t kWindow = 256 * 1024;
// What's kept of the output for a viewer coming back: under the window, so
// it goes out in one go.
constexpr std::size_t kHistory = 192 * 1024;
// Counting the ones running without a viewer.
constexpr std::size_t kMaxPerAccount = 4;
constexpr std::size_t kMaxShells = 8;
constexpr std::size_t kMaxIdLength = 40;
constexpr int kMaxCols = 1000;
constexpr int kMaxRows = 500;

struct RequestHeader {
    std::string   id;
    int           cols = 0;
    int           rows = 0;
    std::uint64_t received = 0;
    // open: one of the choices; all left out for the configured command.
    std::optional<std::string> shell;
    std::optional<std::string> account;
    std::optional<int>         bits;
    bool                       keep = false;  // it knows how to attach again
};

struct ReplyHeader {
    std::string                  id;
    std::optional<std::uint64_t> offset;
    std::optional<std::uint32_t> code;
    std::optional<std::string>   message;
    std::optional<int>           cols;
    std::optional<int>           rows;
    std::optional<std::uint64_t> length;
};

// One shell a viewer could open.
struct ShellChoice {
    std::string              id;
    std::string              name;
    std::vector<std::string> accounts;
    std::vector<int>         bits;  // empty: whatever the command is
};

// One of the account's shells that's still running, or ended unseen.
struct RunningShell {
    std::string        id;
    std::string        name;
    std::string        account;
    std::optional<int> bits;
    bool               attached = false;  // someone has it open
};

struct Choices {
    std::optional<std::string> user;  // who is signed in
    std::vector<ShellChoice>   shells;
    std::vector<RunningShell>  running;
    std::uint32_t              keep_minutes = 0;
};

}  // namespace

}  // namespace hawk::service

template <>
struct glz::meta<hawk::service::RequestHeader> {
    using T                     = hawk::service::RequestHeader;
    static constexpr auto value = object("id", &T::id, "cols", &T::cols, "rows", &T::rows, "received", &T::received,
                                         "shell", &T::shell, "account", &T::account, "bits", &T::bits, "keep", &T::keep);
};

template <>
struct glz::meta<hawk::service::ShellChoice> {
    using T                     = hawk::service::ShellChoice;
    static constexpr auto value =
        object("id", &T::id, "name", &T::name, "accounts", &T::accounts, "bits", &T::bits);
};

template <>
struct glz::meta<hawk::service::Choices> {
    using T                     = hawk::service::Choices;
    static constexpr auto value = object("user", &T::user, "shells", &T::shells, "running", &T::running,
                                         "keep_minutes", &T::keep_minutes);
};

template <>
struct glz::meta<hawk::service::RunningShell> {
    using T                     = hawk::service::RunningShell;
    static constexpr auto value = object("id", &T::id, "name", &T::name, "account", &T::account, "bits", &T::bits,
                                         "attached", &T::attached);
};

template <>
struct glz::meta<hawk::service::ReplyHeader> {
    using T                     = hawk::service::ReplyHeader;
    static constexpr auto value =
        object("id", &T::id, "offset", &T::offset, "code", &T::code, "message", &T::message, "cols",
               &T::cols, "rows", &T::rows, "length", &T::length);
};

namespace hawk::service {

namespace {

[[nodiscard]] bool is_valid_id(std::string_view id) {
    return !id.empty() && id.size() <= kMaxIdLength && std::ranges::all_of(id, [](char c) {
        return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '-';
    });
}

[[nodiscard]] COORD console_size(int cols, int rows) {
    return COORD{.X = static_cast<SHORT>(std::clamp(cols, 1, kMaxCols)),
                 .Y = static_cast<SHORT>(std::clamp(rows, 1, kMaxRows))};
}

// "DOMAIN\\user" for a token, for the log; empty if it can't be told. Also
// how a SYSTEM token is told from a user's, so neither passes for the other.
struct AccountInfo {
    std::string name;
    bool        system = true;
};

[[nodiscard]] AccountInfo describe(HANDLE token) {
    DWORD size = 0;
    GetTokenInformation(token, TokenUser, nullptr, 0, &size);
    std::vector<std::byte> buffer(size);
    if (size == 0 || GetTokenInformation(token, TokenUser, buffer.data(), size, &size) == FALSE) {
        return {};
    }
    PSID sid = reinterpret_cast<TOKEN_USER*>(buffer.data())->User.Sid;
    AccountInfo user{.name = {}, .system = IsWellKnownSid(sid, WinLocalSystemSid) != FALSE};
    std::array<wchar_t, 256> name{};
    std::array<wchar_t, 256> domain{};
    auto                     name_size = static_cast<DWORD>(name.size());
    auto                     domain_size = static_cast<DWORD>(domain.size());
    SID_NAME_USE             use{};
    if (LookupAccountSidW(nullptr, sid, name.data(), &name_size, domain.data(), &domain_size, &use) != FALSE) {
        user.name = to_utf8(std::wstring(domain.data()) + L"\\" + name.data());
    }
    return user;
}

constexpr std::string_view kConfigured = "default";
constexpr std::string_view kConfiguredName = "Machine's default";
constexpr std::string_view kAccountUser = "user";
constexpr std::string_view kAccountSystem = "system";

// The shells a viewer can choose besides the configured command.
struct KnownShell {
    std::string_view  id;
    std::string_view  name;
    std::wstring_view path;  // under the system or the Program Files folder
    bool              in_system = true;
    std::wstring_view arguments;
};

constexpr std::array kKnownShells{
    KnownShell{.id = "powershell",
               .name = "Windows PowerShell",
               .path = L"\\WindowsPowerShell\\v1.0\\powershell.exe",
               .arguments = L" -NoLogo"},
    KnownShell{.id = "pwsh",
               .name = "PowerShell 7",
               .path = L"\\PowerShell\\7\\pwsh.exe",
               .in_system = false,
               .arguments = L" -NoLogo"},
    KnownShell{.id = "cmd", .name = "Command Prompt", .path = L"\\cmd.exe", .arguments = L""},
};

[[nodiscard]] std::wstring system_directory(int bits) {
    std::array<wchar_t, MAX_PATH> path{};
    const auto                    size = static_cast<UINT>(path.size());
    const UINT length = bits == 64 ? GetSystemDirectoryW(path.data(), size) : GetSystemWow64DirectoryW(path.data(), size);
    return length > 0 && length < size ? std::wstring(path.data(), length) : std::wstring{};
}

[[nodiscard]] std::wstring program_files(int bits) {
    PWSTR        raw = nullptr;
    std::wstring path;
    if (SUCCEEDED(SHGetKnownFolderPath(bits == 64 ? FOLDERID_ProgramFilesX64 : FOLDERID_ProgramFilesX86,
                                       KF_FLAG_DEFAULT, nullptr, &raw))) {
        path = raw;
    }
    CoTaskMemFree(raw);
    return path;
}

// Where this build of it is installed; empty if it isn't.
[[nodiscard]] std::wstring find_shell(const KnownShell& shell, int bits) {
    std::wstring path = shell.in_system ? system_directory(bits) : program_files(bits);
    if (path.empty()) {
        return {};
    }
    path += shell.path;
    const DWORD attributes = GetFileAttributesW(path.c_str());
    return attributes != INVALID_FILE_ATTRIBUTES && (attributes & FILE_ATTRIBUTE_DIRECTORY) == 0 ? path
                                                                                                 : std::wstring{};
}

// The logged-on user's token, or empty: nobody is, or it's SYSTEM's own,
// which must never pass for a user's.
struct Account {
    UniqueHandle token;
    std::string  name;
};

[[nodiscard]] Account signed_in_user() {
    Account account{.token = user_token(), .name = {}};
    if (account.token) {
        auto info = describe(account.token.get());
        if (info.system) {
            return {};
        }
        account.name = std::move(info.name);
    }
    return account;
}

// A copy of the service's own token, or empty if that isn't SYSTEM's.
[[nodiscard]] Account system_account() {
    HANDLE raw = nullptr;
    if (OpenProcessToken(GetCurrentProcess(), TOKEN_DUPLICATE | TOKEN_QUERY, &raw) == FALSE) {
        return {};
    }
    const UniqueHandle self(raw);
    auto               info = describe(self.get());
    HANDLE             copy = nullptr;
    if (info.name.empty() || !info.system ||
        DuplicateTokenEx(self.get(), TOKEN_ALL_ACCESS, nullptr, SecurityIdentification, TokenPrimary, &copy) == FALSE) {
        return {};
    }
    return Account{.token = UniqueHandle(copy), .name = std::move(info.name)};
}

// What to start, and as whom.
struct Launch {
    Account      account;
    bool         system = false;
    std::wstring application;  // full path; empty to find it from the command line
    std::wstring command_line;
    std::string  label;  // for the log and errors
    std::string  name;   // for the viewer, who may not read the config
    std::optional<int> bits;
};

// One running shell. Its output is read on a thread of its own, which
// pauses while the window is full; a second thread waits for the process
// to exit and then closes the pseudoconsole, which is what lets the output
// pipe reach its end once the last of the output is read.
struct Shell {
    std::string           id;
    std::string           name;
    std::optional<int>    bits;
    bool                  system = false;

    // Worker thread only.
    ViewerHub::ShellOwner owner;
    bool                  keep = false;  // goes on without a viewer
    COORD                 size{};
    std::chrono::steady_clock::time_point detached_at;

    HPCON         console = nullptr;
    UniqueHandle  input;   // what we write keystrokes to
    UniqueHandle  output;  // what we read the terminal from
    UniqueHandle  process;
    UniqueHandle  job;
    UniqueHandle  stop;  // manual-reset; set when the viewer closes it

    // Held from numbering output to sending it, so that what a viewer missed
    // goes out before anything newer. Taken before `mutex`.
    std::mutex              send_mutex;

    std::mutex              mutex;
    std::condition_variable window_open;
    // Written by the worker alone. No number stands for nobody: the relay
    // counts its viewers from 0.
    std::optional<std::uint64_t> viewer;
    ShellHistory            history{kHistory};
    std::optional<DWORD>    ended;             // its exit code
    bool                    reported = false;  // and a viewer was told
    std::uint64_t           sent = 0;
    std::uint64_t           acked = 0;
    bool                    closing = false;  // drain and discard: nobody is listening

    std::atomic<bool>     console_closed{false};
    std::atomic<bool>     finished{false};
    std::uint64_t         bytes_in = 0;
    std::atomic<std::uint64_t> bytes_out{0};
    std::chrono::steady_clock::time_point started = std::chrono::steady_clock::now();

    std::jthread reader;
    std::jthread waiter;

    Shell() = default;
    Shell(const Shell&) = delete;
    Shell& operator=(const Shell&) = delete;
    Shell(Shell&&) = delete;
    Shell& operator=(Shell&&) = delete;

    ~Shell() {
        shut();
        if (waiter.joinable()) {
            waiter.join();
        }
        if (reader.joinable()) {
            reader.join();
        }
        close_console();
    }

    void close_console() {
        if (!console_closed.exchange(true) && console != nullptr) {
            ClosePseudoConsole(console);
        }
    }

    // Ends it from our side: everything it started is killed, and its
    // output is drained without being sent.
    void shut() {
        {
            const std::lock_guard lock(mutex);
            closing = true;
        }
        window_open.notify_all();
        if (stop) {
            SetEvent(stop.get());
        }
        if (job) {
            TerminateJobObject(job.get(), 1);
        }
    }
};

struct Request {
    std::uint64_t  viewer = 0;
    ChannelMessage message;
};

struct Drop {
    std::uint64_t viewer = 0;
};

struct HubChange {
    ViewerHub*          hub = nullptr;
    std::promise<void>* done = nullptr;
};

using Event = std::variant<Request, Drop, HubChange>;

}  // namespace

struct ShellSessions::Impl {
    ShellConfig config;

    // Changed by the worker alone, under the mutex; the shells' readers send
    // through it under the same.
    std::mutex hub_mutex;
    ViewerHub* hub = nullptr;

    std::mutex              mutex;
    std::condition_variable wake;
    std::deque<Event>       queue;
    bool                    stopping = false;

    // Worker thread only. By account and the id its dashboard gave.
    std::map<std::pair<std::string, std::string>, std::unique_ptr<Shell>> shells;

    std::jthread worker;

    explicit Impl(ShellConfig shell_config) : config(std::move(shell_config)) {
        worker = std::jthread([this] { run(); });
    }

    ~Impl() {
        {
            const std::lock_guard lock(mutex);
            stopping = true;
        }
        wake.notify_all();
        worker.join();
    }

    Impl(const Impl&) = delete;
    Impl& operator=(const Impl&) = delete;
    Impl(Impl&&) = delete;
    Impl& operator=(Impl&&) = delete;

    void push(Event event) {
        {
            const std::lock_guard lock(mutex);
            queue.push_back(std::move(event));
        }
        wake.notify_one();
    }

    void run() {
        for (;;) {
            std::deque<Event> events;
            {
                std::unique_lock lock(mutex);
                // Woken for requests; otherwise now and then, to reap shells
                // that ended on their own.
                wake.wait_for(lock, std::chrono::milliseconds(500), [this] { return stopping || !queue.empty(); });
                if (stopping) {
                    break;
                }
                std::swap(events, queue);
            }
            for (auto& event : events) {
                if (auto* request = std::get_if<Request>(&event)) {
                    serve(request->viewer, request->message);
                } else if (auto* drop = std::get_if<Drop>(&event)) {
                    release([viewer = drop->viewer](const Shell& shell) { return shell.viewer == viewer; });
                } else {
                    change_hub(std::get<HubChange>(event));
                }
            }
            reap();
        }
        for (auto& [key, shell] : shells) {
            log_closed(*shell);
        }
        shells.clear();
    }

    void reply(std::uint64_t viewer, std::uint8_t op, const ReplyHeader& header, std::span<const std::byte> data = {}) {
        auto json = glz::write_json(header);
        const std::lock_guard lock(hub_mutex);
        if (hub != nullptr) {
            hub->send_shell(viewer,
                            ChannelMessage{.op = op, .header = json.value_or("{}"), .data = {data.begin(), data.end()}});
        }
    }

    // Worker thread only.
    [[nodiscard]] std::string fingerprint_of(std::uint64_t viewer) {
        return hub != nullptr ? hub->fingerprint_of(viewer) : std::string{};
    }

    void change_hub(const HubChange& change) {
        // Another connection numbers its viewers anew.
        release([](const Shell& shell) { return shell.viewer.has_value(); });
        {
            const std::lock_guard lock(hub_mutex);
            hub = change.hub;
        }
        change.done->set_value();
    }

    void set_hub(ViewerHub* next) {
        std::promise<void> done;
        push(HubChange{.hub = next, .done = &done});
        done.get_future().wait();
    }

    // The viewers of these are gone.
    template <typename Predicate>
    void release(Predicate predicate) {
        for (auto it = shells.begin(); it != shells.end();) {
            Shell& shell = *it->second;
            if (!predicate(shell)) {
                ++it;
                continue;
            }
            if (!shell.keep) {
                log_closed(shell);
                it = shells.erase(it);
                continue;
            }
            spdlog::info("shell: viewer {} left its {} running, for up to {} min", *shell.viewer, shell.name,
                         config.keep_minutes);
            {
                const std::lock_guard lock(shell.mutex);
                shell.viewer.reset();
                shell.sent = shell.acked = 0;
            }
            shell.detached_at = std::chrono::steady_clock::now();
            shell.window_open.notify_all();  // nobody to wait for
            ++it;
        }
    }

    void fail(std::uint64_t viewer, const std::string& id, std::string message) {
        spdlog::info("shell: viewer {} ({}): {}", viewer, fingerprint_of(viewer), message);
        reply(viewer, shell_op::error, ReplyHeader{.id = id, .message = std::move(message)});
    }

    void serve(std::uint64_t viewer, const ChannelMessage& message) {
        RequestHeader header;
        if (glz::read<glz::opts{.error_on_unknown_keys = false}>(header, message.header) || !is_valid_id(header.id)) {
            return;
        }
        // It may have left since: then it has no shells to act on.
        const auto owner = hub != nullptr ? hub->shell_owner(viewer) : std::nullopt;
        if (!owner.has_value()) {
            return;
        }
        if (message.op == shell_op::open) {
            open(viewer, *owner, header);
            return;
        }
        if (message.op == shell_op::list) {
            list(viewer, *owner, header.id);
            return;
        }
        const auto found = shells.find(std::pair{owner->key, header.id});
        if (found == shells.end()) {
            if (message.op == shell_op::attach) {
                fail(viewer, header.id, "that shell has ended");
            }
            return;
        }
        Shell& shell = *found->second;
        if (message.op == shell_op::attach) {
            attach(viewer, *owner, shell);
            return;
        }
        // Another viewer of the same account has it: only closing it is
        // still this one's to ask, as it is for one nobody has open.
        if (shell.viewer != viewer && message.op != shell_op::close) {
            return;
        }
        switch (message.op) {
            case shell_op::input:
                write_input(shell, message.data);
                break;
            case shell_op::resize:
                shell.size = console_size(header.cols, header.rows);
                ResizePseudoConsole(shell.console, shell.size);
                break;
            case shell_op::ack: {
                {
                    const std::lock_guard lock(shell.mutex);
                    shell.acked = std::clamp(header.received, shell.acked, shell.sent);
                }
                shell.window_open.notify_all();
                break;
            }
            case shell_op::close:
                if (shell.viewer.has_value() && shell.viewer != viewer) {
                    reply(*shell.viewer, shell_op::exited, ReplyHeader{.id = shell.id, .code = 1});
                }
                log_closed(shell);
                shells.erase(found);  // shuts it down
                break;
            default:
                break;
        }
    }

    void write_input(Shell& shell, std::span<const std::byte> data) {
        if (data.size() > kChunkSize) {
            return;
        }
        shell.bytes_in += data.size();
        while (!data.empty()) {
            DWORD written = 0;
            if (WriteFile(shell.input.get(), data.data(), static_cast<DWORD>(data.size()), &written, nullptr) == FALSE ||
                written == 0) {
                return;  // it's exiting; the reader reports that
            }
            data = data.subspan(written);
        }
    }

    // Both the config and the viewer's role have to allow it. Asked again
    // for every shell: what the dashboard was told doesn't count.
    [[nodiscard]] bool may_open_system(std::uint64_t viewer) { return config.system && hub->may_open_system_shell(viewer); }

    // Gives a running shell to this viewer, with what it missed.
    void attach(std::uint64_t viewer, const ViewerHub::ShellOwner& owner, Shell& shell) {
        if (shell.system && !may_open_system(viewer)) {
            fail(viewer, shell.id, "the machine doesn't allow shells as SYSTEM");
            return;
        }
        const std::lock_guard sending(shell.send_mutex);
        std::string           missed;
        std::optional<std::uint64_t> previous;
        std::optional<DWORD>  ended;
        bool                  truncated = false;
        {
            const std::lock_guard lock(shell.mutex);
            previous = std::exchange(shell.viewer, viewer);
            missed = shell.history.replay();
            truncated = shell.history.truncated();
            shell.sent = missed.size();
            shell.acked = 0;
            ended = shell.ended;
            shell.reported = ended.has_value();
        }
        shell.owner = owner;  // a renewed share's dates, too
        shell.window_open.notify_all();
        if (previous.has_value() && previous != viewer) {
            reply(*previous, shell_op::detached, ReplyHeader{.id = shell.id});
        }
        spdlog::info("shell: viewer {} ({}) came back to its {}", viewer, fingerprint_of(viewer), shell.name);
        reply(viewer, shell_op::attached,
              ReplyHeader{.id = shell.id, .cols = shell.size.X, .rows = shell.size.Y, .length = missed.size()});
        const auto bytes = std::as_bytes(std::span(missed));
        for (std::size_t offset = 0; offset < bytes.size(); offset += kChunkSize) {
            reply(viewer, shell_op::output, ReplyHeader{.id = shell.id, .offset = offset},
                  bytes.subspan(offset, std::min(kChunkSize, bytes.size() - offset)));
        }
        if (ended.has_value()) {
            reply(viewer, shell_op::exited, ReplyHeader{.id = shell.id, .code = *ended});
        } else if (truncated) {
            // Part of the picture may be missing: a full-screen program
            // draws all of it again when its window changes size.
            const COORD nudged{.X = shell.size.X, .Y = static_cast<SHORT>(std::max(1, shell.size.Y - 1))};
            ResizePseudoConsole(shell.console, nudged);
            std::this_thread::sleep_for(std::chrono::milliseconds(100));
            ResizePseudoConsole(shell.console, shell.size);
        }
    }

    void list(std::uint64_t viewer, const ViewerHub::ShellOwner& owner, const std::string& id) {
        const auto user = signed_in_user();
        Choices    choices{.user = {}, .shells = {}, .running = {}, .keep_minutes = config.keep_minutes};
        for (const auto& [key, shell] : shells) {
            if (key.first == owner.key) {
                choices.running.push_back(
                    RunningShell{.id = shell->id,
                                 .name = shell->name,
                                 .account = std::string(shell->system ? kAccountSystem : kAccountUser),
                                 .bits = shell->bits,
                                 .attached = shell->viewer.has_value() && shell->viewer != viewer});
            }
        }
        if (user.token) {
            choices.user = user.name;
            choices.shells.push_back(ShellChoice{.id = std::string(kConfigured),
                                                 .name = std::string(kConfiguredName),
                                                 .accounts = {std::string(kAccountUser)},
                                                 .bits = {}});
        }
        std::vector<std::string> accounts;
        if (user.token) {
            accounts.emplace_back(kAccountUser);
        }
        if (may_open_system(viewer) && system_account().token) {
            accounts.emplace_back(kAccountSystem);
        }
        for (const auto& known : kKnownShells) {
            ShellChoice choice{
                .id = std::string(known.id), .name = std::string(known.name), .accounts = accounts, .bits = {}};
            for (const int bits : {64, 32}) {
                if (!find_shell(known, bits).empty()) {
                    choice.bits.push_back(bits);
                }
            }
            if (!choice.bits.empty() && !accounts.empty()) {
                choices.shells.push_back(std::move(choice));
            }
        }
        const auto json = glz::write_json(choices).value_or("{}");
        reply(viewer, shell_op::choices, ReplyHeader{.id = id}, std::as_bytes(std::span(json)));
    }

    // What `open` asked for, if this viewer may have it.
    [[nodiscard]] std::expected<Launch, std::string> resolve(std::uint64_t viewer, const RequestHeader& header) {
        Launch     launch;
        const auto account = header.account.value_or(std::string(kAccountUser));
        const auto wanted = header.shell.value_or(std::string(kConfigured));
        if (account != kAccountUser && account != kAccountSystem) {
            return std::unexpected("the machine doesn't know that account");
        }
        launch.system = account == kAccountSystem;

        if (wanted == kConfigured) {
            if (launch.system) {
                return std::unexpected("the machine's default command doesn't run as SYSTEM; choose a shell");
            }
            auto command = to_wide(config.command);
            if (!command.has_value()) {
                return std::unexpected("the configured shell command isn't valid text");
            }
            launch.command_line = std::move(*command);
            launch.label = config.command;
            launch.name = kConfiguredName;
        } else {
            const auto* known = std::ranges::find(kKnownShells, std::string_view(wanted), &KnownShell::id);
            if (known == kKnownShells.end()) {
                return std::unexpected("the machine doesn't know that shell");
            }
            const int bits = header.bits.value_or(64);
            if (bits != 64 && bits != 32) {
                return std::unexpected("a shell is 64- or 32-bit");
            }
            launch.label = std::format("{} ({}-bit)", known->name, bits);
            launch.name = known->name;
            launch.bits = bits;
            launch.application = find_shell(*known, bits);
            if (launch.application.empty()) {
                return std::unexpected(std::format("{} isn't installed on the machine", launch.label));
            }
            launch.command_line = std::format(L"\"{}\"{}", launch.application, known->arguments);
        }

        if (launch.system) {
            if (!may_open_system(viewer)) {
                return std::unexpected(config.system ? "only the machine's owner can open a shell as SYSTEM"
                                                     : "the machine's config doesn't allow shells as SYSTEM");
            }
            launch.account = system_account();
            if (!launch.account.token) {
                return std::unexpected("the machine's service isn't running as SYSTEM");
            }
        } else {
            launch.account = signed_in_user();
            if (!launch.account.token) {
                return std::unexpected("nobody is logged on to the machine");
            }
        }
        return launch;
    }

    void open(std::uint64_t viewer, const ViewerHub::ShellOwner& owner, const RequestHeader& header) {
        const auto key = std::pair{owner.key, header.id};
        if (shells.contains(key)) {
            return;
        }
        const auto mine = static_cast<std::size_t>(
            std::ranges::count_if(shells, [&](const auto& entry) { return entry.first.first == owner.key; }));
        if (mine >= kMaxPerAccount || shells.size() >= kMaxShells) {
            fail(viewer, header.id, "too many shells open; close one first");
            return;
        }

        auto launch = resolve(viewer, header);
        if (!launch.has_value()) {
            fail(viewer, header.id, launch.error());
            return;
        }

        auto shell = spawn(*launch, header);
        if (!shell.has_value()) {
            fail(viewer, header.id, shell.error());
            return;
        }
        (*shell)->viewer = viewer;
        (*shell)->id = header.id;
        (*shell)->owner = owner;
        (*shell)->name = launch->name;
        (*shell)->bits = launch->bits;
        (*shell)->system = launch->system;
        (*shell)->size = console_size(header.cols, header.rows);
        (*shell)->keep = header.keep && config.keep_minutes > 0 && !owner.single_view;
        spdlog::info("shell: viewer {} ({}) opened \"{}\" as {}", viewer, fingerprint_of(viewer), launch->label,
                     launch->account.name);
        reply(viewer, shell_op::opened, ReplyHeader{.id = header.id});
        start(**shell);
        shells.emplace(key, std::move(*shell));
    }

    [[nodiscard]] std::expected<std::unique_ptr<Shell>, std::string> spawn(Launch& launch, const RequestHeader& header) {
        HANDLE token = launch.account.token.get();
        auto shell = std::make_unique<Shell>();

        HANDLE input_read = nullptr;
        HANDLE input_write = nullptr;
        HANDLE output_read = nullptr;
        HANDLE output_write = nullptr;
        if (CreatePipe(&input_read, &input_write, nullptr, 0) == FALSE) {
            return std::unexpected(std::format("CreatePipe failed (Win32 error {})", GetLastError()));
        }
        const UniqueHandle console_input(input_read);
        shell->input.reset(input_write);
        if (CreatePipe(&output_read, &output_write, nullptr, 0) == FALSE) {
            return std::unexpected(std::format("CreatePipe failed (Win32 error {})", GetLastError()));
        }
        const UniqueHandle console_output(output_write);
        shell->output.reset(output_read);

        if (const HRESULT result = CreatePseudoConsole(console_size(header.cols, header.rows), console_input.get(),
                                                       console_output.get(), 0, &shell->console);
            FAILED(result)) {
            shell->console = nullptr;
            return std::unexpected(std::format("CreatePseudoConsole failed ({:#x})", static_cast<unsigned>(result)));
        }

        SIZE_T attribute_size = 0;
        InitializeProcThreadAttributeList(nullptr, 1, 0, &attribute_size);
        std::vector<std::byte> attribute_buffer(attribute_size);
        auto* attributes = reinterpret_cast<LPPROC_THREAD_ATTRIBUTE_LIST>(attribute_buffer.data());
        if (InitializeProcThreadAttributeList(attributes, 1, 0, &attribute_size) == FALSE) {
            return std::unexpected("couldn't set up the process attributes");
        }
        const bool attached = UpdateProcThreadAttribute(attributes, 0, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
                                                        shell->console, sizeof(HPCON), nullptr, nullptr) != FALSE;
        if (!attached) {
            DeleteProcThreadAttributeList(attributes);
            return std::unexpected("couldn't attach the pseudoconsole");
        }

        // The account's own environment, and the user's home, as if they'd
        // opened it. SYSTEM has no home worth starting in: System32, as
        // Windows' own tools do.
        void* environment = nullptr;
        CreateEnvironmentBlock(&environment, token, FALSE);
        std::wstring directory = system_directory(64);
        if (!launch.system) {
            std::array<wchar_t, MAX_PATH> profile{};
            auto                          profile_size = static_cast<DWORD>(profile.size());
            const bool has_profile = GetUserProfileDirectoryW(token, profile.data(), &profile_size) != FALSE;
            directory = has_profile ? profile.data() : L"";
        }

        shell->job.reset(CreateJobObjectW(nullptr, nullptr));
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if (!shell->job || SetInformationJobObject(shell->job.get(), JobObjectExtendedLimitInformation, &limits,
                                                   sizeof(limits)) == FALSE) {
            DeleteProcThreadAttributeList(attributes);
            if (environment != nullptr) {
                DestroyEnvironmentBlock(environment);
            }
            return std::unexpected("couldn't create a job for the shell");
        }

        STARTUPINFOEXW startup{};
        startup.StartupInfo.cb = sizeof(startup);
        std::wstring desktop = L"winsta0\\default";
        // SYSTEM's stays in the service's session, on its own desktop.
        startup.StartupInfo.lpDesktop = launch.system ? nullptr : desktop.data();
        startup.lpAttributeList = attributes;
        PROCESS_INFORMATION process{};
        const BOOL          created = CreateProcessAsUserW(
            token, launch.application.empty() ? nullptr : launch.application.c_str(), launch.command_line.data(), nullptr, nullptr, FALSE,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | CREATE_SUSPENDED, environment,
            directory.empty() ? nullptr : directory.c_str(), &startup.StartupInfo, &process);
        const DWORD error = GetLastError();
        DeleteProcThreadAttributeList(attributes);
        if (environment != nullptr) {
            DestroyEnvironmentBlock(environment);
        }
        if (created == FALSE) {
            return std::unexpected(std::format("couldn't start \"{}\" (Win32 error {})", launch.label, error));
        }
        const UniqueHandle thread(process.hThread);
        shell->process.reset(process.hProcess);
        if (AssignProcessToJobObject(shell->job.get(), process.hProcess) == FALSE) {
            TerminateProcess(process.hProcess, 1);
            return std::unexpected("couldn't put the shell in its job");
        }
        ResumeThread(thread.get());
        shell->stop.reset(CreateEventW(nullptr, TRUE, FALSE, nullptr));
        return shell;
    }

    void start(Shell& shell) {
        shell.waiter = std::jthread([&shell] {
            const std::array<HANDLE, 2> waits{shell.process.get(), shell.stop.get()};
            WaitForMultipleObjects(static_cast<DWORD>(waits.size()), waits.data(), FALSE, INFINITE);
            // With the process gone the pseudoconsole flushes what's left and
            // closes, and the reader sees the end of its output.
            shell.close_console();
        });
        shell.reader = std::jthread([this, &shell] { read_output(shell); });
    }

    void read_output(Shell& shell) {
        std::vector<std::byte> buffer(kChunkSize);
        for (;;) {
            {
                std::unique_lock lock(shell.mutex);
                // With no viewer the program runs on, into the history.
                shell.window_open.wait(lock, [&] {
                    return shell.closing || !shell.viewer.has_value() || shell.sent - shell.acked < kWindow;
                });
            }
            DWORD read = 0;
            if (ReadFile(shell.output.get(), buffer.data(), static_cast<DWORD>(buffer.size()), &read, nullptr) ==
                    FALSE ||
                read == 0) {
                break;
            }
            const auto            data = std::span(buffer).first(read);
            const std::lock_guard sending(shell.send_mutex);
            std::uint64_t         offset = 0;
            std::optional<std::uint64_t> viewer;
            {
                const std::lock_guard lock(shell.mutex);
                if (shell.closing) {
                    continue;  // drained, not sent
                }
                shell.bytes_out += read;
                shell.history.append(data);
                viewer = shell.viewer;
                if (!viewer.has_value()) {
                    continue;
                }
                offset = shell.sent;
                shell.sent += read;
            }
            reply(*viewer, shell_op::output, ReplyHeader{.id = shell.id, .offset = offset}, data);
        }
        DWORD code = 0;
        WaitForSingleObject(shell.process.get(), 2000);
        GetExitCodeProcess(shell.process.get(), &code);
        // What it started ends with it, whether or not anyone is there to
        // see it end.
        TerminateJobObject(shell.job.get(), 1);
        {
            const std::lock_guard sending(shell.send_mutex);
            std::optional<std::uint64_t> viewer;
            {
                const std::lock_guard lock(shell.mutex);
                shell.ended = code;
                viewer = shell.closing ? std::nullopt : shell.viewer;
                shell.reported = viewer.has_value();
            }
            if (viewer.has_value()) {
                reply(*viewer, shell_op::exited, ReplyHeader{.id = shell.id, .code = code});
            }
        }
        shell.finished.store(true);
        wake.notify_one();
    }

    void log_closed(const Shell& shell) {
        const auto seconds =
            std::chrono::duration_cast<std::chrono::seconds>(std::chrono::steady_clock::now() - shell.started).count();
        spdlog::info("shell: {} closed after {}s ({} bytes in, {} bytes out)",
                     shell.viewer.has_value() ? std::format("viewer {}'s {}", *shell.viewer, shell.name)
                                       : std::format("a {} without a viewer", shell.name),
                     seconds, shell.bytes_in, shell.bytes_out.load());
    }

    // Whether there's no reason left to have it: it exited and its viewer
    // knows, nobody came back for it, or they no longer may.
    [[nodiscard]] bool is_over(Shell& shell) {
        if (shell.finished.load()) {
            const std::lock_guard lock(shell.mutex);
            if (shell.reported || !shell.keep) {
                return true;
            }
        }
        if (!shell.viewer.has_value() &&
            std::chrono::steady_clock::now() - shell.detached_at > std::chrono::minutes(config.keep_minutes)) {
            return true;
        }
        const auto now =
            std::chrono::duration_cast<std::chrono::seconds>(std::chrono::system_clock::now().time_since_epoch());
        // An expired share ends it with the relay unreachable too.
        return (shell.owner.not_after.has_value() && now.count() >= *shell.owner.not_after) ||
               (hub != nullptr && !hub->may_keep_shell(shell.owner));
    }

    void reap() {
        for (auto it = shells.begin(); it != shells.end();) {
            if (is_over(*it->second)) {
                log_closed(*it->second);
                it = shells.erase(it);
            } else {
                ++it;
            }
        }
    }
};

ShellSessions::ShellSessions(ShellConfig config) : impl_(std::make_unique<Impl>(std::move(config))) {}

ShellSessions::~ShellSessions() = default;

void ShellSessions::connect(ViewerHub& hub) {
    impl_->set_hub(&hub);
}

void ShellSessions::disconnect() {
    impl_->set_hub(nullptr);
}

void ShellSessions::handle(std::uint64_t viewer, ChannelMessage message) {
    impl_->push(Request{.viewer = viewer, .message = std::move(message)});
}

void ShellSessions::drop_viewer(std::uint64_t viewer) {
    impl_->push(Drop{.viewer = viewer});
}

}  // namespace hawk::service
