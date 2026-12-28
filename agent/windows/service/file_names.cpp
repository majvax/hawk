#include "file_names.hpp"

#include "win_util.hpp"

#include <algorithm>
#include <cwctype>
#include <format>

namespace hawk::service {

namespace {

// Room for a name and its " (999)" suffix within MAX_PATH-ish limits.
constexpr std::size_t kMaxNameLength = 200;

[[nodiscard]] bool is_reserved_device(std::wstring_view name) {
    auto stem = name.substr(0, name.find(L'.'));
    while (!stem.empty() && stem.back() == L' ') {
        stem.remove_suffix(1);
    }
    std::wstring upper(stem);
    std::ranges::transform(upper, upper.begin(), [](wchar_t c) { return static_cast<wchar_t>(std::towupper(c)); });
    for (const std::wstring_view reserved : {L"CON", L"PRN", L"AUX", L"NUL", L"CONIN$", L"CONOUT$"}) {
        if (upper == reserved) {
            return true;
        }
    }
    return upper.size() == 4 && (upper.starts_with(L"COM") || upper.starts_with(L"LPT")) && upper[3] >= L'0' &&
           upper[3] <= L'9';
}

[[nodiscard]] bool exists(const std::wstring& path) {
    return GetFileAttributesW(path.c_str()) != INVALID_FILE_ATTRIBUTES;
}

}  // namespace

std::optional<std::wstring> sanitize_name(std::string_view utf8) {
    auto wide = win::to_wide(utf8);
    if (!wide.has_value()) {
        return std::nullopt;
    }
    std::wstring name = *wide;
    if (const auto slash = name.find_last_of(L"/\\"); slash != std::wstring::npos) {
        name.erase(0, slash + 1);
    }
    for (auto& c : name) {
        if (c < 0x20 || std::wstring_view(L"<>:\"/\\|?*").find(c) != std::wstring_view::npos) {
            c = L'_';
        }
    }
    // Windows takes them off itself, or worse, leaves a file nothing opens.
    const auto trim = [](std::wstring& text) {
        while (!text.empty() && (text.back() == L' ' || text.back() == L'.')) {
            text.pop_back();
        }
    };
    trim(name);
    while (!name.empty() && name.front() == L' ') {
        name.erase(0, 1);
    }
    if (name.empty()) {
        name = L"file";
    }
    if (is_reserved_device(name) || name.starts_with(kPartialPrefix)) {
        name.insert(0, 1, L'_');
    }
    if (name.size() > kMaxNameLength) {
        const auto dot = name.rfind(L'.');
        const bool keep_extension = dot != std::wstring::npos && name.size() - dot <= 16;
        const std::wstring extension = keep_extension ? name.substr(dot) : std::wstring{};
        name.resize(kMaxNameLength - extension.size());
        trim(name);
        name += extension;
    }
    return name;
}

std::optional<std::wstring> free_name(const std::wstring& dir, const std::wstring& name, bool folder) {
    if (!exists(dir + L"\\" + name)) {
        return name;
    }
    // A folder's name has no extension, dots or not.
    const auto dot = folder ? std::wstring::npos : name.rfind(L'.');
    const auto stem = dot == std::wstring::npos || dot == 0 ? name : name.substr(0, dot);
    const auto extension = dot == std::wstring::npos || dot == 0 ? std::wstring{} : name.substr(dot);
    for (int n = 1; n < 1000; ++n) {
        auto candidate = std::format(L"{} ({}){}", stem, n, extension);
        if (!exists(dir + L"\\" + candidate)) {
            return candidate;
        }
    }
    return std::nullopt;
}

bool write_all(HANDLE file, std::span<const std::byte> data) {
    while (!data.empty()) {
        DWORD written = 0;
        if (WriteFile(file, data.data(), static_cast<DWORD>(data.size()), &written, nullptr) == FALSE || written == 0) {
            return false;
        }
        data = data.subspan(written);
    }
    return true;
}

}  // namespace hawk::service
