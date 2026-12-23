#include "video_texture.h"

#include <windows.h>

namespace {

using SurfaceFunction = bool (*)(void** handle, uint32_t* width,
                                 uint32_t* height);

// What Flutter asks, on its raster thread, for the texture to draw. Lives as
// long as the texture's registration, which can outlast VideoTexture.
struct Source {
  SurfaceFunction surface = nullptr;
  FlutterDesktopGpuSurfaceDescriptor descriptor{};

  const FlutterDesktopGpuSurfaceDescriptor* Describe() {
    void* handle = nullptr;
    uint32_t width = 0;
    uint32_t height = 0;
    if (!surface || !surface(&handle, &width, &height)) {
      return nullptr;
    }
    descriptor.struct_size = sizeof(descriptor);
    descriptor.handle = handle;
    descriptor.width = width;
    descriptor.height = height;
    descriptor.visible_width = width;
    descriptor.visible_height = height;
    descriptor.format = kFlutterDesktopPixelFormatBGRA8888;
    return &descriptor;
  }
};

}  // namespace

VideoTexture::VideoTexture(flutter::FlutterEngine* engine)
    : registrar_(std::make_unique<flutter::PluginRegistrarWindows>(
          engine->GetRegistrarForPlugin("HawkVideo"))) {
  auto source = std::make_shared<Source>();
  // The same library Dart opens. It stays loaded as long as the app runs.
  // System32 is for what it needs itself, such as Media Foundation.
  if (HMODULE bridge = LoadLibraryExW(L"hawk_bridge.dll", nullptr,
                                      LOAD_LIBRARY_SEARCH_APPLICATION_DIR |
                                          LOAD_LIBRARY_SEARCH_SYSTEM32)) {
    listen_ = reinterpret_cast<ListenFunction>(
        reinterpret_cast<void*>(GetProcAddress(bridge, "hawk_video_listen")));
    source->surface = reinterpret_cast<SurfaceFunction>(
        reinterpret_cast<void*>(GetProcAddress(bridge, "hawk_video_surface")));
  }

  texture_ = std::make_unique<flutter::TextureVariant>(
      flutter::GpuSurfaceTexture(kFlutterDesktopGpuSurfaceTypeDxgiSharedHandle,
                                 [source](size_t, size_t) { return source->Describe(); }));
  id_ = registrar_->texture_registrar()->RegisterTexture(texture_.get());

  channel_ = std::make_unique<flutter::MethodChannel<flutter::EncodableValue>>(
      registrar_->messenger(), "hawk/video",
      &flutter::StandardMethodCodec::GetInstance());
  channel_->SetMethodCallHandler([this](const auto& call, auto result) {
    if (call.method_name() == "texture") {
      if (listen_) {
        result->Success(flutter::EncodableValue(id_));
      } else {
        result->Error("bridge", "hawk_bridge.dll can't be loaded");
      }
    } else if (call.method_name() == "resize") {
      // The decoder makes a texture of the right size itself.
      result->Success();
    } else {
      result->NotImplemented();
    }
  });

  if (listen_) {
    listen_(&VideoTexture::OnPicture, this);
  }
}

VideoTexture::~VideoTexture() {
  // Once this returns, OnPicture isn't running and won't be called.
  if (listen_) {
    listen_(nullptr, nullptr);
  }
  channel_->SetMethodCallHandler(nullptr);
  // Flutter may be drawing it right now, so it goes when Flutter says so.
  auto* texture = texture_.release();
  registrar_->texture_registrar()->UnregisterTexture(
      id_, [texture]() { delete texture; });
}

void VideoTexture::OnPicture(void* context) {
  auto* self = static_cast<VideoTexture*>(context);
  self->registrar_->texture_registrar()->MarkTextureFrameAvailable(self->id_);
}
