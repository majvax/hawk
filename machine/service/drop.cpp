#include "drop.hpp"

#include "common/input_pipe.hpp"

#include <windows.h>
#include <userenv.h>

#include <algorithm>
#include <array>
#include <cmath>
#include <cstddef>
#include <format>
#include <utility>

namespace hawk::service {

namespace {

using win::UniqueHandle;

// A pipe whose `theirs` end the helper inherits.
struct Pipe {
    UniqueHandle ours;
    UniqueHandle theirs;
};

// Room for every path at once, so that writing them never waits for the
// helper to read.
constexpr DWORD kPipeSize = 1024 * 1024;

[[nodiscard]] std::optional<Pipe> make_pipe(bool we_write) {
    HANDLE read = nullptr;
    HANDLE write = nullptr;
    if (CreatePipe(&read, &write, nullptr, kPipeSize) == FALSE) {
        return std::nullopt;
    }
    Pipe pipe{.ours = UniqueHandle(we_write ? write : read), .theirs = UniqueHandle(we_write ? read : write)};
    if (SetHandleInformation(pipe.theirs.get(), HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) == FALSE) {
        return std::nullopt;
    }
    return pipe;
}

// hawk-capture.exe, beside this service.
[[nodiscard]] std::wstring helper_path() {
    std::wstring path(32768, L'\0');
    path.resize(GetModuleFileNameW(nullptr, path.data(), static_cast<DWORD>(path.size())));
    path.erase(path.find_last_of(L'\\') + 1);
    return path + L"hawk-capture.exe";
}

}  // namespace

std::expected<PlacedDrop, std::string> PlacedDrop::aim(HANDLE user, double x, double y, const std::string& display,
                                                       bool primary_only) {
    const auto failure = [](const char* what) {
        return std::unexpected(std::format("couldn't {} (Win32 error {})", what, GetLastError()));
    };
    if (!std::isfinite(x) || !std::isfinite(y)) {
        return std::unexpected("that's nowhere on the screen");
    }
    auto paths = make_pipe(true);
    auto answer = make_pipe(false);
    if (!paths.has_value() || !answer.has_value()) {
        return failure("open a pipe");
    }

    const auto   executable = helper_path();
    std::wstring command_line = std::format(L"\"{}\" --drop {:.6f} {:.6f}", executable, std::clamp(x, 0.0, 1.0),
                                            std::clamp(y, 0.0, 1.0));
    if (ipc::is_display_id(display)) {
        command_line += L" --display " + std::wstring(display.begin(), display.end());
    }
    if (primary_only) {
        command_line += L" --primary-only";
    }

    // It inherits its two pipe ends and nothing else of the service's.
    std::array<HANDLE, 2> inherited{paths->theirs.get(), answer->theirs.get()};
    SIZE_T                attribute_size = 0;
    InitializeProcThreadAttributeList(nullptr, 1, 0, &attribute_size);
    std::vector<std::byte> attribute_buffer(attribute_size);
    auto* attributes = reinterpret_cast<LPPROC_THREAD_ATTRIBUTE_LIST>(attribute_buffer.data());
    if (InitializeProcThreadAttributeList(attributes, 1, 0, &attribute_size) == FALSE) {
        return failure("set up the helper");
    }
    if (UpdateProcThreadAttribute(attributes, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, inherited.data(), sizeof(inherited),
                                  nullptr, nullptr) == FALSE) {
        DeleteProcThreadAttributeList(attributes);
        return failure("set up the helper");
    }

    std::wstring   desktop = L"winsta0\\default";
    STARTUPINFOEXW startup{};
    startup.StartupInfo.cb = sizeof(startup);
    startup.StartupInfo.lpDesktop = desktop.data();
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = paths->theirs.get();
    startup.StartupInfo.hStdOutput = answer->theirs.get();
    startup.lpAttributeList = attributes;
    void* environment = nullptr;
    CreateEnvironmentBlock(&environment, user, FALSE);
    PROCESS_INFORMATION process{};
    const BOOL          started = CreateProcessAsUserW(
        user, executable.c_str(), command_line.data(), nullptr, nullptr, TRUE,
        EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW, environment, nullptr,
        &startup.StartupInfo, &process);
    const DWORD error = GetLastError();
    DeleteProcThreadAttributeList(attributes);
    if (environment != nullptr) {
        DestroyEnvironmentBlock(environment);
    }
    if (started == FALSE) {
        SetLastError(error);
        return failure("start the helper");
    }
    CloseHandle(process.hThread);
    PlacedDrop drop;
    drop.process_.reset(process.hProcess);
    drop.paths_ = std::move(paths->ours);
    drop.answer_ = std::move(answer->ours);
    return drop;
}

void PlacedDrop::drop(const std::vector<std::wstring>& paths) {
    std::string text;
    for (const auto& path : paths) {
        text += win::to_utf8(path);
        text += '\0';
    }
    DWORD written = 0;
    WriteFile(paths_.get(), text.data(), static_cast<DWORD>(text.size()), &written, nullptr);
    paths_.reset();
}

std::optional<ipc::DropResult> PlacedDrop::result() {
    // Before looking for an answer: it may come just before the exit.
    const bool ended = WaitForSingleObject(process_.get(), 0) != WAIT_TIMEOUT;
    DWORD      waiting = 0;
    char       byte = 0;
    DWORD      read = 0;
    if (PeekNamedPipe(answer_.get(), nullptr, 0, nullptr, &waiting, nullptr) != FALSE && waiting != 0 &&
        ReadFile(answer_.get(), &byte, 1, &read, nullptr) != FALSE && read == 1) {
        switch (const auto result = static_cast<ipc::DropResult>(byte)) {
            case ipc::DropResult::dropped:
            case ipc::DropResult::refused:
            case ipc::DropResult::changed:
                return result;
            default:
                return ipc::DropResult::failed;
        }
    }
    return ended ? std::optional(ipc::DropResult::failed) : std::nullopt;
}

}  // namespace hawk::service
