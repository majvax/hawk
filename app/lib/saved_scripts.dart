import 'dart:convert';
import 'dart:math';

import 'package:flutter/foundation.dart';

import 'accounts.dart';
import 'main.dart';
import 'src/rust/api.dart';

/// What the form for a script is filled in with.
typedef Terms = ({String name, String language, int minutes, String account, String script});

/// One the account keeps.
class Kept {
  const Kept({required this.id, required this.version, required this.at, required this.terms});

  final String id;
  final int version;

  /// When it was saved, as whatever saved it says.
  final DateTime at;
  final Terms terms;

  /// Null for one that this account's key doesn't open.
  static Kept? open(SavedScript saved) {
    final (header, script) = (saved.header, saved.script);
    if (header == null || script == null) return null;
    final Object? parsed;
    try {
      parsed = jsonDecode(header);
    } on FormatException {
      return null;
    }
    if (parsed is! Map<String, Object?>) return null;
    final (name, language, minutes, at) = (parsed['name'], parsed['language'], parsed['minutes'], parsed['at']);
    return Kept(
      id: saved.id,
      version: saved.version,
      at: DateTime.fromMillisecondsSinceEpoch(at is int ? at : 0),
      terms: (
        name: name is String ? name : 'Script',
        language: language is String ? language : 'shell',
        minutes: minutes is int ? minutes : 10,
        account: accountOf(parsed['account']),
        script: script,
      ),
    );
  }
}

/// The scripts this account keeps on the relay, which can't read them, as in
/// dashboard/src/scripts/useSaved.ts.
class SavedScripts extends ChangeNotifier {
  SavedScripts(this._client);

  final Client _client;

  /// By name; null until they've been read.
  List<Kept>? get all => _all;
  List<Kept>? _all;

  /// The ids of those that don't open.
  List<String> get unreadable => _unreadable;
  List<String> _unreadable = const [];

  /// False once the relay turned out to be too old to keep any.
  bool get supported => _supported;
  bool _supported = true;

  /// Why they couldn't be read.
  String? get problem => _problem;
  String? _problem;

  int _asked = 0;
  bool _closed = false;

  Kept? operator [](String? id) => _all?.where((kept) => kept.id == id).firstOrNull;

  Future<void> load() async {
    final asked = ++_asked;
    String? problem;
    List<SavedScript>? saved;
    try {
      saved = await _client.savedScripts();
    } catch (error) {
      problem = describe(error);
    }
    if (_closed || asked != _asked) return;
    _problem = problem;
    if (problem == null) {
      _supported = saved != null;
      final opened = [for (final one in saved ?? const <SavedScript>[]) (one.id, Kept.open(one))];
      _all = opened.map((one) => one.$2).nonNulls.toList()
        ..sort((a, b) => a.terms.name.toLowerCase().compareTo(b.terms.name.toLowerCase()));
      _unreadable = [
        for (final (id, kept) in opened)
          if (kept == null) id,
      ];
    }
    notifyListeners();
  }

  /// In place of [replaces], or as a new one. Gives back its id.
  Future<String> save(Terms terms, {Kept? replaces}) async {
    final id = replaces?.id ?? _newId();
    final saved = await _client.saveScript(
      id: id,
      header: jsonEncode({
        'name': terms.name,
        'language': terms.language,
        'minutes': terms.minutes,
        'account': terms.account,
        'at': DateTime.now().millisecondsSinceEpoch,
      }),
      script: terms.script,
      replaces: replaces?.version,
    );
    await load();
    if (saved) return id;
    throw 'It was changed on another device meanwhile. Open it again under Saved, or save this as a new one.';
  }

  Future<void> remove(String id) async {
    await _client.ask(method: 'DELETE', path: '/api/account/scripts/$id');
    await load();
  }

  static String _newId() {
    final random = Random.secure();
    return [for (var i = 0; i < 16; i++) random.nextInt(256).toRadixString(16).padLeft(2, '0')].join();
  }

  @override
  void dispose() {
    _closed = true;
    super.dispose();
  }
}
