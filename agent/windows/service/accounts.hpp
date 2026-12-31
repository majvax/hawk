#pragma once

#include "access.hpp"
#include "may.hpp"
#include "win_util.hpp"

#include <windows.h>
#include <shlobj.h>

#include <glaze/glaze.hpp>

#include <array>
#include <cstddef>
#include <expected>
#include <initializer_list>
#include <memory>
#include <optional>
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
    UniqueHandle          token;
    std::string           name;
    std::shared_ptr<void> profile = {};  // for as long as anything runs as them
    // Signed in by the service, and not at a screen: what's started as them has
    // a desktop of its own that nobody sees.
    bool apart = false;
};

inline constexpr std::string_view kNobody = "nobody is signed in on this PC";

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

// One of them to act as; whether they may is another question. By name it's a
// person's, of this PC (`sam`) or a domain (`CORP\\sam`), whether or not they're
// signed in; never SYSTEM or a service's, and never with an administrator's
// rights.
// With what they signed in to it with (Admission::token_of), it's by that.
[[nodiscard]] std::expected<Account, std::string> account_of(const As& as, const std::shared_ptr<void>& signed_in = {});

// What Windows gave for an account and its password.
struct SignedIn {
    std::string           name;  // as As::named has it
    std::shared_ptr<void> token;
};

// One that account_of() would find by that name, or why not. For the log: it says
// more than whoever asks may know.
[[nodiscard]] std::expected<SignedIn, std::string> sign_in_with(std::string_view name, std::string_view password);

// An account to choose from, as viewers get it.
struct Offered {
    std::string                id;    // As::text()
    std::optional<std::string> name;  // none for the signed-in user while there's none
};

// Those someone may do one of these things as. SYSTEM only with `system`.
[[nodiscard]] std::vector<Offered> offered(const Admission& who, std::initializer_list<std::string_view> things,
                                           bool system);

// Whose a process is, as a permission names them. None if it's nobody's, or
// has an administrator's rights.
[[nodiscard]] std::optional<std::string> plain_owner(HANDLE process);

// Where what's started as this account goes: on their desktop, or on one made
// for them. SYSTEM's stays in the service's session, on its own.
[[nodiscard]] inline const wchar_t* desktop_for(const Account& account, bool system) {
    return system ? nullptr : account.apart ? L"" : L"winsta0\\default";
}

}  // namespace hawk::service::win

template <>
struct glz::meta<hawk::service::win::Offered> {
    using T                     = hawk::service::win::Offered;
    static constexpr auto value = object("id", &T::id, "name", &T::name);
};
