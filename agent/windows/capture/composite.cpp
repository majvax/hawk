#include "composite.hpp"

#include <d3d11.h>
#include <wrl/client.h>

#include <algorithm>
#include <array>
#include <cstdint>
#include <format>
#include <utility>

using Microsoft::WRL::ComPtr;

namespace hawk::capture {

namespace {

[[nodiscard]] std::unexpected<CaptureError> failed(HRESULT hresult, std::string_view context) {
    return std::unexpected(CaptureError{
        .code = CaptureError::Code::frame_failed,
        .native_code = static_cast<std::uint32_t>(hresult),
        .message = std::format("{}: HRESULT 0x{:08X}", context, static_cast<std::uint32_t>(hresult)),
    });
}

[[nodiscard]] HRESULT make_texture(ID3D11Device* device, std::uint32_t width, std::uint32_t height, bool staging,
                                   ComPtr<ID3D11Texture2D>& out) {
    const D3D11_TEXTURE2D_DESC desc{
        .Width = width,
        .Height = height,
        .MipLevels = 1,
        .ArraySize = 1,
        .Format = DXGI_FORMAT_B8G8R8A8_UNORM,
        .SampleDesc = {.Count = 1, .Quality = 0},
        .Usage = staging ? D3D11_USAGE_STAGING : D3D11_USAGE_DEFAULT,
        // What a video processor needs to read from or write to it.
        .BindFlags = staging ? 0U : static_cast<UINT>(D3D11_BIND_RENDER_TARGET),
        .CPUAccessFlags = staging ? static_cast<UINT>(D3D11_CPU_ACCESS_READ) : 0U,
        .MiscFlags = 0,
    };
    return device->CreateTexture2D(&desc, nullptr, &out);
}

// Turns one display's frames upright.
struct Turner {
    ComPtr<ID3D11VideoContext>             context;
    ComPtr<ID3D11VideoProcessor>           processor;
    ComPtr<ID3D11VideoProcessorInputView>  from;
    ComPtr<ID3D11VideoProcessorOutputView> to;
    ComPtr<ID3D11Texture2D>                upright;
    ID3D11Texture2D*                       source = nullptr;  // what `from` looks at

    [[nodiscard]] std::expected<void, CaptureError> open(ID3D11Device* device, ID3D11Texture2D* texture,
                                                         std::uint32_t width, std::uint32_t height,
                                                         std::uint32_t quarter_turns) {
        ComPtr<ID3D11VideoDevice>   video;
        ComPtr<ID3D11DeviceContext> immediate;
        device->GetImmediateContext(&immediate);
        HRESULT hresult = device->QueryInterface(__uuidof(ID3D11VideoDevice), &video);
        if (SUCCEEDED(hresult)) {
            hresult = immediate.As(&context);
        }
        if (SUCCEEDED(hresult)) {
            hresult = make_texture(device, width, height, false, upright);
        }
        if (FAILED(hresult)) {
            return failed(hresult, "video device for a rotated display");
        }

        const bool                               sideways = quarter_turns % 2 != 0;
        const D3D11_VIDEO_PROCESSOR_CONTENT_DESC content{
            .InputFrameFormat = D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            .InputFrameRate = {.Numerator = 60, .Denominator = 1},
            .InputWidth = sideways ? height : width,
            .InputHeight = sideways ? width : height,
            .OutputFrameRate = {.Numerator = 60, .Denominator = 1},
            .OutputWidth = width,
            .OutputHeight = height,
            .Usage = D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
        };
        ComPtr<ID3D11VideoProcessorEnumerator> enumerator;
        hresult = video->CreateVideoProcessorEnumerator(&content, &enumerator);
        if (SUCCEEDED(hresult)) {
            hresult = video->CreateVideoProcessor(enumerator.Get(), 0, &processor);
        }
        const D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC from_desc{
            .FourCC = 0,
            .ViewDimension = D3D11_VPIV_DIMENSION_TEXTURE2D,
            .Texture2D = {.MipSlice = 0, .ArraySlice = 0},
        };
        if (SUCCEEDED(hresult)) {
            hresult = video->CreateVideoProcessorInputView(texture, enumerator.Get(), &from_desc, &from);
        }
        const D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC to_desc{
            .ViewDimension = D3D11_VPOV_DIMENSION_TEXTURE2D,
            .Texture2D = {.MipSlice = 0},
        };
        if (SUCCEEDED(hresult)) {
            hresult = video->CreateVideoProcessorOutputView(upright.Get(), enumerator.Get(), &to_desc, &to);
        }
        if (FAILED(hresult)) {
            return failed(hresult, "video processor for a rotated display");
        }

        // Full-range RGB on both sides: nothing to convert.
        const D3D11_VIDEO_PROCESSOR_COLOR_SPACE rgb{};
        context->VideoProcessorSetStreamColorSpace(processor.Get(), 0, &rgb);
        context->VideoProcessorSetOutputColorSpace(processor.Get(), &rgb);
        context->VideoProcessorSetStreamRotation(processor.Get(), 0, TRUE,
                                                 static_cast<D3D11_VIDEO_PROCESSOR_ROTATION>(quarter_turns));
        source = texture;
        return {};
    }

    [[nodiscard]] HRESULT turn() const {
        D3D11_VIDEO_PROCESSOR_STREAM stream{};
        stream.Enable = TRUE;
        stream.pInputSurface = from.Get();
        return context->VideoProcessorBlt(processor.Get(), to.Get(), 0, 1, &stream);
    }
};

struct Part {
    DesktopBounds           bounds;
    ComPtr<ID3D11Texture2D> readable;  // on the other card, for the CPU
    ComPtr<ID3D11Texture2D> local;     // its frames, brought over
    Turner                  turner;
};

}  // namespace

DesktopBounds around(const std::vector<DesktopBounds>& displays) {
    if (displays.empty()) {
        return {};
    }
    DesktopBounds all = displays.front();
    for (const DesktopBounds& bounds : displays) {
        all.left = std::min(all.left, bounds.left);
        all.top = std::min(all.top, bounds.top);
        all.right = std::max(all.right, bounds.right);
        all.bottom = std::max(all.bottom, bounds.bottom);
    }
    all.right += (all.right - all.left) % 2;
    all.bottom += (all.bottom - all.top) % 2;
    return all;
}

struct Composite::Impl {
    ComPtr<ID3D11Device>        device;
    ComPtr<ID3D11DeviceContext> context;
    ComPtr<ID3D11Texture2D>     picture;
    DesktopBounds               bounds;
    std::vector<Part>           parts;

    // Copies a texture of another device's into `part.local`.
    [[nodiscard]] std::expected<void, CaptureError> bring_over(Part& part, ID3D11Texture2D* texture,
                                                               ID3D11Device* other) const {
        D3D11_TEXTURE2D_DESC desc{};
        texture->GetDesc(&desc);
        if (part.local.Get() == nullptr) {
            HRESULT hresult = make_texture(other, desc.Width, desc.Height, true, part.readable);
            if (SUCCEEDED(hresult)) {
                hresult = make_texture(device.Get(), desc.Width, desc.Height, false, part.local);
            }
            if (FAILED(hresult)) {
                part.local.Reset();
                return failed(hresult, "textures for another graphics card's display");
            }
        }
        ComPtr<ID3D11DeviceContext> other_context;
        other->GetImmediateContext(&other_context);
        other_context->CopyResource(part.readable.Get(), texture);
        D3D11_MAPPED_SUBRESOURCE mapped{};
        if (const HRESULT hresult = other_context->Map(part.readable.Get(), 0, D3D11_MAP_READ, 0, &mapped);
            FAILED(hresult)) {
            return failed(hresult, "reading another graphics card's display");
        }
        context->UpdateSubresource(part.local.Get(), 0, nullptr, mapped.pData, mapped.RowPitch, 0);
        other_context->Unmap(part.readable.Get(), 0);
        return {};
    }
};

Composite::Composite() : impl_(std::make_unique<Impl>()) {}
Composite::~Composite() = default;
Composite::Composite(Composite&&) noexcept = default;
Composite& Composite::operator=(Composite&&) noexcept = default;

std::expected<void, CaptureError> Composite::open(ID3D11Device* device, std::vector<DesktopBounds> displays) {
    impl_->device = device;
    device->GetImmediateContext(&impl_->context);
    impl_->bounds = around(displays);
    impl_->parts.clear();
    for (const DesktopBounds& bounds : displays) {
        impl_->parts.push_back({.bounds = bounds, .readable = {}, .local = {}, .turner = {}});
    }
    const Frame size = frame();
    HRESULT     hresult = make_texture(device, size.width, size.height, false, impl_->picture);
    ComPtr<ID3D11RenderTargetView> target;
    if (SUCCEEDED(hresult)) {
        hresult = device->CreateRenderTargetView(impl_->picture.Get(), nullptr, &target);
    }
    if (FAILED(hresult)) {
        return failed(hresult, std::format("a {}x{} picture of every display", size.width, size.height));
    }
    constexpr std::array<float, 4> black{0.0F, 0.0F, 0.0F, 1.0F};
    impl_->context->ClearRenderTargetView(target.Get(), black.data());
    return {};
}

std::expected<void, CaptureError> Composite::draw(std::size_t index, const Frame& frame, ID3D11Device* device) {
    Part&      part = impl_->parts.at(index);
    const auto width = static_cast<std::uint32_t>(part.bounds.right - part.bounds.left);
    const auto height = static_cast<std::uint32_t>(part.bounds.bottom - part.bounds.top);
    if (frame.width != width || frame.height != height) {
        // It would land on its neighbours.
        return std::unexpected(CaptureError{
            .code = CaptureError::Code::frame_failed,
            .message = std::format("a {}x{} frame for a {}x{} display", frame.width, frame.height, width, height)});
    }

    ID3D11Texture2D* texture = frame.texture;
    if (device != impl_->device.Get()) {
        if (auto brought = impl_->bring_over(part, texture, device); !brought.has_value()) {
            return brought;
        }
        texture = part.local.Get();
    }
    if (frame.quarter_turns != 0) {
        if (part.turner.source != texture) {
            part.turner = Turner{};
            if (auto opened = part.turner.open(impl_->device.Get(), texture, width, height, frame.quarter_turns);
                !opened.has_value()) {
                return opened;
            }
        }
        if (const HRESULT hresult = part.turner.turn(); FAILED(hresult)) {
            return failed(hresult, "turning a rotated display");
        }
        texture = part.turner.upright.Get();
    }
    impl_->context->CopySubresourceRegion(impl_->picture.Get(), 0,
                                          static_cast<UINT>(part.bounds.left - impl_->bounds.left),
                                          static_cast<UINT>(part.bounds.top - impl_->bounds.top), 0, texture, 0, nullptr);
    return {};
}

Frame Composite::frame() const noexcept {
    return Frame{.width = static_cast<std::uint32_t>(impl_->bounds.right - impl_->bounds.left),
                 .height = static_cast<std::uint32_t>(impl_->bounds.bottom - impl_->bounds.top),
                 .texture = impl_->picture.Get()};
}

DesktopBounds Composite::bounds() const noexcept {
    return impl_->bounds;
}

}  // namespace hawk::capture
