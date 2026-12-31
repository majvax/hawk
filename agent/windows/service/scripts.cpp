#include "scripts.hpp"

#include "accounts.hpp"
#include "crypto.hpp"
#include "schedule.hpp"
#include "win_util.hpp"

#include <windows.h>
#include <aclapi.h>
#include <sddl.h>
#include <userenv.h>

#include <glaze/glaze.hpp>
#include <spdlog/spdlog.h>

#include <algorithm>
#include <array>
#include <atomic>
#include <charconv>
#include <chrono>
#include <condition_variable>
#include <cstddef>
#include <deque>
#include <expected>
#include <format>
#include <fstream>
#include <future>
#include <iterator>
#include <map>
#include <mutex>
#include <set>
#include <span>
#include <string_view>
#include <system_error>
#include <thread>
#include <utility>
#include <variant>

namespace hawk::service {

namespace {

namespace fs = std::filesystem;
using win::UniqueHandle;

constexpr std::size_t kChunk = 16 * 1024;
constexpr std::size_t kMaxScript = 64 * 1024;
// The last of the output, which is where an error usually is.
constexpr std::size_t kKeep = 256 * 1024;
// Sent to a viewer and not yet acknowledged.
constexpr std::uint64_t kWindow = 128 * 1024;
constexpr std::size_t   kMaxWaiting = 5;
constexpr std::size_t   kMaxUploads = 4;
// Runs remembered, output and all.
constexpr std::size_t   kMaxRuns = 100;
constexpr std::size_t   kMaxName = 80;
constexpr std::size_t   kMaxId = 40;
constexpr std::uint32_t kMaxMinutes = 24 * 60;
// Of them, those of one schedule: an hourly one would push out all others.
constexpr std::size_t kMaxTurns = 30;
constexpr std::size_t kMaxSchedules = 20;
// Room for schedule::run_id in a run's.
constexpr std::size_t kMaxScheduleId = 24;
// Of the listing, in one message: well under kChunk.
constexpr std::size_t kListedAtOnce = 20;
// Output on its way from the program to the worker, in chunks.
constexpr std::size_t kMaxUnread = 32;
constexpr auto        kLook = std::chrono::milliseconds(50);
// The key a copy goes with, in base64.
constexpr std::size_t kMaxHanded = 170;
// Without a word from the relay, a copy is sent again after this.
constexpr auto kUnheard = std::chrono::seconds(120);
// For one that was left here and can't run yet: how often that's looked at.
constexpr auto kLookAgain = std::chrono::seconds(2);
// How much a sender's clock may be ahead (ms). With more, it's this one
// that's wrong: just started, and not told the time yet.
constexpr std::int64_t kAhead = 5LL * 60 * 1000;
// The longest one may have waited (s), and some.
constexpr std::int64_t kLongest = (7LL * 24 + 1) * 60 * 60;

constexpr std::string_view kNoSchedule = "this machine doesn't have that schedule any more";

constexpr std::string_view kWaiting = "waiting";
constexpr std::string_view kRunning = "running";
constexpr std::string_view kDone = "done";  // by itself, well or not: `code` says
constexpr std::string_view kTimedOut = "timed_out";
constexpr std::string_view kStopped = "stopped";
constexpr std::string_view kFailed = "failed";            // it couldn't be started
constexpr std::string_view kInterrupted = "interrupted";  // the service or the PC went down

// What a copy of the results is sealed with, in base64: for this PC, and the
// same for the account alone.
struct HandedKey {
    std::string key;
    std::string sealed;
};

struct ScriptRequest {
    std::string                id;
    std::string                name;
    std::string                language;
    std::uint32_t              minutes = 0;
    std::uint64_t              length = 0;
    std::uint64_t              offset = 0;
    std::uint64_t              received = 0;
    std::optional<std::string> account;
    schedule::When             when;
    bool                       catch_up = false;
    bool                       paused = false;
    std::optional<HandedKey>   copy;
};

// One run, as it's kept on disk.
struct ScriptRecord {
    std::string                 id;
    std::string                 by;  // the identity key of the account that sent it
    std::string                 name;
    std::string                 language;
    std::uint32_t               minutes = 0;
    std::optional<std::string>  account;  // As::text()
    std::string                 state;
    std::optional<std::int32_t> code;
    std::optional<std::string>  message;  // why, where the state and the code don't say
    std::int64_t                sent = 0;  // unix milliseconds
    std::optional<std::int64_t> started;
    std::optional<std::int64_t> ended;
    std::uint64_t               length = 0;  // bytes it printed; more than are kept, maybe
    std::optional<std::string>  schedule;    // whose turn it was, if nobody sent it just then
    std::optional<HandedKey>    copy;        // until the relay has one
};

// A script that runs by itself, as it's kept on disk, next to the script.
struct ScriptSchedule {
    std::string                id;
    std::string                by;  // the owner's identity key
    std::string                name;
    std::string                language;
    std::uint32_t              minutes = 0;
    std::optional<std::string> account;
    schedule::When             when;
    bool                       catch_up = false;  // whether one missed while the PC was off is made up for
    bool                       paused = false;
    // Its last turn, run or not; or when it was set: schedule::Wall's count.
    std::int64_t taken = 0;
    std::optional<HandedKey> copy;
};

// As viewers get it. Never whose it is, but whether it's theirs.
struct ScriptShown {
    std::string                  id;
    std::string                  name;
    std::string                  language;
    std::uint32_t                minutes = 0;
    std::optional<std::string>   account;
    std::string                  state;
    std::optional<std::int32_t>  code;
    std::optional<std::string>   message;
    std::int64_t                 sent = 0;
    std::optional<std::int64_t>  started;
    std::optional<std::int64_t>  ended;
    std::uint64_t                length = 0;
    bool                         mine = false;
    std::optional<std::uint64_t> from;
    std::optional<std::string>   schedule;
};

struct ScheduleShown {
    std::string                 id;
    std::string                 name;
    std::string                 language;
    std::uint32_t               minutes = 0;
    std::optional<std::string>  account;
    schedule::When              when;
    bool                        catch_up = false;
    bool                        paused = false;
    std::optional<std::int64_t> next;    // unix milliseconds
    std::optional<ScriptShown>  latest;  // how it went last
};

struct ScriptReply {
    std::string                  id;
    std::optional<std::uint64_t> offset;
    std::optional<bool>          last;
    std::optional<std::string>   message;
    std::optional<std::uint64_t> length = {};
    // `listed` only: whom they may have scripts run as.
    std::optional<std::vector<win::Offered>> accounts = {};
};

// To the relay: ScriptResult in relay/src/protocol.rs.
struct ScriptCopy {
    std::string type = "script_result";
    std::string to;
    std::string run;
    std::string key;
    std::string about;
    std::string output;
};

struct MailboxSaid {
    std::string type = "mailbox";
    std::string statement;
    std::string signature;
};

struct LeftDone {
    std::string                type = "waiting_script_done";
    std::string                run;
    std::string                by;
    std::optional<std::string> problem;
};

}  // namespace

}  // namespace hawk::service

template <>
struct glz::meta<hawk::service::MailboxSaid> {
    using T                     = hawk::service::MailboxSaid;
    static constexpr auto value = object("type", &T::type, "statement", &T::statement, "signature", &T::signature);
};

template <>
struct glz::meta<hawk::service::LeftDone> {
    using T                     = hawk::service::LeftDone;
    static constexpr auto value = object("type", &T::type, "run", &T::run, "by", &T::by, "problem", &T::problem);
};

template <>
struct glz::meta<hawk::service::schedule::When> {
    using T                     = hawk::service::schedule::When;
    static constexpr auto value = object("every", &T::every, "hours", &T::hours, "days", &T::days, "day", &T::day,
                                         "hour", &T::hour, "minute", &T::minute);
};

template <>
struct glz::meta<hawk::service::HandedKey> {
    using T                     = hawk::service::HandedKey;
    static constexpr auto value = object("key", &T::key, "sealed", &T::sealed);
};

template <>
struct glz::meta<hawk::service::ScriptCopy> {
    using T                     = hawk::service::ScriptCopy;
    static constexpr auto value = object("type", &T::type, "to", &T::to, "run", &T::run, "key", &T::key, "about",
                                         &T::about, "output", &T::output);
};

template <>
struct glz::meta<hawk::service::ScriptSchedule> {
    using T                     = hawk::service::ScriptSchedule;
    static constexpr auto value =
        object("id", &T::id, "by", &T::by, "name", &T::name, "language", &T::language, "minutes", &T::minutes,
               "account", &T::account, "when", &T::when, "catch_up", &T::catch_up, "paused", &T::paused, "taken",
               &T::taken, "copy", &T::copy);
};

template <>
struct glz::meta<hawk::service::ScriptRequest> {
    using T                     = hawk::service::ScriptRequest;
    static constexpr auto value =
        object("id", &T::id, "name", &T::name, "language", &T::language, "minutes", &T::minutes, "length", &T::length,
               "offset", &T::offset, "received", &T::received, "account", &T::account, "when", &T::when,
               "catch_up", &T::catch_up, "paused", &T::paused, "copy", &T::copy);
};

template <>
struct glz::meta<hawk::service::ScriptRecord> {
    using T                     = hawk::service::ScriptRecord;
    static constexpr auto value =
        object("id", &T::id, "by", &T::by, "name", &T::name, "language", &T::language, "minutes", &T::minutes,
               "account", &T::account, "state", &T::state, "code", &T::code, "message", &T::message, "sent", &T::sent,
               "started", &T::started, "ended", &T::ended, "length", &T::length, "schedule", &T::schedule, "copy",
               &T::copy);
};

template <>
struct glz::meta<hawk::service::ScriptShown> {
    using T                     = hawk::service::ScriptShown;
    static constexpr auto value =
        object("id", &T::id, "name", &T::name, "language", &T::language, "minutes", &T::minutes, "account",
               &T::account, "state", &T::state, "code", &T::code, "message", &T::message, "sent", &T::sent, "started",
               &T::started, "ended", &T::ended, "length", &T::length, "mine", &T::mine, "from", &T::from, "schedule",
               &T::schedule);
};

template <>
struct glz::meta<hawk::service::ScheduleShown> {
    using T                     = hawk::service::ScheduleShown;
    static constexpr auto value =
        object("id", &T::id, "name", &T::name, "language", &T::language, "minutes", &T::minutes, "account",
               &T::account, "when", &T::when, "catch_up", &T::catch_up, "paused", &T::paused, "next", &T::next,
               "latest", &T::latest);
};

template <>
struct glz::meta<hawk::service::ScriptReply> {
    using T                     = hawk::service::ScriptReply;
    static constexpr auto value =
        object("id", &T::id, "offset", &T::offset, "last", &T::last, "message", &T::message, "length", &T::length,
               "accounts", &T::accounts);
};

namespace hawk::service {

namespace {

[[nodiscard]] std::int64_t now_ms() {
    return std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::system_clock::now().time_since_epoch())
        .count();
}

[[nodiscard]] bool is_over(const ScriptRecord& record) {
    return record.state != kWaiting && record.state != kRunning;
}

[[nodiscard]] std::optional<crypto::AesGcm> key_of(const HandedKey& handed) {
    const auto key = crypto::base64_decode(handed.key);
    return key.has_value() && handed.sealed.size() <= kMaxHanded ? crypto::AesGcm::create(*key) : std::nullopt;
}

// IV, ciphertext and tag, in base64. Bound to the run, and to which part of a
// copy it is ("about" or "output").
[[nodiscard]] std::string seal_part(const crypto::AesGcm& key, std::string_view run, std::string_view part,
                                    std::string_view plain) {
    using namespace std::string_view_literals;
    std::string bound("hawk-result-v1\0"sv);
    bound.append(part).append("\0"sv).append(run);
    crypto::Bytes sealed(crypto::gcm_iv_size);
    crypto::random(sealed);
    const auto rest = key.encrypt(sealed, std::as_bytes(std::span(plain)), std::as_bytes(std::span(bound)));
    sealed.insert(sealed.end(), rest.begin(), rest.end());
    return crypto::base64_encode(sealed);
}

[[nodiscard]] bool is_valid_id(std::string_view id) {
    return !id.empty() && id.size() <= kMaxId && std::ranges::all_of(id, [](char c) {
        return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '-';
    });
}

// A name to show, whatever was sent as one.
[[nodiscard]] std::string tidy(std::string_view name) {
    std::string tidied;
    std::size_t letters = 0;
    for (const char c : name) {
        const auto byte = static_cast<unsigned char>(c);
        if (byte < 0x20 || byte == 0x7f) {
            continue;
        }
        const bool starts_letter = (byte & 0xc0) != 0x80;
        if (starts_letter && ++letters > kMaxName) {
            break;
        }
        tidied += c;
    }
    const auto first = tidied.find_first_not_of(' ');
    if (first == std::string::npos || !win::to_wide(tidied).has_value()) {
        return "Script";
    }
    return tidied.substr(first, tidied.find_last_not_of(' ') - first + 1);
}

[[nodiscard]] std::wstring installed(std::string_view language) {
    const auto shell = std::ranges::find(win::kKnownShells, language, &win::KnownShell::id);
    return shell == win::kKnownShells.end() ? std::wstring{} : win::find_shell(*shell, 64);
}

// --- Files -------------------------------------------------------------------

// Frees what the security functions allocate.
struct LocalMemory {
    void* memory = nullptr;
    LocalMemory() = default;
    ~LocalMemory() { LocalFree(memory); }
    LocalMemory(const LocalMemory&) = delete;
    LocalMemory& operator=(const LocalMemory&) = delete;
    LocalMemory(LocalMemory&&) = delete;
    LocalMemory& operator=(LocalMemory&&) = delete;
};

// A token's user, as text ("S-1-5-..."); empty if it can't be told.
[[nodiscard]] std::wstring sid_of(HANDLE token) {
    DWORD size = 0;
    GetTokenInformation(token, TokenUser, nullptr, 0, &size);
    std::vector<std::byte> buffer(size);
    LocalMemory            text;
    if (size == 0 || GetTokenInformation(token, TokenUser, buffer.data(), size, &size) == FALSE ||
        ConvertSidToStringSidW(reinterpret_cast<TOKEN_USER*>(buffer.data())->User.Sid,
                               reinterpret_cast<LPWSTR*>(&text.memory)) == FALSE) {
        return {};
    }
    return static_cast<const wchar_t*>(text.memory);
}

[[nodiscard]] std::wstring own_sid() {
    HANDLE raw = nullptr;
    if (OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw) == FALSE) {
        return {};
    }
    const UniqueHandle token(raw);
    return sid_of(token.get());
}

// A folder for SYSTEM, the administrators and this process alone, and for
// `reader` to read. One that's there already has to be one of theirs, and
// not a link: any user can create files in ProgramData.
[[nodiscard]] std::expected<void, std::string> make_folder(const fs::path& path, const std::wstring& reader = {}) {
    const std::wstring self = own_sid();
    std::wstring       rules = L"D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)";
    if (self.empty()) {
        return std::unexpected(std::string("this account can't be told"));
    }
    rules += L"(A;OICI;FA;;;" + self + L")";
    if (!reader.empty() && reader != self) {
        rules += L"(A;OICI;FRFX;;;" + reader + L")";
    }
    LocalMemory descriptor;
    if (ConvertStringSecurityDescriptorToSecurityDescriptorW(rules.c_str(), SDDL_REVISION_1,
                                                             &descriptor.memory, nullptr) == FALSE) {
        return std::unexpected(std::format("its access rules are wrong (error {})", GetLastError()));
    }
    SECURITY_ATTRIBUTES attributes{.nLength = sizeof(SECURITY_ATTRIBUTES),
                                   .lpSecurityDescriptor = descriptor.memory,
                                   .bInheritHandle = FALSE};
    if (CreateDirectoryW(path.c_str(), &attributes) != FALSE) {
        return {};
    }
    if (const DWORD error = GetLastError(); error != ERROR_ALREADY_EXISTS) {
        return std::unexpected(std::format("can't create {} (error {})", win::to_utf8(path.wstring()), error));
    }
    const UniqueHandle folder(CreateFileW(path.c_str(), READ_CONTROL | FILE_READ_ATTRIBUTES,
                                          FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, nullptr,
                                          OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                                          nullptr));
    BY_HANDLE_FILE_INFORMATION info{};
    if (!folder || GetFileInformationByHandle(folder.get(), &info) == FALSE ||
        (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) == 0 ||
        (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0) {
        return std::unexpected(win::to_utf8(path.wstring()) + " isn't a folder");
    }
    PSID        owner = nullptr;
    LocalMemory current;
    LocalMemory owner_text;
    if (GetSecurityInfo(folder.get(), SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION, &owner, nullptr, nullptr, nullptr,
                        &current.memory) != ERROR_SUCCESS ||
        ConvertSidToStringSidW(owner, reinterpret_cast<LPWSTR*>(&owner_text.memory)) == FALSE) {
        return std::unexpected("can't tell whose " + win::to_utf8(path.wstring()) + " is");
    }
    if (IsWellKnownSid(owner, WinLocalSystemSid) == FALSE && IsWellKnownSid(owner, WinBuiltinAdministratorsSid) == FALSE &&
        self != static_cast<const wchar_t*>(owner_text.memory)) {
        return std::unexpected(win::to_utf8(path.wstring()) + " isn't owned by SYSTEM or the administrators");
    }
    return {};
}

[[nodiscard]] bool write_file(const fs::path& path, std::string_view contents) {
    const UniqueHandle file(
        CreateFileW(path.c_str(), GENERIC_WRITE, 0, nullptr, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr));
    DWORD written = 0;
    return file && WriteFile(file.get(), contents.data(), static_cast<DWORD>(contents.size()), &written, nullptr) != FALSE &&
           written == contents.size();
}

// Written beside it, then in its place: never half of it.
[[nodiscard]] bool replace_file(const fs::path& path, std::string_view contents) {
    const auto temporary = fs::path(path).concat(".tmp");
    return write_file(temporary, contents) &&
           MoveFileExW(temporary.c_str(), path.c_str(), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH) != FALSE;
}

// Empty if it's gone.
[[nodiscard]] std::string read_file(const fs::path& path) {
    std::ifstream file(path, std::ios::binary);
    return {std::istreambuf_iterator<char>(file), std::istreambuf_iterator<char>()};
}

// --- Running one -------------------------------------------------------------

// The end of what a script printed.
struct Tail {
    std::string   kept;
    std::uint64_t start = 0;  // bytes before it that are gone

    void append(std::string_view data) {
        kept.append(data);
        // Now and then rather than every time: it moves everything kept.
        if (kept.size() > kKeep * 2) {
            trim();
        }
    }

    void trim() {
        if (kept.size() > kKeep) {
            const auto extra = kept.size() - kKeep;
            kept.erase(0, extra);
            start += extra;
        }
    }

    [[nodiscard]] std::uint64_t end() const { return start + kept.size(); }
};

struct Program {
    win::Account account;  // it's theirs until it's over
    UniqueHandle process;
    UniqueHandle job;
    UniqueHandle output;
    UniqueHandle stop;  // manual-reset; set to end it early
};

[[nodiscard]] std::wstring quoted_for_powershell(const std::wstring& text) {
    std::wstring quoted = L"'";
    for (const wchar_t c : text) {
        quoted += c;
        if (c == L'\'') {
            quoted += c;
        }
    }
    return quoted + L"'";
}

// What runs the script at `path`. No profile, so that it does the same on
// every PC; and everything it prints is UTF-8.
[[nodiscard]] std::wstring command_line(std::string_view language, const std::wstring& program, const fs::path& path) {
    if (language == "cmd") {
        return std::format(L"\"{}\" /d /q /s /c \"chcp 65001>nul & call \"{}\"\"", program, path.wstring());
    }
    // Read here, as text: PowerShell looks through every folder above a
    // file it's given, and this account can't read those.
    return std::format(
        L"\"{}\" -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command \""
        L"$ProgressPreference='SilentlyContinue';"
        L"[Console]::OutputEncoding=New-Object Text.UTF8Encoding $false;"
        L"try{{$hawkScript=[ScriptBlock]::Create([IO.File]::ReadAllText({}))}}"
        L"catch{{[Console]::Error.WriteLine($_.Exception.InnerException.Message);exit 1}};"
        L"& $hawkScript;exit $LASTEXITCODE\"",
        program, quoted_for_powershell(path.wstring()));
}

// Batch files are read line by line, and labels are missed without the CR.
[[nodiscard]] std::string with_line_ends(std::string_view script) {
    std::string text;
    for (std::size_t i = 0; i < script.size(); ++i) {
        if (script[i] == '\n' && (i == 0 || script[i - 1] != '\r')) {
            text += '\r';
        }
        text += script[i];
    }
    return text;
}

// Starts it in a job of its own, with nothing to read and one pipe for all
// it prints, so that errors stay where they were printed. An account without
// a token is this process's own.
[[nodiscard]] std::expected<Program, std::string> launch(win::Account account, bool system, const std::wstring& program,
                                                         std::wstring command) {
    HANDLE     token = account.token.get();
    const auto failed = [](std::string_view what) {
        return std::unexpected(std::format("{} (Win32 error {})", what, GetLastError()));
    };
    SECURITY_ATTRIBUTES inherited{.nLength = sizeof(SECURITY_ATTRIBUTES),
                                  .lpSecurityDescriptor = nullptr,
                                  .bInheritHandle = TRUE};
    Program started;
    HANDLE  read = nullptr;
    HANDLE  write = nullptr;
    if (CreatePipe(&read, &write, &inherited, 64 * 1024) == FALSE) {
        return failed("couldn't make a pipe for its output");
    }
    started.output.reset(read);
    const UniqueHandle printed(write);
    SetHandleInformation(read, HANDLE_FLAG_INHERIT, 0);
    const UniqueHandle nothing(
        CreateFileW(L"NUL", GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, &inherited, OPEN_EXISTING, 0, nullptr));
    if (!nothing) {
        return failed("couldn't open NUL");
    }

    started.stop.reset(CreateEventW(nullptr, TRUE, FALSE, nullptr));
    started.job.reset(CreateJobObjectW(nullptr, nullptr));
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    if (!started.stop || !started.job ||
        SetInformationJobObject(started.job.get(), JobObjectExtendedLimitInformation, &limits, sizeof(limits)) == FALSE) {
        return failed("couldn't create a job for it");
    }

    // Only these two: the service has other handles a script must not get.
    std::array<HANDLE, 2> handles{nothing.get(), printed.get()};
    SIZE_T                size = 0;
    InitializeProcThreadAttributeList(nullptr, 1, 0, &size);
    std::vector<std::byte> buffer(size);
    auto*                  list = reinterpret_cast<LPPROC_THREAD_ATTRIBUTE_LIST>(buffer.data());
    if (InitializeProcThreadAttributeList(list, 1, 0, &size) == FALSE) {
        return failed("couldn't set up the process attributes");
    }
    if (UpdateProcThreadAttribute(list, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, handles.data(),
                                  handles.size() * sizeof(HANDLE), nullptr, nullptr) == FALSE) {
        DeleteProcThreadAttributeList(list);
        return failed("couldn't set up the process attributes");
    }

    // The account's own environment, from the user's own folder. SYSTEM has
    // none worth starting in: System32, as Windows' own tools do.
    void*        environment = nullptr;
    std::wstring directory = win::system_directory(64);
    if (token != nullptr) {
        CreateEnvironmentBlock(&environment, token, FALSE);
        std::array<wchar_t, MAX_PATH> profile{};
        auto                          length = static_cast<DWORD>(profile.size());
        if (!system && GetUserProfileDirectoryW(token, profile.data(), &length) != FALSE) {
            directory = profile.data();
        }
    }

    STARTUPINFOEXW startup{};
    startup.StartupInfo.cb = sizeof(startup);
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = nothing.get();
    startup.StartupInfo.hStdOutput = printed.get();
    startup.StartupInfo.hStdError = printed.get();
    startup.StartupInfo.lpDesktop =
        token == nullptr ? nullptr : const_cast<wchar_t*>(win::desktop_for(account, system));
    startup.lpAttributeList = list;
    constexpr DWORD kFlags =
        EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | CREATE_SUSPENDED | CREATE_NO_WINDOW;
    PROCESS_INFORMATION process{};
    const BOOL          created =
        token != nullptr ? CreateProcessAsUserW(token, program.c_str(), command.data(), nullptr, nullptr, TRUE, kFlags,
                                                environment, directory.c_str(), &startup.StartupInfo, &process)
                         : CreateProcessW(program.c_str(), command.data(), nullptr, nullptr, TRUE, kFlags, nullptr,
                                          directory.c_str(), &startup.StartupInfo, &process);
    const DWORD error = GetLastError();
    DeleteProcThreadAttributeList(list);
    if (environment != nullptr) {
        DestroyEnvironmentBlock(environment);
    }
    if (created == FALSE) {
        return std::unexpected(std::format("couldn't start {} (Win32 error {})", win::to_utf8(program), error));
    }
    const UniqueHandle thread(process.hThread);
    started.process.reset(process.hProcess);
    if (AssignProcessToJobObject(started.job.get(), process.hProcess) == FALSE) {
        TerminateProcess(process.hProcess, 1);
        return failed("couldn't put it in its job");
    }
    ResumeThread(thread.get());
    started.account = std::move(account);
    return started;
}

// --- What the worker is told -------------------------------------------------

struct Request {
    std::uint64_t  viewer = 0;
    ChannelMessage message;
};

struct Drop {
    std::uint64_t viewer = 0;
};

struct Connect {
    std::optional<ScriptViewers> viewers;
    std::promise<void>*          done = nullptr;
};

struct Printed {
    std::uint64_t serial = 0;
    std::string   data;
};

// Nothing comes after it.
struct Ended {
    std::uint64_t               serial = 0;
    std::string_view            state;
    std::optional<std::int32_t> code;
};

// The relay can be told things now.
struct Ready {};

struct Copied {
    std::string run;
};

struct Withdrawn {
    std::string run;
    std::string by;
};

// Whether SYSTEM is let, from now on.
struct Follow {
    bool system = false;
};

using Event = std::variant<Follow, Request, Drop, Connect, Printed, Ended, Ready, Copied, LeftScript, Withdrawn>;

struct Watcher {
    std::uint64_t sent = 0;
    std::uint64_t acked = 0;
    bool          mine = false;  // who sent it, and not this PC's owner looking on
};

struct Run {
    ScriptRecord record;
    // Who sent it, and on what terms, until it's over.
    std::optional<Admission> terms;
    std::string                          script;  // until it starts
    std::optional<Tail>                  output;  // none when it's over and nobody reads it: it's on disk
    std::map<std::uint64_t, Watcher>     watchers;
    std::optional<std::string>           reason;  // why it's being stopped, if anyone but its sender did
};

struct Upload {
    ScriptRecord record;
    std::size_t  length = 0;
    std::string  script;
    // For one that's to run by itself.
    std::optional<ScriptSchedule> schedule;
};

struct Scheduled {
    ScriptSchedule kept;
    std::string    script;
};

}  // namespace

std::vector<std::string> script_languages() {
    std::vector<std::string> languages;
    for (const auto& shell : win::kKnownShells) {
        if (!win::find_shell(shell, 64).empty()) {
            languages.emplace_back(shell.id);
        }
    }
    return languages;
}

struct Scripts::Impl {
    ScriptsOptions options;
    const Access&  access;
    // Why nothing can be run or kept, if so.
    std::optional<std::string> broken;

    std::mutex              mutex;
    std::condition_variable wake;
    std::condition_variable room;  // for more output
    std::deque<Event>       queue;
    std::size_t             unread = 0;  // Printed ones in it
    bool                    stopping = false;

    // Worker thread only, from here on.
    std::optional<ScriptViewers>                             viewers;
    std::map<std::uint64_t, Run>                             runs;  // by number, in the order they came
    std::deque<std::uint64_t>                                waiting;
    std::optional<std::uint64_t>                             running;
    std::map<std::uint64_t, Scheduled>                       schedules;  // by number
    std::chrono::steady_clock::time_point                    looked;     // for turns that have come
    std::map<std::pair<std::uint64_t, std::string>, Upload>  uploads;  // by viewer and the run's id
    Program                                                  program;  // the running one's
    bool                                                     ready = false;  // the relay can be told things
    // The copy it hasn't answered yet, and since when.
    std::optional<std::pair<std::uint64_t, std::chrono::steady_clock::time_point>> copying;
    ScriptMailbox                                            mailbox;
    std::optional<crypto::Bytes>                             published;  // the key the relay was told, this time
    std::vector<LeftScript>                                  held;       // left here, and not dealt with yet
    std::chrono::steady_clock::time_point                    dealt;      // when they were last looked at
    bool                                                     came = false;  // one of them since
    std::jthread                                             follower;

    std::jthread worker;

    Impl(ScriptsOptions given, const Access& who_may) : options(std::move(given)), access(who_may) {
        if (auto made = make_folder(options.folder); !made.has_value()) {
            broken = "scripts can't be kept here: " + made.error();
            spdlog::error("scripts: {}", *broken);
        } else {
            load();
            mailbox = ScriptMailbox::parse(read_file(mailbox_file()));
        }
        worker = std::jthread([this] { work(); });
    }

    ~Impl() {
        {
            const std::lock_guard lock(mutex);
            stopping = true;
        }
        wake.notify_all();
        room.notify_all();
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

    void set_viewers(std::optional<ScriptViewers> next) {
        std::promise<void> done;
        push(Connect{.viewers = std::move(next), .done = &done});
        done.get_future().wait();
    }

    void work() {
        for (;;) {
            std::deque<Event> events;
            {
                std::unique_lock lock(mutex);
                wake.wait_for(lock, std::chrono::milliseconds(500), [this] { return stopping || !queue.empty(); });
                if (stopping) {
                    break;
                }
                std::swap(events, queue);
                unread = 0;
            }
            room.notify_all();
            for (auto& event : events) {
                std::visit([this](auto& what) { on(what); }, event);
            }
            reap();
            if (const auto now = std::chrono::steady_clock::now(); now - looked >= std::chrono::milliseconds(900)) {
                looked = now;
                take_turns();
            }
            leave_copy();
            deal();
        }
        close();
    }

    // Ends the one that runs, and says so of those that never did.
    void close() {
        if (follower.joinable()) {
            SetEvent(program.stop.get());
            follower.join();
        }
        std::deque<Event> events;
        {
            const std::lock_guard lock(mutex);
            std::swap(events, queue);
        }
        for (auto& event : events) {
            if (auto* printed = std::get_if<Printed>(&event)) {
                on(*printed);
            } else if (auto* connect = std::get_if<Connect>(&event)) {
                on(*connect);
            } else if (auto* ended = std::get_if<Ended>(&event); ended != nullptr && ended->state != kStopped) {
                finish(ended->serial, ended->state, ended->code);  // just in time
            }
        }
        waiting.clear();
        for (auto& [serial, run] : runs) {
            if (!is_over(run.record)) {
                finish(serial, kInterrupted, std::nullopt);
            }
        }
    }

    // --- On disk ---

    [[nodiscard]] fs::path file(std::uint64_t serial, std::string_view kind) const {
        return options.folder / std::format("{}.{}", serial, kind);
    }

    [[nodiscard]] fs::path mailbox_file() const { return options.folder / "mailbox.json"; }

    [[nodiscard]] fs::path workplace(std::uint64_t serial) const { return options.folder / std::to_string(serial); }

    void load() {
        std::error_code error;
        for (const auto& entry : fs::directory_iterator(options.folder, error)) {
            const std::string name = win::to_utf8(entry.path().filename().wstring());
            std::uint64_t     serial = 0;
            const auto [end, bad] = std::from_chars(name.data(), name.data() + name.size(), serial);
            if (bad != std::errc{}) {
                continue;
            }
            const std::string_view rest(end, name.data() + name.size());
            if (rest.empty()) {
                std::error_code ignored;
                fs::remove_all(entry.path(), ignored);  // what a run left when the service went down
                continue;
            }
            if (rest == ".schedule") {
                Scheduled schedule;
                if (glz::read<glz::opts{.error_on_unknown_keys = false}>(schedule.kept, read_file(entry.path())) ||
                    !schedule::is_valid(schedule.kept.when)) {
                    spdlog::warn("scripts: passing over {}, which doesn't parse", name);
                    continue;
                }
                schedule.script = read_file(file(serial, "scheduled"));
                schedules.emplace(serial, std::move(schedule));
                continue;
            }
            if (rest != ".json") {
                continue;
            }
            ScriptRecord record;
            if (glz::read<glz::opts{.error_on_unknown_keys = false}>(record, read_file(entry.path()))) {
                spdlog::warn("scripts: passing over {}, which doesn't parse", name);
                continue;
            }
            Run run;
            run.record = std::move(record);
            runs.emplace(serial, std::move(run));
        }
        for (auto& [serial, run] : runs) {
            if (!is_over(run.record)) {
                run.record.state = kInterrupted;
                static_cast<void>(save(serial, run.record));
            }
        }
    }

    [[nodiscard]] bool save(std::uint64_t serial, const ScriptRecord& record) {
        const auto json = glz::write_json(record);
        const bool saved = json.has_value() && replace_file(file(serial, "json"), *json);
        if (!saved) {
            spdlog::error("scripts: couldn't keep a script's record (error {})", GetLastError());
        }
        return saved;
    }

    [[nodiscard]] bool save(std::uint64_t number, const ScriptSchedule& schedule) {
        const auto json = glz::write_json(schedule);
        const bool saved = json.has_value() && replace_file(file(number, "schedule"), *json);
        if (!saved) {
            spdlog::error("scripts: couldn't keep a schedule (error {})", GetLastError());
        }
        return saved;
    }

    void forget(std::uint64_t serial) {
        std::error_code ignored;
        fs::remove(file(serial, "json"), ignored);
        fs::remove(file(serial, "out"), ignored);
    }

    // --- Telling viewers ---

    void send(std::uint64_t viewer, std::uint8_t op, std::string header, std::string_view data = {}) {
        if (viewers.has_value()) {
            const auto bytes = std::as_bytes(std::span(data));
            ChannelMessage message{.op = op, .header = std::move(header), .data = {}};
            message.data.assign(bytes.begin(), bytes.end());
            viewers->send(viewer, message);
        }
    }

    void reply(std::uint64_t viewer, std::uint8_t op, const ScriptReply& header, std::string_view data = {}) {
        send(viewer, op, glz::write_json(header).value_or("{}"), data);
    }

    void refuse(std::uint64_t viewer, const std::string& id, std::string message) {
        spdlog::info("scripts: viewer {}: {}", viewer, message);
        reply(viewer, script_op::error, {.id = id, .offset = {}, .last = {}, .message = std::move(message)});
    }

    [[nodiscard]] static ScriptShown shown(const ScriptRecord& record, bool mine) {
        return {.id = record.id,
                .name = record.name,
                .language = record.language,
                .minutes = record.minutes,
                .account = record.account,
                .state = record.state,
                .code = record.code,
                .message = record.message,
                .sent = record.sent,
                .started = record.started,
                .ended = record.ended,
                .length = record.length,
                .mine = mine,
                .from = std::nullopt,
                .schedule = record.schedule};
    }

    void tell_state(const Run& run, std::uint64_t viewer, bool mine) {
        auto state = shown(run.record, mine);
        state.from = run.output.has_value() ? run.output->start : 0;
        send(viewer, script_op::state, glz::write_json(state).value_or("{}"));
    }

    void tell_state(const Run& run) {
        for (const auto& [viewer, watcher] : run.watchers) {
            tell_state(run, viewer, watcher.mine);
        }
    }

    // As much of the output as each viewer has room for.
    void pump(Run& run) {
        if (!run.output.has_value()) {
            return;
        }
        const Tail& output = *run.output;
        for (auto& [viewer, watcher] : run.watchers) {
            while (watcher.sent - watcher.acked < kWindow && watcher.sent < output.end()) {
                const auto offset = std::max(watcher.sent, output.start);
                const auto data = std::string_view(output.kept).substr(offset - output.start, kChunk);
                reply(viewer, script_op::output,
                      {.id = run.record.id, .offset = offset, .last = {}, .message = {}}, data);
                // What was skipped was never sent, so it's not waited for.
                watcher.acked += offset - watcher.sent;
                watcher.sent = offset + data.size();
            }
        }
    }

    // Lets go of an output that's on disk and that nobody is reading.
    static void rest(Run& run) {
        const auto end = run.output.has_value() ? run.output->end() : 0;
        if (is_over(run.record) &&
            std::ranges::all_of(run.watchers, [end](const auto& entry) { return entry.second.sent >= end; })) {
            run.output.reset();
            run.watchers.clear();
        }
    }

    // --- Events ---

    void on(Connect& change) {
        // Another connection numbers its viewers anew.
        uploads.clear();
        for (auto& [serial, run] : runs) {
            run.watchers.clear();
            rest(run);
        }
        viewers = std::move(change.viewers);
        ready = false;
        copying.reset();
        published.reset();
        held.clear();  // the relay hands them over again
        change.done->set_value();
    }

    void on(const Ready&) { ready = true; }
    void on(const Follow& change) { options.system = change.system; }

    void on(const Copied& copied) {
        if (!copying.has_value()) {
            return;
        }
        const auto found = runs.find(copying->first);
        if (found == runs.end()) {
            copying.reset();  // forgotten meanwhile
        } else if (found->second.record.id == copied.run) {
            copying.reset();
            // What it was sealed with isn't needed here any more.
            found->second.record.copy.reset();
            static_cast<void>(save(found->first, found->second.record));
        }
    }

    void on(LeftScript& left) {
        on(Withdrawn{.run = left.run, .by = said_sender(left)});
        held.push_back(std::move(left));
        came = true;
    }

    // Once it's in line, it's its sender's to stop.
    void on(const Withdrawn& gone) {
        std::erase_if(held, [&](const LeftScript& one) { return one.run == gone.run && said_sender(one) == gone.by; });
    }

    template <typename Message>
    bool say(const Message& message) {
        const auto json = glz::write_json(message);
        return json.has_value() && viewers->tell_relay(*json);
    }

    // Says where to leave scripts for this PC, and puts in line those that
    // were, as soon as they can be.
    void deal() {
        if (!ready || !viewers.has_value() || !viewers->tell_relay || !viewers->sign) {
            return;
        }
        const auto now = std::chrono::steady_clock::now();
        if (published.has_value() && !came && now - dealt < kLookAgain) {
            return;
        }
        dealt = now;
        came = false;
        publish();
        for (auto& left : std::exchange(held, {})) {
            const auto [verdict, problem] = take(left);
            if (verdict == Verdict::later) {
                held.push_back(std::move(left));
                continue;
            }
            static_cast<void>(say(LeftDone{.run = left.run, .by = said_sender(left), .problem = problem}));
        }
        start_next();
    }

    void publish() {
        crypto::Bytes key;
        if (!broken.has_value()) {
            bool changed = false;
            key = mailbox.current(clock(), changed);
            if (changed && !replace_file(mailbox_file(), mailbox.json())) {
                spdlog::error("scripts: couldn't keep the mailbox's key (error {})", GetLastError());
                key.clear();
            }
        }
        if (published == key) {
            return;
        }
        const auto  languages = script_languages();
        const auto  statement = mailbox_statement(viewers->machine, languages.empty() ? crypto::Bytes{} : key, languages, clock());
        std::string signature = viewers->sign(statement);
        // Also when it can't be sent: the connection is as good as gone.
        published = std::move(key);
        if (signature.empty() || !say(MailboxSaid{.statement = statement, .signature = std::move(signature)})) {
            spdlog::warn("scripts: couldn't tell the relay where to leave scripts");
        }
    }

    enum class Verdict : std::uint8_t { later, settled };
    struct Outcome {
        Verdict                    verdict = Verdict::settled;
        std::optional<std::string> problem;
    };

    [[nodiscard]] Outcome take(const LeftScript& left) {
        const auto never = [](std::string_view why) { return Outcome{.problem = std::string(why)}; };
        const auto now = clock();
        const auto sealed = crypto::base64_decode(left.sealed);
        const auto order = sealed.has_value() ? read_order(viewers->machine, left, *sealed) : std::nullopt;
        if (broken.has_value() || !order.has_value() || !is_valid_id(order->run)) {
            return never("refused");
        }
        if (mailbox.was_taken(*order)) {
            return {};  // and the relay hasn't heard
        }
        if (order->issued > now + kAhead) {
            return {.verdict = Verdict::later, .problem = {}};
        }
        if (now / 1000 >= order->not_after) {
            return never("expired");
        }
        if (order->not_after - order->issued / 1000 > kLongest) {
            return never("refused");
        }
        const auto who = access.who(order->viewer, now / 1000);
        if (!who.has_value() || who->once || !who->may(may::scripts_wait) ||
            !who->permissions.has_as_any(may::scripts)) {
            spdlog::info("scripts: one that was left isn't run: {}",
                         who.has_value() ? "its sender may not leave any" : who.error());
            return never("refused");
        }
        const auto    opened = mailbox.open(viewers->machine, *order, *sealed);
        ScriptRequest header;
        if (!opened.has_value() ||
            glz::read<glz::opts{.error_on_unknown_keys = false}>(header, opened->header)) {
            return never("unreadable");
        }
        if (is_full() || is_nobodys(header.account)) {
            return {.verdict = Verdict::later, .problem = {}};  // until there's room, or somebody signs in
        }
        take(*order, *who, header, opened->script);
        return {};
    }

    void take(const ScriptOrder& order, const Admission& who, const ScriptRequest& header,
              const std::string& script) {
        const auto                 as = As::parse(header.account);
        std::optional<std::string> refused;
        if (installed(header.language).empty()) {
            refused = "this machine doesn't run that kind of script";
        } else if (const auto why = refuses(who, as); why.has_value()) {
            refused = why;
        } else if (script.empty() || script.size() > kMaxScript) {
            refused = "a script is 64 KB at most, and not empty";
        }
        const bool known = std::ranges::any_of(runs, [&](const auto& it) {
            return it.second.record.by == who.key && it.second.record.id == order.run;
        });
        std::optional<std::uint64_t> serial;
        if (!known) {
            ScriptRecord record{.id = order.run,
                                .by = who.key,
                                .name = tidy(header.name),
                                .language = header.language,
                                .minutes = std::clamp(header.minutes, 1U, kMaxMinutes),
                                .account = as.value_or(As{}).text(),
                                .state = std::string(kWaiting),
                                .code = std::nullopt,
                                .message = refused,
                                .sent = order.issued,
                                .started = std::nullopt,
                                .ended = std::nullopt,
                                .length = 0,
                                .schedule = std::nullopt,
                                .copy = header.copy.has_value() && key_of(*header.copy) ? header.copy : std::nullopt};
            spdlog::info("scripts: \"{}\" was left here", record.name);
            serial = put_in_line(std::move(record), who, script);
        }
        // Only now, and before it starts: until then the record has it.
        mailbox.take(order);
        if (!replace_file(mailbox_file(), mailbox.json())) {
            spdlog::error("scripts: couldn't keep that a script was taken (error {})", GetLastError());
        }
        if (serial.has_value() && refused.has_value()) {
            std::erase(waiting, *serial);
            finish(*serial, kFailed, std::nullopt);
        }
    }

    // Has the relay keep how a script went, for whoever sent it: one at a
    // time, the oldest first, each until it says that it has it.
    void leave_copy() {
        const auto now = std::chrono::steady_clock::now();
        if (!ready || !viewers.has_value() || !viewers->tell_relay ||
            (copying.has_value() && now - copying->second < kUnheard)) {
            return;
        }
        const auto found = std::ranges::find_if(
            runs, [](const auto& it) { return is_over(it.second.record) && it.second.record.copy.has_value(); });
        if (found == runs.end()) {
            return;
        }
        const auto& [serial, run] = *found;
        const ScriptRecord& record = run.record;
        const auto          key = key_of(*record.copy);
        if (!key.has_value()) {
            return;
        }
        const std::string output = read_file(file(serial, "out"));
        auto              about = shown(record, true);
        about.from = record.length - std::min<std::uint64_t>(record.length, output.size());
        const ScriptCopy copy{.to = record.by,
                              .run = record.id,
                              .key = record.copy->sealed,
                              .about = seal_part(*key, record.id, "about", glz::write_json(about).value_or("{}")),
                              .output = seal_part(*key, record.id, "output", output)};
        // Also when it can't be sent: the connection is as good as gone.
        copying.emplace(serial, now);
        if (const auto json = glz::write_json(copy); !json.has_value() || !viewers->tell_relay(*json)) {
            spdlog::warn("scripts: couldn't leave a copy of the results on the relay");
        }
    }

    void on(const Drop& drop) {
        std::erase_if(uploads, [&](const auto& entry) { return entry.first.first == drop.viewer; });
        for (auto& [serial, run] : runs) {
            if (run.watchers.erase(drop.viewer) > 0) {
                rest(run);
            }
        }
    }

    void on(const Printed& printed) {
        const auto found = runs.find(printed.serial);
        if (found == runs.end()) {
            return;
        }
        Run& run = found->second;
        if (!run.output.has_value()) {
            run.output.emplace();
        }
        run.output->append(printed.data);
        run.record.length = run.output->end();
        pump(run);
    }

    void on(const Ended& ended) {
        follower.join();
        program = {};
        finish(ended.serial, ended.state, ended.code);
        start_next();
    }

    void on(Request& request) {
        ScriptRequest header;
        if (glz::read<glz::opts{.error_on_unknown_keys = false}>(header, request.message.header) ||
            !is_valid_id(header.id) || !viewers.has_value()) {
            return;
        }
        const auto viewer = request.viewer;
        // It may have left since, or lost its access.
        const auto who = viewers->sender(viewer);
        if (!who.has_value()) {
            return;
        }
        const auto&            bytes = request.message.data;
        const std::string_view data(reinterpret_cast<const char*>(bytes.data()), bytes.size());
        if (request.message.op >= script_op::schedule && !who->may(may::scripts_schedule)) {
            refuse(viewer, header.id, "you may not schedule scripts on this machine");
            return;
        }
        switch (request.message.op) {
            case script_op::run:
            case script_op::schedule:
                receive(viewer, *who, header, data, request.message.op == script_op::schedule);
                break;
            case script_op::schedules:
                list_schedules(viewer, *who, header.id);
                break;
            case script_op::unschedule:
                unschedule(viewer, *who, header.id);
                break;
            case script_op::pause:
                pause(viewer, *who, header.id, header.paused);
                break;
            case script_op::script:
                send_script(viewer, *who, header.id);
                break;
            case script_op::part: {
                const auto found = uploads.find({viewer, header.id});
                if (found == uploads.end()) {
                    break;
                }
                if (found->second.script.size() != header.offset) {
                    uploads.erase(found);
                    refuse(viewer, header.id, "part of the script went missing; send it again");
                    break;
                }
                found->second.script.append(data);
                received(viewer, *who, header.id);
                break;
            }
            case script_op::runs:
                list(viewer, *who, header.id);
                break;
            case script_op::watch:
                if (const auto serial = find(*who, header.id); serial.has_value()) {
                    watch(*serial, viewer, *who, header.offset);
                } else {
                    refuse(viewer, header.id, "this machine doesn't have that run any more");
                }
                break;
            case script_op::ack:
                if (const auto serial = find(*who, header.id); serial.has_value()) {
                    Run& run = runs.at(*serial);
                    if (const auto watcher = run.watchers.find(viewer); watcher != run.watchers.end()) {
                        watcher->second.acked =
                            std::clamp(header.received, watcher->second.acked, watcher->second.sent);
                    }
                    pump(run);
                    rest(run);
                }
                break;
            case script_op::stop:
                if (const auto serial = find(*who, header.id); serial.has_value()) {
                    const bool mine = runs.at(*serial).record.by == who->key;
                    stop(*serial, mine ? std::nullopt : std::optional<std::string>("this machine's owner stopped it"));
                }
                break;
            default:
                break;
        }
    }

    // Stops what its sender may no longer have here, with the relay
    // unreachable too.
    void reap() {
        std::vector<std::pair<std::uint64_t, std::string>> ended;
        for (const auto& [serial, run] : runs) {
            if (!run.terms.has_value()) {
                continue;
            }
            const auto as = as_of(run.record.account);
            if (as.is_system() && !options.system) {
                ended.emplace_back(serial, "this machine doesn't let you run scripts as SYSTEM");
                continue;
            }
            if (auto why = access.ended_as(*run.terms, may::scripts, as, clock() / 1000); why.has_value()) {
                ended.emplace_back(serial, std::move(*why));
            }
        }
        for (auto& [serial, why] : ended) {
            stop(serial, std::move(why));
        }
    }

    [[nodiscard]] static Admission without_passwords(Admission who) {
        who.signed_in.clear();
        return who;
    }

    // Why they can't have one run as that account, if so.
    [[nodiscard]] std::optional<std::string> refuses(const Admission& who, const std::optional<As>& as) const {
        if (!as.has_value()) {
            return "the machine doesn't know that account";
        }
        if (as->is_system() && !(options.system && who.may_as(may::scripts, *as))) {
            return "this machine doesn't let you run scripts as SYSTEM";
        }
        if (!who.may_as(may::scripts, *as)) {
            return "you may not run scripts as that account on this machine";
        }
        return std::nullopt;
    }

    // Of what's kept here, which was looked at before.
    [[nodiscard]] static As as_of(const std::optional<std::string>& account) {
        return As::parse(account).value_or(As{});
    }

    // Whether it's for whoever is signed in, while nobody is.
    [[nodiscard]] bool is_nobodys(const std::optional<std::string>& account) const {
        return as_of(account).is_user() && !options.as_self && !win::signed_in_user().token;
    }

    // --- Runs ---

    // A run this account sent; or anyone's, for the owner.
    [[nodiscard]] std::optional<std::uint64_t> find(const Admission& who, std::string_view id) const {
        std::optional<std::uint64_t> any;
        for (auto it = runs.rbegin(); it != runs.rend(); ++it) {
            if (it->second.record.id != id) {
                continue;
            }
            if (it->second.record.by == who.key) {
                return it->first;
            }
            if (!any.has_value()) {
                any = it->first;
            }
        }
        return any.has_value() && who.owner ? any : std::nullopt;
    }

    void receive(std::uint64_t viewer, const Admission& who, const ScriptRequest& header,
                 std::string_view script, bool scheduled) {
        for (const auto& [serial, run] : runs) {
            if (!scheduled && run.record.by == who.key && run.record.id == header.id) {
                watch(serial, viewer, who, 0);
                return;
            }
        }
        const auto as = As::parse(header.account);
        const auto uploading = std::ranges::count_if(uploads, [&](const auto& it) { return it.first.first == viewer; });
        if (broken.has_value()) {
            refuse(viewer, header.id, *broken);
        } else if (who.once) {
            refuse(viewer, header.id, "a share for one visit can't run scripts");
        } else if (const auto why = refuses(who, as); why.has_value()) {
            refuse(viewer, header.id, *why);
        } else if (scheduled && refuses(without_passwords(who), as).has_value()) {
            // It isn't kept, so there's none when its turn comes.
            refuse(viewer, header.id, "an account that takes its password can't have scripts scheduled");
        } else if (installed(header.language).empty()) {
            refuse(viewer, header.id, "this machine doesn't run that kind of script");
        } else if (header.length == 0 || header.length > kMaxScript) {
            refuse(viewer, header.id, "a script is 64 KB at most, and not empty");
        } else if (static_cast<std::size_t>(uploading) >= kMaxUploads) {
            refuse(viewer, header.id, "too many scripts at once");
        } else if (scheduled && (!schedule::is_valid(header.when) || header.id.size() > kMaxScheduleId)) {
            refuse(viewer, header.id, "this machine can't run a script at those times");
        } else {
            ScriptRecord record{.id = header.id,
                                .by = who.key,
                                .name = tidy(header.name),
                                .language = header.language,
                                .minutes = std::clamp(header.minutes, 1U, kMaxMinutes),
                                .account = as.value_or(As{}).text(),
                                .state = std::string(kWaiting),
                                .code = std::nullopt,
                                .message = std::nullopt,
                                .sent = now_ms(),
                                .started = std::nullopt,
                                .ended = std::nullopt,
                                .length = 0,
                                .schedule = std::nullopt,
                                .copy = header.copy.has_value() && key_of(*header.copy) ? header.copy : std::nullopt};
            std::optional<ScriptSchedule> schedule;
            if (scheduled) {
                schedule = ScriptSchedule{.id = record.id,
                                          .by = record.by,
                                          .name = record.name,
                                          .language = record.language,
                                          .minutes = record.minutes,
                                          .account = record.account,
                                          .when = header.when,
                                          .catch_up = header.catch_up,
                                          .paused = header.paused,
                                          .taken = 0,
                                          .copy = record.copy};
            }
            uploads.insert_or_assign({viewer, header.id},
                                     Upload{.record = std::move(record),
                                            .length = static_cast<std::size_t>(header.length),
                                            .script = std::string(script),
                                            .schedule = std::move(schedule)});
            received(viewer, who, header.id);
        }
    }

    // Puts it in line once all of it is here.
    void received(std::uint64_t viewer, const Admission& who, const std::string& id) {
        const auto found = uploads.find({viewer, id});
        if (found->second.script.size() < found->second.length) {
            return;
        }
        Upload upload = std::move(found->second);
        uploads.erase(found);
        if (upload.script.size() > upload.length) {
            refuse(viewer, id, "the script isn't the length it was said to be");
            return;
        }
        if (upload.schedule.has_value()) {
            schedule_script(viewer, who, std::move(*upload.schedule), std::move(upload.script));
            return;
        }
        if (is_full()) {
            refuse(viewer, id, "too many scripts are waiting on this machine");
            return;
        }
        const std::string name = upload.record.name;
        const auto        serial = put_in_line(std::move(upload.record), who, std::move(upload.script));
        if (!serial.has_value()) {
            refuse(viewer, id, "couldn't keep the script");
            return;
        }
        spdlog::info("scripts: viewer {} sent \"{}\"", viewer, name);
        watch(*serial, viewer, who, 0);
        start_next();
    }

    // Whether as many wait as may, but for the schedules'.
    [[nodiscard]] bool is_full() const {
        const auto sent = std::ranges::count_if(
            waiting, [this](std::uint64_t serial) { return !runs.at(serial).record.schedule.has_value(); });
        return static_cast<std::size_t>(sent) >= kMaxWaiting;
    }

    [[nodiscard]] std::optional<std::uint64_t> put_in_line(ScriptRecord record, const Admission& terms,
                                                           std::string script) {
        const std::uint64_t serial = runs.empty() ? 1 : runs.rbegin()->first + 1;
        if (!save(serial, record)) {
            return std::nullopt;
        }
        const auto schedule = record.schedule;
        Run        run;
        run.record = std::move(record);
        run.terms = terms;
        run.script = std::move(script);
        run.output.emplace();
        runs.emplace(serial, std::move(run));
        waiting.push_back(serial);
        if (schedule.has_value()) {
            forget_old(kMaxTurns, [&](const Run& one) { return one.record.schedule == schedule; });
        }
        forget_old(kMaxRuns, [](const Run&) { return true; });
        return serial;
    }

    // The oldest of these that are over, but for the last `most`.
    template <typename These>
    void forget_old(std::size_t most, These these) {
        auto count = static_cast<std::size_t>(
            std::ranges::count_if(runs, [&](const auto& entry) { return these(entry.second); }));
        for (auto it = runs.begin(); it != runs.end() && count > most;) {
            if (these(it->second) && is_over(it->second.record)) {
                forget(it->first);
                it = runs.erase(it);
                --count;
            } else {
                ++it;
            }
        }
    }

    // --- Schedules ---

    [[nodiscard]] std::int64_t clock() const { return options.clock ? options.clock() : now_ms(); }

    [[nodiscard]] std::int64_t clock_on_the_wall() const {
        return schedule::wall(clock()).time_since_epoch().count();
    }

    // One of theirs; or anyone's, for the owner.
    [[nodiscard]] std::optional<std::uint64_t> numbered(const Admission& who, std::string_view id) const {
        const auto found = std::ranges::find_if(
            schedules, [&](const auto& it) { return it.second.kept.id == id && theirs(who, it.second.kept); });
        return found == schedules.end() ? std::nullopt : std::optional(found->first);
    }

    [[nodiscard]] static bool theirs(const Admission& who, const ScriptSchedule& schedule) {
        return who.owner || schedule.by == who.key;
    }

    void schedule_script(std::uint64_t viewer, const Admission& who, ScriptSchedule schedule, std::string script) {
        const auto known = numbered(who, schedule.id);
        if (!known.has_value() && std::ranges::any_of(schedules, [&](const auto& it) { return it.second.kept.id == schedule.id; })) {
            refuse(viewer, schedule.id, std::string(kNoSchedule));
            return;
        }
        if (!win::to_wide(script).has_value()) {
            refuse(viewer, schedule.id, "a script that's scheduled has to be text");
            return;
        }
        if (!known.has_value() && schedules.size() >= kMaxSchedules) {
            refuse(viewer, schedule.id, "this machine has 20 schedules, and takes no more");
            return;
        }
        const std::uint64_t number =
            known.has_value() ? *known : (schedules.empty() ? 1 : schedules.rbegin()->first + 1);
        schedule.taken = clock_on_the_wall();
        if (!replace_file(file(number, "scheduled"), script) || !save(number, schedule)) {
            refuse(viewer, schedule.id, "couldn't keep the schedule");
            return;
        }
        spdlog::info("scripts: viewer {} scheduled \"{}\"", viewer, schedule.name);
        const auto& kept =
            schedules.insert_or_assign(number, Scheduled{.kept = std::move(schedule), .script = std::move(script)})
                .first->second.kept;
        tell_schedules(viewer, kept.id, true, {shown(kept)});
    }

    void unschedule(std::uint64_t viewer, const Admission& who, const std::string& id) {
        if (const auto number = numbered(who, id); number.has_value()) {
            std::error_code error;
            fs::remove(file(*number, "schedule"), error);
            if (error) {
                refuse(viewer, id, "couldn't remove the schedule");
                return;
            }
            fs::remove(file(*number, "scheduled"), error);
            spdlog::info("scripts: viewer {} removed the schedule \"{}\"", viewer, schedules.at(*number).kept.name);
            schedules.erase(*number);
        }
        tell_schedules(viewer, id, true, {});
    }

    void pause(std::uint64_t viewer, const Admission& who, const std::string& id, bool paused) {
        const auto number = numbered(who, id);
        if (!number.has_value()) {
            refuse(viewer, id, std::string(kNoSchedule));
            return;
        }
        ScriptSchedule changed = schedules.at(*number).kept;
        changed.paused = paused;
        // What it missed meanwhile isn't made up for.
        changed.taken = clock_on_the_wall();
        if (!save(*number, changed)) {
            refuse(viewer, id, "couldn't keep the schedule");
            return;
        }
        schedules.at(*number).kept = std::move(changed);
        tell_schedules(viewer, id, true, {shown(schedules.at(*number).kept)});
    }

    void send_script(std::uint64_t viewer, const Admission& who, const std::string& id) {
        const auto number = numbered(who, id);
        if (!number.has_value()) {
            refuse(viewer, id, std::string(kNoSchedule));
            return;
        }
        const std::string_view script = schedules.at(*number).script;
        for (std::size_t offset = 0; offset < script.size(); offset += kChunk) {
            reply(viewer, script_op::text,
                  {.id = id, .offset = offset, .last = {}, .message = {}, .length = script.size()},
                  script.substr(offset, kChunk));
        }
    }

    void list_schedules(std::uint64_t viewer, const Admission& who, const std::string& id) {
        std::vector<std::vector<ScheduleShown>> pages(1);
        for (const auto& [number, schedule] : schedules) {
            if (!theirs(who, schedule.kept)) {
                continue;
            }
            if (pages.back().size() == kListedAtOnce) {
                pages.emplace_back();
            }
            pages.back().push_back(shown(schedule.kept));
        }
        for (std::size_t i = 0; i < pages.size(); ++i) {
            tell_schedules(viewer, id, i + 1 == pages.size(), pages[i]);
        }
    }

    // For one that was changed: how it is now, or nothing if it's gone.
    void tell_schedules(std::uint64_t viewer, const std::string& id, bool last, const std::vector<ScheduleShown>& page) {
        reply(viewer, script_op::scheduled, {.id = id, .offset = {}, .last = last, .message = {}},
              glz::write_json(page).value_or("[]"));
    }

    // With when it's next, and how it went last.
    [[nodiscard]] ScheduleShown shown(const ScriptSchedule& schedule) const {
        ScheduleShown shows{.id = schedule.id,
                            .name = schedule.name,
                            .language = schedule.language,
                            .minutes = schedule.minutes,
                            .account = schedule.account,
                            .when = schedule.when,
                            .catch_up = schedule.catch_up,
                            .paused = schedule.paused,
                            .next = std::nullopt,
                            .latest = std::nullopt};
        if (!schedule.paused) {
            shows.next = schedule::next(schedule.when, taken(schedule));
        }
        for (auto it = runs.rbegin(); it != runs.rend(); ++it) {
            if (it->second.record.schedule == schedule.id) {
                shows.latest = shown(it->second.record, true);
                break;
            }
        }
        return shows;
    }

    [[nodiscard]] static schedule::Wall taken(const ScriptSchedule& schedule) {
        return schedule::Wall(std::chrono::minutes(schedule.taken));
    }

    // Puts in line each schedule whose turn has come, if its author may still
    // have it run.
    void take_turns() {
        if (access.number() == 0) {
            return;  // not before it's known whose this PC is
        }
        const auto now = clock();
        const auto here = schedule::wall(now);
        for (auto& [number, schedule] : schedules) {
            ScriptSchedule& kept = schedule.kept;
            if (kept.paused) {
                continue;
            }
            // The clock was wrong when it was set, or last ran.
            if (taken(kept) > here + std::chrono::days(1)) {
                kept.taken = here.time_since_epoch().count();
            }
            const auto turn = schedule::due(kept.when, taken(kept), now);
            if (!turn.has_value()) {
                continue;
            }
            if (kept.catch_up && is_nobodys(kept.account)) {
                continue;  // until somebody signs in
            }
            kept.taken = turn->at.time_since_epoch().count();
            if (turn->missed && !kept.catch_up) {
                spdlog::info("scripts: the schedule \"{}\" missed its turn", kept.name);
            } else {
                const auto who = access.who(kept.by, now / 1000);
                if (who.has_value() && !who->once && who->may(may::scripts_schedule)) {
                    take_turn(schedule, turn->at, *who);
                } else {
                    spdlog::warn("scripts: the schedule \"{}\" doesn't run: {}", kept.name,
                                 who.has_value() ? "its author may not have any" : who.error());
                }
            }
            // Only now: a turn is known by its id if this is never reached.
            static_cast<void>(save(number, kept));
        }
        start_next();
    }

    void take_turn(const Scheduled& schedule, schedule::Wall turn, const Admission& who) {
        const ScriptSchedule& kept = schedule.kept;
        if (const auto why = refuses(who, as_of(kept.account)); why.has_value()) {
            spdlog::warn("scripts: the schedule \"{}\" doesn't run: {}", kept.name, *why);
            return;
        }
        const std::string     id = schedule::run_id(kept.id, turn);
        for (const auto& [serial, run] : runs) {
            if (run.record.id == id) {
                return;
            }
            if (run.record.schedule == kept.id && !is_over(run.record)) {
                spdlog::info("scripts: the schedule \"{}\" still runs from its last turn", kept.name);
                return;
            }
        }
        spdlog::info("scripts: it's time for \"{}\"", kept.name);
        static_cast<void>(put_in_line(ScriptRecord{.id = id,
                                                   .by = kept.by,
                                                   .name = kept.name,
                                                   .language = kept.language,
                                                   .minutes = kept.minutes,
                                                   .account = kept.account,
                                                   .state = std::string(kWaiting),
                                                   .code = std::nullopt,
                                                   .message = std::nullopt,
                                                   .sent = now_ms(),
                                                   .started = std::nullopt,
                                                   .ended = std::nullopt,
                                                   .length = 0,
                                                   .schedule = kept.id,
                                                   .copy = kept.copy},
                                      who, schedule.script));
    }

    // Its state, then its output from `offset` on, as it comes.
    void watch(std::uint64_t serial, std::uint64_t viewer, const Admission& who, std::uint64_t offset) {
        Run& run = runs.at(serial);
        if (!run.output.has_value()) {
            Tail tail{.kept = read_file(file(serial, "out")), .start = 0};
            tail.start = run.record.length - std::min<std::uint64_t>(run.record.length, tail.kept.size());
            run.output = std::move(tail);
        }
        const auto from = std::min(offset, run.output->end());
        const bool mine = run.record.by == who.key;
        run.watchers.insert_or_assign(viewer, Watcher{.sent = from, .acked = from, .mine = mine});
        tell_state(run, viewer, mine);
        pump(run);
        rest(run);
    }

    void list(std::uint64_t viewer, const Admission& who, const std::string& id) {
        std::vector<std::vector<ScriptShown>> pages(1);
        for (auto it = runs.rbegin(); it != runs.rend(); ++it) {
            const auto& record = it->second.record;
            if (!who.owner && record.by != who.key) {
                continue;
            }
            if (pages.back().size() == kListedAtOnce) {
                pages.emplace_back();
            }
            pages.back().push_back(shown(record, record.by == who.key));
        }
        const auto accounts = win::offered(who, {may::scripts}, options.system);
        for (std::size_t i = 0; i < pages.size(); ++i) {
            reply(viewer, script_op::listed,
                  {.id = id, .offset = {}, .last = i + 1 == pages.size(), .message = {}, .length = {}, .accounts = accounts},
                  glz::write_json(pages[i]).value_or("[]"));
        }
    }

    void stop(std::uint64_t serial, std::optional<std::string> reason) {
        Run& run = runs.at(serial);
        if (is_over(run.record)) {
            return;
        }
        run.reason = std::move(reason);
        if (running == serial) {
            run.terms.reset();             // once is enough
            SetEvent(program.stop.get());  // and Ended comes when it has
            return;
        }
        std::erase(waiting, serial);
        finish(serial, kStopped, std::nullopt);
    }

    void finish(std::uint64_t serial, std::string_view state, std::optional<std::int32_t> code) {
        Run& run = runs.at(serial);
        run.record.state = state;
        run.record.code = code;
        run.record.ended = now_ms();
        if (state == kStopped) {
            run.record.message = std::exchange(run.reason, std::nullopt);
        }
        run.terms.reset();
        run.script.clear();
        if (!run.output.has_value()) {
            run.output.emplace();
        }
        run.output->trim();
        if (!replace_file(file(serial, "out"), run.output->kept)) {
            spdlog::error("scripts: couldn't keep a script's output (error {})", GetLastError());
        }
        static_cast<void>(save(serial, run.record));
        std::error_code ignored;
        fs::remove_all(workplace(serial), ignored);
        spdlog::info("scripts: \"{}\" is over: {}{}", run.record.name, state,
                     code.has_value() ? std::format(", exit code {}", *code) : "");
        tell_state(run);
        rest(run);
        if (running == serial) {
            running.reset();
        }
    }

    void start_next() {
        while (!running.has_value() && !waiting.empty()) {
            const auto serial = waiting.front();
            waiting.pop_front();
            Run& run = runs.at(serial);
            auto started = start(serial, run);
            if (!started.has_value()) {
                run.record.message = started.error();
                finish(serial, kFailed, std::nullopt);
                continue;
            }
            run.script.clear();
            run.record.state = kRunning;
            run.record.started = now_ms();
            static_cast<void>(save(serial, run.record));
            running = serial;
            program = std::move(*started);
            const auto limit = std::chrono::minutes(run.record.minutes);
            follower = std::jthread([this, serial, limit] { follow(serial, limit); });
            tell_state(run);
        }
    }

    [[nodiscard]] std::expected<Program, std::string> start(std::uint64_t serial, const Run& run) {
        const As     as = as_of(run.record.account);
        win::Account account;
        if (as.is_system() && !options.system) {
            return std::unexpected(std::string("this machine doesn't let scripts run as SYSTEM any more"));
        }
        if (!options.as_self || !as.is_user()) {
            auto found = win::account_of(as, run.terms.has_value() ? run.terms->token_of(as) : nullptr);
            if (!found.has_value()) {
                return std::unexpected(std::move(found.error()));
            }
            account = std::move(*found);
        }
        const std::wstring program_path = installed(run.record.language);
        if (program_path.empty()) {
            return std::unexpected(std::string("this machine doesn't run that kind of script any more"));
        }
        // In a folder of its own, which only that account can read, and
        // can't change.
        const fs::path place = workplace(serial);
        if (auto made = make_folder(place, account.token ? sid_of(account.token.get()) : std::wstring{});
            !made.has_value()) {
            return std::unexpected("couldn't keep the script: " + made.error());
        }
        const bool     batch = run.record.language == "cmd";
        const fs::path path = place / (batch ? "script.cmd" : "script.ps1");
        if (!write_file(path, batch ? with_line_ends(run.script) : run.script)) {
            return std::unexpected(std::format("couldn't keep the script (Win32 error {})", GetLastError()));
        }
        return launch(std::move(account), as.is_system(), program_path,
                      command_line(run.record.language, program_path, path));
    }

    // --- The follower's thread ---

    // Waits while the worker is behind: the program does too, once its pipe
    // is full.
    void said(std::uint64_t serial, std::string data) {
        std::unique_lock lock(mutex);
        room.wait(lock, [this] { return stopping || unread < kMaxUnread; });
        queue.emplace_back(Printed{.serial = serial, .data = std::move(data)});
        ++unread;
        lock.unlock();
        wake.notify_one();
    }

    // Passes on what's there to read, up to about `most` bytes; false when
    // there was nothing.
    bool drain(std::uint64_t serial, std::size_t most) {
        bool any = false;
        while (most > 0) {
            DWORD there = 0;
            if (PeekNamedPipe(program.output.get(), nullptr, 0, nullptr, &there, nullptr) == FALSE || there == 0) {
                break;
            }
            std::string data(std::min<std::size_t>({there, kChunk, most}), '\0');
            DWORD       read = 0;
            if (ReadFile(program.output.get(), data.data(), static_cast<DWORD>(data.size()), &read, nullptr) == FALSE ||
                read == 0) {
                break;
            }
            data.resize(read);
            most -= read;
            said(serial, std::move(data));
            any = true;
        }
        return any;
    }

    void follow(std::uint64_t serial, std::chrono::minutes limit) {
        const auto                  deadline = std::chrono::steady_clock::now() + limit;
        const std::array<HANDLE, 2> waits{program.stop.get(), program.process.get()};
        std::string_view            state = kDone;
        std::optional<std::int32_t> code;
        for (;;) {
            const bool  busy = drain(serial, kChunk * 4);
            const DWORD what = WaitForMultipleObjects(static_cast<DWORD>(waits.size()), waits.data(), FALSE,
                                                      busy ? 0 : static_cast<DWORD>(kLook.count()));
            if (what == WAIT_OBJECT_0) {
                state = kStopped;
                break;
            }
            if (what == WAIT_OBJECT_0 + 1) {
                DWORD raw = 0;
                GetExitCodeProcess(program.process.get(), &raw);
                code = static_cast<std::int32_t>(raw);
                break;
            }
            if (std::chrono::steady_clock::now() >= deadline) {
                state = kTimedOut;
                break;
            }
        }
        if (state == kDone) {
            // Something it started and left running stays, as on Linux.
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION none{};
            SetInformationJobObject(program.job.get(), JobObjectExtendedLimitInformation, &none, sizeof(none));
        } else {
            TerminateJobObject(program.job.get(), 1);
            WaitForSingleObject(program.process.get(), 3000);
        }
        // The last of what it printed; not whatever such a one goes on to.
        drain(serial, kKeep);
        push(Ended{.serial = serial, .state = state, .code = code});
    }
};

Scripts::Scripts(ScriptsOptions options, const Access& access)
    : impl_(std::make_unique<Impl>(std::move(options), access)) {}

Scripts::~Scripts() = default;

void Scripts::follow(bool system) {
    impl_->push(Follow{.system = system});
}

void Scripts::connect(ScriptViewers viewers) {
    impl_->set_viewers(std::move(viewers));
}

void Scripts::disconnect() {
    impl_->set_viewers(std::nullopt);
}

void Scripts::relay_ready() {
    impl_->push(Ready{});
}

void Scripts::copied(std::string run) {
    impl_->push(Copied{.run = std::move(run)});
}

void Scripts::left(LeftScript script) {
    impl_->push(std::move(script));
}

void Scripts::withdrawn(std::string run, std::string by) {
    impl_->push(Withdrawn{.run = std::move(run), .by = std::move(by)});
}

void Scripts::handle(std::uint64_t viewer, ChannelMessage message) {
    impl_->push(Request{.viewer = viewer, .message = std::move(message)});
}

void Scripts::drop_viewer(std::uint64_t viewer) {
    impl_->push(Drop{.viewer = viewer});
}

}  // namespace hawk::service
