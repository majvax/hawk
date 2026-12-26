#ifndef RUNNER_NOTIFICATIONS_H_
#define RUNNER_NOTIFICATIONS_H_

#include <windows.h>

#include <optional>
#include <string>

// Windows' notifications, for app/lib/notifications.dart. They come from an
// icon by the clock, there for as long as the notification is: the other kind
// needs an app that was installed.
class Notifications {
 public:
  // What the icon tells its window with.
  static constexpr UINT kMessage = WM_APP + 1;

  explicit Notifications(HWND window) : window_(window) {}
  ~Notifications() { Remove(); }
  Notifications(const Notifications&) = delete;
  Notifications& operator=(const Notifications&) = delete;

  // Takes the place of the last one. All are UTF-8.
  bool Show(const std::string& title, const std::string& body,
            const std::string& open);

  // For kMessage: what to open, if the notification was pressed.
  std::optional<std::string> OnMessage(LPARAM lparam);

 private:
  void Remove();

  HWND window_;
  bool shown_ = false;
  std::string open_;
};

#endif  // RUNNER_NOTIFICATIONS_H_
