import 'groups.dart';
import 'recommended.dart';
import 'src/rust/api.dart';

// What a fleet can say of its machines' settings, as in
// dashboard/src/fleetSettings.ts: change them together. The machines have the
// last word on each: one they don't know, or a value they don't take, changes
// nothing there. What's here is what there is to pick.

class FleetOption {
  const FleetOption(this.key, this.label, this.values, {this.hint, this.looser, this.forGood = false});

  final String key, label;
  final String? hint;

  /// As in the list, each with its name, the one that lets people do the most
  /// first.
  final List<(String, String)> values;

  /// The value that lets people do more than the others: machines take it only
  /// if they were set up to.
  final String? looser;

  /// Machines keep it once they've heard it, whatever the fleet says later:
  /// only someone at each of them sets it back.
  final bool forGood;
}

const _onOff = [('true', 'On'), ('false', 'Off')];

const fleetOptions = <({String name, List<FleetOption> settings})>[
  (
    name: 'Terminal and scripts',
    settings: [
      FleetOption('shell.enabled', 'Terminals', _onOff, looser: 'true'),
      FleetOption('scripts.enabled', 'Scripts', _onOff, hint: 'Where terminals are on', looser: 'true'),
      FleetOption(
        'shell.system',
        'As System',
        _onOff,
        hint: 'Terminals and scripts with full control of the computer; root on Linux',
        looser: 'true',
      ),
      FleetOption('shell.keep_minutes', 'Left running', [
        ('10080', 'A week'),
        ('1440', 'A day'),
        ('480', '8 hours'),
        ('60', 'An hour'),
        ('0', 'Not at all'),
      ], hint: 'How long a terminal goes on without anyone'),
    ],
  ),
  (
    name: 'Files',
    settings: [
      FleetOption('files.enabled', 'Files', _onOff, hint: 'In and out of the drop folder', looser: 'true'),
      FleetOption('files.max_size', 'The largest file', [
        ('68719476736', '64 GB'),
        ('10737418240', '10 GB'),
        ('1073741824', '1 GB'),
        ('104857600', '100 MB'),
      ]),
    ],
  ),
  (
    name: 'Screen',
    settings: [
      FleetOption('displays.shareable', 'Displays', [
        ('all', 'All'),
        ('primary', 'Only the primary one'),
      ], looser: 'all'),
      FleetOption('stream.quality', 'Quality', [
        ('auto', 'Auto'),
        ('max', 'Max'),
        ('high', 'High'),
        ('balanced', 'Balanced'),
        ('low', 'Low'),
      ], hint: 'Until a viewer picks another'),
      FleetOption('audio.enabled', 'Sound', _onOff, hint: 'On Windows'),
      FleetOption('clipboard.mode', 'Clipboard', [
        ('sync', 'Every copy is sent to viewers'),
        ('pull', 'Paste in, and read when asked'),
        ('off', 'Off'),
      ], hint: 'On Windows'),
      FleetOption('clipboard.images', 'Copied pictures', _onOff, hint: 'On Windows'),
    ],
  ),
  (
    name: 'Health',
    settings: [
      FleetOption('metrics.enabled', 'Health', _onOff, hint: 'Numbers, history and alerts'),
      FleetOption('metrics.history_days', 'History', [
        ('90', '90 days'),
        ('30', '30 days'),
        ('7', '7 days'),
        ('1', 'A day'),
      ]),
    ],
  ),
  (
    name: 'Who decides',
    settings: [
      FleetOption(
        'update.policy',
        'New versions of Hawk',
        [('notify', 'Someone installs them'), ('off', 'None')],
        hint: 'On Windows',
        forGood: true,
      ),
      FleetOption(
        'remote.loosen',
        'Letting people do more',
        [('wait', 'By its fleet, after a wait'), ('machine', 'Only at the machine')],
        hint: 'Terminals, files, System and every display',
        forGood: true,
      ),
      FleetOption(
        'remote.access',
        'New access counts',
        [('wait', 'After a wait'), ('accept', 'Once accepted at the machine')],
        hint: 'For people who are given something new, not when it\'s taken away',
        forGood: true,
      ),
      FleetOption(
        'remote.wait_hours',
        'The wait',
        [('24', 'A day'), ('72', '3 days'), ('168', 'A week')],
        hint: 'Where something waits; those who could stop it are told at once',
        forGood: true,
      ),
    ],
  ),
];

/// What a fleet says, by name.
typedef FleetSaid = Map<String, ({String value, bool looser})>;

final _all = [for (final section in fleetOptions) ...section.settings];

FleetOption? _find(String key) => _all.where((option) => option.key == key).firstOrNull;

String valueName(String key, String value) =>
    _find(key)?.values.where((one) => one.$1 == value).firstOrNull?.$2 ?? value;

FleetSaid saidBy(InnerFleet? fleet) => {
  for (final FleetSetting(:key, :value, :looser) in fleet?.settings ?? const []) key: (value: value, looser: looser),
};

/// As client/src/fleet.rs takes them.
String writeSettings(FleetSaid said) =>
    [for (final key in said.keys.toList()..sort()) '${said[key]!.looser ? '+' : ''}$key=${said[key]!.value}'].join(',');

FleetSaid readSettings(String text) => {
  for (final line in text.split(','))
    if (line.indexOf('=') case final at when at > 0)
      line.substring(line.startsWith('+') ? 1 : 0, at): (value: line.substring(at + 1), looser: line.startsWith('+')),
};

/// Those it says that this app doesn't know; they stay as they are.
List<String> others(FleetSaid said) => [
  for (final key in said.keys)
    if (_find(key) == null) key,
];

/// With a setting changed; null to say nothing of it.
FleetSaid withSetting(FleetSaid said, String key, String? value) => {
  for (final MapEntry(key: other, :value) in said.entries)
    if (other != key) other: value,
  if (value != null) key: (value: value, looser: _find(key)?.looser == value),
};

/// Whether they may let people do more than [before] did: something says so,
/// or something that didn't is gone, and may have held them back.
bool loosens(FleetSaid said, FleetSaid before) =>
    said.entries.any((one) => one.value.looser && before[one.key] != one.value) ||
    before.entries.any((one) => !one.value.looser && !said.containsKey(one.key));

extension FleetSays on Fleet {
  /// What the fleets above say of it, the nearest first.
  ({String value, String from})? inherited(String id, String key) {
    for (final at in above(id).reversed.skip(1)) {
      if (saidBy(inner(at))[key] case final said?) return (value: said.value, from: nameOf(at));
    }
    return null;
  }

  /// How many machines go by what this fleet says of it: not those in a fleet
  /// inside that says something itself.
  int reachedBy(String id, String key) => machines.where((machine) {
    for (final at in above(machine.fleet).reversed) {
      if (at == id) return true;
      if (saidBy(inner(at)).containsKey(key)) return false;
    }
    return false;
  }).length;

  /// FleetSaid before it's signed, a line for each change: "Terminals on, for 500
  /// machines."
  List<({String text, Weight weight})> saying(String id, FleetSaid before, FleetSaid after) {
    final keys = {for (final option in _all) option.key, ...before.keys, ...after.keys};
    return [
      for (final key in keys)
        if (after[key] != before[key]) _line(id, key, before, after),
    ];
  }

  ({String text, Weight weight}) _line(String id, String key, FleetSaid before, FleetSaid after) {
    final count = counted(reachedBy(id, key), 'machine');
    final option = _find(key);
    if (after[key] case final said?) {
      final weight = said.looser
          ? Weight.looser
          : option?.forGood ?? false
          ? Weight.forGood
          : Weight.none;
      return (text: '${_words(key, said.value)}, for $count.', weight: weight);
    }
    final above = inherited(id, key);
    final then = above == null ? 'each machine\'s own' : 'what ${above.from} says (${valueName(key, above.value)})';
    // It may have held them back.
    final loose = !(before[key]?.looser ?? true) && option?.looser != null;
    return (text: '${option?.label ?? key}: $then, for $count.', weight: loose ? Weight.looser : Weight.none);
  }
}

/// What to say of a change besides: it can let people do more, or it's not to
/// be undone from afar.
enum Weight { none, looser, forGood }

String _words(String key, String value) {
  final name = valueName(key, value);
  return '${_find(key)?.label ?? key} ${name == 'On' || name == 'Off' ? name.toLowerCase() : '“$name”'}';
}

/// For the log: "Terminals on, Quality “Low”".
String settingsText(String text) {
  final said = [
    for (final one in text.split(','))
      if (one.replaceFirst('+', '').split('=') case [final key, final value]) _words(key, value),
  ];
  return said.isEmpty ? 'nothing said any more' : said.join(', ');
}

/// What a fleet can say of a profile. Not what its machines would keep for
/// good, unless being strict about that is what the profile is for.
Map<String, String> _saidIn(Profile profile, Map<String, String> byRelay) {
  final own = ownOf(profile, byRelay);
  bool isStrict(String key, String value) =>
      own.containsKey(key) && !looserThan({key: value}, const {}).any((one) => one.key == key);
  return {
    for (final MapEntry(:key, :value) in settingsOf(profile, byRelay).entries)
      if (_find(key) case final option? when option.values.any((one) => one.$1 == value))
        if (!option.forGood || isStrict(key, value)) key: value,
  };
}

/// With all of it said, over what was.
FleetSaid withProfile(FleetSaid said, Profile profile, Map<String, String> byRelay) =>
    _saidIn(profile, byRelay).entries.fold(said, (said, one) => withSetting(said, one.key, one.value));

/// The profile a fleet's settings are as, if they say all of it: the one that
/// says the most, where one says no more than another.
Profile? profileSaid(FleetSaid said, Map<String, String> byRelay) {
  Profile? found;
  var most = 0;
  for (final profile in profiles) {
    final wanted = _saidIn(profile, byRelay);
    if (wanted.length > most && wanted.entries.every((one) => said[one.key]?.value == one.value)) {
      (found, most) = (profile, wanted.length);
    }
  }
  return found;
}
