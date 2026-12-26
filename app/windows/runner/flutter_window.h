#ifndef RUNNER_FLUTTER_WINDOW_H_
#define RUNNER_FLUTTER_WINDOW_H_

#include <flutter/dart_project.h>
#include <flutter/encodable_value.h>
#include <flutter/flutter_view_controller.h>
#include <flutter/method_channel.h>

#include <memory>

#include "notifications.h"
#include "video_texture.h"
#include "win32_window.h"

// A window that does nothing but host a Flutter view.
class FlutterWindow : public Win32Window {
 public:
  // Creates a new FlutterWindow hosting a Flutter view running |project|.
  explicit FlutterWindow(const flutter::DartProject& project);
  virtual ~FlutterWindow();

 protected:
  // Win32Window:
  bool OnCreate() override;
  void OnDestroy() override;
  LRESULT MessageHandler(HWND window, UINT const message, WPARAM const wparam,
                         LPARAM const lparam) noexcept override;

 private:
  // Fills the monitor the window is on, over the taskbar, or puts the window
  // back as it was.
  void SetFullScreen(bool on);

  // The project to run.
  flutter::DartProject project_;

  // The Flutter instance hosted by this window.
  std::unique_ptr<flutter::FlutterViewController> flutter_controller_;

  // Where the decoder's pictures are drawn.
  std::unique_ptr<VideoTexture> video_texture_;

  // For app/lib/full_screen.dart.
  std::unique_ptr<flutter::MethodChannel<flutter::EncodableValue>> channel_;

  // For app/lib/picture_clipboard.dart.
  std::unique_ptr<flutter::MethodChannel<flutter::EncodableValue>> clipboard_;

  // For app/lib/notifications.dart.
  std::unique_ptr<flutter::MethodChannel<flutter::EncodableValue>> notifier_;
  std::unique_ptr<Notifications> notifications_;

  // How the window was before it filled the screen.
  bool full_screen_ = false;
  LONG_PTR style_ = 0;
  WINDOWPLACEMENT placement_{sizeof(WINDOWPLACEMENT)};
};

#endif  // RUNNER_FLUTTER_WINDOW_H_
