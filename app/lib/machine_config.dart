import 'dart:convert';

import 'relay.dart';

// A machine's config, as in dashboard/src/machineConfig.ts: change them
// together. The machine describes every setting, so a new one there needs
// nothing here. What's checked here is only for a quick answer: the machine
// checks every change itself.

enum SettingType { boolean, integer, choice, text }

class Setting {
  const Setting({
    required this.key,
    required this.type,
    required this.value,
    required this.standard,
    this.description = '',
    this.choices = const [],
    this.least = 0,
    this.most = 0,
    this.unit = '',
    this.live = false,
    this.locked = false,
    this.fleet,
    this.refused = const [],
  });

  /// "clipboard.mode": the config file's table, a dot, the key.
  final String key;
  final SettingType type;
  final String description;
  final List<String> choices;
  final int least;
  final int most;

  /// What a number counts: "bytes".
  final String unit;

  /// It takes effect at once; otherwise when the machine's agent next
  /// starts.
  final bool live;

  /// Only someone at the machine can change it.
  final bool locked;

  /// The name of the fleet that decides it: it's changed there.
  final String? fleet;

  /// The values this account can't give it from here.
  final List<Object> refused;

  /// Whether there's nothing to change it to from here.
  bool get fixed =>
      locked ||
      fleet != null ||
      (value is bool && refused.contains(!(value as bool))) ||
      (type == SettingType.choice && choices.every((one) => one == value || refused.contains(one)));

  /// Whether its fleet can still turn on what can't be turned on from here:
  /// the machine waits before that counts, and tells of it.
  bool byFleet(List<Setting> all) =>
      all.any((one) => one.key == 'remote.loosen' && one.value == 'wait') &&
      key != 'update.policy' &&
      table != 'remote';

  /// Whether only someone at the machine could undo a change of it to [next].
  bool oneWay(Object? next) => next != value && refused.contains(value) && !refused.contains(next);

  /// A bool, an int or a String.
  final Object value;

  /// What it is when the file doesn't say.
  final Object standard;

  String get table => key.split('.').first;
  String get name => key.contains('.') ? key.substring(key.indexOf('.') + 1) : key;

  /// Null for one this app can't show.
  static Setting? parse(Object? raw) {
    if (raw is! Json) return null;
    final (key, type, value, standard) = (raw['key'], raw['type'], raw['value'], raw['default']);
    bool known(Object? value) => value is bool || value is num || value is String;
    final kind = SettingType.values.asNameMap()[type];
    if (key is! String || kind == null || !known(value) || !known(standard)) return null;
    String text(String name) => raw[name] is String ? raw[name]! as String : '';
    int number(String name) => raw[name] is num ? (raw[name]! as num).toInt() : 0;
    Object whole(Object? value) => value is num ? value.toInt() : value!;
    return Setting(
      key: key,
      type: kind,
      description: text('description'),
      choices: raw['choices'] is List ? [...(raw['choices']! as List).whereType<String>()] : const [],
      least: number('min'),
      most: number('max'),
      unit: text('unit'),
      live: raw['apply'] == 'live',
      // Anything unclear is read-only: the machine would refuse it anyway.
      locked: raw['locked'] != false,
      fleet: raw['fleet'] is String ? raw['fleet']! as String : null,
      refused: raw['refused'] is List
          ? [
              for (final one in raw['refused']! as List)
                if (known(one)) whole(one),
            ]
          : const [],
      value: whole(value),
      standard: whole(standard),
    );
  }

  /// Why it can't be that, or null when it can.
  String? problemWith(Object? value) {
    switch (type) {
      case SettingType.boolean:
        return value is bool ? null : 'Must be on or off.';
      case SettingType.integer:
        final fits = value is int && value >= least && value <= most;
        return fits ? null : 'A whole number from ${_thousands(least)} to ${_thousands(most)}.';
      case SettingType.choice:
        return choices.contains(value) ? null : 'One of ${choices.join(', ')}.';
      case SettingType.text:
        // A tab is all the machine takes below a space (nor DEL, which TOML
        // doesn't allow), and it counts the limit in UTF-8 bytes.
        final fits =
            value is String &&
            utf8.encode(value).length <= 1024 &&
            !value.runes.any((rune) => (rune < 0x20 && rune != 0x09) || rune == 0x7f);
        return fits ? null : 'One line, at most 1024 bytes.';
    }
  }

  /// "on", "262,144 bytes", "(empty)".
  String describe(Object value) => switch (value) {
    true => 'on',
    false => 'off',
    final num number => '${_thousands(number.toInt())}${unit.isEmpty ? '' : ' $unit'}',
    '' => '(empty)',
    _ => '$value',
  };
}

String _thousands(int number) =>
    number.toString().replaceAllMapped(RegExp(r'(\d)(?=(\d{3})+$)'), (match) => '${match[1]},');

class MachineConfig {
  const MachineConfig({
    required this.version,
    required this.settings,
    this.writable = false,
    this.saved = false,
    this.error = '',
  });

  /// Of the file it came from. A change names it, and is refused if the file
  /// changed since.
  final String version;
  final List<Setting> settings;

  /// This account may change it.
  final bool writable;

  /// Answers a change that was made.
  final bool saved;

  /// Why it can't be shown, or why a change wasn't made.
  final String error;

  /// Null if it isn't one.
  static MachineConfig? parse(String text) {
    final Object? json;
    try {
      json = jsonDecode(text);
    } on FormatException {
      return null;
    }
    if (json is! Json || json['version'] is! String || json['settings'] is! List) return null;
    return MachineConfig(
      version: json['version']! as String,
      settings: [for (final raw in json['settings']! as List) ?Setting.parse(raw)],
      writable: json['writable'] == true,
      saved: json['saved'] == true,
      error: json['error'] is String ? json['error']! as String : '',
    );
  }

  /// By the file's table, in the order they came.
  Map<String, List<Setting>> get tables {
    final tables = <String, List<Setting>>{};
    for (final setting in settings) {
      tables.putIfAbsent(setting.table, () => []).add(setting);
    }
    return tables;
  }

  /// Only what differs, and never one that can't be changed. A null is a number that
  /// isn't one.
  Map<String, Object?> changes(Map<String, Object?> draft) => {
    for (final setting in settings)
      if (draft.containsKey(setting.key) && draft[setting.key] != setting.value && !setting.fixed)
        setting.key: draft[setting.key],
  };
}
