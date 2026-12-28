#pragma once

#include "composite.hpp"
#include "displays.hpp"
#include "duplication.hpp"

#include <expected>
#include <string_view>
#include <vector>

namespace hawk::capture {

// What the stream shows: one display, or all of them in one picture. Used
// the way a DesktopDuplicator is, and fails the way one does.
class ScreenSource {
public:
    // `display` is one of `displays`, or all_displays.
    [[nodiscard]] std::expected<void, CaptureError> open(const std::vector<Display>& displays,
                                                         std::string_view            display);

    // Doesn't wait: no change on any display is CaptureError::Code::timeout.
    // With one of several lost, the others' part of the last frame still
    // updates.
    [[nodiscard]] std::expected<Frame, CaptureError> capture_frame();

    [[nodiscard]] std::expected<void, CaptureError> reacquire();

    [[nodiscard]] DesktopBounds bounds() const noexcept;
    [[nodiscard]] ID3D11Device* device() const noexcept;

private:
    struct Part {
        DesktopDuplicator duplicator;
        bool              lost = false;
    };

    std::vector<Part> parts_;      // the first one's device makes the picture
    Composite         composite_;  // only with several parts
};

}  // namespace hawk::capture
