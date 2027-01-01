#include "duplication.hpp"

#include "displays.hpp"

#include <d3d11.h>
#include <dxgi1_2.h>

#include <spdlog/spdlog.h>

#include <array>
#include <cstdint>
#include <format>
#include <utility>

namespace hawk::capture {

namespace {

[[nodiscard]] CaptureError make_error(CaptureError::Code code, long hresult, std::string_view context) {
    return CaptureError{
        .code = code,
        .native_code = static_cast<std::uint32_t>(hresult),
        .message = std::format("{}: HRESULT 0x{:08X}", context, static_cast<std::uint32_t>(hresult)),
    };
}

[[nodiscard]] CaptureError make_simple_error(CaptureError::Code code, std::string message) {
    return CaptureError{.code = code, .native_code = 0, .message = std::move(message)};
}

template <typename T>
void release(T*& ptr) noexcept {
    if (ptr != nullptr) {
        ptr->Release();
        ptr = nullptr;
    }
}

// QueryInterface fundamentally reinterprets a vtable pointer as a different
// interface type; funnelling that single cast through a void* here (rather
// than reinterpret_cast<T**> at each call site) keeps every call site to a
// plain, checkable static_cast<T*>(void*).
template <typename T>
[[nodiscard]] HRESULT query_interface(IUnknown* source, REFIID iid, T** out) {
    void*          raw = nullptr;
    const HRESULT  result = source->QueryInterface(iid, &raw);
    *out = static_cast<T*>(raw);
    return result;
}

// How far clockwise a duplicated frame has to be turned to be upright.
[[nodiscard]] std::uint32_t quarter_turns(DXGI_MODE_ROTATION rotation) {
    switch (rotation) {
        case DXGI_MODE_ROTATION_ROTATE90:
            return 1;
        case DXGI_MODE_ROTATION_ROTATE180:
            return 2;
        case DXGI_MODE_ROTATION_ROTATE270:
            return 3;
        default:
            return 0;
    }
}

// The adapter's output with this display on it, or null.
[[nodiscard]] IDXGIOutput* find_output(IDXGIAdapter* adapter, std::string_view display) {
    IDXGIOutput* output = nullptr;
    for (UINT index = 0; SUCCEEDED(adapter->EnumOutputs(index, &output)); ++index) {
        DXGI_OUTPUT_DESC desc{};
        if (SUCCEEDED(output->GetDesc(&desc)) && display_id(desc.DeviceName) == display) {
            return output;
        }
        release(output);
    }
    return nullptr;
}

// Whether the device is one of this adapter's.
[[nodiscard]] bool is_on(ID3D11Device* device, IDXGIAdapter* adapter) {
    IDXGIDevice* dxgi_device = nullptr;
    if (device == nullptr || FAILED(query_interface(device, __uuidof(IDXGIDevice), &dxgi_device))) {
        return false;
    }
    IDXGIAdapter*     own = nullptr;
    DXGI_ADAPTER_DESC own_desc{};
    DXGI_ADAPTER_DESC desc{};
    const bool        known = SUCCEEDED(dxgi_device->GetAdapter(&own)) && SUCCEEDED(own->GetDesc(&own_desc)) &&
                       SUCCEEDED(adapter->GetDesc(&desc));
    release(own);
    release(dxgi_device);
    return known && own_desc.AdapterLuid.LowPart == desc.AdapterLuid.LowPart &&
           own_desc.AdapterLuid.HighPart == desc.AdapterLuid.HighPart;
}

// The adapter driving this display, or null.
[[nodiscard]] IDXGIAdapter* find_adapter(std::string_view display) {
    void* raw = nullptr;
    if (FAILED(CreateDXGIFactory1(__uuidof(IDXGIFactory1), &raw))) {
        return nullptr;
    }
    auto*         factory = static_cast<IDXGIFactory1*>(raw);
    IDXGIAdapter* found = nullptr;
    for (UINT index = 0; SUCCEEDED(factory->EnumAdapters(index, &found)); ++index) {
        if (IDXGIOutput* output = find_output(found, display); output != nullptr) {
            release(output);
            break;
        }
        release(found);
    }
    release(factory);
    return found;
}

}  // namespace

std::string_view to_string(CaptureError::Code code) noexcept {
    switch (code) {
        case CaptureError::Code::no_duplication_support:
            return "no_duplication_support";
        case CaptureError::Code::device_creation_failed:
            return "device_creation_failed";
        case CaptureError::Code::duplication_failed:
            return "duplication_failed";
        case CaptureError::Code::access_lost:
            return "access_lost";
        case CaptureError::Code::timeout:
            return "timeout";
        case CaptureError::Code::frame_failed:
            return "frame_failed";
    }
    return "unknown";
}

std::string to_string(const CaptureError& error) {
    if (error.native_code != 0) {
        return std::format("[{}] {} (native code 0x{:08X})", to_string(error.code), error.message,
                            error.native_code);
    }
    return std::format("[{}] {}", to_string(error.code), error.message);
}

struct DesktopDuplicator::Impl {
    ID3D11Device*           device = nullptr;
    ID3D11DeviceContext*    context = nullptr;
    IDXGIOutputDuplication* duplication = nullptr;
    ID3D11Texture2D*        copy = nullptr;  // GPU-resident BGRA8, reused every frame

    std::uint32_t width = 0;
    std::uint32_t height = 0;
    std::uint32_t quarter_turns = 0;  // see Frame
    std::string   display;  // the one open() bound, so reacquire() hits the same one
    DesktopBounds bounds{};

    Impl() = default;
    Impl(const Impl&) = delete;
    Impl& operator=(const Impl&) = delete;
    Impl(Impl&&) = delete;
    Impl& operator=(Impl&&) = delete;

    ~Impl() {
        release(copy);
        release(duplication);
        release(context);
        release(device);
    }
};

DesktopDuplicator::DesktopDuplicator() : impl_(std::make_unique<Impl>()) {}
DesktopDuplicator::~DesktopDuplicator() = default;
DesktopDuplicator::DesktopDuplicator(DesktopDuplicator&&) noexcept = default;
DesktopDuplicator& DesktopDuplicator::operator=(DesktopDuplicator&&) noexcept = default;

std::expected<void, CaptureError> DesktopDuplicator::open(std::string_view display, ID3D11Device* shared) {
    impl_->display = display;
    IDXGIAdapter* adapter = find_adapter(display);
    if (adapter == nullptr) {
        return std::unexpected(make_simple_error(CaptureError::Code::no_duplication_support,
                                                 std::format("no display \"{}\" on any adapter", display)));
    }
    static constexpr std::array<D3D_FEATURE_LEVEL, 4> feature_levels{
        D3D_FEATURE_LEVEL_11_1,
        D3D_FEATURE_LEVEL_11_0,
        D3D_FEATURE_LEVEL_10_1,
        D3D_FEATURE_LEVEL_10_0,
    };

    // VIDEO_SUPPORT + BGRA_SUPPORT: required for the ID3D11VideoDevice /
    // video processor interop that H264Encoder uses to convert these BGRA8
    // frames to NV12 on the GPU.
    constexpr UINT device_flags = D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT;

    D3D_FEATURE_LEVEL obtained_level{};
    HRESULT           hresult = S_OK;
    if (is_on(shared, adapter)) {
        shared->AddRef();
        impl_->device = shared;
        shared->GetImmediateContext(&impl_->context);
    } else {
        hresult = D3D11CreateDevice(adapter, D3D_DRIVER_TYPE_UNKNOWN, nullptr, device_flags, feature_levels.data(),
                          static_cast<UINT>(feature_levels.size()), D3D11_SDK_VERSION, &impl_->device,
                          &obtained_level, &impl_->context);
        if (FAILED(hresult)) {
            // No graphics card, as in most virtual machines: Windows draws
            // with the processor then, and H264Encoder encodes with it.
            spdlog::info("capture: no graphics card that handles video (HRESULT 0x{:08X})",
                         static_cast<std::uint32_t>(hresult));
            hresult = D3D11CreateDevice(adapter, D3D_DRIVER_TYPE_UNKNOWN, nullptr, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                                        feature_levels.data(), static_cast<UINT>(feature_levels.size()),
                                        D3D11_SDK_VERSION, &impl_->device, &obtained_level, &impl_->context);
        }
    }
    release(adapter);
    if (FAILED(hresult)) {
        return std::unexpected(
            make_error(CaptureError::Code::device_creation_failed, hresult, "D3D11CreateDevice"));
    }

    if (auto acquired = acquire_duplication(); !acquired.has_value()) {
        return acquired;
    }

    // The size the frames themselves have: the mode's is the desktop's, so
    // on a display standing on its side the two are swapped.
    const bool                 sideways = impl_->quarter_turns % 2 != 0;
    const D3D11_TEXTURE2D_DESC copy_desc{
        .Width = sideways ? impl_->height : impl_->width,
        .Height = sideways ? impl_->width : impl_->height,
        .MipLevels = 1,
        .ArraySize = 1,
        .Format = DXGI_FORMAT_B8G8R8A8_UNORM,
        .SampleDesc = {.Count = 1, .Quality = 0},
        .Usage = D3D11_USAGE_DEFAULT,
        // D3D11 video-processor input views (see H264Encoder's BGRA->NV12
        // step) require the source resource to carry this bind flag;
        // SHADER_RESOURCE alone makes CreateVideoProcessorInputView fail
        // with E_INVALIDARG.
        .BindFlags = D3D11_BIND_RENDER_TARGET,
        .CPUAccessFlags = 0,
        .MiscFlags = 0,
    };
    hresult = impl_->device->CreateTexture2D(&copy_desc, nullptr, &impl_->copy);
    if (FAILED(hresult)) {
        return std::unexpected(
            make_error(CaptureError::Code::device_creation_failed, hresult, "CreateTexture2D(copy)"));
    }

    return {};
}

// (Re)acquires the duplication interface for the display on the already
// created device, releasing any prior one. Everything else the duplicator
// holds — the D3D device the encoder is bound to, the copy texture — is
// left intact, so this is safe to call to recover a lost duplication
// without disturbing the encoder. See reacquire().
std::expected<void, CaptureError> DesktopDuplicator::acquire_duplication() {
    release(impl_->duplication);
    impl_->duplication = nullptr;

    IDXGIDevice* dxgi_device = nullptr;
    HRESULT      hresult = query_interface(impl_->device, __uuidof(IDXGIDevice), &dxgi_device);
    if (FAILED(hresult)) {
        return std::unexpected(make_error(CaptureError::Code::device_creation_failed, hresult, "IDXGIDevice"));
    }

    IDXGIAdapter* adapter = nullptr;
    hresult = dxgi_device->GetAdapter(&adapter);
    release(dxgi_device);
    if (FAILED(hresult)) {
        return std::unexpected(make_error(CaptureError::Code::device_creation_failed, hresult, "IDXGIAdapter"));
    }

    IDXGIOutput* output = find_output(adapter, impl_->display);
    release(adapter);
    if (output == nullptr) {
        return std::unexpected(make_simple_error(CaptureError::Code::no_duplication_support,
                                                 std::format("display \"{}\" is gone", impl_->display)));
    }

    IDXGIOutput1* output1 = nullptr;
    hresult = query_interface(output, __uuidof(IDXGIOutput1), &output1);
    release(output);
    if (FAILED(hresult)) {
        return std::unexpected(make_error(CaptureError::Code::no_duplication_support, hresult, "IDXGIOutput1"));
    }

    // Where this monitor sits on the virtual desktop; input replayed into
    // the session is positioned against it (see capture/input.cpp).
    DXGI_OUTPUT_DESC output_desc{};
    if (SUCCEEDED(output1->GetDesc(&output_desc))) {
        impl_->bounds = DesktopBounds{
            .left = output_desc.DesktopCoordinates.left,
            .top = output_desc.DesktopCoordinates.top,
            .right = output_desc.DesktopCoordinates.right,
            .bottom = output_desc.DesktopCoordinates.bottom,
        };
    }

    hresult = output1->DuplicateOutput(impl_->device, &impl_->duplication);
    release(output1);
    if (FAILED(hresult)) {
        return std::unexpected(make_error(CaptureError::Code::duplication_failed, hresult, "DuplicateOutput"));
    }

    DXGI_OUTDUPL_DESC desc{};
    impl_->duplication->GetDesc(&desc);
    impl_->width = desc.ModeDesc.Width;
    impl_->height = desc.ModeDesc.Height;
    impl_->quarter_turns = quarter_turns(desc.Rotation);
    if (impl_->bounds.right <= impl_->bounds.left || impl_->bounds.bottom <= impl_->bounds.top) {
        // GetDesc above didn't say where the monitor is; assume it's the one
        // at the desktop's origin, which is where a single monitor sits.
        impl_->bounds = DesktopBounds{.left = 0,
                                      .top = 0,
                                      .right = static_cast<std::int32_t>(impl_->width),
                                      .bottom = static_cast<std::int32_t>(impl_->height)};
    }
    return {};
}

std::expected<void, CaptureError> DesktopDuplicator::reacquire() {
    if (impl_->device == nullptr) {
        return std::unexpected(make_simple_error(CaptureError::Code::duplication_failed, "reacquire() before open()"));
    }
    const std::uint32_t previous_width = impl_->width;
    const std::uint32_t previous_height = impl_->height;
    const std::uint32_t previous_turns = impl_->quarter_turns;
    if (auto acquired = acquire_duplication(); !acquired.has_value()) {
        return acquired;
    }
    // The copy texture and the encoder downstream are sized to the old
    // resolution, and the encoder turns frames the old way. If the mode changed while duplication was lost, keeping
    // them would feed the encoder a mismatched frame; report it as a lost
    // duplication so the caller restarts instead.
    if (impl_->width != previous_width || impl_->height != previous_height ||
        impl_->quarter_turns != previous_turns) {
        return std::unexpected(make_simple_error(CaptureError::Code::access_lost,
                                                 "display mode changed while duplication was lost"));
    }
    return {};
}

std::expected<Frame, CaptureError> DesktopDuplicator::capture_frame(std::uint32_t timeout_ms) {
    if (impl_->duplication == nullptr && impl_->device != nullptr) {
        // reacquire() failed: still lost, and still worth another try.
        return std::unexpected(make_simple_error(CaptureError::Code::access_lost, "duplication not reacquired yet"));
    }
    if (impl_->duplication == nullptr) {
        return std::unexpected(
            make_simple_error(CaptureError::Code::duplication_failed, "capture_frame() called before open()"));
    }

    DXGI_OUTDUPL_FRAME_INFO frame_info{};
    IDXGIResource*          resource = nullptr;
    HRESULT hresult = impl_->duplication->AcquireNextFrame(timeout_ms, &frame_info, &resource);

    if (hresult == DXGI_ERROR_WAIT_TIMEOUT) {
        return std::unexpected(make_simple_error(CaptureError::Code::timeout, "no new frame within timeout"));
    }
    if (hresult == DXGI_ERROR_ACCESS_LOST) {
        return std::unexpected(make_error(CaptureError::Code::access_lost, hresult, "AcquireNextFrame"));
    }
    if (FAILED(hresult)) {
        return std::unexpected(make_error(CaptureError::Code::frame_failed, hresult, "AcquireNextFrame"));
    }

    ID3D11Texture2D* frame_texture = nullptr;
    hresult = query_interface(resource, __uuidof(ID3D11Texture2D), &frame_texture);
    release(resource);
    if (FAILED(hresult)) {
        impl_->duplication->ReleaseFrame();
        return std::unexpected(make_error(CaptureError::Code::frame_failed, hresult, "ID3D11Texture2D"));
    }

    // Copying between sizes does nothing, without an error: the picture would
    // just stay black.
    D3D11_TEXTURE2D_DESC frame_desc{};
    D3D11_TEXTURE2D_DESC copy_desc{};
    frame_texture->GetDesc(&frame_desc);
    impl_->copy->GetDesc(&copy_desc);
    if (frame_desc.Width != copy_desc.Width || frame_desc.Height != copy_desc.Height) {
        release(frame_texture);
        impl_->duplication->ReleaseFrame();
        return std::unexpected(make_simple_error(
            CaptureError::Code::frame_failed, std::format("got a {}x{} frame, expected {}x{}", frame_desc.Width,
                                                          frame_desc.Height, copy_desc.Width, copy_desc.Height)));
    }

    impl_->context->CopyResource(impl_->copy, frame_texture);
    release(frame_texture);
    impl_->duplication->ReleaseFrame();

    return Frame{
        .width = impl_->width,
        .height = impl_->height,
        .quarter_turns = impl_->quarter_turns,
        .texture = impl_->copy,
    };
}

DesktopBounds DesktopDuplicator::bounds() const noexcept {
    return impl_->bounds;
}

ID3D11Device* DesktopDuplicator::device() const noexcept {
    return impl_->device;
}

}  // namespace hawk::capture
