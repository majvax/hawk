#include "inventory.hpp"

#include "win_util.hpp"

#include <windows.h>
#include <winioctl.h>

#include <glaze/glaze.hpp>

#include <algorithm>
#include <array>
#include <chrono>
#include <cstddef>
#include <format>
#include <optional>
#include <string_view>
#include <utility>

namespace hawk::service {

struct InventoryCpu {
    std::string   name;
    std::uint32_t cores = 0;
    std::uint32_t threads = 0;
};

struct InventoryDisk {
    std::string   model;
    std::uint64_t size = 0;
    std::string   kind;  // "nvme", "ssd" or "hdd"
};

struct InventoryProgram {
    std::string                  name;
    std::string                  version;
    std::string                  about;  // who made it
    std::string                  from = "windows";
    std::optional<std::uint64_t> size;       // bytes on disk
    std::optional<std::int64_t>  installed;  // unix seconds
};

struct Inventory {
    std::int64_t                  t = 0;
    std::string                   hostname;
    std::string                   os;
    std::string                   arch;
    std::string                   maker;
    std::string                   model;
    std::string                   board;
    std::string                   firmware;
    InventoryCpu                  cpu;
    std::uint64_t                 memory = 0;
    std::vector<std::string>      graphics;
    std::vector<InventoryDisk>    disks;
    std::vector<InventoryProgram> programs;
    std::size_t                   more = 0;  // that didn't fit
};

namespace {

constexpr std::size_t kLongest = 100;
constexpr auto*       kUninstall = LR"(SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall)";

class Key {
public:
    Key(HKEY root, const wchar_t* path, REGSAM view = 0) {
        if (RegOpenKeyExW(root, path, 0, KEY_READ | view, &key_) != ERROR_SUCCESS) {
            key_ = nullptr;
        }
    }
    ~Key() {
        if (key_ != nullptr) {
            RegCloseKey(key_);
        }
    }
    Key(const Key&) = delete;
    Key& operator=(const Key&) = delete;
    Key(Key&&) = delete;
    Key& operator=(Key&&) = delete;

    [[nodiscard]] HKEY get() const { return key_; }

    [[nodiscard]] std::vector<std::wstring> names() const {
        std::vector<std::wstring> found;
        for (DWORD at = 0; key_ != nullptr; ++at) {
            std::array<wchar_t, 256> name{};
            DWORD                    size = static_cast<DWORD>(name.size());
            const auto result = RegEnumKeyExW(key_, at, name.data(), &size, nullptr, nullptr, nullptr, nullptr);
            if (result == ERROR_NO_MORE_ITEMS) {
                break;
            }
            if (result == ERROR_SUCCESS) {
                found.emplace_back(name.data(), size);
            } else if (result != ERROR_MORE_DATA) {
                break;
            }
        }
        return found;
    }

    // On one line and not too long; anyone can write some of these.
    [[nodiscard]] std::string text(const wchar_t* name) const {
        std::array<wchar_t, 1024> buffer{};
        DWORD                     size = sizeof(buffer);
        if (key_ == nullptr ||
            RegGetValueW(key_, nullptr, name, RRF_RT_REG_SZ, nullptr, buffer.data(), &size) != ERROR_SUCCESS) {
            return {};
        }
        std::wstring value = buffer.data();
        std::erase_if(value, [](wchar_t one) { return one < L' ' || one == 0x7f; });
        value.erase(0, std::min(value.find_first_not_of(L' '), value.size()));
        if (value.size() > kLongest) {
            // Not between the two halves of a character.
            value.resize(IS_HIGH_SURROGATE(value[kLongest - 1]) ? kLongest - 1 : kLongest);
        }
        value.erase(value.find_last_not_of(L' ') + 1);
        return win::to_utf8(value.c_str());
    }

    [[nodiscard]] std::optional<std::uint32_t> number(const wchar_t* name) const {
        DWORD value = 0;
        DWORD size = sizeof(value);
        if (key_ == nullptr ||
            RegGetValueW(key_, nullptr, name, RRF_RT_REG_DWORD, nullptr, &value, &size) != ERROR_SUCCESS) {
            return std::nullopt;
        }
        return value;
    }

private:
    HKEY key_ = nullptr;
};

[[nodiscard]] std::string lower(std::string text) {
    std::ranges::transform(text, text.begin(),
                           [](char one) { return one >= 'A' && one <= 'Z' ? static_cast<char>(one + 32) : one; });
    return text;
}

// "20261227", as installers write it.
[[nodiscard]] std::optional<std::int64_t> day(const std::string& text) {
    if (text.size() != 8 || !std::ranges::all_of(text, [](char one) { return one >= '0' && one <= '9'; })) {
        return std::nullopt;
    }
    const auto date = std::chrono::year(std::stoi(text.substr(0, 4))) /
                      std::chrono::month(static_cast<unsigned>(std::stoi(text.substr(4, 2)))) /
                      std::chrono::day(static_cast<unsigned>(std::stoi(text.substr(6, 2))));
    if (!date.ok()) {
        return std::nullopt;
    }
    return std::chrono::duration_cast<std::chrono::seconds>(std::chrono::sys_days(date).time_since_epoch()).count();
}

// What Windows' own list of installed apps shows, from one of its places.
void add_programs(std::vector<InventoryProgram>& programs, HKEY root, const std::wstring& path, REGSAM view) {
    const Key all(root, path.c_str(), view);
    for (const auto& name : all.names()) {
        const Key        one(all.get(), name.c_str(), view);
        InventoryProgram program{.name = one.text(L"DisplayName"),
                                 .version = one.text(L"DisplayVersion"),
                                 .about = one.text(L"Publisher"),
                                 .installed = day(one.text(L"InstallDate"))};
        // Parts of others, and updates to them.
        if (program.name.empty() || one.number(L"SystemComponent") == 1U || !one.text(L"ParentKeyName").empty()) {
            continue;
        }
        if (const auto size = one.number(L"EstimatedSize"); size.has_value()) {
            program.size = std::uint64_t{*size} * 1024;
        }
        programs.push_back(std::move(program));
    }
}

[[nodiscard]] std::vector<InventoryProgram> programs() {
    std::vector<InventoryProgram> found;
    add_programs(found, HKEY_LOCAL_MACHINE, kUninstall, KEY_WOW64_64KEY);
    add_programs(found, HKEY_LOCAL_MACHINE, kUninstall, KEY_WOW64_32KEY);
    // Those people installed for themselves, of whoever is signed in.
    for (const auto& user : Key(HKEY_USERS, nullptr).names()) {
        if (!user.ends_with(L"_Classes")) {
            add_programs(found, HKEY_USERS, user + L"\\" + kUninstall, 0);
        }
    }
    const auto order = [](const InventoryProgram& program) { return std::pair(lower(program.name), program.version); };
    std::ranges::sort(found, {}, order);
    // One can be in more than one place.
    const auto again = std::ranges::unique(found, {}, order);
    found.erase(again.begin(), again.end());
    return found;
}

[[nodiscard]] std::optional<InventoryDisk> disk(int number) {
    const auto              path = std::format(LR"(\\.\PhysicalDrive{})", number);
    const win::UniqueHandle drive(
        CreateFileW(path.c_str(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, nullptr, OPEN_EXISTING, 0, nullptr));
    if (!drive) {
        return std::nullopt;
    }
    DWORD                                     read = 0;
    STORAGE_PROPERTY_QUERY                    query{.PropertyId = StorageDeviceProperty, .QueryType = PropertyStandardQuery};
    alignas(8) std::array<std::byte, 4096> buffer{};
    if (DeviceIoControl(drive.get(), IOCTL_STORAGE_QUERY_PROPERTY, &query, sizeof(query), buffer.data(),
                        static_cast<DWORD>(buffer.size() - 1), &read, nullptr) == FALSE ||
        read < offsetof(STORAGE_DEVICE_DESCRIPTOR, RawDeviceProperties)) {
        return std::nullopt;
    }
    const auto* about = reinterpret_cast<const STORAGE_DEVICE_DESCRIPTOR*>(buffer.data());
    if (about->RemovableMedia != FALSE) {
        return std::nullopt;
    }
    InventoryDisk disk{.kind = about->BusType == BusTypeNvme ? "nvme" : "ssd"};
    if (about->ProductIdOffset != 0 && about->ProductIdOffset < read) {
        // The buffer's last byte stays zero, so this ends.
        for (const char* at = reinterpret_cast<const char*>(buffer.data()) + about->ProductIdOffset;
             *at != '\0' && disk.model.size() < kLongest; ++at) {
            disk.model += *at >= ' ' && *at <= '~' ? *at : ' ';
        }
        disk.model.erase(0, std::min(disk.model.find_first_not_of(' '), disk.model.size()));
        disk.model.erase(disk.model.find_last_not_of(' ') + 1);
    }

    DEVICE_SEEK_PENALTY_DESCRIPTOR seek{};
    query.PropertyId = StorageDeviceSeekPenaltyProperty;
    if (DeviceIoControl(drive.get(), IOCTL_STORAGE_QUERY_PROPERTY, &query, sizeof(query), &seek, sizeof(seek), &read,
                        nullptr) != FALSE &&
        seek.IncursSeekPenalty != FALSE) {
        disk.kind = "hdd";
    }

    alignas(8) std::array<std::byte, 1024> geometry{};
    if (DeviceIoControl(drive.get(), IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, nullptr, 0, geometry.data(),
                        static_cast<DWORD>(geometry.size()), &read, nullptr) != FALSE) {
        disk.size = static_cast<std::uint64_t>(
            reinterpret_cast<const DISK_GEOMETRY_EX*>(geometry.data())->DiskSize.QuadPart);
    }
    return disk;
}

[[nodiscard]] std::string arch() {
    SYSTEM_INFO system{};
    GetNativeSystemInfo(&system);
    switch (system.wProcessorArchitecture) {
        case PROCESSOR_ARCHITECTURE_AMD64:
            return "x86_64";
        case PROCESSOR_ARCHITECTURE_ARM64:
            return "aarch64";
        default:
            return "x86";
    }
}

// What a maker didn't fill in says so in many ways.
[[nodiscard]] std::string filled(std::string text) {
    constexpr std::array<std::string_view, 6> kNothing = {"to be filled",        "default string", "system manufacturer",
                                                          "system product name", "not applicable", "o.e.m."};
    const auto                                small = lower(text);
    return std::ranges::any_of(kNothing, [&](auto filler) { return small.starts_with(filler); }) ? "" : text;
}

[[nodiscard]] std::string joined(std::initializer_list<std::string> parts) {
    std::string all;
    for (const auto& part : parts) {
        all += (all.empty() || part.empty() ? "" : " ") + part;
    }
    return all;
}

}  // namespace

std::string inventory_json(const InventoryBasics& basics, bool hardware, bool software, std::size_t most) {
    const auto now = std::chrono::system_clock::now().time_since_epoch();
    Inventory  all{.t = std::chrono::duration_cast<std::chrono::milliseconds>(now).count(), .arch = arch()};
    if (software) {
        all.programs = programs();
    }
    if (hardware) {
        const Key  board(HKEY_LOCAL_MACHINE, LR"(HARDWARE\DESCRIPTION\System\BIOS)");
        const auto said = [&](const wchar_t* name) { return filled(board.text(name)); };
        all.hostname = basics.hostname;
        all.os = basics.os;
        all.maker = said(L"SystemManufacturer");
        all.model = said(L"SystemProductName");
        all.board = joined({said(L"BaseBoardManufacturer"), said(L"BaseBoardProduct")});
        all.firmware = joined({said(L"BIOSVendor"), said(L"BIOSVersion"), said(L"BIOSReleaseDate")});
        all.cpu = {.name = basics.cpu, .cores = basics.cores, .threads = basics.threads};
        all.memory = basics.memory;
        all.graphics = basics.graphics;
        for (int number = 0; number < 32; ++number) {
            if (auto found = disk(number); found.has_value()) {
                all.disks.push_back(std::move(*found));
            }
        }
    }

    auto json = glz::write_json(all).value_or("{}");
    while (json.size() > most && !all.programs.empty()) {
        const auto fewer = all.programs.size() * 9 / 10;
        all.more += all.programs.size() - fewer;
        all.programs.resize(fewer);
        json = glz::write_json(all).value_or("{}");
    }
    return json;
}

}  // namespace hawk::service
