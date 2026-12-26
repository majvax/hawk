#include "clipboard_channel.h"

#include <gtk/gtk.h>

static GtkClipboard* clipboard() {
  return gtk_clipboard_get(GDK_SELECTION_CLIPBOARD);
}

static GdkAtom png() { return gdk_atom_intern_static_string("image/png"); }

static void succeed(FlMethodCall* call, FlValue* value) {
  g_autoptr(FlMethodResponse) response =
      FL_METHOD_RESPONSE(fl_method_success_response_new(value));
  fl_method_call_respond(call, response, nullptr);
}

static void on_pixbuf(GtkClipboard*, GdkPixbuf* pixbuf, gpointer data) {
  g_autoptr(FlMethodCall) call = FL_METHOD_CALL(data);
  g_autofree gchar* bytes = nullptr;
  gsize size = 0;
  if (pixbuf != nullptr && gdk_pixbuf_save_to_buffer(pixbuf, &bytes, &size,
                                                     "png", nullptr, nullptr)) {
    g_autoptr(FlValue) picture = fl_value_new_uint8_list(
        reinterpret_cast<const uint8_t*>(bytes), size);
    succeed(call, picture);
  } else {
    succeed(call, nullptr);
  }
}

static void on_png(GtkClipboard* from, GtkSelectionData* selection,
                   gpointer data) {
  gint size = 0;
  const guchar* bytes =
      gtk_selection_data_get_data_with_length(selection, &size);
  if (bytes == nullptr || size <= 0) {
    // Another format, if any.
    gtk_clipboard_request_image(from, on_pixbuf, data);
    return;
  }
  g_autoptr(FlMethodCall) call = FL_METHOD_CALL(data);
  g_autoptr(FlValue) picture = fl_value_new_uint8_list(bytes, size);
  succeed(call, picture);
}

static void give(GtkClipboard*, GtkSelectionData* selection, guint,
                 gpointer bytes) {
  gsize size = 0;
  gconstpointer data =
      g_bytes_get_data(static_cast<GBytes*>(bytes), &size);
  gtk_selection_data_set(selection, png(), 8,
                         static_cast<const guchar*>(data),
                         static_cast<gint>(size));
}

static void let_go(GtkClipboard*, gpointer bytes) {
  g_bytes_unref(static_cast<GBytes*>(bytes));
}

static void on_call(FlMethodChannel*, FlMethodCall* call, gpointer) {
  const gchar* name = fl_method_call_get_name(call);
  FlValue* picture = fl_method_call_get_args(call);
  if (g_strcmp0(name, "read") == 0) {
    gtk_clipboard_request_contents(clipboard(), png(), on_png,
                                   g_object_ref(call));
  } else if (g_strcmp0(name, "write") == 0 &&
             fl_value_get_type(picture) == FL_VALUE_TYPE_UINT8_LIST) {
    static gchar target[] = "image/png";
    const GtkTargetEntry targets[] = {{target, 0, 0}};
    GBytes* bytes = g_bytes_new(fl_value_get_uint8_list(picture),
                                fl_value_get_length(picture));
    if (gtk_clipboard_set_with_data(clipboard(), targets, 1, give, let_go,
                                    bytes)) {
      succeed(call, nullptr);
    } else {
      g_bytes_unref(bytes);
      g_autoptr(FlMethodResponse) response =
          FL_METHOD_RESPONSE(fl_method_error_response_new(
              "clipboard", "the desktop didn't take it", nullptr));
      fl_method_call_respond(call, response, nullptr);
    }
  } else {
    g_autoptr(FlMethodResponse) response =
        FL_METHOD_RESPONSE(fl_method_not_implemented_response_new());
    fl_method_call_respond(call, response, nullptr);
  }
}

void clipboard_channel_register(FlView* view) {
  g_autoptr(FlStandardMethodCodec) codec = fl_standard_method_codec_new();
  FlMethodChannel* channel = fl_method_channel_new(
      fl_engine_get_binary_messenger(fl_view_get_engine(view)),
      "hawk/clipboard", FL_METHOD_CODEC(codec));
  fl_method_channel_set_method_call_handler(channel, on_call, nullptr, nullptr);
  g_object_set_data_full(G_OBJECT(view), "hawk-clipboard", channel,
                         g_object_unref);
}
