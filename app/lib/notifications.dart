import 'package:flutter/services.dart';

/// The system's notifications. Its other sides are
/// linux/runner/notification_channel.cc, windows/runner/notifications.cpp and
/// Notifications.kt.
const _channel = MethodChannel('hawk/notifications');

/// Asks for them where that's needed. False if they're not allowed, or the
/// system has none.
Future<bool> allowNotifications() async {
  try {
    return await _channel.invokeMethod<bool>('allow') ?? false;
  } on PlatformException {
    return false;
  } on MissingPluginException {
    return false;
  }
}

/// Takes the place of the last one with the same [tag]. [open] comes back when
/// it's pressed ([onNotificationPressed]).
Future<void> notify({required String tag, required String title, required String body, required String open}) async {
  try {
    await _channel.invokeMethod<void>('show', {'tag': tag, 'title': title, 'body': body, 'open': open});
  } on PlatformException {
    // The app shows it itself too.
  } on MissingPluginException {
    // The same.
  }
}

/// The app is in front by then. Null for nobody.
void onNotificationPressed(ValueChanged<String>? pressed) => _channel.setMethodCallHandler(
  pressed == null
      ? null
      : (call) async {
          if (call.arguments case final String open when call.method == 'pressed') pressed(open);
        },
);
