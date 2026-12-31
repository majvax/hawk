import 'src/rust/api.dart';

/// Finding machines among many: by words, and by the tags this account gave
/// them. dashboard/src/machineFilter.ts does the same: change them together.
class MachineFilter {
  const MachineFilter({this.text = '', this.tags = const [], this.only});

  final String text;

  /// It has all of these.
  final List<String> tags;

  final Only? only;

  MachineFilter searching(String text) => MachineFilter(text: text, tags: tags, only: only);
  MachineFilter toggling(String tag) => MachineFilter(text: text, tags: toggleTag(tags, tag), only: only);
  MachineFilter having(Only? only) => MachineFilter(text: text, tags: tags, only: only);

  bool get isEmpty => text.trim().isEmpty && tags.isEmpty && only == null;

  bool has(String tag) => tags.any((other) => _same(other, tag));

  /// Every word is somewhere in its names, its owner's address or its tags.
  /// [alerting] says whether an alert is on.
  List<Machine> of(List<Machine> machines, {bool Function(Machine) alerting = _never}) {
    if (isEmpty) return machines;
    final words = text.toLowerCase().split(RegExp(r'\s+')).where((word) => word.isNotEmpty);
    return [
      for (final machine in machines)
        if (switch (only) {
          null => true,
          Only.attention => needsAttention(machine, alerting: alerting(machine)),
          Only.offline => !machine.online,
        })
          if (tags.every((wanted) => machine.tagged.any((tag) => _same(tag, wanted))))
            if ([machine.name, machine.hostname, machine.owner, ...machine.tagged].join('\n').toLowerCase()
                case final said when words.every(said.contains))
              machine,
    ];
  }
}

enum Only {
  attention('Needs attention'),
  offline('Offline');

  const Only(this.label);

  final String label;
}

bool _never(Machine _) => false;

/// Something there waits for someone.
bool needsAttention(Machine machine, {required bool alerting}) =>
    alerting || machine.fleet == null || machine.waiting.isNotEmpty;

extension Tagged on Machine {
  List<String> get tagged => tags ?? const [];
}

bool _same(String a, String b) => a.toLowerCase() == b.toLowerCase();

/// Every tag in use and on how many machines, by name.
List<(String, int)> tagCounts(List<Machine> machines) {
  final counts = <String, (String, int)>{};
  for (final tag in machines.expand((machine) => machine.tagged)) {
    counts.update(tag.toLowerCase(), (entry) => (entry.$1, entry.$2 + 1), ifAbsent: () => (tag, 1));
  }
  final names = counts.keys.toList()..sort();
  return [for (final name in names) counts[name]!];
}

/// With a tag put on or taken off, whatever its case.
List<String> toggleTag(List<String> tags, String tag) {
  final without = [
    for (final other in tags)
      if (!_same(other, tag)) other,
  ];
  return without.length < tags.length ? without : [...tags, tag];
}
