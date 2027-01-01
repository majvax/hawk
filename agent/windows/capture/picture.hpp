#pragma once

#include <cstddef>
#include <cstdint>
#include <span>

namespace hawk::capture {

// A BGRA8 picture in memory, its rows `pitch` bytes apart.
struct Bgra {
    std::span<const std::byte> bytes;
    std::size_t                pitch = 0;
    std::uint32_t              width = 0;
    std::uint32_t              height = 0;
};

// What to_nv12() writes: a byte of brightness per pixel, then the colours at
// half the size each way.
[[nodiscard]] constexpr std::size_t nv12_size(std::uint32_t width, std::uint32_t height) noexcept {
    return std::size_t{width} * height * 3 / 2;
}

// Turns the picture `quarter_turns` clockwise, scales it to width x height
// (both even) if it isn't that size, and writes it as NV12: studio-range
// BT.709, as the graphics card's own conversion does. This one is for PCs
// without one. `out` holds nv12_size(width, height) bytes. False, and nothing
// written, if the sizes don't fit together.
bool to_nv12(const Bgra& picture, std::uint32_t quarter_turns, std::uint32_t width, std::uint32_t height,
             std::span<std::byte> out);

}  // namespace hawk::capture
