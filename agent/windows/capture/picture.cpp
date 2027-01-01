#include "picture.hpp"

#include <vector>

namespace hawk::capture {

namespace {

struct Pixel {
    int blue;
    int green;
    int red;
};

[[nodiscard]] Pixel pixel_at(const std::uint8_t* row, std::size_t offset) noexcept {
    return {.blue = row[offset], .green = row[offset + 1], .red = row[offset + 2]};
}

// BT.709, studio range; 65536 is 1.
[[nodiscard]] std::byte brightness(const Pixel& p) noexcept {
    return static_cast<std::byte>((11966 * p.red + 40254 * p.green + 4064 * p.blue + (16 << 16) + (1 << 15)) >> 16);
}

// From the sum of four pixels, hence two more bits.
[[nodiscard]] std::byte blueness(const Pixel& p) noexcept {
    return static_cast<std::byte>((-6596 * p.red - 22189 * p.green + 28785 * p.blue + (128 << 18) + (1 << 17)) >> 18);
}
[[nodiscard]] std::byte redness(const Pixel& p) noexcept {
    return static_cast<std::byte>((28785 * p.red - 26145 * p.green - 2640 * p.blue + (128 << 18) + (1 << 17)) >> 18);
}

}  // namespace

bool to_nv12(const Bgra& picture, std::uint32_t quarter_turns, std::uint32_t width, std::uint32_t height,
             std::span<std::byte> out) {
    quarter_turns %= 4;
    if (picture.width == 0 || picture.height == 0 || width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 ||
        picture.pitch < std::size_t{picture.width} * 4 ||
        picture.bytes.size() < picture.pitch * (picture.height - 1) + std::size_t{picture.width} * 4 ||
        out.size() < nv12_size(width, height)) {
        return false;
    }

    // Where each column and row of the result comes from, in bytes into the
    // picture: `along` by column, `down` by row. That covers turning and
    // scaling (to the nearest pixel) without a case for each below.
    const bool               sideways = quarter_turns % 2 != 0;
    const std::uint64_t      across = sideways ? picture.height : picture.width;
    const std::uint64_t      deep = sideways ? picture.width : picture.height;
    std::vector<std::size_t> along(width);
    std::vector<std::size_t> down(height);
    const std::size_t        along_step = sideways ? picture.pitch : 4;
    const std::size_t        down_step = sideways ? 4 : picture.pitch;
    const bool               along_back = quarter_turns == 1 || quarter_turns == 2;
    const bool               down_back = quarter_turns == 2 || quarter_turns == 3;
    for (std::uint32_t x = 0; x < width; ++x) {
        const std::uint64_t from = x * across / width;
        along[x] = (along_back ? across - 1 - from : from) * along_step;
    }
    for (std::uint32_t y = 0; y < height; ++y) {
        const std::uint64_t from = y * deep / height;
        down[y] = (down_back ? deep - 1 - from : from) * down_step;
    }

    const auto*  pixels = reinterpret_cast<const std::uint8_t*>(picture.bytes.data());
    std::byte*   colours = out.data() + std::size_t{width} * height;
    for (std::uint32_t y = 0; y < height; y += 2) {
        const std::uint8_t* upper = pixels + down[y];
        const std::uint8_t* lower = pixels + down[y + 1];
        std::byte*          upper_out = out.data() + std::size_t{y} * width;
        std::byte*          lower_out = upper_out + width;
        for (std::uint32_t x = 0; x < width; x += 2) {
            const Pixel a = pixel_at(upper, along[x]);
            const Pixel b = pixel_at(upper, along[x + 1]);
            const Pixel c = pixel_at(lower, along[x]);
            const Pixel d = pixel_at(lower, along[x + 1]);
            upper_out[x] = brightness(a);
            upper_out[x + 1] = brightness(b);
            lower_out[x] = brightness(c);
            lower_out[x + 1] = brightness(d);
            const Pixel all{.blue = a.blue + b.blue + c.blue + d.blue,
                            .green = a.green + b.green + c.green + d.green,
                            .red = a.red + b.red + c.red + d.red};
            colours[x] = blueness(all);
            colours[x + 1] = redness(all);
        }
        colours += width;
    }
    return true;
}

}  // namespace hawk::capture
