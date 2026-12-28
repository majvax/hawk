#include "folder.hpp"

#include "file_names.hpp"

#include <glaze/glaze.hpp>
#include <spdlog/spdlog.h>

#include <algorithm>
#include <array>
#include <atomic>
#include <chrono>
#include <cstdint>
#include <format>
#include <set>
#include <span>
#include <string_view>
#include <thread>
#include <utility>
#include <vector>

namespace hawk::service {

namespace {

struct PackedEntry {
    std::string                  path;
    std::optional<std::uint64_t> size;
};

}  // namespace

}  // namespace hawk::service

template <>
struct glz::meta<hawk::service::PackedEntry> {
    using T                     = hawk::service::PackedEntry;
    static constexpr auto value = object("path", &T::path, "size", &T::size);
};

namespace hawk::service {

namespace {

using win::Impersonation;
using win::UniqueHandle;

using Result = std::expected<std::wstring, std::string>;
using Names = std::vector<std::wstring>;

constexpr std::uint64_t kMaxIndex = 32 * 1024 * 1024;
constexpr std::size_t   kMaxEntries = 100'000;
constexpr std::size_t   kMaxDepth = 100;
constexpr std::size_t   kBuffer = 1024 * 1024;

constexpr std::string_view kMalformed = "the folder didn't arrive as it should; send it again";

[[nodiscard]] std::string because(std::string_view what, DWORD error) {
    if (error == ERROR_DISK_FULL || error == ERROR_HANDLE_DISK_FULL) {
        return "the machine's disk is full";
    }
    return std::format("couldn't {} (Win32 error {})", what, error);
}

// The same path, free of the 260 characters most of Windows stops at.
[[nodiscard]] std::wstring long_path(const std::wstring& path) {
    if (path.starts_with(LR"(\\?\)")) {
        return path;
    }
    std::wstring full(32768, L'\0');
    const DWORD  length = GetFullPathNameW(path.c_str(), static_cast<DWORD>(full.size()), full.data(), nullptr);
    if (length == 0 || length >= full.size()) {
        return path;
    }
    full.resize(length);
    return full.starts_with(LR"(\\)") ? LR"(\\?\UNC\)" + full.substr(2) : LR"(\\?\)" + full;
}

[[nodiscard]] bool read_all(HANDLE file, std::span<std::byte> into) {
    while (!into.empty()) {
        DWORD      read = 0;
        const auto want = static_cast<DWORD>(std::min(into.size(), kBuffer));
        if (ReadFile(file, into.data(), want, &read, nullptr) == FALSE || read == 0) {
            return false;
        }
        into = into.subspan(read);
    }
    return true;
}

// The names on the way to it, each safe in its folder. nullopt if it isn't
// a path into the folder at all.
[[nodiscard]] std::optional<Names> names_of(std::string_view path) {
    Names names;
    for (;;) {
        const auto slash = path.find('/');
        const auto part = path.substr(0, slash);
        if (part.empty() || part == "." || part == ".." || names.size() == kMaxDepth) {
            return std::nullopt;
        }
        auto name = sanitize_name(part);
        if (!name.has_value()) {
            return std::nullopt;
        }
        names.push_back(std::move(*name));
        if (slash == std::string_view::npos) {
            return names;
        }
        path.remove_prefix(slash + 1);
    }
}

struct Item {
    Names                        names;
    std::optional<std::uint64_t> size;
};

// What's in the pack, leaving `file` at the first one's contents. nullopt
// unless every path is good and the sizes add up.
[[nodiscard]] std::optional<std::vector<Item>> read_index(HANDLE file) {
    LARGE_INTEGER whole{};
    std::array<std::byte, 8> prefix{};
    if (GetFileSizeEx(file, &whole) == FALSE || !read_all(file, prefix)) {
        return std::nullopt;
    }
    std::uint64_t length = 0;
    for (std::size_t i = 0; i < prefix.size(); ++i) {
        length |= std::to_integer<std::uint64_t>(prefix[i]) << (8 * i);
    }
    auto left = static_cast<std::uint64_t>(whole.QuadPart) - prefix.size();
    if (length > kMaxIndex || length > left) {
        return std::nullopt;
    }
    left -= length;
    std::string json(static_cast<std::size_t>(length), '\0');
    if (!read_all(file, std::as_writable_bytes(std::span(json)))) {
        return std::nullopt;
    }
    std::vector<PackedEntry> entries;
    if (glz::read<glz::opts{.error_on_unknown_keys = false}>(entries, json) || entries.size() > kMaxEntries) {
        return std::nullopt;
    }
    std::vector<Item> items;
    items.reserve(entries.size());
    for (const auto& entry : entries) {
        auto names = names_of(entry.path);
        if (!names.has_value() || entry.size.value_or(0) > left) {
            return std::nullopt;
        }
        left -= entry.size.value_or(0);
        items.push_back(Item{.names = std::move(*names), .size = entry.size});
    }
    if (left != 0) {
        return std::nullopt;
    }
    return items;
}

// Removes the folder being filled, unless it got its name.
struct Unfinished {
    std::wstring path;
    bool         named = false;

    explicit Unfinished(std::wstring folder) : path(std::move(folder)) {}
    ~Unfinished() {
        if (!named) {
            remove_folder(path);
        }
    }
    Unfinished(const Unfinished&) = delete;
    Unfinished& operator=(const Unfinished&) = delete;
    Unfinished(Unfinished&&) = delete;
    Unfinished& operator=(Unfinished&&) = delete;
};

[[nodiscard]] Result unpack(const std::stop_token& stop, HANDLE user, const std::wstring& dir,
                            const std::wstring& packed, const std::wstring& name) {
    const Impersonation as_user(user);
    if (!as_user.ok()) {
        return std::unexpected("couldn't act as the logged-on user");
    }
    UniqueHandle file(CreateFileW(packed.c_str(), GENERIC_READ, FILE_SHARE_READ, nullptr, OPEN_EXISTING,
                                  FILE_FLAG_SEQUENTIAL_SCAN, nullptr));
    if (!file) {
        return std::unexpected(because("read what arrived", GetLastError()));
    }
    const auto items = read_index(file.get());
    if (!items.has_value()) {
        file.reset();
        DeleteFileW(packed.c_str());
        return std::unexpected(std::string(kMalformed));
    }

    const std::wstring base = long_path(dir);
    std::wstring       hidden = long_path(packed);
    if (hidden.ends_with(kPartialSuffix)) {
        hidden.resize(hidden.size() - kPartialSuffix.size());
    }
    hidden += kUnpackingSuffix;
    remove_folder(hidden);  // from a service that stopped halfway
    if (CreateDirectoryW(hidden.c_str(), nullptr) == FALSE) {
        return std::unexpected(because("make the folder", GetLastError()));
    }
    Unfinished unfinished(hidden);
    SetFileAttributesW(hidden.c_str(), FILE_ATTRIBUTE_HIDDEN);

    std::set<std::wstring> made;
    const auto make = [&made](const std::wstring& path) {
        if (made.contains(path)) {
            return true;
        }
        if (CreateDirectoryW(path.c_str(), nullptr) == FALSE) {
            // Names that differ by case only, or by what was replaced in
            // them: the two folders become one.
            const DWORD error = GetLastError();
            const DWORD attributes = GetFileAttributesW(path.c_str());
            if (error != ERROR_ALREADY_EXISTS || attributes == INVALID_FILE_ATTRIBUTES ||
                (attributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) != FILE_ATTRIBUTE_DIRECTORY) {
                SetLastError(error);
                return false;
            }
        }
        made.insert(path);
        return true;
    };
    std::vector<std::byte> buffer(kBuffer);
    for (const auto& item : *items) {
        std::wstring parent = hidden;
        const auto   folders = item.names.size() - (item.size.has_value() ? 1 : 0);
        for (std::size_t i = 0; i < folders; ++i) {
            parent += L"\\" + item.names[i];
            if (!make(parent)) {
                return std::unexpected(because("make a folder in it", GetLastError()));
            }
        }
        if (stop.stop_requested()) {
            return std::unexpected("cancelled");
        }
        if (!item.size.has_value()) {
            continue;
        }
        const auto create = [&parent](const std::wstring& leaf) {
            return CreateFileW((parent + L"\\" + leaf).c_str(), GENERIC_WRITE, 0, nullptr, CREATE_NEW,
                               FILE_ATTRIBUTE_NORMAL, nullptr);
        };
        UniqueHandle into(create(item.names.back()));
        if (!into && GetLastError() == ERROR_FILE_EXISTS) {
            const auto leaf = free_name(parent, item.names.back());
            if (!leaf.has_value()) {
                return std::unexpected("too many of its files would have the same name");
            }
            into.reset(create(*leaf));
        }
        if (!into) {
            return std::unexpected(because("save a file in it", GetLastError()));
        }
        for (auto left = *item.size; left > 0;) {
            const auto part = std::span(buffer).first(static_cast<std::size_t>(std::min<std::uint64_t>(left, kBuffer)));
            if (!read_all(file.get(), part)) {
                return std::unexpected(because("read what arrived", GetLastError()));
            }
            if (!write_all(into.get(), part)) {
                return std::unexpected(because("save a file in it", GetLastError()));
            }
            left -= part.size();
            if (stop.stop_requested()) {
                return std::unexpected("cancelled");
            }
        }
    }

    // An antivirus or the indexer may still be looking at what's in it, and
    // then it can't be renamed.
    constexpr int kTries = 50;
    for (int attempt = 0;; ++attempt) {
        const auto free = free_name(base, name, true);
        if (!free.has_value()) {
            return std::unexpected("too many folders have that name");
        }
        const auto named = base + L"\\" + *free;
        if (MoveFileExW(hidden.c_str(), named.c_str(), 0) != FALSE) {
            unfinished.named = true;
            SetFileAttributesW(named.c_str(), FILE_ATTRIBUTE_NORMAL);
            file.reset();
            DeleteFileW(packed.c_str());
            return *free;
        }
        if (attempt == kTries || stop.stop_requested()) {
            return std::unexpected(because("give the folder its name", GetLastError()));
        }
        std::this_thread::sleep_for(std::chrono::milliseconds(100));
    }
}

}  // namespace

void remove_folder(const std::wstring& path) {
    WIN32_FIND_DATAW found{};
    const DWORD      attributes = GetFileAttributesW(path.c_str());
    if (attributes == INVALID_FILE_ATTRIBUTES) {
        return;
    }
    if ((attributes & FILE_ATTRIBUTE_REPARSE_POINT) == 0) {
        HANDLE search = FindFirstFileW((path + L"\\*").c_str(), &found);
        if (search != INVALID_HANDLE_VALUE) {
            do {
                const std::wstring_view name(found.cFileName);
                if (name == L"." || name == L"..") {
                    continue;
                }
                const auto inside = path + L"\\" + std::wstring(name);
                if ((found.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0) {
                    remove_folder(inside);
                } else {
                    DeleteFileW(inside.c_str());
                }
            } while (FindNextFileW(search, &found) != FALSE);
            FindClose(search);
        }
    }
    RemoveDirectoryW(path.c_str());
}

struct FolderUnpack::Impl {
    UniqueHandle      user;
    std::wstring      dir;
    std::wstring      packed;
    std::wstring      name;
    Result            result;
    std::atomic<bool> over = false;
    // Last: it stops before the rest goes.
    std::jthread worker;
};

FolderUnpack::FolderUnpack(UniqueHandle user, std::wstring dir, std::wstring packed, std::wstring name)
    : impl_(std::make_unique<Impl>()) {
    impl_->user = std::move(user);
    impl_->dir = std::move(dir);
    impl_->packed = std::move(packed);
    impl_->name = std::move(name);
    impl_->worker = std::jthread([impl = impl_.get()](const std::stop_token& stop) {
        try {
            impl->result = unpack(stop, impl->user.get(), impl->dir, impl->packed, impl->name);
        } catch (const std::exception& error) {
            spdlog::error("files: unpacking a folder: {}", error.what());
            impl->result = std::unexpected("couldn't unpack the folder");
        }
        impl->over = true;
    });
}

FolderUnpack::~FolderUnpack() = default;

const std::wstring& FolderUnpack::packed() const {
    return impl_->packed;
}

std::optional<Result> FolderUnpack::result() const {
    return impl_->over ? std::optional(impl_->result) : std::nullopt;
}

}  // namespace hawk::service
