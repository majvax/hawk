#include "screen_source.hpp"

#include <algorithm>
#include <cstddef>
#include <optional>
#include <utility>

namespace hawk::capture {

std::expected<void, CaptureError> ScreenSource::open(const std::vector<Display>& displays, std::string_view display) {
    parts_.clear();
    if (display != all_displays) {
        return parts_.emplace_back().duplicator.open(display);
    }

    // The primary one first: its graphics card is the one that does the work.
    std::vector<Display> ordered = displays;
    std::ranges::stable_partition(ordered, &Display::primary);
    std::vector<DesktopBounds> bounds;
    for (const Display& each : ordered) {
        ID3D11Device* shared = parts_.empty() ? nullptr : device();
        Part&         part = parts_.emplace_back();
        if (auto opened = part.duplicator.open(each.id, shared); !opened.has_value()) {
            return opened;
        }
        bounds.push_back(part.duplicator.bounds());
    }
    if (parts_.empty()) {
        return std::unexpected(
            CaptureError{.code = CaptureError::Code::no_duplication_support, .message = "there are no displays"});
    }
    composite_ = Composite();
    return composite_.open(device(), std::move(bounds));
}

std::expected<Frame, CaptureError> ScreenSource::capture_frame() {
    if (parts_.size() == 1) {
        return parts_.front().duplicator.capture_frame(0);
    }
    bool                        drawn = false;
    std::optional<CaptureError> lost;
    for (std::size_t index = 0; index < parts_.size(); ++index) {
        Part& part = parts_[index];
        auto  frame = part.duplicator.capture_frame(0);
        if (frame.has_value()) {
            if (auto done = composite_.draw(index, *frame, part.duplicator.device()); !done.has_value()) {
                return std::unexpected(done.error());
            }
            drawn = true;
        } else if (frame.error().code == CaptureError::Code::access_lost) {
            part.lost = true;
            lost = frame.error();
        } else if (frame.error().code != CaptureError::Code::timeout) {
            return frame;
        }
    }
    if (lost.has_value()) {
        return std::unexpected(*lost);
    }
    if (!drawn) {
        return std::unexpected(CaptureError{.code = CaptureError::Code::timeout, .message = "no new frame"});
    }
    return composite_.frame();
}

std::expected<void, CaptureError> ScreenSource::reacquire() {
    if (parts_.size() == 1) {
        return parts_.front().duplicator.reacquire();
    }
    for (Part& part : parts_) {
        if (!part.lost) {
            continue;
        }
        const DesktopBounds before = part.duplicator.bounds();
        if (auto reacquired = part.duplicator.reacquire(); !reacquired.has_value()) {
            return reacquired;
        }
        if (part.duplicator.bounds() != before) {
            return std::unexpected(
                CaptureError{.code = CaptureError::Code::access_lost, .message = "a display moved while it was lost"});
        }
        part.lost = false;
    }
    return {};
}

DesktopBounds ScreenSource::bounds() const noexcept {
    return parts_.size() == 1 ? parts_.front().duplicator.bounds() : composite_.bounds();
}

ID3D11Device* ScreenSource::device() const noexcept {
    return parts_.empty() ? nullptr : parts_.front().duplicator.device();
}

}  // namespace hawk::capture
