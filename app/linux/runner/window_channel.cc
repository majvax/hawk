#include "window_channel.h"

static void on_call(FlMethodChannel* channel, FlMethodCall* call,
                    gpointer window) {
  g_autoptr(FlMethodResponse) response = nullptr;
  FlValue* on = fl_method_call_get_args(call);
  if (g_strcmp0(fl_method_call_get_name(call), "fullScreen") == 0 &&
      fl_value_get_type(on) == FL_VALUE_TYPE_BOOL) {
    if (fl_value_get_bool(on)) {
      gtk_window_fullscreen(GTK_WINDOW(window));
    } else {
      gtk_window_unfullscreen(GTK_WINDOW(window));
    }
    response = FL_METHOD_RESPONSE(fl_method_success_response_new(nullptr));
  } else {
    response = FL_METHOD_RESPONSE(fl_method_not_implemented_response_new());
  }
  fl_method_call_respond(call, response, nullptr);
}

static gboolean on_state(GtkWidget* window, GdkEventWindowState* event,
                         gpointer channel) {
  if (event->changed_mask & GDK_WINDOW_STATE_FULLSCREEN) {
    g_autoptr(FlValue) on = fl_value_new_bool(
        (event->new_window_state & GDK_WINDOW_STATE_FULLSCREEN) != 0);
    fl_method_channel_invoke_method(FL_METHOD_CHANNEL(channel), "fullScreen",
                                    on, nullptr, nullptr, nullptr);
  }
  return FALSE;
}

void window_channel_register(FlView* view, GtkWindow* window) {
  g_autoptr(FlStandardMethodCodec) codec = fl_standard_method_codec_new();
  FlMethodChannel* channel = fl_method_channel_new(
      fl_engine_get_binary_messenger(fl_view_get_engine(view)), "hawk/window",
      FL_METHOD_CODEC(codec));
  fl_method_channel_set_method_call_handler(channel, on_call, window, nullptr);
  g_signal_connect_object(window, "window-state-event", G_CALLBACK(on_state),
                          channel, static_cast<GConnectFlags>(0));
  g_object_set_data_full(G_OBJECT(view), "hawk-window", channel,
                         g_object_unref);
}
