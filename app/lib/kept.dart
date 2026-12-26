import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

import 'shells.dart';
import 'src/rust/api.dart' as rust;

/// What the app keeps between runs. Tests put their own here.
Kept kept = Kept(const SystemVault());

/// Keeps one text where only this user's programs, or on a phone only this
/// app, can read it.
abstract interface class Vault {
  /// Null if there's none. It fails if there may be one but it can't be read
  /// now, as with a locked keyring.
  Future<String?> load();

  Future<void> store(String text);
}

/// The Keystore on Android; elsewhere the system's own (rust/src/vault.rs).
class SystemVault implements Vault {
  const SystemVault();

  static const _android = MethodChannel('hawk/vault');
  static bool get _isAndroid => defaultTargetPlatform == TargetPlatform.android;

  @override
  Future<String?> load() => _isAndroid ? _android.invokeMethod<String>('load') : rust.loadKept();

  @override
  Future<void> store(String text) => _isAndroid ? _android.invokeMethod('store', text) : rust.keep(value: text);
}

/// The session, so that nobody signs in each time; what to fill in when they
/// do; the keys of other people's PCs; the last shell picked on each; whether
/// their sound is on; and how fingers drive them.
///
/// Changes show at once, and are stored after. The futures say how that went.
class Kept {
  Kept(this._vault);

  final Vault _vault;
  Map<String, Object?> _all = {};
  bool _loaded = false;
  Future<void> _last = Future.value();

  Future<void> load() async {
    final text = await _vault.load();
    Map<String, Object?> before;
    try {
      before = text == null ? {} : jsonDecode(text) as Map<String, Object?>;
    } catch (_) {
      before = {};
    }
    final owners = {for (final relay in _map(_all, 'owners').keys) relay: _map(_map(_all, 'owners'), relay)};
    for (final relay in _map(before, 'owners').keys) {
      // The key from before is the one to go by.
      owners[relay] = {...?owners[relay], ..._map(_map(before, 'owners'), relay)};
    }
    _all = {...before, ..._all, 'owners': owners};
    _loaded = true;
  }

  static Map<String, Object?> _map(Map<String, Object?> from, String name) => switch (from[name]) {
    final Map<String, Object?> map => map,
    _ => {},
  };

  String _text(String name) => switch (_all[name]) {
    final String text => text,
    _ => '',
  };

  /// One at a time, in order.
  Future<void> _store() => _last = _last.catchError((_) {}).then((_) async {
    // What couldn't be read is still there, and mustn't be lost.
    if (!_loaded) await load();
    await _vault.store(jsonEncode(_all));
  });

  /// For [rust.Client.resume].
  String? get session => _all['session'] as String?;
  String get relay => _text('relay');
  String get pin => _text('pin');
  String get email => _text('email');

  /// Before the client runs.
  Future<void> signedIn(rust.Client client, {required String pin, required String email}) {
    _all = {..._all, 'session': client.session(), 'relay': client.relay(), 'pin': pin, 'email': email};
    return _store();
  }

  /// [byThem], little is left for whoever uses the app next.
  Future<void> signedOut({bool byThem = false}) {
    _all = {..._all, 'session': null, if (byThem) 'email': null, if (byThem) 'shells': null};
    return _store();
  }

  /// The keys first seen on this relay, by their owner's email. They stay
  /// when signing out: a key that changes meanwhile is worth noticing.
  Map<String, String> owners(String relay) => _map(_map(_all, 'owners'), relay).cast();

  Future<void> ownerSeen(String relay, String email, String key) {
    final owners = _map(_all, 'owners');
    _all['owners'] = {
      ...owners,
      relay: {..._map(owners, relay), email: key},
    };
    return _store();
  }

  /// Whether they confirmed themselves that this key is theirs.
  bool isVerified(String relay, String email, String key) => _map(_map(_all, 'verified'), relay)[email] == key;

  /// They did: it takes the place of the one first seen.
  Future<void> verified(String relay, String email, String key) {
    final verified = _map(_all, 'verified');
    _all['verified'] = {
      ...verified,
      relay: {..._map(verified, relay), email: key},
    };
    return ownerSeen(relay, email, key);
  }

  /// Whether the PCs' sound is off here.
  bool get muted => _all['muted'] == true;
  set muted(bool muted) {
    _all['muted'] = muted;
    // It's only a convenience.
    _store().ignore();
  }

  /// Whether fingers drive a PC as a touchpad, or click where they touch. Null
  /// until it's chosen.
  bool? get trackpad => _all['trackpad'] as bool?;
  set trackpad(bool? trackpad) {
    _all['trackpad'] = trackpad;
    // It's only a convenience.
    _store().ignore();
  }

  ShellChoice? shell(String machine) => switch (_map(_all, 'shells')[machine]) {
    {'shell': final String shell, 'account': final String account, 'bits': final int? bits} => (
      shell: shell,
      account: account,
      bits: bits,
    ),
    _ => null,
  };

  void pickShell(String machine, ShellChoice choice) {
    final pick = {'shell': choice.shell, 'account': choice.account, 'bits': choice.bits};
    _all['shells'] = {..._map(_all, 'shells'), machine: pick};
    // It's only a convenience.
    _store().ignore();
  }
}
