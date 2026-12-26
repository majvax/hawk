#include "notification_channel.h"

#include <gio/gio.h>

// https://specifications.freedesktop.org/notification-spec/latest/
static const char kName[] = "org.freedesktop.Notifications";
static const char kPath[] = "/org/freedesktop/Notifications";

struct Notifications {
  GtkWindow* window;
  FlMethodChannel* channel;
  GDBusConnection* bus;
  // The desktop's number for the last notification of each tag.
  GHashTable* numbers;
  // What the app opens when it's pressed, by that number.
  GHashTable* opens;
};

struct Shown {
  Notifications* all;
  FlMethodCall* call;
};

static const gchar* text(FlValue* map, const gchar* key) {
  FlValue* value = fl_value_lookup_string(map, key);
  return value != nullptr && fl_value_get_type(value) == FL_VALUE_TYPE_STRING
             ? fl_value_get_string(value)
             : "";
}

static void on_shown(GObject* bus, GAsyncResult* result, gpointer data) {
  g_autofree Shown* shown = static_cast<Shown*>(data);
  g_autoptr(FlMethodCall) call = shown->call;
  g_autoptr(GError) error = nullptr;
  g_autoptr(GVariant) answer =
      g_dbus_connection_call_finish(G_DBUS_CONNECTION(bus), result, &error);
  g_autoptr(FlMethodResponse) response = nullptr;
  if (answer != nullptr) {
    guint32 number = 0;
    g_variant_get(answer, "(u)", &number);
    FlValue* about = fl_method_call_get_args(call);
    g_hash_table_insert(shown->all->numbers, g_strdup(text(about, "tag")),
                        GUINT_TO_POINTER(number));
    g_hash_table_insert(shown->all->opens, GUINT_TO_POINTER(number),
                        g_strdup(text(about, "open")));
    response = FL_METHOD_RESPONSE(fl_method_success_response_new(nullptr));
  } else {
    response = FL_METHOD_RESPONSE(fl_method_error_response_new(
        "notifications", error->message, nullptr));
  }
  fl_method_call_respond(call, response, nullptr);
}

static void show(Notifications* all, FlMethodCall* call) {
  FlValue* about = fl_method_call_get_args(call);
  // It may have markup, which this isn't.
  g_autofree gchar* body = g_markup_escape_text(text(about, "body"), -1);
  GVariantBuilder actions, hints;
  g_variant_builder_init(&actions, G_VARIANT_TYPE("as"));
  // Pressing the notification itself.
  g_variant_builder_add(&actions, "s", "default");
  g_variant_builder_add(&actions, "s", "Open");
  g_variant_builder_init(&hints, G_VARIANT_TYPE("a{sv}"));
  g_variant_builder_add(&hints, "{sv}", "desktop-entry",
                        g_variant_new_string(APPLICATION_ID));
  const guint32 before = GPOINTER_TO_UINT(
      g_hash_table_lookup(all->numbers, text(about, "tag")));
  Shown* shown = g_new(Shown, 1);
  *shown = {all, FL_METHOD_CALL(g_object_ref(call))};
  g_dbus_connection_call(
      all->bus, kName, kPath, kName, "Notify",
      g_variant_new("(susssasa{sv}i)", "Hawk", before, APPLICATION_ID,
                    text(about, "title"), body, &actions, &hints, -1),
      G_VARIANT_TYPE("(u)"), G_DBUS_CALL_FLAGS_NONE, -1, nullptr, on_shown,
      shown);
}

static void on_signal(GDBusConnection*, const gchar*, const gchar*,
                      const gchar*, const gchar* signal, GVariant* values,
                      gpointer data) {
  auto* all = static_cast<Notifications*>(data);
  const bool token = g_strcmp0(signal, "ActivationToken") == 0;
  const bool pressed = g_strcmp0(signal, "ActionInvoked") == 0;
  if ((!token && !pressed) ||
      !g_variant_is_of_type(values, G_VARIANT_TYPE("(us)"))) {
    return;
  }
  guint32 number = 0;
  const gchar* what = nullptr;
  g_variant_get(values, "(u&s)", &number, &what);
  // Every app hears of every notification.
  const auto* open = static_cast<const gchar*>(
      g_hash_table_lookup(all->opens, GUINT_TO_POINTER(number)));
  if (open == nullptr) {
    return;
  }
  if (token) {
    // Comes first, and lets the window come to the front under Wayland.
    gtk_window_set_startup_id(all->window, what);
    return;
  }
  gtk_window_present(all->window);
  g_autoptr(FlValue) argument = fl_value_new_string(open);
  fl_method_channel_invoke_method(all->channel, "pressed", argument, nullptr,
                                  nullptr, nullptr);
}

static void on_call(FlMethodChannel*, FlMethodCall* call, gpointer data) {
  auto* all = static_cast<Notifications*>(data);
  const gchar* name = fl_method_call_get_name(call);
  if (all->bus != nullptr && g_strcmp0(name, "show") == 0 &&
      fl_value_get_type(fl_method_call_get_args(call)) == FL_VALUE_TYPE_MAP) {
    show(all, call);
    return;
  }
  g_autoptr(FlMethodResponse) response = nullptr;
  if (g_strcmp0(name, "allow") == 0) {
    g_autoptr(FlValue) has = fl_value_new_bool(all->bus != nullptr);
    response = FL_METHOD_RESPONSE(fl_method_success_response_new(has));
  } else {
    response = FL_METHOD_RESPONSE(fl_method_not_implemented_response_new());
  }
  fl_method_call_respond(call, response, nullptr);
}

void notification_channel_register(FlView* view, GtkWindow* window) {
  // For as long as the app runs, as its window does.
  auto* all = g_new0(Notifications, 1);
  all->window = window;
  all->numbers = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, nullptr);
  all->opens = g_hash_table_new_full(nullptr, nullptr, nullptr, g_free);
  all->bus = g_bus_get_sync(G_BUS_TYPE_SESSION, nullptr, nullptr);
  if (all->bus != nullptr) {
    g_dbus_connection_signal_subscribe(
        all->bus, kName, kName, nullptr, kPath, nullptr,
        G_DBUS_SIGNAL_FLAGS_NONE, on_signal, all, nullptr);
  }
  g_autoptr(FlStandardMethodCodec) codec = fl_standard_method_codec_new();
  all->channel = fl_method_channel_new(
      fl_engine_get_binary_messenger(fl_view_get_engine(view)),
      "hawk/notifications", FL_METHOD_CODEC(codec));
  fl_method_channel_set_method_call_handler(all->channel, on_call, all,
                                            nullptr);
}
