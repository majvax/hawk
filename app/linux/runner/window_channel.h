#ifndef RUNNER_WINDOW_CHANNEL_H_
#define RUNNER_WINDOW_CHANNEL_H_

#include <flutter_linux/flutter_linux.h>

// Lets Dart fill the screen with the window (app/lib/full_screen.dart), and
// tells it when the desktop did, or undid it. Lasts as long as the view.
void window_channel_register(FlView* view, GtkWindow* window);

#endif  // RUNNER_WINDOW_CHANNEL_H_
