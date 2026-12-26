#include "flutter_window.h"

#include <flutter/standard_method_codec.h>

#include <optional>
#include <string>
#include <utility>
#include <variant>
#include <vector>

#include "flutter/generated_plugin_registrant.h"
#include "picture_clipboard.h"

FlutterWindow::FlutterWindow(const flutter::DartProject& project)
    : project_(project) {}

FlutterWindow::~FlutterWindow() {}

bool FlutterWindow::OnCreate() {
  if (!Win32Window::OnCreate()) {
    return false;
  }

  RECT frame = GetClientArea();

  // The size here must match the window dimensions to avoid unnecessary surface
  // creation / destruction in the startup path.
  flutter_controller_ = std::make_unique<flutter::FlutterViewController>(
      frame.right - frame.left, frame.bottom - frame.top, project_);
  // Ensure that basic setup of the controller was successful.
  if (!flutter_controller_->engine() || !flutter_controller_->view()) {
    return false;
  }
  RegisterPlugins(flutter_controller_->engine());
  video_texture_ = std::make_unique<VideoTexture>(flutter_controller_->engine());
  channel_ = std::make_unique<flutter::MethodChannel<flutter::EncodableValue>>(
      flutter_controller_->engine()->messenger(), "hawk/window",
      &flutter::StandardMethodCodec::GetInstance());
  channel_->SetMethodCallHandler([this](const auto& call, auto result) {
    const auto* on = std::get_if<bool>(call.arguments());
    if (call.method_name() == "fullScreen" && on) {
      SetFullScreen(*on);
      result->Success();
    } else {
      result->NotImplemented();
    }
  });
  clipboard_ = std::make_unique<flutter::MethodChannel<flutter::EncodableValue>>(
      flutter_controller_->engine()->messenger(), "hawk/clipboard",
      &flutter::StandardMethodCodec::GetInstance());
  clipboard_->SetMethodCallHandler([this](const auto& call, auto result) {
    using Bytes = std::vector<uint8_t>;
    if (call.method_name() == "read") {
      std::optional<Bytes> picture = ReadPicture(GetHandle());
      if (!picture) {
        result->Error("clipboard", "another app is using it");
      } else if (picture->empty()) {
        result->Success();
      } else {
        result->Success(flutter::EncodableValue(std::move(*picture)));
      }
      return;
    }
    // The PNG, then the DIB.
    const auto* both = std::get_if<flutter::EncodableList>(call.arguments());
    if (call.method_name() != "write" || !both || both->size() != 2) {
      result->NotImplemented();
      return;
    }
    const auto* png = std::get_if<Bytes>(&(*both)[0]);
    const auto* dib = std::get_if<Bytes>(&(*both)[1]);
    if (png && dib && WritePicture(GetHandle(), *png, *dib)) {
      result->Success();
    } else {
      result->Error("clipboard", "Windows didn't take it");
    }
  });
  notifications_ = std::make_unique<Notifications>(GetHandle());
  notifier_ = std::make_unique<flutter::MethodChannel<flutter::EncodableValue>>(
      flutter_controller_->engine()->messenger(), "hawk/notifications",
      &flutter::StandardMethodCodec::GetInstance());
  notifier_->SetMethodCallHandler([this](const auto& call, auto result) {
    if (call.method_name() == "allow") {
      result->Success(flutter::EncodableValue(true));
      return;
    }
    const auto* about = std::get_if<flutter::EncodableMap>(call.arguments());
    if (call.method_name() != "show" || !about) {
      result->NotImplemented();
      return;
    }
    const auto text = [about](const char* key) {
      const auto found = about->find(flutter::EncodableValue(key));
      const auto* value = found == about->end()
                              ? nullptr
                              : std::get_if<std::string>(&found->second);
      return value ? *value : std::string();
    };
    if (notifications_->Show(text("title"), text("body"), text("open"))) {
      result->Success();
    } else {
      result->Error("notifications", "Windows didn't take it");
    }
  });
  SetChildContent(flutter_controller_->view()->GetNativeWindow());

  flutter_controller_->engine()->SetNextFrameCallback([&]() {
    this->Show();
  });

  // Flutter can complete the first frame before the "show window" callback is
  // registered. The following call ensures a frame is pending to ensure the
  // window is shown. It is a no-op if the first frame hasn't completed yet.
  flutter_controller_->ForceRedraw();

  return true;
}

void FlutterWindow::OnDestroy() {
  // Before the engine it belongs to.
  video_texture_ = nullptr;
  channel_ = nullptr;
  clipboard_ = nullptr;
  notifier_ = nullptr;
  notifications_ = nullptr;
  if (flutter_controller_) {
    flutter_controller_ = nullptr;
  }

  Win32Window::OnDestroy();
}

void FlutterWindow::SetFullScreen(bool on) {
  HWND window = GetHandle();
  if (!window || on == full_screen_) {
    return;
  }
  if (on) {
    MONITORINFO monitor{sizeof(MONITORINFO)};
    if (!GetWindowPlacement(window, &placement_) ||
        !GetMonitorInfo(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST),
                        &monitor)) {
      return;
    }
    style_ = GetWindowLongPtr(window, GWL_STYLE);
    SetWindowLongPtr(window, GWL_STYLE,
                     style_ & ~static_cast<LONG_PTR>(WS_OVERLAPPEDWINDOW));
    const RECT& area = monitor.rcMonitor;
    SetWindowPos(window, HWND_TOP, area.left, area.top, area.right - area.left,
                 area.bottom - area.top, SWP_NOOWNERZORDER | SWP_FRAMECHANGED);
  } else {
    // It may have been maximized, which the placement has, not the style.
    SetWindowLongPtr(window, GWL_STYLE, style_);
    SetWindowPlacement(window, &placement_);
    SetWindowPos(window, nullptr, 0, 0, 0, 0,
                 SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER |
                     SWP_FRAMECHANGED);
  }
  full_screen_ = on;
}

LRESULT
FlutterWindow::MessageHandler(HWND hwnd, UINT const message,
                              WPARAM const wparam,
                              LPARAM const lparam) noexcept {
  // Give Flutter, including plugins, an opportunity to handle window messages.
  if (flutter_controller_) {
    std::optional<LRESULT> result =
        flutter_controller_->HandleTopLevelWindowProc(hwnd, message, wparam,
                                                      lparam);
    if (result) {
      return *result;
    }
  }

  switch (message) {
    case Notifications::kMessage:
      if (const auto open = notifications_
                                ? notifications_->OnMessage(lparam)
                                : std::nullopt) {
        if (::IsIconic(hwnd)) {
          ::ShowWindow(hwnd, SW_RESTORE);
        }
        ::SetForegroundWindow(hwnd);
        notifier_->InvokeMethod(
            "pressed", std::make_unique<flutter::EncodableValue>(*open));
      }
      return 0;
    case WM_FONTCHANGE:
      flutter_controller_->engine()->ReloadSystemFonts();
      break;
  }

  return Win32Window::MessageHandler(hwnd, message, wparam, lparam);
}
