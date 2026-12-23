#pragma once

#include "duplication.hpp"

#include <string>
#include <string_view>
#include <vector>

namespace hawk::capture {

// One of the session's displays.
struct Display {
    std::string   id;  // "DISPLAY1": its device name, without the "\\.\"
    DesktopBounds bounds;
    bool          primary = false;

    bool operator==(const Display&) const = default;
};

// Stands for all of them in one picture, wherever an id goes. No device is
// called that.
inline constexpr std::string_view all_displays = "all";

// What a device name ("\\.\DISPLAY1") is called here.
[[nodiscard]] std::string display_id(const wchar_t* device_name);

// The displays on the desktop now, where Windows says they are; with
// `primary_only`, just that one. Cheap enough to ask every second, which is
// how a display plugged in, moved or rotated is noticed.
[[nodiscard]] std::vector<Display> list_displays(bool primary_only);

// Which of them to capture: all_displays if that's chosen and there are
// several, the one chosen while it's there, else the
// primary one, else any. Empty when there are none.
[[nodiscard]] std::string pick_display(const std::vector<Display>& displays, std::string_view chosen);

// The list and the one captured, as the JSON hawk-service expects in a
// packet flagged ipc::capture_flag_displays.
[[nodiscard]] std::string describe_displays(const std::vector<Display>& displays, std::string_view current);

}  // namespace hawk::capture
