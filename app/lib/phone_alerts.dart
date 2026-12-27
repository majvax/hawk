import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

/// What this phone is like. [way] is its way to be told, while it listens;
/// [unlimited] whether Android lets it do so at any time.
typedef PhoneState = ({String name, String? way, bool unlimited});

const phoneAlerts = PhoneAlerts();

/// Alerts while the app is closed: a service of Android's (PhoneAlerts.kt and
/// AlertsService.kt) keeps a connection to the relay. Elsewhere it does nothing.
class PhoneAlerts {
  const PhoneAlerts();

  static const _channel = MethodChannel('hawk/phone-alerts');

  Future<T?> _call<T>(String method, [Object? argument]) async {
    if (defaultTargetPlatform != TargetPlatform.android) return null;
    try {
      return await _channel.invokeMethod<T>(method, argument);
    } on MissingPluginException {
      return null;
    }
  }

  /// Null if this isn't an Android phone.
  Future<PhoneState?> state() async {
    final state = await _call<Map<Object?, Object?>>('state');
    if (state == null) return null;
    return (name: state['phone']! as String, way: state['way'] as String?, unlimited: state['unlimited'] == true);
  }

  /// From now on, with the app closed and after a restart too. The [token] is
  /// good for nothing but this.
  Future<void> start({required String way, required String relay, required String pin, required String token}) =>
      _call('start', jsonEncode({'way': way, 'relay': relay, 'pin': pin.isEmpty ? null : pin, 'token': token}));

  /// It's not to be told any more, and the relay forgets it.
  Future<void> leave() => _call('leave');

  /// Asks to be let run at any time.
  Future<void> unlimit() => _call('unlimit');
}
