#define SECURITY_WIN32  // for security.h
#include "accounts.hpp"

#include <windows.h>
#include <lm.h>
#include <ntsecapi.h>
#include <security.h>
#include <userenv.h>

#include <spdlog/spdlog.h>

#include <algorithm>
#include <cstring>
#include <format>
#include <map>
#include <span>
#include <utility>

namespace hawk::service::win {

namespace {

// Named to a viewer. Others there may still be asked for by name.
constexpr std::size_t kMaxOffered = 200;

// Somebody's account, on this PC or in its domain.
struct Person {
    std::wstring           domain;
    std::wstring           user;
    std::vector<std::byte> sid;
    bool                   local = false;

    [[nodiscard]] PSID id() const { return const_cast<std::byte*>(sid.data()); }
    // As a permission has it: one of this PC's own goes without its domain,
    // so that a share for several PCs can name it.
    [[nodiscard]] std::string name() const { return to_utf8(local ? user : domain + L"\\" + user); }
    [[nodiscard]] std::string full_name() const { return to_utf8(domain + L"\\" + user); }
};

[[nodiscard]] std::wstring computer_name() {
    std::array<wchar_t, MAX_COMPUTERNAME_LENGTH + 1> name{};
    auto                                             size = static_cast<DWORD>(name.size());
    return GetComputerNameW(name.data(), &size) != FALSE ? std::wstring(name.data(), size) : std::wstring{};
}

[[nodiscard]] bool same_text(const std::wstring& one, const std::wstring& other) {
    return CompareStringOrdinal(one.c_str(), -1, other.c_str(), -1, TRUE) == CSTR_EQUAL;
}

// Whether it's one people have: of this PC or a domain (S-1-5-21-...), or of
// Entra ID (S-1-12-1-...). SYSTEM, the services' and the app pools' aren't;
// nor are Windows' own Guest, krbtgt, DefaultAccount and WDAGUtilityAccount.
[[nodiscard]] bool is_a_persons(PSID sid) {
    if (IsValidSid(sid) == FALSE) {
        return false;
    }
    const auto authority = GetSidIdentifierAuthority(sid)->Value[5];
    const auto parts = *GetSidSubAuthorityCount(sid);
    if (authority == 12) {
        return parts == 5 && *GetSidSubAuthority(sid, 0) == 1;
    }
    if (authority != 5 || parts != 5 || *GetSidSubAuthority(sid, 0) != 21) {
        return false;
    }
    const auto number = *GetSidSubAuthority(sid, 4);
    return number < 501 || number > 504;
}

[[nodiscard]] std::optional<Person> person(PSID sid) {
    std::array<wchar_t, 256> name{};
    std::array<wchar_t, 256> domain{};
    auto                     name_size = static_cast<DWORD>(name.size());
    auto                     domain_size = static_cast<DWORD>(domain.size());
    SID_NAME_USE             use{};
    if (!is_a_persons(sid) ||
        LookupAccountSidW(nullptr, sid, name.data(), &name_size, domain.data(), &domain_size, &use) == FALSE ||
        use != SidTypeUser) {
        return std::nullopt;
    }
    Person found{.domain = domain.data(), .user = name.data(), .sid = {}, .local = false};
    // A computer's, or one a service has that its domain looks after.
    if (found.user.empty() || found.user.back() == L'$') {
        return std::nullopt;
    }
    const auto* bytes = static_cast<const std::byte*>(sid);
    found.sid.assign(bytes, bytes + GetLengthSid(sid));
    found.local = same_text(found.domain, computer_name());
    return found;
}

// By its name as Person::name() has it.
[[nodiscard]] std::optional<Person> person(std::string_view name) {
    auto wide = to_wide(name);
    if (!wide.has_value() || wide->empty() || wide->find(L'\0') != std::wstring::npos) {
        return std::nullopt;
    }
    // Without its domain it would be looked for in all there are.
    const auto                        full = wide->contains(L'\\') ? *wide : computer_name() + L"\\" + *wide;
    std::array<std::byte, SECURITY_MAX_SID_SIZE> sid{};
    std::array<wchar_t, 256>          domain{};
    auto                              sid_size = static_cast<DWORD>(sid.size());
    auto                              domain_size = static_cast<DWORD>(domain.size());
    SID_NAME_USE                      use{};
    if (LookupAccountNameW(nullptr, full.c_str(), sid.data(), &sid_size, domain.data(), &domain_size, &use) == FALSE ||
        use != SidTypeUser) {
        return std::nullopt;
    }
    return person(static_cast<PSID>(sid.data()));
}

[[nodiscard]] std::vector<std::byte> token_user(HANDLE token) {
    DWORD size = 0;
    GetTokenInformation(token, TokenUser, nullptr, 0, &size);
    std::vector<std::byte> buffer(size);
    if (size == 0 || GetTokenInformation(token, TokenUser, buffer.data(), size, &size) == FALSE) {
        return {};
    }
    return buffer;
}

[[nodiscard]] std::optional<Person> person_of(HANDLE token) {
    const auto user = token_user(token);
    return user.empty() ? std::nullopt : person(reinterpret_cast<const TOKEN_USER*>(user.data())->User.Sid);
}

// The tokens of everybody signed in, at the screen or not.
[[nodiscard]] std::vector<UniqueHandle> signed_in() {
    std::vector<UniqueHandle> tokens;
    WTS_SESSION_INFOW*        sessions = nullptr;
    DWORD                     count = 0;
    if (WTSEnumerateSessionsW(WTS_CURRENT_SERVER_HANDLE, 0, 1, &sessions, &count) == FALSE) {
        return tokens;
    }
    for (const auto& session : std::span(sessions, count)) {
        HANDLE token = nullptr;
        if ((session.State == WTSActive || session.State == WTSDisconnected) &&
            WTSQueryUserToken(session.SessionId, &token) != FALSE) {
            tokens.emplace_back(token);
        }
    }
    WTSFreeMemory(sessions);
    return tokens;
}

// Has the rights of an administrator, or more than a user in some other way.
// One that can't be told counts as such.
[[nodiscard]] bool is_elevated(HANDLE token) {
    std::array<std::byte, SECURITY_MAX_SID_SIZE> administrators{};
    auto                                         size = static_cast<DWORD>(administrators.size());
    HANDLE                                       copy = nullptr;
    BOOL                                         member = TRUE;
    if (CreateWellKnownSid(WinBuiltinAdministratorsSid, nullptr, administrators.data(), &size) == FALSE ||
        DuplicateTokenEx(token, TOKEN_QUERY, nullptr, SecurityIdentification, TokenImpersonation, &copy) == FALSE) {
        return true;
    }
    const UniqueHandle asked(copy);
    if (CheckTokenMembership(asked.get(), administrators.data(), &member) == FALSE || member != FALSE) {
        return true;
    }
    alignas(TOKEN_MANDATORY_LABEL) std::array<std::byte, 128> label{};
    if (GetTokenInformation(token, TokenIntegrityLevel, label.data(), static_cast<DWORD>(label.size()), &size) == FALSE) {
        return true;
    }
    PSID sid = reinterpret_cast<TOKEN_MANDATORY_LABEL*>(label.data())->Label.Sid;
    return *GetSidSubAuthority(sid, *GetSidSubAuthorityCount(sid) - 1UL) >= SECURITY_MANDATORY_HIGH_RID;
}

// Without an administrator's rights, as Windows itself starts their programs
// until they say otherwise.
[[nodiscard]] std::expected<UniqueHandle, std::string> without_elevation(UniqueHandle token) {
    if (!is_elevated(token.get())) {
        return token;
    }
    const auto failed = [](std::string_view what) {
        return std::unexpected(std::format("couldn't leave out their administrator's rights: {} (Win32 error {})", what,
                                           GetLastError()));
    };
    HANDLE raw = nullptr;
    if (CreateRestrictedToken(token.get(), LUA_TOKEN, 0, nullptr, 0, nullptr, 0, nullptr, &raw) == FALSE) {
        return failed("restricting");
    }
    UniqueHandle plain(raw);

    std::array<std::byte, SECURITY_MAX_SID_SIZE> medium{};
    auto                                         size = static_cast<DWORD>(medium.size());
    if (CreateWellKnownSid(WinMediumLabelSid, nullptr, medium.data(), &size) == FALSE) {
        return failed("the level");
    }
    TOKEN_MANDATORY_LABEL label{.Label = {.Sid = medium.data(), .Attributes = SE_GROUP_INTEGRITY}};
    if (SetTokenInformation(plain.get(), TokenIntegrityLevel, &label, sizeof(label) + size) == FALSE) {
        return failed("the level");
    }

    // What it makes is the user's, and not the administrators'.
    auto user = token_user(plain.get());
    if (user.empty()) {
        return failed("whose it is");
    }
    PSID        self = reinterpret_cast<TOKEN_USER*>(user.data())->User.Sid;
    TOKEN_OWNER owner{.Owner = self};
    if (SetTokenInformation(plain.get(), TokenOwner, &owner, sizeof(owner)) == FALSE) {
        return failed("the owner");
    }
    std::array<std::byte, SECURITY_MAX_SID_SIZE> system{};
    size = static_cast<DWORD>(system.size());
    CreateWellKnownSid(WinLocalSystemSid, nullptr, system.data(), &size);
    std::array<EXPLICIT_ACCESSW, 2> rules{};
    for (std::size_t i = 0; i < rules.size(); ++i) {
        rules[i].grfAccessPermissions = GENERIC_ALL;
        rules[i].grfAccessMode = SET_ACCESS;
        rules[i].grfInheritance = NO_INHERITANCE;
        rules[i].Trustee.TrusteeForm = TRUSTEE_IS_SID;
        rules[i].Trustee.ptstrName = reinterpret_cast<LPWSTR>(i == 0 ? self : static_cast<PSID>(system.data()));
    }
    PACL access = nullptr;
    if (const DWORD error = SetEntriesInAclW(static_cast<ULONG>(rules.size()), rules.data(), nullptr, &access);
        error != ERROR_SUCCESS) {
        SetLastError(error);
        return failed("the access");
    }
    TOKEN_DEFAULT_DACL standard{.DefaultDacl = access};
    const BOOL         set = SetTokenInformation(plain.get(), TokenDefaultDacl, &standard, sizeof(standard));
    LocalFree(access);
    if (set == FALSE) {
        return failed("the access");
    }
    if (is_elevated(plain.get())) {
        return std::unexpected(std::string("couldn't leave out their administrator's rights"));
    }
    return plain;
}

[[nodiscard]] LSA_STRING lsa_string(const char* text) {
    const auto length = static_cast<USHORT>(std::strlen(text));
    return LSA_STRING{.Length = length, .MaximumLength = length, .Buffer = const_cast<char*>(text)};
}

// As the domain knows them by, or just their name.
[[nodiscard]] std::wstring principal_of(const Person& who) {
    const auto               full = who.domain + L"\\" + who.user;
    std::array<wchar_t, 1024> name{};
    auto                     size = static_cast<ULONG>(name.size());
    return TranslateNameW(full.c_str(), NameSamCompatible, NameUserPrincipal, name.data(), &size) != FALSE
               ? std::wstring(name.data())
               : who.user;
}

// Signs them in without their password, which Windows lets SYSTEM do ("S4U",
// as its own scheduled tasks and OpenSSH do). What comes of it is them on this
// PC, and nobody on the network.
[[nodiscard]] std::expected<UniqueHandle, std::string> sign_in(const Person& who) {
    const auto refused = [&](std::string_view what, NTSTATUS status) {
        spdlog::warn("accounts: couldn't sign {} in: {} ({:#x})", who.full_name(), what, static_cast<unsigned>(status));
        return std::unexpected(std::format("Windows didn't sign {} in without a password (error {})", who.name(),
                                           LsaNtStatusToWinError(status)));
    };
    static_cast<void>(enable_privilege(SE_TCB_NAME));
    HANDLE               lsa = nullptr;
    LSA_OPERATIONAL_MODE mode = 0;
    auto                 process = lsa_string("Hawk");
    if (const auto status = LsaRegisterLogonProcess(&process, &lsa, &mode); status < 0) {
        return refused("this isn't SYSTEM", status);
    }
    struct Closing {
        HANDLE lsa;
        ~Closing() { LsaDeregisterLogonProcess(lsa); }
    } const closing{lsa};

    auto  package_name = lsa_string(who.local ? MSV1_0_PACKAGE_NAME : MICROSOFT_KERBEROS_NAME_A);
    ULONG package = 0;
    if (const auto status = LsaLookupAuthenticationPackage(lsa, &package_name, &package); status < 0) {
        return refused("no such package", status);
    }

    // The names have to follow in the same piece of memory.
    static_assert(sizeof(MSV1_0_S4U_LOGON) == sizeof(KERB_S4U_LOGON));
    const std::wstring     user = who.local ? who.user : principal_of(who);
    const std::size_t      user_bytes = user.size() * sizeof(wchar_t);
    const std::size_t      domain_bytes = who.domain.size() * sizeof(wchar_t);
    std::vector<std::byte> request(sizeof(MSV1_0_S4U_LOGON) + user_bytes + domain_bytes);
    auto*                  names = request.data() + sizeof(MSV1_0_S4U_LOGON);
    std::memcpy(names, user.data(), user_bytes);
    std::memcpy(names + user_bytes, who.domain.data(), domain_bytes);
    const auto placed = [](std::byte* at, std::size_t bytes) {
        return UNICODE_STRING{.Length = static_cast<USHORT>(bytes),
                              .MaximumLength = static_cast<USHORT>(bytes),
                              .Buffer = reinterpret_cast<PWSTR>(at)};
    };
    if (who.local) {
        auto* asked = reinterpret_cast<MSV1_0_S4U_LOGON*>(request.data());
        asked->MessageType = MsV1_0S4ULogon;
        asked->UserPrincipalName = placed(names, user_bytes);
        asked->DomainName = placed(names + user_bytes, domain_bytes);
    } else {
        auto* asked = reinterpret_cast<KERB_S4U_LOGON*>(request.data());
        asked->MessageType = KerbS4ULogon;
        asked->ClientUpn = placed(names, user_bytes);
        asked->ClientRealm = placed(names + user_bytes, domain_bytes);
    }

    TOKEN_SOURCE source{.SourceName = {'H', 'a', 'w', 'k'}, .SourceIdentifier = {}};
    AllocateLocallyUniqueId(&source.SourceIdentifier);
    auto         origin = lsa_string("Hawk");
    void*        profile = nullptr;
    ULONG        profile_size = 0;
    LUID         logon{};
    HANDLE       token = nullptr;
    QUOTA_LIMITS quotas{};
    NTSTATUS     reason = 0;
    const auto   status = LsaLogonUser(lsa, &origin, Network, package, request.data(), static_cast<ULONG>(request.size()),
                                       nullptr, &source, &profile, &profile_size, &logon, &token, &quotas, &reason);
    if (profile != nullptr) {
        LsaFreeReturnBuffer(profile);
    }
    if (status < 0) {
        return refused("refused", reason < 0 ? reason : status);
    }
    const UniqueHandle signed_in(token);
    HANDLE             primary = nullptr;
    if (DuplicateTokenEx(signed_in.get(), TOKEN_ALL_ACCESS, nullptr, SecurityImpersonation, TokenPrimary, &primary) == FALSE) {
        return std::unexpected(std::format("couldn't use {}'s account (Win32 error {})", who.name(), GetLastError()));
    }
    return UniqueHandle(primary);
}

// Their settings and folders, there for as long as something is started as
// them. Windows makes them for whoever never signed in here.
struct Profile {
    UniqueHandle token;
    HANDLE       settings = nullptr;

    Profile() = default;
    Profile(const Profile&) = delete;
    Profile& operator=(const Profile&) = delete;
    Profile(Profile&&) = delete;
    Profile& operator=(Profile&&) = delete;
    ~Profile() {
        if (settings != nullptr) {
            UnloadUserProfile(token.get(), settings);
        }
    }
};

[[nodiscard]] std::expected<std::shared_ptr<void>, std::string> load_profile(const Person& who, HANDLE token) {
    static_cast<void>(enable_privilege(SE_BACKUP_NAME));
    static_cast<void>(enable_privilege(SE_RESTORE_NAME));
    auto   loaded = std::make_shared<Profile>();
    HANDLE copy = nullptr;
    if (DuplicateTokenEx(token, TOKEN_ALL_ACCESS, nullptr, SecurityImpersonation, TokenPrimary, &copy) == FALSE) {
        return std::unexpected(std::format("couldn't use {}'s account (Win32 error {})", who.name(), GetLastError()));
    }
    loaded->token.reset(copy);
    std::wstring user = who.user;
    PROFILEINFOW about{};
    about.dwSize = sizeof(about);
    about.dwFlags = PI_NOUI;
    about.lpUserName = user.data();
    if (LoadUserProfileW(copy, &about) == FALSE) {
        return std::unexpected(std::format("couldn't load {}'s profile (Win32 error {})", who.name(), GetLastError()));
    }
    loaded->settings = about.hProfile;
    return loaded;
}

[[nodiscard]] std::expected<Account, std::string> started_apart(const Person& who, UniqueHandle signed_in) {
    auto token = without_elevation(std::move(signed_in));
    if (!token.has_value()) {
        return std::unexpected(std::move(token.error()));
    }
    auto profile = load_profile(who, token->get());
    if (!profile.has_value()) {
        return std::unexpected(std::move(profile.error()));
    }
    return Account{.token = std::move(*token), .name = who.full_name(), .profile = std::move(*profile), .apart = true};
}

[[nodiscard]] std::expected<Account, std::string> named(std::string_view name) {
    const auto who = person(name);
    if (!who.has_value()) {
        return std::unexpected(std::string("this machine has no account of that name to use"));
    }
    // Signed in already: with all that's theirs, on their own desktop.
    for (auto& token : signed_in()) {
        const auto user = token_user(token.get());
        if (user.empty() || EqualSid(reinterpret_cast<const TOKEN_USER*>(user.data())->User.Sid, who->id()) == FALSE) {
            continue;
        }
        auto plain = without_elevation(std::move(token));
        if (!plain.has_value()) {
            return std::unexpected(std::move(plain.error()));
        }
        return Account{.token = std::move(*plain), .name = who->full_name()};
    }
    return sign_in(*who).and_then([&](UniqueHandle token) { return started_apart(*who, std::move(token)); });
}

// This PC's own that aren't turned off.
[[nodiscard]] std::vector<std::wstring> local_users() {
    std::vector<std::wstring> names;
    DWORD                     resume = 0;
    NET_API_STATUS            status = ERROR_MORE_DATA;
    while (status == ERROR_MORE_DATA && names.size() < kMaxOffered) {
        LPBYTE buffer = nullptr;
        DWORD  read = 0;
        DWORD  total = 0;
        status = NetUserEnum(nullptr, 1, FILTER_NORMAL_ACCOUNT, &buffer, 64 * 1024, &read, &total, &resume);
        if (status == NERR_Success || status == ERROR_MORE_DATA) {
            for (const auto& user : std::span(reinterpret_cast<const USER_INFO_1*>(buffer), read)) {
                if ((user.usri1_flags & UF_ACCOUNTDISABLE) == 0) {
                    names.emplace_back(user.usri1_name);
                }
            }
        }
        if (buffer != nullptr) {
            NetApiBufferFree(buffer);
        }
    }
    return names;
}

}  // namespace

std::expected<SignedIn, std::string> sign_in_with(std::string_view name, std::string_view password) {
    const auto who = person(name);
    auto       secret = to_wide(password);
    if (!who.has_value() || !secret.has_value()) {
        return std::unexpected(std::string("no such account"));
    }
    HANDLE     raw = nullptr;
    const auto try_as = [&](DWORD type) {
        return LogonUserExW(who->user.c_str(), who->domain.c_str(), secret->c_str(), type, LOGON32_PROVIDER_DEFAULT, &raw,
                            nullptr, nullptr, nullptr, nullptr) != FALSE;
    };
    // As at the screen; or as over the network, where only that's allowed them.
    const bool  in = try_as(LOGON32_LOGON_INTERACTIVE) ||
                    (GetLastError() == ERROR_LOGON_TYPE_NOT_GRANTED && try_as(LOGON32_LOGON_NETWORK_CLEARTEXT));
    const DWORD error = in ? ERROR_SUCCESS : GetLastError();
    SecureZeroMemory(secret->data(), secret->size() * sizeof(wchar_t));
    if (!in) {
        return std::unexpected(std::format("Win32 error {}", error));
    }
    return SignedIn{.name = who->name(), .token = std::shared_ptr<void>(raw, CloseHandle)};
}

std::expected<Account, std::string> account_of(const As& as, const std::shared_ptr<void>& signed_in) {
    if (signed_in != nullptr) {
        const auto who = person_of(signed_in.get());
        HANDLE     copy = nullptr;
        if (!who.has_value() || DuplicateTokenEx(signed_in.get(), TOKEN_ALL_ACCESS, nullptr, SecurityImpersonation,
                                                 TokenPrimary, &copy) == FALSE) {
            return std::unexpected(std::format("couldn't use {}'s account (Win32 error {})", as.name, GetLastError()));
        }
        return started_apart(*who, UniqueHandle(copy));
    }
    switch (as.kind) {
        case As::Kind::system: {
            auto account = system_account();
            return account.token ? std::expected<Account, std::string>(std::move(account))
                                 : std::unexpected(std::string("the machine's agent isn't running as SYSTEM"));
        }
        case As::Kind::named:
            return named(as.name);
        case As::Kind::user:
            break;
    }
    auto account = signed_in_user();
    return account.token ? std::expected<Account, std::string>(std::move(account))
                         : std::unexpected(std::string(kNobody));
}

std::vector<Offered> offered(const Admission& someone, std::initializer_list<std::string_view> things, bool system) {
    const Permissions& permissions = someone.permissions;
    const auto may = [&](const As& as) {
        return std::ranges::any_of(things, [&](auto thing) { return someone.may_as(thing, as); });
    };
    std::vector<Offered> all;
    if (const As user; may(user)) {
        auto account = signed_in_user();
        all.push_back({.id = user.text(), .name = account.token ? std::optional(std::move(account.name)) : std::nullopt});
    }
    std::map<std::string, std::string> people;  // their full names, by the one to ask with
    const auto add = [&](const std::optional<Person>& who) {
        if (who.has_value() && may(As::named(who->name()))) {
            people.try_emplace(who->name(), who->full_name());
        }
    };
    // Looked up only if any of them could be theirs to use.
    if (std::ranges::any_of(things, [&](auto thing) { return permissions.has(std::format("{}@any", thing)); })) {
        for (const auto& name : local_users()) {
            add(person(to_utf8(name)));
        }
        for (const auto& token : signed_in()) {
            add(person_of(token.get()));
        }
    }
    // By the name they were given, however this PC would put it.
    for (const auto& name : permissions.accounts()) {
        if (const auto who = person(name); who.has_value() && may(As::named(name))) {
            people.try_emplace(name, who->full_name());
        }
    }
    for (const auto& [name, token] : someone.signed_in) {
        add(person_of(token.get()));
    }
    for (auto& [name, full] : people) {
        if (all.size() >= kMaxOffered) {
            break;
        }
        all.push_back({.id = As::named(name).text(), .name = std::move(full)});
    }
    if (system && may(As::system())) {
        if (auto account = system_account(); account.token) {
            all.push_back({.id = As::system().text(), .name = std::move(account.name)});
        }
    }
    return all;
}

std::optional<std::string> plain_owner(HANDLE process) {
    HANDLE raw = nullptr;
    if (OpenProcessToken(process, TOKEN_QUERY | TOKEN_DUPLICATE, &raw) == FALSE) {
        return std::nullopt;
    }
    const UniqueHandle token(raw);
    const auto         who = person_of(token.get());
    return who.has_value() && !is_elevated(token.get()) ? std::optional(who->name()) : std::nullopt;
}

}  // namespace hawk::service::win
