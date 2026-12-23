#include "displays.hpp"

#include "common/input_pipe.hpp"

#include <windows.h>

#include <algorithm>
#include <format>

namespace hawk::capture {

std::string display_id(const wchar_t* device_name) {
    std::wstring_view name(device_name);
    if (name.starts_with(LR"(\\.\)")) {
        name.remove_prefix(4);
    }
    std::string id;
    for (const wchar_t unit : name) {
        // Always ASCII letters and digits; anything else could break the JSON
        // this ends up in.
        id.push_back(unit < 0x80 && ipc::is_display_id(std::string_view(std::string(1, static_cast<char>(unit))))
                         ? static_cast<char>(unit)
                         : '_');
    }
    return id;
}

std::vector<Display> list_displays(bool primary_only) {
    std::vector<Display> displays;
    const auto           add = [](HMONITOR monitor, HDC, LPRECT, LPARAM out) -> BOOL {
        MONITORINFOEXW info{};
        info.cbSize = sizeof(info);
        if (GetMonitorInfoW(monitor, &info) != FALSE) {
            reinterpret_cast<std::vector<Display>*>(out)->push_back({
                .id = display_id(info.szDevice),
                .bounds = {.left = info.rcMonitor.left,
                           .top = info.rcMonitor.top,
                           .right = info.rcMonitor.right,
                           .bottom = info.rcMonitor.bottom},
                .primary = (info.dwFlags & MONITORINFOF_PRIMARY) != 0,
            });
        }
        return TRUE;
    };
    EnumDisplayMonitors(nullptr, nullptr, add, reinterpret_cast<LPARAM>(&displays));
    if (primary_only) {
        std::erase_if(displays, [](const Display& display) { return !display.primary; });
    }
    std::ranges::sort(displays, {}, &Display::id);
    return displays;
}

std::string pick_display(const std::vector<Display>& displays, std::string_view chosen) {
    if (chosen == all_displays && displays.size() > 1) {
        return std::string(all_displays);
    }
    if (const auto found = std::ranges::find(displays, chosen, &Display::id); found != displays.end()) {
        return found->id;
    }
    if (const auto primary = std::ranges::find(displays, true, &Display::primary); primary != displays.end()) {
        return primary->id;
    }
    return displays.empty() ? std::string() : displays.front().id;
}

std::string describe_displays(const std::vector<Display>& displays, std::string_view current) {
    std::string json = R"({"displays":[)";
    for (const Display& display : displays) {
        const auto& bounds = display.bounds;
        json += std::format(R"({}{{"id":"{}","x":{},"y":{},"width":{},"height":{},"primary":{}}})",
                            json.ends_with('[') ? "" : ",", display.id, bounds.left, bounds.top,
                            bounds.right - bounds.left, bounds.bottom - bounds.top, display.primary);
    }
    return json + std::format(R"(],"current":"{}"}})", current);
}

}  // namespace hawk::capture
