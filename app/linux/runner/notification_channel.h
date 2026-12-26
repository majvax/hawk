#ifndef RUNNER_NOTIFICATION_CHANNEL_H_
#define RUNNER_NOTIFICATION_CHANNEL_H_

#include <flutter_linux/flutter_linux.h>
#include <gtk/gtk.h>

// The desktop's notifications, for app/lib/notifications.dart.
void notification_channel_register(FlView* view, GtkWindow* window);

#endif  // RUNNER_NOTIFICATION_CHANNEL_H_
