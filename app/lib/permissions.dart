import 'dart:convert';

import 'accounts.dart';
import 'src/rust/api.dart';

// What there is to allow on a machine, as people are shown it, and the
// ready-made sets, as in dashboard/src/permissions.ts: change them together.
// The names are client/src/may.rs's, which the machines go by.

class Tick {
  const Tick(this.id, this.label, {this.hint, this.needs, this.part, this.wide = false});

  final String id, label;
  final String? hint;

  /// What it's no use without.
  final String? needs;

  /// The part of a machine it's about, if that's another than its section's.
  final String? part;

  /// Of no use on one machine alone.
  final bool wide;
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
      Tick(
        'files.drop',
        'Drop files on the screen',
        hint: 'Where the pointer is: the desktop, an open folder, a program',
        needs: 'files.send@user',
        part: 'files',
      ),
    ],
  ),
  Section(
    'Terminal and scripts',
    part: 'shell',
    ticks: [
      Tick('terminal.keep', 'Leave terminals running', hint: 'And come back to them'),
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
      Tick(
        'config.loosen',
        'Loosen settings',
        hint: 'Turn on terminals, files and what else lets people do more, where the machine allows it',
        needs: 'config.change',
      ),
      Tick('alerts.change', 'Change alerts', hint: 'What\'s watched, and who is told', needs: 'alerts.see'),
      Tick('machine.update', 'Update the agent'),
      Tick('machine.rename', 'Rename'),
    ],
  ),
  Section(
    'The fleet',
    ticks: [
      Tick('viewers.see', 'See who is connected'),
      Tick('activity.see', 'See activity', hint: 'What was done, and by whom'),
      Tick('access.see', 'See who has access', hint: 'People, groups and what they may do'),
      Tick(
        'access.share',
        'Share one machine',
        hint: 'With one person, at most what they have themselves',
        needs: 'access.see',
      ),
      Tick(
        'access.people',
        'Put people in groups',
        hint: 'And take them out. Only in groups with nothing more than they have',
        needs: 'access.see',
        wide: true,
      ),
      Tick(
        'access.groups',
        'Change groups',
        hint: 'Make them, what they may do and what they cover',
        needs: 'access.see',
        wide: true,
      ),
      Tick(
        'access.own',
        'Own permissions only',
        hint: 'Say which groups from above reach a machine or a fleet inside. Only groups with nothing more than they have',
        needs: 'access.see',
        wide: true,
      ),
      Tick('machines.add', 'Add machines', wide: true),
      Tick('machines.move', 'Move machines', hint: 'Between fleets, with this on both sides', wide: true),
      Tick('machines.remove', 'Remove machines'),
      Tick('fleets.create', 'Create fleets inside', hint: 'And rename them', wide: true),
      Tick('fleets.remove', 'Remove fleets', hint: 'Once empty', wide: true),
    ],
  ),
];

final _ticks = [for (final section in sections) ...section.ticks];

/// What's done as one of the computer's accounts, which is part of the
/// permission: that goes after the name, with an @.
const accountTicks = [
  Tick('terminal.open', 'Terminal', part: 'shell'),
  Tick('scripts.run', 'Run scripts', hint: 'The same as a terminal', part: 'shell'),
  Tick('files.see', 'See the drop folder', part: 'files'),
  Tick('files.get', 'Get files', hint: 'Out of the drop folder', needs: 'files.see', part: 'files'),
  Tick('files.send', 'Send files', hint: 'Into the drop folder', part: 'files'),
  Tick('health.end', 'End processes', hint: 'Those of the account', needs: 'health.processes', part: 'metrics'),
];

/// One of a computer's accounts, or a kind of them, and what may be done as it:
/// `user`, `account:NAME`, `password` for those they give the password of,
/// `any` for any person's, or `system`.
class AccountSection extends Section {
  const AccountSection(super.name, this.whose, this.hint, {required super.ticks});

  final String whose, hint;

  static AccountSection of(String whose) {
    final (name, hint) = switch (whose) {
      'user' => ('As the signed-in user', 'Whoever is at the computer, with all their files'),
      'password' => (
        'As any account, with its password',
        'Those they know the password of, on a domain too. The computer checks it each time they come. Not for schedules',
      ),
      'any' => (
        'As any account',
        'Every person\'s, without their password. On Linux, one with sudo and no password is as good as root',
      ),
      'system' => (
        'As System',
        'Root on Linux, where the machine allows it. It can\'t be fully taken back: they could leave themselves another way in',
      ),
      _ => ('As ${accountName(whose)}', 'Signed in or not. On Linux, one with sudo and no password is as good as root'),
    };
    final system = whose == 'system';
    return AccountSection(
      name,
      whose,
      hint,
      ticks: [
        for (final Tick(:id, :label, :hint, :needs, :part) in accountTicks)
          // Files are never System's.
          if (system ? part != 'files' : whose != 'password' || id != 'health.end')
            Tick(
              '$id@$whose',
              system && id == 'health.end' ? 'End any process' : label,
              hint: system && id == 'health.end' ? 'The computer\'s own too' : hint,
              needs: needs == null || needs == 'health.processes' ? needs : '$needs@$whose',
              part: part,
            ),
      ],
    );
  }
}

/// The names there's something of among these.
List<String> accountsIn(Iterable<String> permissions) => {
  for (final permission in permissions)
    if (permission.split('@account:') case [_, ...final name] when name.isNotEmpty) name.join('@account:'),
}.toList()..sort();

/// What there is to tick for each account: [names] are those by name.
List<AccountSection> accountSections(List<String> names, bool Function(String part) fits) => [
  for (final whose in ['user', for (final name in names) 'account:$name', 'password', 'any', 'system'])
    if (AccountSection.of(whose) case AccountSection(:final name, :final hint, :final ticks))
      if ([
            for (final tick in ticks)
              if (fits(tick.part!)) tick,
          ]
          case final fitted when fitted.isNotEmpty)
        AccountSection(name, whose, hint, ticks: fitted),
];

/// Why a name can't be added; null if it can.
String? nameProblem(String name) {
  if (const {'root', 'system', r'nt authority\system'}.contains(name.toLowerCase())) {
    return 'That\'s System, which has ticks of its own.';
  }
  // They go in a list with commas, sealed as text of so many bytes.
  final odd = name.contains(',') || name.runes.any((rune) => rune < 0x20 || (rune >= 0x7f && rune < 0xa0));
  return odd || utf8.encode(name).length > 200 ? 'No account is called that.' : null;
}

const _view = ['screen.watch', 'screen.sound', 'clipboard.read'];
const _files = ['files.see@user', 'files.get@user', 'files.send@user'];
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

/// Whether [name] is for those they give the password of, and no others.
bool withPassword(List<String> all, String name) => has(all, '$name@password') && !has(all, '$name@any');

/// Whether that account takes its password first.
bool takesPassword(List<String> all, String name, String account) =>
    accountName(account) != null && !has(all, '$name@$account') && withPassword(all, name);

/// What there is to tick on a machine, by what it has; or, [wide], on a fleet.
List<Section> sectionsFor(bool Function(String part) fits, {bool wide = false}) => [
  for (final Section(:name, :part, :ticks) in sections)
    if (part == null || fits(part))
      Section(
        name,
        part: part,
        ticks: [
          for (final tick in ticks)
            if ((tick.part == null || fits(tick.part!)) && (wide || !tick.wide)) tick,
        ],
      ),
];

/// The sets there are for it, without what it doesn't have.
List<(String, List<String>)> setsFor(bool Function(String part) fits) {
  final there = {
    for (final section in [...sectionsFor(fits), ...accountSections(const [], fits)])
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

/// What's ticked before anything is chosen: nothing that opens a terminal.
List<String> firstSet(bool Function(String part) fits) => [
  ...?setsFor(fits).where((set) => !hasAsAny(set.$2, 'terminal.open')).firstOrNull?.$2,
];

bool same(List<String> one, List<String> other) => one.length == other.length && one.every(other.contains);

/// Every one there is, each by itself.
Set<String> _each(List<String> permissions) => {
  for (final permission in permissions)
    if (permission == '*')
      for (final tick in _ticks) tick.id
    else if (permission.startsWith('*@'))
      for (final whose in permission == '*@*' ? const ['any', 'system'] : [permission.substring(2)])
        for (final tick in AccountSection.of(whose).ticks) tick.id
    else
      permission,
};

String? _needsOf(String id) {
  final at = id.indexOf('@');
  final ticks = at < 0 ? _ticks : AccountSection.of(id.substring(at + 1)).ticks;
  return ticks.where((tick) => tick.id == id).firstOrNull?.needs;
}

/// Whether it's had only because "any account" is: it goes with that tick.
bool implied(List<String> permissions, String id) =>
    id.contains('@') && has(permissions, id) && !_each(permissions).contains(id);

/// With a tick changed, and what goes with it: "Mouse and keyboard" ticks
/// "Watch the screen", and goes when that does.
List<String> ticked(List<String> permissions, String id, {required bool on}) {
  final all = _each(permissions);
  if (on == all.contains(id)) return permissions;
  if (on) {
    for (String? next = id; next != null; next = _needsOf(next)) {
      if (!has([...all], next)) all.add(next);
    }
  } else {
    bool unmet(String one) => switch (_needsOf(one)) {
      final need? => !has([...all], need),
      null => false,
    };
    // Those that did without before still do.
    final kept = [...all.where((one) => !unmet(one))];
    all.remove(id);
    for (List<String>? gone; gone == null || gone.isNotEmpty;) {
      gone = [
        for (final one in kept)
          if (all.contains(one) && unmet(one)) one,
      ];
      all.removeAll(gone);
    }
  }
  return [...all];
}

/// All there is as an account, taken away.
List<String> withoutAccount(List<String> permissions, String name) => [
  for (final permission in permissions)
    if (!permission.endsWith('@account:$name')) permission,
];

const _parts = [
  ('Screen', ['screen', 'clipboard']),
  ('Files', ['files']),
  ('Terminal and scripts', ['terminal', 'scripts']),
  ('Health', ['health', 'alerts.see']),
  ('Power', ['power']),
  ('The machine', ['config', 'machine.', 'alerts.change']),
  ('The fleet', ['viewers', 'activity', 'access', 'machines', 'fleets']),
];

bool _anything(String part) => true;

/// In a word or two: the set it is, or the parts there's something of.
String summary(List<String> permissions, [bool Function(String part) fits = _anything]) {
  for (final (name, set) in [...sets, ...setsFor(fits)]) {
    if (same(permissions, set)) return name;
  }
  if (has(permissions, '*@*')) return 'Owner';
  final all = _each(permissions);
  final parts = [
    for (final (part, names) in _parts)
      if (all.any((id) => names.any(id.startsWith))) part,
  ];
  if (parts.isEmpty) return 'None';
  // As the signed-in user goes without saying.
  bool some(String whose) => all.any((id) => id.endsWith('@$whose'));
  final others = [
    ...accountsIn(all),
    if (some('password')) 'any account with its password',
    if (some('any')) 'any account',
    if (some('system')) 'System',
  ];
  final as = others.isEmpty ? '' : ' (${some('user') ? 'also ' : ''}as ${others.join(', ')})';
  return '${parts.length == _parts.length ? 'A bit of everything' : parts.join(', ')}$as';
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
