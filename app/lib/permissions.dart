import 'src/rust/api.dart';

// What there is to allow on a machine, as people are shown it, and the
// ready-made sets, as in dashboard/src/permissions.ts: change them together.
// The names are client/src/may.rs's, which the machines go by.

class Tick {
  const Tick(this.id, this.label, {this.hint, this.needs, this.part});

  final String id, label;
  final String? hint;

  /// What it's no use without.
  final String? needs;

  /// The part of a machine it's about, if that's another than its section's.
  final String? part;
}

class Section {
  const Section(this.name, {required this.ticks, this.part});

  final String name;

  /// The part of a machine it's about, for those without it.
  final String? part;
  final List<Tick> ticks;
}

const sections = [
  Section(
    'Screen',
    part: 'screen',
    ticks: [
      Tick('screen.watch', 'Watch the screen'),
      Tick('screen.sound', 'Sound', hint: 'Hear it, and choose the output', needs: 'screen.watch'),
      Tick(
        'screen.control',
        'Mouse and keyboard',
        hint: 'In practice nearly all the signed-in user can do, files and a terminal included',
        needs: 'screen.watch',
      ),
      Tick('screen.sas', 'Ctrl+Alt+Del', hint: 'On Windows', needs: 'screen.watch'),
      Tick('clipboard.read', 'Read the clipboard', hint: 'Text and pictures', needs: 'screen.watch'),
      Tick('clipboard.paste', 'Paste into it', hint: 'Text and pictures', needs: 'screen.watch'),
    ],
  ),
  Section(
    'Files',
    part: 'files',
    ticks: [
      Tick('files.see', 'See the drop folder'),
      Tick('files.get', 'Get files', hint: 'Out of the drop folder', needs: 'files.see'),
      Tick('files.send', 'Send files', hint: 'Into the drop folder'),
      Tick(
        'files.drop',
        'Drop files on the screen',
        hint: 'Where the pointer is: the desktop, an open folder, a program',
        needs: 'files.send',
        part: 'screen',
      ),
    ],
  ),
  Section(
    'Terminal and scripts',
    part: 'shell',
    ticks: [
      Tick('terminal.open@user', 'Terminal', hint: 'As the signed-in user, with all their files'),
      Tick(
        'terminal.open@system',
        'Terminal as System',
        hint: 'Root on Linux. It can\'t be fully taken back: they could leave themselves another way in',
      ),
      Tick('terminal.keep', 'Leave terminals running', hint: 'And come back to them'),
      Tick('scripts.run@user', 'Run scripts', hint: 'As the signed-in user: the same as a terminal'),
      Tick('scripts.run@system', 'Run scripts as System', hint: 'Root on Linux. It can\'t be fully taken back either'),
      Tick('scripts.wait', 'Scripts for when it\'s off', hint: 'They wait, and run later'),
      Tick('scripts.schedule', 'Schedules', hint: 'Have scripts run again and again'),
    ],
  ),
  Section(
    'Health',
    part: 'metrics',
    ticks: [
      Tick('health.numbers', 'Numbers', hint: 'Processor, memory, disks and network, live'),
      Tick('health.history', 'History', hint: 'The same over time', needs: 'health.numbers'),
      Tick('health.processes', 'Processes', hint: 'See what\'s running'),
      Tick('health.end@user', 'End processes', hint: 'Those of the signed-in user', needs: 'health.processes'),
      Tick(
        'health.end@system',
        'End any process',
        hint: 'Other accounts\' and the computer\'s own too',
        needs: 'health.processes',
      ),
      Tick('health.hardware', 'Hardware', hint: 'The model, disks and graphics card'),
      Tick('health.programs', 'Installed programs'),
      Tick('alerts.see', 'See alerts', hint: 'What\'s watched, and what happened'),
    ],
  ),
  Section(
    'Power',
    ticks: [
      Tick('power.lock', 'Lock'),
      Tick('power.sign-out', 'Sign out', hint: 'Closes what\'s open'),
      Tick('power.restart', 'Restart'),
      Tick('power.sleep', 'Sleep and hibernate', hint: 'It may not come back by itself'),
      Tick('power.shut-down', 'Shut down', hint: 'It may not come back by itself'),
    ],
  ),
  Section(
    'The machine',
    ticks: [
      Tick('config.see', 'See its config'),
      Tick('config.change', 'Change its config', needs: 'config.see'),
      Tick('alerts.change', 'Change alerts', hint: 'What\'s watched, and who is told', needs: 'alerts.see'),
      Tick('machine.update', 'Update the agent'),
      Tick('machine.rename', 'Rename'),
    ],
  ),
];

final _ticks = [for (final section in sections) ...section.ticks];

const _view = ['screen.watch', 'screen.sound', 'clipboard.read'];
const _files = ['files.see', 'files.get', 'files.send'];
const _power = ['power.lock', 'power.sign-out', 'power.restart', 'power.sleep', 'power.shut-down'];
const _terminal = ['terminal.open@user', 'terminal.keep', 'scripts.run@user', 'scripts.wait'];
const _health = [
  'health.numbers',
  'health.history',
  'health.processes',
  'health.hardware',
  'health.programs',
  'alerts.see',
];
const _control = [
  ..._view,
  'screen.control',
  'screen.sas',
  'clipboard.paste',
  ..._files,
  'files.drop',
  ..._power,
  'config.see',
];

/// What a later Hawk adds is in this too.
const everything = ['*', '*@any', '*@system'];

const sets = [
  ('View only', _view),
  ('Can control', _control),
  ('Terminal only', [..._terminal, ..._files]),
  ('Health only', _health),
  (
    'Technician',
    [
      ..._control,
      ..._terminal,
      'scripts.schedule',
      ..._health,
      'health.end@user',
      'alerts.change',
      'machine.update',
      'machine.rename',
    ],
  ),
  ('Administrators', everything),
];

/// Those that are nothing without one.
const _ofTheScreen = ['View only', 'Can control'];

/// Whether these include that one, as client/src/fleet.rs has it.
bool has(List<String> all, String permission) {
  final [name, ...account] = permission.split('@');
  if (account.isEmpty) return all.contains(permission) || all.contains('*');
  if (all.contains('*@*')) return true;
  final whose = account.first;
  final any = whose == 'user' || whose == 'password' || whose.startsWith('account:');
  return [name, '*'].any((name) => all.contains('$name@$whose') || (any && all.contains('$name@any')));
}

/// The same as some account or other: which, the machine checks once it's
/// asked.
bool hasAsAny(List<String> all, String name) =>
    all.any((permission) => permission.startsWith('$name@') || permission.startsWith('*@'));

/// What there is to tick on a machine, by what it has.
List<Section> sectionsFor(bool Function(String part) fits) => [
  for (final Section(:name, :part, :ticks) in sections)
    if (part == null || fits(part))
      Section(
        name,
        part: part,
        ticks: [
          for (final tick in ticks)
            if (tick.part == null || fits(tick.part!)) tick,
        ],
      ),
];

/// The sets there are for it, without what it doesn't have.
List<(String, List<String>)> setsFor(bool Function(String part) fits) {
  final there = {
    for (final section in sectionsFor(fits))
      for (final tick in section.ticks) tick.id,
  };
  return [
    for (final (name, set) in sets)
      if (fits('screen') || !_ofTheScreen.contains(name))
        if ([
              for (final id in set)
                if (id.startsWith('*') || there.contains(id)) id,
            ]
            case final fitted when fitted.isNotEmpty)
          (name, fitted),
  ];
}

bool same(List<String> one, List<String> other) => one.length == other.length && one.every(other.contains);

/// With a tick changed, and what goes with it: "Mouse and keyboard" ticks
/// "Watch the screen", and goes when that does.
List<String> ticked(List<String> permissions, String id, {required bool on}) {
  // Every one there is, each by itself.
  final all = {
    for (final tick in _ticks)
      if (has(permissions, tick.id)) tick.id,
    for (final permission in permissions)
      if (!permission.startsWith('*')) permission,
  };
  if (on == all.contains(id)) return permissions;
  if (on) {
    for (String? next = id; next != null;) {
      all.add(next);
      next = _ticks.where((tick) => tick.id == next).firstOrNull?.needs;
    }
  } else {
    final gone = [id];
    for (var index = 0; index < gone.length; index++) {
      all.remove(gone[index]);
      gone.addAll([
        for (final tick in _ticks)
          if (tick.needs == gone[index]) tick.id,
      ]);
    }
  }
  return [...all];
}

bool _anything(String part) => true;

/// In a word or two: the set it is, or the parts there's something of.
String summary(List<String> permissions, [bool Function(String part) fits = _anything]) {
  for (final (name, set) in [...sets, ...setsFor(fits)]) {
    if (same(permissions, set)) return name;
  }
  if (has(permissions, '*@*')) return 'Owner';
  final parts = [
    for (final Section(:name, :ticks) in sections)
      if (ticks.any((tick) => has(permissions, tick.id))) name,
  ];
  return switch (parts.length) {
    0 => 'None',
    final some when some == sections.length => 'A bit of everything',
    _ => parts.join(', '),
  };
}

extension Access on Machine {
  /// Whether this account may, as the relay sees it. The machine checks again.
  bool may(String permission) => has(permissions, permission);

  /// Whether the machine has that part at all.
  bool hasPart(String part) => switch (part) {
    'screen' => hasScreen,
    'files' => hasFiles,
    'shell' => hasShell,
    'metrics' => hasMetrics,
    _ => true,
  };

  /// What this account has on it, in a word or two.
  String get access => mine
      ? 'Owner'
      : fleet == null
      ? 'Not added yet'
      : summary(permissions, hasPart);
}
