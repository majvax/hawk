import 'src/rust/api.dart';
import 'machine_filter.dart';

/// The list of machines in parts: by the fleet each is in, or by tag.
/// dashboard/src/machineGroups.ts does the same: change them together.
enum GroupBy {
  fleet('Fleet'),
  tag('Tag'),
  none('None');

  const GroupBy(this.label);

  final String label;
}

typedef MachineGroup = ({String name, List<Machine> machines});

/// What the fleets in a list are called for this account, by machine. The top
/// one of a person has only their address for a name.
Map<String, String> fleetNames(Fleet list) {
  final fleets = {for (final fleet in list.fleets) fleet.id: fleet};
  final named = fleets[list.id]?.name != list.ownerAddress;
  String name(String id) {
    final path = <String>[];
    for (var at = fleets[id]; at != null; at = fleets[at.parent]) {
      if (at.id != list.id || named) path.insert(0, at.name);
    }
    if (path.isNotEmpty) return path.join(' / ');
    return list.owner == list.me ? 'Your machines' : 'Shared by ${list.ownerAddress}';
  }

  return {for (final machine in list.machines) machine.id: name(machine.fleet)};
}

/// By tag, a machine with several is in each. [names] are the fleets', by
/// machine.
List<MachineGroup> groupMachines(List<Machine> machines, GroupBy by, Map<String, String> names) {
  if (by == GroupBy.none) return machines.isEmpty ? const [] : [(name: '', machines: machines)];
  final groups = <String, MachineGroup>{};
  final rest = <Machine>[];
  void put(String name, Machine machine) =>
      (groups[name.toLowerCase()] ??= (name: name, machines: [])).machines.add(machine);
  for (final machine in machines) {
    if (by == GroupBy.fleet ? machine.fleet == null : machine.tagged.isEmpty) {
      rest.add(machine);
    } else if (by == GroupBy.fleet) {
      // Until its list is read, whose it is says enough.
      put(names[machine.id] ?? (machine.mine ? 'Your machines' : 'Shared by ${machine.owner}'), machine);
    } else {
      for (final tag in machine.tagged) {
        put(tag, machine);
      }
    }
  }
  return [
    ...groups.values.toList()..sort((a, b) => a.name.toLowerCase().compareTo(b.name.toLowerCase())),
    if (rest.isNotEmpty) (name: by == GroupBy.fleet ? 'Not added yet' : 'Without a tag', machines: rest),
  ];
}
