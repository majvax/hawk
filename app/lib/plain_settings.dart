/// The few settings of a machine that its page puts first, in the words setup
/// asks with (recommended.dart), and what's to say of each. The others show as
/// the machine describes them, under Advanced. dashboard/src/plainSettings.ts
/// is the same: change them together.
library;

import 'machine_config.dart';
import 'recommended.dart';

/// The values are as in the config, each with its name.
typedef PlainSetting = ({String key, String label, String hint, List<(String, String)> values});

PlainSetting _asked(String key, String hint, [List<(String, String)> more = const []]) {
  final (key: _, :label, :values, hawk: _) = recommendations.firstWhere((one) => one.key == key);
  return (key: key, label: label, hint: hint, values: [for (final (value, name, _) in values) (value, name), ...more]);
}

/// What it lets people do, whatever their access says.
final List<PlainSetting> allows = [
  _asked('shell.enabled', 'As whoever is signed in there'),
  _asked('shell.system', 'With full control of the computer: SYSTEM on Windows, root on Linux'),
  _asked('files.enabled', 'In and out of its Hawk folder'),
  _asked('displays.shareable', 'Those that viewers can see'),
  _asked('clipboard.mode', 'What\'s copied there'),
  (
    key: 'audio.enabled',
    label: 'Sound',
    hint: 'What it plays, sent with the picture',
    values: const [('true', 'On'), ('false', 'Off')],
  ),
];

/// Who decides, and when it counts.
final List<PlainSetting> decides = [
  _asked('remote.loosen', 'What lets people do more, once it\'s off'),
  _asked('remote.access', 'For someone who is given access, or more of it'),
];

final List<PlainSetting> updates = [
  _asked('update.policy', 'Only those signed by Hawk install', const [('off', 'Never')]),
];

final _plain = [...allows, ...decides, ...updates];

typedef Draft = Map<String, Object?>;

Object? valueIn(Draft draft, Setting setting) => draft.containsKey(setting.key) ? draft[setting.key] : setting.value;

/// Those of [plain] this machine has. As System says nothing where there are
/// no terminals.
List<(PlainSetting, Setting)> shownOf(List<PlainSetting> plain, List<Setting> settings, Draft draft) {
  final shell = settings.where((one) => one.key == 'shell.enabled').firstOrNull;
  final terminals = shell != null && valueIn(draft, shell) == true;
  return [
    for (final one in plain)
      if (one.key != 'shell.system' || terminals)
        for (final setting in settings)
          if (setting.key == one.key) (one, setting),
  ];
}

List<Setting> advancedOf(List<Setting> settings) => [
  for (final setting in settings)
    if (!_plain.any((one) => one.key == setting.key)) setting,
];

/// As the config has it: "true" for a switch that's on.
Object fromText(Setting setting, String text) => setting.type == SettingType.boolean ? text == 'true' : text;

/// What there is to pick, and which of it can't be from here.
List<({String value, String name, bool refused})> optionsOf(PlainSetting plain, Setting setting) {
  final has = setting.type == SettingType.boolean ? const ['true', 'false'] : setting.choices;
  final now = '${setting.value}';
  final named = [
    for (final one in plain.values)
      if (has.contains(one.$1)) one,
  ];
  return [
    for (final (value, name) in [
      ...named,
      // One this app doesn't know, or that the file doesn't say, still shows.
      for (final value in {...has, now})
        if (!named.any((one) => one.$1 == value)) (value, value.isEmpty ? 'Not set' : value),
    ])
      (
        value: value,
        name: name,
        refused: value != now && (!has.contains(value) || setting.refused.contains(fromText(setting, value))),
      ),
  ];
}

/// Who decides it, if that isn't whoever looks: "Set by Paris".
String? decidedBy(List<Setting> settings, Setting setting, {required bool writable}) {
  if (setting.fleet case final fleet?) return 'Set by $fleet';
  if (setting.locked) return 'Only someone at the machine can change it';
  if (!setting.fixed || !writable) return null;
  final what = setting.type == SettingType.boolean ? 'turn it on' : 'change it';
  return setting.byFleet(settings)
      ? 'Its fleet can $what, or someone at the machine'
      : 'Only someone at the machine can $what';
}

/// What to heed about it as it's drafted.
String? warningOf(List<Setting> settings, Setting setting, Draft draft, Map<String, String> byRelay) {
  final value = valueIn(draft, setting);
  final problem = value == setting.value ? null : setting.problemWith(value);
  if (problem != null) return problem;
  if (setting.oneWay(value)) {
    final now = '${setting.value}';
    final names = _plain.where((one) => one.key == setting.key).expand((one) => one.values);
    return 'From here you can\'t set it back to “${names.where((one) => one.$1 == now).firstOrNull?.$2 ?? now}”.';
  }
  // What a fleet decides was agreed to there.
  if (setting.fleet != null) return null;
  final values = {for (final one in settings) one.key: '${valueIn(draft, one)}'};
  final more = looserThan(values, byRelay).where((one) => one.key == setting.key).firstOrNull;
  if (more == null) return null;
  return '${more.opens} ${more.byRelay ? 'Your relay' : 'Hawk'} recommends '
      '“${recommendedName(more.key, more.recommended)}”.';
}

/// What a profile makes of these settings, and what it can't change from here,
/// by name.
({Draft draft, List<String> left}) filled(Profile profile, List<Setting> settings, Map<String, String> byRelay) {
  final draft = <String, Object?>{};
  final left = <String>[];
  for (final MapEntry(:key, value: text) in settingsOf(profile, byRelay).entries) {
    final setting = settings.where((one) => one.key == key).firstOrNull;
    if (setting == null) continue;
    final value = fromText(setting, text);
    final stays =
        value != setting.value &&
        (setting.fixed || setting.refused.contains(value) || setting.problemWith(value) != null);
    draft[key] = stays ? setting.value : value;
    // As System says nothing where there are no terminals.
    if (stays && (key != 'shell.system' || draft['shell.enabled'] == true)) {
      left.add(recommendations.firstWhere((one) => one.key == key).label);
    }
  }
  return (draft: draft, left: left);
}

/// The profile a machine is as, with what's drafted.
Profile? profileIn(List<Setting> settings, Draft draft, Map<String, String> byRelay) =>
    profileOf({for (final one in settings) one.key: '${valueIn(draft, one)}'}, byRelay);
