import 'package:material_ui/material_ui.dart';

import 'controls.dart';
import 'fleet_settings.dart';
import 'format.dart';
import 'groups.dart';
import 'src/rust/api.dart';
import 'theme.dart';

// What's new and doesn't count yet, on a machine or on those of a fleet, as in
// dashboard/src/waiting.ts and its pages/Waiting.tsx.

typedef Waits = ({WaitingChange change, List<Machine> machines});

/// Each change once, the newest first: a group can let someone in on hundreds
/// of machines. All of one top fleet, whose changes are numbered.
List<Waits> waitsOn(Iterable<Machine> machines) {
  final all = <int, Waits>{};
  for (final machine in machines) {
    for (final change in machine.waiting) {
      final known = all[change.number];
      // Until the last of them has it.
      final until = known?.change.until;
      final later = known == null || until != null && (change.until == null || change.until! > until);
      all[change.number] = (change: later ? change : known.change, machines: [...?known?.machines, machine]);
    }
  }
  return all.values.toList()..sort((a, b) => b.change.number - a.change.number);
}

/// "ana@example.com may do more", "Terminals on".
String waitsText(WaitingChange change) => [
  if (change.people case [final one]) '$one may do more',
  if (change.people case [final first, _, ...]) '$first and ${counted(change.people.length - 1, 'other')} may do more',
  if (change.settings.isNotEmpty) settingsText(change.settings),
].join('; ');

String countsText(WaitingChange change) => switch (change.until) {
  null => 'once accepted at the machine',
  final until => 'from ${formatShortTime(until)}',
};

/// Nothing while nothing waits.
class WaitingBlock extends StatelessWidget {
  const WaitingBlock(this.machines, {super.key, this.one = false});

  final List<Machine> machines;

  /// It's about a single one, which needn't be named.
  final bool one;

  @override
  Widget build(BuildContext context) {
    final all = waitsOn(machines);
    if (all.isEmpty) return const SizedBox.shrink();
    return Block(
      'Waiting',
      children: [
        for (final (:change, machines: on) in all)
          Container(
            width: double.infinity,
            padding: const EdgeInsets.only(top: 8),
            decoration: const BoxDecoration(border: Border(top: Hawk.hairline)),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              spacing: 2,
              children: [
                Text(waitsText(change)),
                Text(
                  [
                    'From ${change.by}',
                    if (!one) 'on ${on.length == 1 ? on.single.name : counted(on.length, 'machine')}',
                    'counts ${countsText(change)}',
                  ].join(' · '),
                  style: const TextStyle(fontSize: 12, color: Hawk.fg2),
                ),
              ],
            ),
          ),
        const Prose(
          'To stop any of it, take it back: that counts at once. To have it now, someone at the machine accepts it, with '
          '“hawk-setup” on Windows and “sudo hawk-agent waiting” on Linux.',
        ),
      ],
    );
  }
}
