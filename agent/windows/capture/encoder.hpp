#pragma once

#include <chrono>
#include <cstddef>
#include <cstdint>
#include <expected>
#include <memory>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

struct ID3D11Device;
struct ID3D11Texture2D;

namespace hawk::capture {

struct EncoderError {
    enum class Code : std::uint8_t {
        mf_startup_failed,
        no_hardware_encoder,
        no_software_encoder,
        configure_failed,
        device_manager_failed,
        convert_failed,
        encode_failed,
    };

    Code          code;
    std::uint32_t native_code = 0;  // underlying HRESULT, if any
    std::string   message;
};

[[nodiscard]] std::string_view to_string(EncoderError::Code code) noexcept;
[[nodiscard]] std::string      to_string(const EncoderError& error);

inline constexpr std::uint32_t default_encoder_fps = 60;
inline constexpr std::uint32_t default_encoder_bitrate_bps = 4'000'000;

struct EncoderConfig {
    // The frames' size, upright. Frames turned a quarter or three (see
    // below) come in with the two swapped. The stream has this size too,
    // unless it's more than stream_size() allows.
    std::uint32_t width = 0;
    std::uint32_t height = 0;
    // How far clockwise to turn every frame, 0..=3, for a rotated display.
    std::uint32_t quarter_turns = 0;
    std::uint32_t fps = default_encoder_fps;
    std::uint32_t bitrate_bps = default_encoder_bitrate_bps;
};

struct StreamSize {
    std::uint32_t width = 0;
    std::uint32_t height = 0;
};

// What a picture of this size is streamed at: as it is when hardware H.264
// encoders and decoders can take it at 60 frames per second (level 5.2,
// 4096 a side), else scaled down until they can. Always even.
[[nodiscard]] StreamSize stream_size(std::uint32_t width, std::uint32_t height);

// One Annex-B (start-code-prefixed) H.264 access unit.
struct EncodedPacket {
    std::vector<std::byte>    data;
    bool                       is_keyframe = false;
    std::chrono::microseconds timestamp{0};
};

// H.264 through Media Foundation: the graphics card's own encoder (whichever
// this system exposes — Quick Sync, NVENC, VCE, ...), or else Windows' own,
// which uses the processor: in a virtual machine, or on a server without a
// graphics card.
//
// Takes BGRA8 frames straight off the DesktopDuplicator's own D3D11 device.
// With a graphics card, its video processor does the BGRA->NV12 conversion
// the encoder needs, so a frame never has to round-trip through system
// memory. Without one it does, and picture.hpp converts it.
//
// Requires the caller's process to have called CoInitializeEx on the
// encoding thread before open() — Media Foundation and the hardware MFTs
// it activates depend on COM being initialized.
class H264Encoder {
public:
    H264Encoder();
    ~H264Encoder();

    H264Encoder(H264Encoder&&) noexcept;
    H264Encoder& operator=(H264Encoder&&) noexcept;

    H264Encoder(const H264Encoder&) = delete;
    H264Encoder& operator=(const H264Encoder&) = delete;

    // `device` must be the same ID3D11Device the frames passed to encode()
    // live on (e.g. DesktopDuplicator::device()).
    [[nodiscard]] std::expected<void, EncoderError> open(ID3D11Device* device, const EncoderConfig& config);

    // What it encodes at once open: as asked, or less with the processor.
    [[nodiscard]] std::uint32_t fps() const noexcept;
    [[nodiscard]] bool          uses_processor() const noexcept;

    // Submits one BGRA8 GPU texture, sized to match the EncoderConfig given
    // to open() before it's turned, for encoding, and returns every access unit the encoder has
    // finished so far. Output lags input, so the result is often empty and
    // the packets may belong to earlier frames (see EncodedPacket::timestamp).
    // The frame itself may be dropped if the encoder isn't ready for input.
    // `changed` is false when it's the one from last time: the processor is
    // spared converting it again.
    [[nodiscard]] std::expected<std::vector<EncodedPacket>, EncoderError> encode(
        ID3D11Texture2D* bgra_texture, std::chrono::microseconds timestamp, bool changed);

    // Retargets the open encoder's bitrate without starting the stream
    // over, through ICodecAPI's mean bitrate, which hardware encoders take
    // mid-stream from the next frame on (no keyframe needed: nothing the
    // decoder holds changes). False when this encoder doesn't take it; the
    // caller then opens a new one at the new bitrate.
    [[nodiscard]] bool set_bitrate(std::uint32_t bitrate_bps);

private:
    [[nodiscard]] std::expected<void, EncoderError> open_hardware(ID3D11Device* device, const EncoderConfig& config);
    [[nodiscard]] std::expected<void, EncoderError> open_software(ID3D11Device* device, const EncoderConfig& config);

    struct Impl;
    std::unique_ptr<Impl> impl_;
};

}  // namespace hawk::capture
