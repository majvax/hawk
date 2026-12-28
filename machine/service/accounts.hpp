#pragma once

#include "win_util.hpp"

#include <windows.h>
#include <shlobj.h>

#include <array>
#include <cstddef>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

// Whom the service starts things as for a viewer, and the shells Windows
// has to start: for the shells (shell.cpp) and scripts (scripts.cpp).
namespace hawk::service::win {

// "DOMAIN\\user" for a token, for the log; empty if it can't be told. Also
// how a SYSTEM token is told from a user's, so neither passes for the other.
struct AccountInfo {
    std::string name;
    bool        system = true;
};

[[nodiscard]] inline AccountInfo describe(HANDLE token) {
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

// The shells a viewer can choose besides the configured command.
struct KnownShell {
    std::string_view  id;
    std::string_view  name;
    std::wstring_view path;  // under the system or the Program Files folder
    bool              in_system = true;
    std::wstring_view arguments;
};

inline constexpr std::array kKnownShells{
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

[[nodiscard]] inline std::wstring system_directory(int bits) {
    std::array<wchar_t, MAX_PATH> path{};
    const auto                    size = static_cast<UINT>(path.size());
    const UINT length = bits == 64 ? GetSystemDirectoryW(path.data(), size) : GetSystemWow64DirectoryW(path.data(), size);
    return length > 0 && length < size ? std::wstring(path.data(), length) : std::wstring{};
}

[[nodiscard]] inline std::wstring program_files(int bits) {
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
[[nodiscard]] inline std::wstring find_shell(const KnownShell& shell, int bits) {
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

[[nodiscard]] inline Account signed_in_user() {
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
[[nodiscard]] inline Account system_account() {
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

}  // namespace hawk::service::win
