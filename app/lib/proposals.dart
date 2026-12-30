import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'controls.dart';
import 'fleet_settings.dart';
import 'format.dart';
import 'groups.dart';
import 'hand_over.dart';
import 'people.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

// Large changes, which take a second person: those that wait for one, and the
// rule that says which they are. As in dashboard/src/proposals.ts and its
// pages/Proposals.tsx; the rules themselves are in client/src/fleet.rs.

/// Makes a change, or proposes it; null if it didn't go through.
typedef MakeChange = Future<Made?> Function(String kind, List<(String, String)> fields);

/// Said once something was proposed.
const proposedText = 'Proposed. It counts once somebody else who may do it agrees: they\'re told, and find it';

String _hours(int hours) => hours % 24 == 0 ? counted(hours ~/ 24, 'day') : counted(hours, 'hour');

String ruleText(SecondPerson? rule) => rule == null
    ? 'One person is enough for anything they may do.'
    : 'A second person has to agree when a setting lets people do more, when somebody gets access to '
          '${rule.machines == 1 ? 'any machine' : '${rule.machines} machines or more'}, and when they get a say in who '
          'has it. The owner can go ahead alone after ${_hours(rule.hours)}.';

/// What it comes to, which whoever agrees to it signs.
String proposalText(Fleet fleet, Proposal proposal, String Function(String machine) nameOfMachine) {
  String get(String field) => proposal.fields[field] ?? '';
  List<String> all(String field) => get(field).isEmpty ? const [] : get(field).split(',');
  int? time(String field) => int.tryParse(get(field));
  String limits() {
    final text = describeLimits(from: time('from'), until: time('until'), once: get('once') == '1');
    return 'For how long: ${text.isEmpty ? 'until it\'s taken back' : text}.';
  }

  switch (proposal.kind) {
    case 'settings':
      final id = get('id');
      final lines = fleet.saying(id, saidBy(fleet.inner(id)), readSettings(get('settings')));
      return '${fleet.nameOf(id)}: ${[for (final line in lines) line.text].join(' ')}';
    case 'move-machine':
      return 'Move ${nameOfMachine(get('id'))} to ${fleet.nameOf(get('into'))}, whose settings let people do more.';
    case 'own':
      final place = get('place');
      final after = fleet.withOwn(place, get('on') == '0' ? null : all('kept'));
      final into = [
        for (final (:group, from: _) in fleet.comingTo(place))
          if (after.reaches(group.id, group.covers, place) && !fleet.reaches(group.id, group.covers, place))
            group.name!,
      ];
      final id = place.substring(place.indexOf(':') + 1);
      return 'Let ${into.isEmpty ? 'groups from above' : listed(into)} reach '
          '${place.startsWith('machine:') ? nameOfMachine(id) : fleet.nameOf(id)}, which has only permissions of its own.';
    case 'group':
      final covers = all('covers');
      final who = counted(fleet.group(get('id'))?.people.length ?? 0, 'person', 'people');
      return 'Change the group “${get('name')}”, for ${fleet.coversText(covers, nameOfMachine)}. '
          '${said(who, all('permissions'), fleet.machinesOf(get('id'), covers).length)}';
    case 'put':
      final group = fleet.group(get('group'));
      if (group == null) return 'Put someone in a group that\'s gone.';
      return 'Put ${get('address')} in “${group.name}”. '
          '${said(get('address'), group.permissions, fleet.machinesOf(group.id, group.covers).length)} ${limits()}';
    case 'offer':
      return 'Hand ${fleet.nameOf(fleet.id)} over to ${get('address')}, with ${counted(fleet.machines.length, 'machine')}. '
          'Once they take it, ${keepsText(fleet.ownerAddress, stays: get('stays').isNotEmpty)}.';
    case 'share':
      return 'Share ${nameOfMachine(get('machine'))} with ${get('address')}. '
          '${said(get('address'), all('permissions'), 1)} ${limits()}';
    case 'second-person':
      final (machines, hours) = (time('machines'), time('hours'));
      final rule = machines == null || hours == null ? null : SecondPerson(machines: machines, hours: hours);
      return 'Change the rule for large changes. ${ruleText(rule)}';
    default:
      return proposal.kind;
  }
}

/// Those to show this account: its own, those it has a say in, and all of them
/// if it may see who has access.
List<Proposal> proposalsFor(Fleet fleet) => [
  for (final proposal in fleet.proposals)
    if (proposal.mayDrop || fleet.may('fleet:${fleet.id}', 'access.see')) proposal,
];

/// Nothing while nothing is proposed.
class ProposalsBlock extends StatelessWidget {
  const ProposalsBlock(
    this.fleet, {
    super.key,
    required this.busy,
    required this.nameOfMachine,
    required this.onChange,
    this.only,
  });

  final Fleet fleet;
  final bool busy;
  final String Function(String id) nameOfMachine;
  final MakeChange onChange;

  /// Null for all of them.
  final bool Function(Proposal proposal)? only;

  String _from(Proposal proposal) {
    final by = proposal.by == fleet.me
        ? 'you'
        : proposal.by == fleet.owner
        ? fleet.ownerAddress
        : [
                for (final group in fleet.groups)
                  for (final member in group.people)
                    if (member.person == proposal.by) member.address,
              ].firstOrNull ??
              'someone who isn\'t in it any more';
    final alone = proposal.aloneFrom;
    return [
      'From $by, ${formatShortTime(proposal.time)}',
      if (proposal.by == fleet.me)
        alone == null || alone <= unixSeconds()
            ? 'somebody else who may do it has to agree'
            : 'somebody else has to agree, or you alone from ${formatShortTime(alone)}',
    ].join(' · ');
  }

  @override
  Widget build(BuildContext context) {
    final all = [...proposalsFor(fleet).where(only ?? (_) => true)];
    if (all.isEmpty) return const SizedBox.shrink();
    return Block(
      'Proposed',
      children: [
        for (final proposal in all)
          Container(
            key: ValueKey(proposal.number),
            width: double.infinity,
            padding: const EdgeInsets.only(top: 8),
            decoration: const BoxDecoration(border: Border(top: Hawk.hairline)),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              spacing: 6,
              children: [
                Text(proposalText(fleet, proposal, nameOfMachine), style: const TextStyle(height: 1.45)),
                Text(_from(proposal), style: const TextStyle(fontSize: 12, color: Hawk.fg2)),
                if (proposal.mayAgree || proposal.mayDrop)
                  Wrap(
                    spacing: 8,
                    runSpacing: 8,
                    children: [
                      if (proposal.mayAgree)
                        ConfirmButton(
                          proposal.by == fleet.me ? 'Go ahead alone' : 'Agree',
                          confirm: 'Confirm',
                          small: true,
                          plain: true,
                          onConfirm: busy
                              ? null
                              : () => unawaited(onChange('agree', [('proposal', '${proposal.number}')])),
                        ),
                      if (proposal.mayDrop)
                        HawkButton(
                          proposal.by == fleet.me ? 'Take back' : 'Turn down',
                          small: true,
                          onPressed: busy
                              ? null
                              : () => unawaited(onChange('drop', [('proposal', '${proposal.number}')])),
                        ),
                    ],
                  ),
              ],
            ),
          ),
        const Prose(
          'Nothing is different until somebody else agrees. A proposal is over after 30 days, or once what it\'s about is '
          'changed otherwise.',
        ),
      ],
    );
  }
}

/// Beside what is about to be signed, if one person isn't enough for it.
class TakesAnother extends StatefulWidget {
  const TakesAnother(this.fleet, {super.key, required this.about, required this.ask});

  final Fleet fleet;

  /// What it's about, to ask again once that's different; null for nothing.
  final String? about;

  /// By the list as it was last read ([Client.takesAnother]).
  final Future<bool> Function() ask;

  /// For a change by its fields.
  static Widget change(Client client, Fleet fleet, String kind, List<(String, String)>? fields) => TakesAnother(
    fleet,
    about: fields == null ? null : '$kind ${[for (final (name, value) in fields) '$name=$value'].join(' ')}',
    ask: () => client.takesAnother(fleet: fleet.id, kind: kind, fields: fields!),
  );

  @override
  State<TakesAnother> createState() => _TakesAnotherState();
}

class _TakesAnotherState extends State<TakesAnother> {
  bool _takes = false;

  @override
  void initState() {
    super.initState();
    unawaited(_ask());
  }

  @override
  void didUpdateWidget(TakesAnother old) {
    super.didUpdateWidget(old);
    if (old.about != widget.about || old.fleet != widget.fleet) unawaited(_ask());
  }

  Future<void> _ask() async {
    final asked = widget;
    var takes = false;
    if (asked.about != null && asked.fleet.secondPerson != null) {
      try {
        takes = await asked.ask();
      } catch (_) {
        // Saving it says what's wrong.
      }
    }
    if (mounted && widget.about == asked.about && _takes != takes) setState(() => _takes = takes);
  }

  @override
  Widget build(BuildContext context) {
    final rule = widget.fleet.secondPerson;
    if (!_takes || rule == null || widget.about == null) return const SizedBox.shrink();
    return Text(
      'This takes a second person: it\'s only proposed, and counts once somebody else who may do it agrees'
      '${widget.fleet.mine ? ', or once you go ahead alone, in ${_hours(rule.hours)}' : ''}.',
      style: const TextStyle(height: 1.45, color: Hawk.warn),
    );
  }
}

/// What takes a second person, for a whole top fleet.
class SecondPersonBlock extends StatefulWidget {
  const SecondPersonBlock(this.fleet, {super.key, required this.client, required this.busy, required this.onChange});

  final Fleet fleet;
  final Client client;
  final bool busy;
  final MakeChange onChange;

  @override
  State<SecondPersonBlock> createState() => _SecondPersonBlockState();
}

class _SecondPersonBlockState extends State<SecondPersonBlock> {
  ({int? machines, int hours})? _draft;

  @override
  Widget build(BuildContext context) {
    final (fleet, busy) = (widget.fleet, widget.busy);
    final rule = fleet.secondPerson;
    final mayChange = fleet.may('fleet:${fleet.id}', '*');
    if (!mayChange && rule == null) return const SizedBox.shrink();
    final now = (machines: rule?.machines, hours: rule?.hours ?? 24);
    final (:machines, :hours) = _draft ?? now;
    final changed = machines != now.machines || (machines != null && hours != now.hours);
    final fields = [('machines', '${machines ?? '-'}'), ('hours', machines == null ? '-' : '$hours')];
    // One that was set to something else stays on the list.
    List<int> withNow(List<int> all, int? now) => {...all, ?now}.toList()..sort();
    return Block(
      'Large changes',
      children: [
        if (mayChange)
          Wrap(
            spacing: 14,
            runSpacing: 10,
            children: [
              Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                spacing: 6,
                children: [
                  const Label('Take a second person'),
                  Select<int?>(
                    label: 'Take a second person',
                    options: [
                      (null, 'No'),
                      for (final count in withNow([1, 2, 10, 50, 100, 500], rule?.machines))
                        (count, count == 1 ? 'For any machine' : 'From $count machines'),
                    ],
                    value: machines,
                    onChanged: busy ? null : (machines) => setState(() => _draft = (machines: machines, hours: hours)),
                  ),
                ],
              ),
              if (machines != null)
                Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  spacing: 6,
                  children: [
                    const Label('Or the owner alone, after'),
                    Select<int>(
                      label: 'Or the owner alone, after',
                      options: [
                        for (final count in withNow([24, 72, 168], rule?.hours)) (count, _hours(count)),
                      ],
                      value: hours,
                      onChanged: busy ? null : (hours) => setState(() => _draft = (machines: machines, hours: hours)),
                    ),
                  ],
                ),
            ],
          ),
        if (ruleText(machines == null ? null : SecondPerson(machines: machines, hours: hours)) case final text)
          changed ? Said(text) : Prose(text),
        TakesAnother.change(widget.client, fleet, 'second-person', changed ? fields : null),
        if (mayChange && changed)
          Wrap(
            spacing: 8,
            runSpacing: 8,
            children: [
              HawkButton(
                busy ? 'Signing…' : 'Save the rule',
                look: Look.primary,
                onPressed: busy
                    ? null
                    : () async {
                        final made = await widget.onChange('second-person', fields);
                        if (made != null && mounted) setState(() => _draft = null);
                      },
              ),
              HawkButton('Discard', look: Look.ghost, onPressed: busy ? null : () => setState(() => _draft = null)),
            ],
          ),
      ],
    );
  }
}
