import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'controls.dart';
import 'format.dart';
import 'groups.dart';
import 'main.dart';
import 'people.dart';
import 'proposals.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

// Whose a top fleet is: held out to somebody else, who takes it or not. Until
// they do, nothing is different. As in dashboard/src/pages/HandOver.tsx; the
// rules are in client/src/fleet.rs.

/// What whoever had a fleet has left once it's taken over.
String keepsText(String who, {required bool stays, String until = 'the new owner says'}) => stays
    ? '$who ${who == 'you' ? 'stay' : 'stays'} as an administrator, until $until otherwise'
    : '$who can\'t reach it any more';

/// On a top fleet's page.
class HandOverBlock extends StatefulWidget {
  const HandOverBlock(this.fleet, {super.key, required this.client, required this.busy, required this.onChange});

  final Fleet fleet;
  final Client client;
  final bool busy;
  final MakeChange onChange;

  @override
  State<HandOverBlock> createState() => _HandOverBlockState();
}

class _HandOverBlockState extends State<HandOverBlock> {
  final _email = TextEditingController();
  bool _open = false, _stays = false;
  String? _problem;
  KeyChanged? _changed;

  @override
  void initState() {
    super.initState();
    _email.addListener(() => setState(() {}));
  }

  @override
  void dispose() {
    _email.dispose();
    super.dispose();
  }

  void _close() => setState(() {
    _email.clear();
    _open = _stays = false;
    _problem = _changed = null;
  });

  void _forget() => setState(() => _problem = _changed = null);

  Future<void> _submit() async {
    final email = _email.text.trim().toLowerCase();
    if (email.isEmpty || widget.busy) return;
    _forget();
    try {
      final (:address, :key) = await personBy(widget.client, email);
      if (key == widget.fleet.me) throw 'It\'s yours already.';
      final made = await widget.onChange('offer', [
        ('person', key),
        ('address', address),
        ('stays', _stays ? widget.client.newId() : ''),
      ]);
      if (made != null && mounted) _close();
    } catch (error) {
      if (!mounted) return;
      setState(() {
        _problem = describe(error);
        if (error is KeyChanged) _changed = error;
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final (fleet, busy) = (widget.fleet, widget.busy);
    final offer = fleet.offer;
    if (!fleet.mine && (offer == null || !fleet.may('fleet:${fleet.id}', 'access.see'))) return const SizedBox.shrink();
    if (offer != null) {
      return Block(
        'Owner',
        children: [
          Said(
            'Offered to ${offer.address}, who can take it over until ${formatShortTime(offer.until)}. Nothing is different '
            'until they do. Then ${keepsText(fleet.mine ? 'you' : fleet.ownerAddress, stays: offer.stays)}.',
          ),
          if (fleet.mine || fleet.may('fleet:${fleet.id}', '*'))
            HawkButton(
              fleet.mine ? 'Take the offer back' : 'Stop it',
              onPressed: busy ? null : () => unawaited(widget.onChange('end-offer', [])),
            ),
        ],
      );
    }
    if (!_open) {
      return Block(
        'Owner',
        children: [
          const Prose('You own this fleet: you may do everything in it, and nobody can take that away.'),
          HawkButton('Hand it over…', onPressed: () => setState(() => _open = true)),
        ],
      );
    }
    return Block(
      'Owner',
      children: [
        ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 420),
          child: Field(
            label: 'To, by email',
            hint: 'name@example.com',
            controller: _email,
            keyboard: TextInputType.emailAddress,
            autofocus: true,
            last: true,
            onSubmitted: _submit,
          ),
        ),
        Check(
          'Stay as an administrator',
          value: _stays,
          onChanged: busy ? null : (stays) => setState(() => _stays = stays),
        ),
        Said(
          'Once they take it, they own ${fleet.nameOf(fleet.id)} with ${counted(fleet.machines.length, 'machine')}, and '
          '${keepsText('you', stays: _stays)}. Only they can give it back. Until then they see the whole list: its '
          'machines, its groups and who is in them.',
        ),
        // Whoever it's for, by the rule there is.
        TakesAnother(fleet, about: 'offer', ask: () async => true),
        if (_problem case final problem?) ErrorNote(problem),
        if (_changed case final changed?) KeyChangedBlock(changed, client: widget.client, onDone: (_) => _forget()),
        Wrap(
          spacing: 8,
          runSpacing: 8,
          children: [
            HawkButton(
              busy ? 'Signing…' : 'Offer it',
              look: Look.primary,
              onPressed: busy || _email.text.trim().isEmpty ? null : _submit,
            ),
            HawkButton('Cancel', look: Look.ghost, onPressed: busy ? null : _close),
          ],
        ),
      ],
    );
  }
}

/// For whoever it's offered to, who may not be in it at all yet.
class OfferedBlock extends StatefulWidget {
  const OfferedBlock(this.fleet, {super.key, required this.client, required this.busy, required this.onChange});

  final Fleet fleet;
  final Client client;
  final bool busy;
  final MakeChange onChange;

  @override
  State<OfferedBlock> createState() => _OfferedBlockState();
}

class _OfferedBlockState extends State<OfferedBlock> {
  String? _problem;
  KeyChanged? _changed;

  Future<void> _take() async {
    setState(() => _problem = null);
    try {
      // The relay says whose it is, and it could be somebody else's.
      await asFirstSeen(widget.client, widget.fleet.ownerAddress, widget.fleet.owner);
      await widget.onChange('take-over', []);
    } catch (error) {
      if (!mounted) return;
      setState(() {
        _problem = describe(error);
        if (error is KeyChanged) _changed = error;
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final (fleet, busy) = (widget.fleet, widget.busy);
    final offer = fleet.offer;
    if (offer == null) return const SizedBox.shrink();
    final people = {
      for (final group in fleet.groups)
        for (final member in group.people)
          if (member.person != offer.to) member.person,
    }.length;
    final inside = fleet.fleets.length - 1;
    final holds = [
      counted(fleet.machines.length, 'machine'),
      if (inside > 0) '${counted(inside, 'fleet')} inside',
      if (people > 0) '${counted(people, 'person', 'people')} who ${people == 1 ? 'has' : 'have'} access',
    ];
    return Container(
      margin: const EdgeInsets.all(14),
      padding: const EdgeInsets.fromLTRB(14, 14, 14, 0),
      decoration: BoxDecoration(
        color: Hawk.rail,
        border: Border.all(color: Hawk.lineStrong),
      ),
      child: Block(
        'Offered to you',
        children: [
          Said(
            '${fleet.ownerAddress} offers you the fleet ${fleet.nameOf(fleet.id)}, with ${listed(holds)}. Take it over, and '
            'you own it: you may do everything in it, and its machines count as yours. Then '
            '${keepsText(fleet.ownerAddress, stays: offer.stays, until: 'you say')}.',
          ),
          Prose(
            'Until ${formatShortTime(offer.until)}. The others keep the access they have. Machines that wait with what\'s new '
            'let you in later, or once someone there accepts it.',
          ),
          if (_problem case final problem?) ErrorNote(problem),
          if (_changed case final changed?)
            KeyChangedBlock(changed, client: widget.client, onDone: (_) => setState(() => _problem = _changed = null)),
          Wrap(
            spacing: 8,
            runSpacing: 8,
            children: [
              ConfirmButton(
                'Take it over',
                confirm: 'Confirm: it\'s yours then',
                plain: true,
                onConfirm: busy ? null : _take,
              ),
              HawkButton(
                'No thanks',
                look: Look.ghost,
                onPressed: busy ? null : () => unawaited(widget.onChange('end-offer', [])),
              ),
            ],
          ),
        ],
      ),
    );
  }
}
