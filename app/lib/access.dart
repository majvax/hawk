import 'groups.dart';
import 'people.dart';
import 'permissions.dart';
import 'src/rust/api.dart';

// Who may do what on which machine, as the table of people and machines shows
// it, worked out from a top fleet's list. As in dashboard/src/accessTable.ts.

enum When { now, later, over }

When _when(Member member, int now) => (member.until ?? now + 1) <= now
    ? When.over
    : (member.from ?? now) > now
    ? When.later
    : When.now;

/// What somebody has on a machine.
typedef Access = ({
  /// Now, by whatever way.
  List<String> may,

  /// What was given to them alone, there alone.
  ({Share share, When when})? share,

  /// Those they're in that get there, now or later.
  List<({Group group, Member member, When when})> groups,
});

/// What a cell of the table says.
typedef Cell = ({
  /// Empty if there's nothing, or nothing this machine has.
  String text,

  /// Until when, and by which groups.
  String note,

  /// Not yet.
  bool later,
});

extension WhoMay on Fleet {
  Access accessOf(String person, String machine, int now) {
    final held = <String>{};
    ({Share share, When when})? share;
    final through = <({Group group, Member member, When when})>[];
    for (final group in groups) {
      final member = group.people.where((member) => member.person == person).firstOrNull;
      if (member == null || !reaches(group.id, group.covers, 'machine:$machine')) continue;
      // The list doesn't know that a visit is over: the relay does.
      final when = group.used ? When.over : _when(member, now);
      if (when == When.now) held.addAll(group.permissions);
      if (group.name == null) {
        share = (
          share: Share(
            id: group.id,
            person: person,
            address: member.address,
            permissions: group.permissions,
            from: member.from,
            until: member.until,
            once: group.once,
            used: group.used,
          ),
          when: when,
        );
      } else if (when != When.over) {
        through.add((group: group, member: member, when: when));
      }
    }
    through.sort((a, b) => a.group.name!.compareTo(b.group.name!));
    return (may: person == owner ? const ['*', '*@*'] : [...held], share: share, groups: through);
  }

  /// The share somebody has of a machine, by their address.
  Share? shareWith(String address, String machine) {
    for (final group in groups) {
      final person = group.people.where((member) => member.address == address).firstOrNull?.person;
      if (group.name == null && person != null && group.covers.contains('machine:$machine')) {
        return accessOf(person, machine, unixSeconds()).share?.share;
      }
    }
    return null;
  }

  /// Everyone with something on any of these machines, now or later, or who is
  /// let into the fleet with this id: its owner first, then by address.
  List<({String key, String address})> peopleOf(String id, List<String> machines, int now) {
    final people = <String, String>{};
    final places = ['fleet:$id', for (final machine in machines) 'machine:$machine'];
    for (final group in groups) {
      if (group.used || !places.any((place) => reaches(group.id, group.covers, place))) continue;
      for (final member in group.people) {
        if (_when(member, now) != When.over) people[member.person] = member.address;
      }
    }
    people.remove(owner);
    return [
      (key: owner, address: ownerAddress),
      ...[for (final MapEntry(:key, :value) in people.entries) (key: key, address: value)]
        ..sort((a, b) => a.address.compareTo(b.address)),
    ];
  }
}

Cell cellOf(Access access, bool Function(String part) fits) {
  final (:may, :share, :groups) = access;
  final note = [
    if (share != null && share.when != When.over)
      describeLimits(from: share.share.from, until: share.share.until, once: share.share.once),
    for (final (:group, :member, when: _) in groups)
      '${group.name} ${describeLimits(from: member.from, until: member.until)}'.trim(),
  ].where((one) => one.isNotEmpty).join(' · ');
  if (may.isNotEmpty) return (text: levelOf(may, fits), note: note, later: false);
  final next = share?.when == When.later ? share!.share.permissions : groups.firstOrNull?.group.permissions;
  if (next != null) return (text: levelOf(next, fits), note: note, later: true);
  return (text: '', note: share == null ? '' : 'Over', later: false);
}

/// Those whose names have what's typed. What's typed can be of people or of
/// machines: what it's nothing of stays whole.
({List<P> people, List<M> machines}) finding<P, M>(
  String text,
  List<P> people,
  List<M> machines, {
  required String Function(P) person,
  required String Function(M) machine,
}) {
  final wanted = text.trim().toLowerCase();
  final found = [...people.where((one) => person(one).toLowerCase().contains(wanted))];
  final where = [...machines.where((one) => machine(one).toLowerCase().contains(wanted))];
  if (found.isEmpty && where.isEmpty) return (people: found, machines: where);
  return (people: found.isEmpty ? people : found, machines: where.isEmpty ? machines : where);
}
