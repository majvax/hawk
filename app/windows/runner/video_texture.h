#ifndef RUNNER_VIDEO_TEXTURE_H_
#define RUNNER_VIDEO_TEXTURE_H_

#include <flutter/flutter_engine.h>
#include <flutter/method_channel.h>
#include <flutter/plugin_registrar_windows.h>
#include <flutter/standard_method_codec.h>
#include <flutter/texture_registrar.h>

#include <cstdint>
#include <memory>

// Shows Flutter the texture that the decoder in Rust draws on
// (app/rust/src/video/windows.rs), and tells Dart its id.
class VideoTexture {
 public:
  explicit VideoTexture(flutter::FlutterEngine* engine);
  ~VideoTexture();

  VideoTexture(const VideoTexture&) = delete;
  VideoTexture& operator=(const VideoTexture&) = delete;

 private:
  using ListenFunction = void (*)(void (*listener)(void*), void* context);

  // Called by Rust, on the decoder's thread.
  static void OnPicture(void* context);

  std::unique_ptr<flutter::PluginRegistrarWindows> registrar_;
  std::unique_ptr<flutter::MethodChannel<flutter::EncodableValue>> channel_;
  std::unique_ptr<flutter::TextureVariant> texture_;
  int64_t id_ = -1;
  ListenFunction listen_ = nullptr;
};

#endif  // RUNNER_VIDEO_TEXTURE_H_
