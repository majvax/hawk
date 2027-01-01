import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

import 'alerts.dart';
import 'app_updates.dart' show UpdateChoice, UpdatePolicy;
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

/// The Keystore on Android; elsewhere the system's own (client/src/vault.rs).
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
/// do; the keys of other people's machines; the codes made to add one's own; the
/// last shell picked on each; what to warn about; whether their sound is on; and
/// how fingers drive them.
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
    final lists = {for (final relay in _map(_all, 'lists').keys) relay: _map(_map(_all, 'lists'), relay)};
    for (final relay in _map(before, 'lists').keys) {
      for (final MapEntry(key: fleet, :value) in _map(_map(before, 'lists'), relay).entries) {
        final now = lists.putIfAbsent(relay, () => {})[fleet];
        if (value is int && (now is! int || now < value)) lists[relay]![fleet] = value;
      }
    }
    final codes = {..._map(before, 'codes'), ..._map(_all, 'codes')};
    _all = {...before, ..._all, 'owners': owners, 'lists': lists, 'codes': codes};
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
    _all = {
      ..._all,
      'session': null,
      if (byThem) 'email': null,
      if (byThem) ...{'shells': null, 'alerts': null, 'notify': null},
    };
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

  /// The newest change seen in each fleet's list, by its id. They stay, too:
  /// a relay that shows an older one is hiding something.
  Map<String, int> lists(String relay) => {
    for (final MapEntry(key: fleet, :value) in _map(_map(_all, 'lists'), relay).entries)
      if (value is int) fleet: value,
  };

  Future<void> listSeen(String relay, String fleet, int number) async {
    final lists = this.lists(relay);
    if ((lists[fleet] ?? 0) >= number) return;
    _all['lists'] = {
      ..._map(_all, 'lists'),
      relay: {...lists, fleet: number},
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

  /// Longer than an enrollment code lives, so a slow install still gets checked.
  static const _codesFor = Duration(days: 7);

  /// The enrollment codes made here, by what the relay knows them by, until the
  /// machine that used one is in the fleet.
  Map<String, Object?> get _codes => {
    for (final MapEntry(key: hash, :value) in _map(_all, 'codes').entries)
      if (value case {'made': final int made} when _now - made < _codesFor.inMilliseconds) hash: value,
  };

  int get _now => DateTime.now().millisecondsSinceEpoch;

  /// The fleet it's for is a top one, and the one inside, or that itself.
  Future<void> codeMade(String hash, String code, {required String fleet, required String into}) {
    _all['codes'] = {
      ..._codes,
      hash: {'code': code, 'fleet': fleet, 'into': into, 'made': _now},
    };
    return _store();
  }

  /// One from before there was a choice of fleet is of no use.
  ({String code, String fleet, String into})? code(String hash) => switch (_map(_codes, hash)) {
    {'code': final String code, 'fleet': final String fleet, 'into': final String into} => (
      code: code,
      fleet: fleet,
      into: into,
    ),
    _ => null,
  };

  Future<void> codeDone(String hash) {
    _all['codes'] = _codes..remove(hash);
    return _store();
  }

  /// How all the machines are shown: the name of one of its ways.
  String? get machinesAs => _all['machinesAs'] as String?;
  set machinesAs(String? name) {
    _all['machinesAs'] = name;
    // It's only a convenience.
    _store().ignore();
  }

  /// And what their list is grouped by.
  String? get machinesBy => _all['machinesBy'] as String?;
  set machinesBy(String? name) {
    _all['machinesBy'] = name;
    // It's only a convenience.
    _store().ignore();
  }

  /// Whether the machines' sound is off here.
  bool get muted => _all['muted'] == true;
  set muted(bool muted) {
    _all['muted'] = muted;
    // It's only a convenience.
    _store().ignore();
  }

  /// The accent of the app; null for the usual one.
  Color? get accent => switch (_all['accent']) {
    final int color => Color(0xFF000000 | color),
    _ => null,
  };
  set accent(Color? accent) {
    _all['accent'] = accent == null ? null : accent.toARGB32() & 0xFFFFFF;
    // It's only a convenience.
    _store().ignore();
  }

  /// Whether fingers drive a machine as a touchpad, or click where they touch. Null
  /// until it's chosen.
  bool? get trackpad => _all['trackpad'] as bool?;
  set trackpad(bool? trackpad) {
    _all['trackpad'] = trackpad;
    // It's only a convenience.
    _store().ignore();
  }

  /// How much of the width what's beside a machine's screen has.
  double get beside => (_all['beside'] as num?)?.toDouble() ?? 0.42;
  set beside(double share) {
    _all['beside'] = share;
    // It's only a convenience.
    _store().ignore();
  }

  /// How this app is kept up to date.
  UpdateChoice get updates {
    final updates = _map(_all, 'updates');
    String text(String name) => switch (updates[name]) {
      final String text => text,
      _ => '',
    };
    return (
      policy: UpdatePolicy.values.asNameMap()[text('policy')] ?? UpdatePolicy.notify,
      channel: text('channel'),
      url: text('url'),
      key: text('key'),
    );
  }

  set updates(UpdateChoice choice) {
    final (:policy, :channel, :url, :key) = choice;
    _all['updates'] = {'policy': policy.name, 'channel': channel, 'url': url, 'key': key};
    // It's only a convenience.
    _store().ignore();
  }

  /// What to warn about on this machine.
  Rules alerts(String machine) => Rules.parse(_map(_all, 'alerts')[machine]);

  void setAlerts(String machine, Rules rules) {
    _all['alerts'] = {..._map(_all, 'alerts'), machine: rules.toJson()};
    // It's only a convenience.
    _store().ignore();
  }

  /// Whether what fires is also told as the system's notification.
  bool get notifies => _all['notify'] == true;
  set notifies(bool notifies) {
    _all['notify'] = notifies;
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
