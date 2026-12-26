#include "notifications.h"

#include <shellapi.h>

#include "resource.h"

namespace {

constexpr UINT kIcon = 1;

NOTIFYICONDATAW About(HWND window) {
  NOTIFYICONDATAW about{};
  about.cbSize = sizeof(about);
  about.hWnd = window;
  about.uID = kIcon;
  return about;
}

// As much as fits.
template <size_t size>
void Copy(const std::string& from, wchar_t (&to)[size]) {
  std::wstring wide(from.size(), L'\0');
  const int length = ::MultiByteToWideChar(
      CP_UTF8, 0, from.data(), static_cast<int>(from.size()), wide.data(),
      static_cast<int>(wide.size()));
  wide.resize(length > 0 ? length : 0);
  ::wcsncpy_s(to, wide.c_str(), _TRUNCATE);
}

}  // namespace

bool Notifications::Show(const std::string& title, const std::string& body,
                         const std::string& open) {
  NOTIFYICONDATAW about = About(window_);
  about.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_INFO;
  about.uCallbackMessage = kMessage;
  about.hIcon = ::LoadIconW(::GetModuleHandleW(nullptr),
                            MAKEINTRESOURCEW(IDI_APP_ICON));
  about.dwInfoFlags = NIIF_WARNING;
  Copy("Hawk", about.szTip);
  Copy(title, about.szInfoTitle);
  Copy(body, about.szInfo);
  if (!::Shell_NotifyIconW(shown_ ? NIM_MODIFY : NIM_ADD, &about)) {
    return false;
  }
  shown_ = true;
  open_ = open;
  return true;
}

std::optional<std::string> Notifications::OnMessage(LPARAM lparam) {
  switch (LOWORD(lparam)) {
    case NIN_BALLOONUSERCLICK:
      Remove();
      return open_;
    case NIN_BALLOONTIMEOUT:
      Remove();
      break;
  }
  return std::nullopt;
}

void Notifications::Remove() {
  if (shown_) {
    NOTIFYICONDATAW about = About(window_);
    ::Shell_NotifyIconW(NIM_DELETE, &about);
    shown_ = false;
  }
}
