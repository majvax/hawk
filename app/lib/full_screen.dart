import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

/// Whether the app fills the screen. The desktop can undo it too, which Linux
/// tells.
final fullScreen = ValueNotifier(false);

const _window = MethodChannel('hawk/window');

/// Without the system's bars on a phone, or the window's frame on a computer.
Future<void> setFullScreen({required bool on}) async {
  if (on == fullScreen.value) return;
  if (defaultTargetPlatform == TargetPlatform.android) {
    await SystemChrome.setEnabledSystemUIMode(on ? SystemUiMode.immersiveSticky : SystemUiMode.edgeToEdge);
  } else {
    _window.setMethodCallHandler((call) async {
      if (call.arguments case final bool now when call.method == 'fullScreen') fullScreen.value = now;
    });
    await _window.invokeMethod<void>('fullScreen', on);
  }
  fullScreen.value = on;
}
