// Pictures turned into what the encoder takes, without a graphics card
// (capture/picture.hpp).

#include "capture/picture.hpp"

#include <array>
#include <cstdio>
#include <cstdlib>
#include <string>
#include <vector>

namespace {

using hawk::capture::Bgra;
using hawk::capture::nv12_size;
using hawk::capture::to_nv12;

int failures = 0;

void check(bool ok, const std::string& what) {
    std::printf("%s %s\n", ok ? "ok    " : "FAILED", what.c_str());
    failures += ok ? 0 : 1;
}

using Colour = std::array<int, 3>;  // red, green, blue

constexpr Colour black{0, 0, 0};
constexpr Colour white{255, 255, 255};
constexpr Colour grey{128, 128, 128};
constexpr Colour red{255, 0, 0};
constexpr Colour green{0, 255, 0};
constexpr Colour blue{0, 0, 255};

// A picture of 2x2 blocks, each of one colour, with some bytes after every row
// as graphics memory has.
struct Blocks {
    std::uint32_t          width;
    std::uint32_t          height;
    std::size_t            pitch;
    std::vector<std::byte> bytes;

    explicit Blocks(const std::vector<std::vector<Colour>>& rows)
        : width(static_cast<std::uint32_t>(rows.front().size() * 2)),
          height(static_cast<std::uint32_t>(rows.size() * 2)),
          pitch(std::size_t{width} * 4 + 12),
          bytes(pitch * height, std::byte{0x5A}) {
        for (std::size_t y = 0; y < height; ++y) {
            for (std::size_t x = 0; x < width; ++x) {
                const Colour& colour = rows[y / 2][x / 2];
                for (std::size_t part = 0; part < 3; ++part) {
                    bytes[y * pitch + x * 4 + part] = static_cast<std::byte>(colour[2 - part]);
                }
            }
        }
    }
    [[nodiscard]] Bgra picture() const { return {.bytes = bytes, .pitch = pitch, .width = width, .height = height}; }
};

// Brightness, blueness and redness of a 2x2 block of the result.
std::array<int, 3> block(const std::vector<std::byte>& nv12, std::uint32_t width, std::uint32_t height, std::uint32_t x,
                         std::uint32_t y) {
    const std::size_t colours = std::size_t{width} * height + std::size_t{y} * width + std::size_t{x} * 2;
    return {std::to_integer<int>(nv12[std::size_t{y} * 2 * width + std::size_t{x} * 2]),
            std::to_integer<int>(nv12[colours]), std::to_integer<int>(nv12[colours + 1])};
}

bool about(const std::array<int, 3>& is, const std::array<int, 3>& wanted) {
    for (std::size_t part = 0; part < 3; ++part) {
        if (std::abs(is[part] - wanted[part]) > 1) {
            std::printf("       got %d %d %d, not %d %d %d\n", is[0], is[1], is[2], wanted[0], wanted[1], wanted[2]);
            return false;
        }
    }
    return true;
}

// What BT.709 says these are, in studio range.
constexpr std::array<int, 3> as_black{16, 128, 128};
constexpr std::array<int, 3> as_white{235, 128, 128};
constexpr std::array<int, 3> as_grey{126, 128, 128};
constexpr std::array<int, 3> as_red{63, 102, 240};
constexpr std::array<int, 3> as_green{173, 42, 26};
constexpr std::array<int, 3> as_blue{32, 240, 118};

void colours() {
    const Blocks           shown({{black, white, grey}, {red, green, blue}});
    std::vector<std::byte> out(nv12_size(6, 4));
    check(to_nv12(shown.picture(), 0, 6, 4, out), "a picture is converted");
    check(about(block(out, 6, 4, 0, 0), as_black) && about(block(out, 6, 4, 1, 0), as_white), "black and white");
    check(about(block(out, 6, 4, 2, 0), as_grey), "grey has no colour");
    check(about(block(out, 6, 4, 0, 1), as_red) && about(block(out, 6, 4, 1, 1), as_green) &&
              about(block(out, 6, 4, 2, 1), as_blue),
          "red, green and blue");
}

void turned() {
    // red green
    // blue white
    // grey black
    const Blocks           shown({{red, green}, {blue, white}, {grey, black}});
    std::vector<std::byte> out(nv12_size(6, 6));
    check(to_nv12(shown.picture(), 1, 6, 4, out) && about(block(out, 6, 4, 0, 0), as_grey) &&
              about(block(out, 6, 4, 2, 0), as_red) && about(block(out, 6, 4, 0, 1), as_black) &&
              about(block(out, 6, 4, 2, 1), as_green),
          "a quarter clockwise: the bottom left goes to the top left");
    check(to_nv12(shown.picture(), 2, 4, 6, out) && about(block(out, 4, 6, 0, 0), as_black) &&
              about(block(out, 4, 6, 1, 2), as_red),
          "upside down");
    check(to_nv12(shown.picture(), 3, 6, 4, out) && about(block(out, 6, 4, 0, 0), as_green) &&
              about(block(out, 6, 4, 2, 0), as_black) && about(block(out, 6, 4, 0, 1), as_red),
          "three quarters: the top right goes to the top left");
}

void sizes() {
    const Blocks           shown({{red, green}, {blue, white}});
    std::vector<std::byte> out(nv12_size(8, 8));
    check(to_nv12(shown.picture(), 0, 8, 8, out) && about(block(out, 8, 8, 0, 0), as_red) &&
              about(block(out, 8, 8, 3, 3), as_white),
          "scaled to the stream's size");
    check(to_nv12(shown.picture(), 0, 2, 2, out), "down to the smallest");
    check(!to_nv12(shown.picture(), 0, 3, 4, out), "an odd size is refused");
    check(!to_nv12(shown.picture(), 0, 16, 16, out), "and more than there's room for");
    Bgra cut = shown.picture();
    cut.bytes = cut.bytes.first(cut.bytes.size() - 13);
    check(!to_nv12(cut, 0, 4, 4, out), "and a picture that ends too soon");
}

}  // namespace

int main() {
    colours();
    turned();
    sizes();
    return failures == 0 ? 0 : 1;
}
