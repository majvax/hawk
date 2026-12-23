#pragma once

#include "duplication.hpp"

#include <cstddef>
#include <expected>
#include <memory>
#include <vector>

namespace hawk::capture {

// The smallest rectangle around all of them, made even both ways: H.264
// takes nothing else, and scaling by a pixel would blur all of it.
[[nodiscard]] DesktopBounds around(const std::vector<DesktopBounds>& displays);

// Several displays' frames in one picture, each where it sits on the
// desktop and upright; black where there's no display. All on the GPU,
// except frames from another graphics card, which go through memory.
class Composite {
public:
    Composite();
    ~Composite();

    Composite(Composite&&) noexcept;
    Composite& operator=(Composite&&) noexcept;

    Composite(const Composite&) = delete;
    Composite& operator=(const Composite&) = delete;

    // The picture is made on `device`.
    [[nodiscard]] std::expected<void, CaptureError> open(ID3D11Device* device, std::vector<DesktopBounds> displays);

    // Puts one display's new frame in its place. `index` is into open()'s
    // list, `device` what the frame's texture lives on.
    [[nodiscard]] std::expected<void, CaptureError> draw(std::size_t index, const Frame& frame, ID3D11Device* device);

    // The picture so far, under Frame's usual terms.
    [[nodiscard]] Frame frame() const noexcept;

    [[nodiscard]] DesktopBounds bounds() const noexcept;

private:
    struct Impl;
    std::unique_ptr<Impl> impl_;
};

}  // namespace hawk::capture
