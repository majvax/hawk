import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'add_machine.dart';
import 'controls.dart';
import 'enrollment.dart';
import 'groups.dart';
import 'kept.dart';
import 'main.dart';
import 'relay.dart';
import 'permissions.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

/// The machine itself: its name, its key and its removal, as in
/// dashboard/src/pages/MachineAccess.tsx.
class MachineSettings extends StatefulWidget {
  const MachineSettings({super.key, required this.client, required this.account, required this.machine, this.check});

  final Client client;

  /// This one's address.
  final String account;
  final Machine machine;
  final KeyCheck? check;

  @override
  State<MachineSettings> createState() => _MachineSettingsState();
}

class _MachineSettingsState extends State<MachineSettings> {
  late final _name = TextEditingController(text: widget.machine.name)..addListener(() => setState(() {}));
  String? _error;
  bool _busy = false;

  /// The key it has in its fleet's list, which has the last word on it.
  String? _listed;

  /// Where it can go when its code was made elsewhere, by path, and what's
  /// chosen.
  List<({String id, String path})> _places = const [];
  String? _into;

  @override
  void initState() {
    super.initState();
    unawaited(_look());
  }

  @override
  void didUpdateWidget(MachineSettings old) {
    super.didUpdateWidget(old);
    if (old.machine.fleet != _machine.fleet) unawaited(_look());
  }

  Future<void> _look() async {
    final fleet = _machine.fleet;
    if (fleet == null) return _lookForPlaces();
    try {
      final key = await widget.client.machineKey(fleet: fleet, machine: _machine.id);
      if (mounted) setState(() => _listed = key ?? '');
    } catch (error) {
      if (mounted) setState(() => _error = describe(error));
    }
  }

  Future<void> _lookForPlaces() async {
    if (widget.check != null || _machine.enrollFleet == null) return;
    try {
      final all = (await widget.client.fleets()).all;
      final fleet = all.where((fleet) => fleet.id == _machine.enrollFleet).firstOrNull;
      if (!mounted || fleet == null) return;
      setState(() {
        _places = [
          for (final node in fleet.tree)
            if (fleet.may('fleet:${node.id}', 'machines.add')) (id: node.id, path: fleet.pathOf(node.id)),
        ];
        _into = _places.firstOrNull?.id;
      });
    } catch (error) {
      if (mounted) setState(() => _error = describe(error));
    }
  }

  Machine get _machine => widget.machine;
  String get _path => '/api/machines/${Uri.encodeComponent(_machine.id)}';

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  /// What comes of it is in the machine list that follows.
  Future<void> _run(Future<void> Function() act) async {
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await confirmed(context, widget.client, act);
    } catch (error) {
      if (mounted) setState(() => _error = describe(error));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  void _rename() => unawaited(_run(() => widget.client.send('PATCH', _path, {'name': _name.text.trim()})));

  /// Where its code was for, if it was made here, or what's chosen.
  void _add(String key) {
    final made = switch (_machine.enrollCode) {
      final hash? => kept.code(hash),
      null => null,
    };
    final (fleet, into) = made == null ? (_machine.enrollFleet, _into) : (made.fleet, made.into);
    if (fleet == null || into == null) {
      return setState(() => _error = 'You may not add machines to the fleet its code was for.');
    }
    unawaited(_run(() => widget.client.addMachine(fleet: fleet, into: into, machine: _machine.id, key: key)));
  }

  void _remove() => unawaited(
    _run(() async {
      final fleet = _machine.fleet;
      fleet == null
          ? await widget.client.send('DELETE', _path)
          : await widget.client.removeMachine(fleet: fleet, machine: _machine.id);
    }),
  );

  @override
  Widget build(BuildContext context) {
    final name = _name.text.trim();
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (_error case final error?) Padding(padding: const EdgeInsets.only(bottom: 16), child: ErrorNote(error)),
        if (_machine.fleet == null) ?_encryption(),
        if (_machine.may('machine.rename'))
          Block(
            'Name',
            children: [
              ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 480),
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.end,
                  spacing: 8,
                  children: [
                    Expanded(
                      child: Field(label: 'Display name', controller: _name, last: true, onSubmitted: _rename),
                    ),
                    HawkButton('Rename', onPressed: _busy || name.isEmpty || name == _machine.name ? null : _rename),
                  ],
                ),
              ),
              Prose('Only changes how it\'s listed here; the host name stays ${_machine.hostname}.'),
            ],
          ),
        Block('Identity', children: [_fact('Key storage', keyStorageName(_machine)), _fact('Machine ID', _machine.id)]),
        if (_machine.fleet != null) ?_encryption(),
        if (_machine.fleet == null || _machine.may('machines.remove'))
          Block(
            'Remove',
            children: [
              Container(
                constraints: const BoxConstraints(maxWidth: 640),
                padding: const EdgeInsets.all(12),
                decoration: BoxDecoration(border: Border.all(color: Hawk.tint(Hawk.err, 0.45))),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  spacing: 12,
                  children: [
                    Prose(
                      'Disconnects ${_machine.name}, revokes everyone it\'s shared with, and it needs a new enrollment '
                      'code to come back.',
                    ),
                    ConfirmButton('Remove machine', confirm: 'Confirm removal', onConfirm: _remove),
                  ],
                ),
              ),
            ],
          ),
      ],
    );
  }

  Widget _fact(String label, String value) => Row(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      SizedBox(width: 110, child: Label(label)),
      Expanded(child: SelectableText(value, style: Hawk.mono)),
    ],
  );

  /// Everyone trusts what the machine signs only through its fleet's list, and
  /// it lets nobody in before it's there.
  Widget? _encryption() {
    final key = _machine.publicKey;
    if (key == null) return null;
    final shown = _machine.fleet == null ? key : _listed;
    return Block(
      'End-to-end encryption',
      children: [
        _fact('Machine key', switch (shown) {
          null => '…',
          '' => 'not in the list',
          final key => widget.client.fingerprint(key: key),
        }),
        if (_machine.fleet != null)
          Wrap(
            spacing: 10,
            runSpacing: 6,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              const Tag('In the fleet', tone: Hawk.ok),
              Text(
                'This key was signed into the fleet\'s list by who added it; every view is checked against it.',
                style: const TextStyle(color: Hawk.fg2),
              ),
            ],
          )
        else if (widget.check == KeyCheck.mismatch)
          const ErrorNote(mismatchWarning)
        else if (widget.check == KeyCheck.matches) ...[
          const Prose(
            'It\'s the machine that used your enrollment code. Adding it to the fleet takes a fresh code from your '
            'authenticator; until then nobody has access, you included.',
          ),
          HawkButton('Add it', look: Look.primary, onPressed: _busy ? null : () => _add(key)),
        ] else ...[
          const Prose(
            'It isn\'t in a fleet yet, so nobody has access. The app or browser that made its enrollment code adds '
            'it. From here, first compare this fingerprint with the one on the machine: the line "machine key '
            'fingerprint" in C:\\ProgramData\\HawkAgent\\hawk-agent.log on Windows, or sudo hawk-agent fingerprint on '
            'Linux.',
          ),
          if (_places.length > 1)
            Select(
              label: 'Into',
              options: [for (final (:id, :path) in _places) (id, path)],
              value: _into!,
              onChanged: (into) => setState(() => _into = into),
            ),
          HawkButton('The fingerprints match: add it', onPressed: _busy ? null : () => _add(key)),
        ],
      ],
    );
  }
}

/// Where it keeps its key.
String keyStorageName(Machine machine) => switch (machine.keyStorage) {
  'tpm' => 'TPM',
  null => 'Re-enroll needed',
  _ => 'Software',
};
