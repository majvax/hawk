import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'add_machine.dart';
import 'controls.dart';
import 'enrollment.dart';
import 'main.dart';
import 'relay.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

/// The machine itself, for its owner: its name, its key and its removal, as in
/// dashboard/src/pages/MachineAccess.tsx.
class MachineSettings extends StatefulWidget {
  const MachineSettings({super.key, required this.client, required this.machine, this.check});

  final Client client;
  final Machine machine;
  final KeyCheck? check;

  @override
  State<MachineSettings> createState() => _MachineSettingsState();
}

class _MachineSettingsState extends State<MachineSettings> {
  late final _name = TextEditingController(text: widget.machine.name)..addListener(() => setState(() {}));
  String? _error;
  bool _busy = false;

  Machine get _machine => widget.machine;
  String get _path => '/api/machines/${Uri.encodeComponent(_machine.id)}';

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  /// What comes of it is in the machine list that follows.
  Future<void> _run(String method, String path, [Json? body]) async {
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await confirmed(context, widget.client, () => widget.client.send(method, path, body));
    } catch (error) {
      if (mounted) setState(() => _error = describe(error));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  void _rename() => unawaited(_run('PATCH', _path, {'name': _name.text.trim()}));

  void _verify(String key) {
    final signed = widget.client.signMachine(machine: _machine.id, key: key);
    unawaited(_run('POST', '$_path/endorsement', {'signature': signed.signature}));
  }

  @override
  Widget build(BuildContext context) {
    final name = _name.text.trim();
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (_error case final error?) Padding(padding: const EdgeInsets.only(bottom: 16), child: ErrorNote(error)),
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
        if (_machine.publicKey case final key?) _verification(key),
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
                  ConfirmButton('Remove machine', confirm: 'Confirm removal', onConfirm: () => _run('DELETE', _path)),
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

  /// Viewers trust the machine only through its owner's word, so until then
  /// nobody can watch it.
  Widget _verification(String key) => Block(
    'End-to-end encryption',
    children: [
      _fact('Machine key', widget.client.fingerprint(key: key)),
      if (_machine.verified)
        const Wrap(
          spacing: 10,
          runSpacing: 6,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            Tag('Verified', tone: Hawk.ok),
            Text('You vouched for this key; viewers check every stream against it.', style: TextStyle(color: Hawk.fg2)),
          ],
        )
      else if (widget.check == KeyCheck.mismatch)
        const ErrorNote(mismatchWarning)
      else if (widget.check == KeyCheck.matches) ...[
        const Prose(
          'Not verified yet, so nobody can watch it. Its key matches the enrollment code made here, so it\'s your '
          'machine.',
        ),
        HawkButton('Verify', onPressed: _busy ? null : () => _verify(key)),
      ] else ...[
        const Prose(
          'Not verified yet, so nobody can watch it. The app or browser that made its enrollment code verifies it by itself. '
          'From here, compare this fingerprint with the one on the machine: the line "machine key fingerprint" in '
          'C:\\ProgramData\\HawkAgent\\hawk-agent.log on Windows, or sudo hawk-agent fingerprint on Linux.',
        ),
        HawkButton('The fingerprints match', onPressed: _busy ? null : () => _verify(key)),
      ],
    ],
  );
}

/// Where it keeps its key.
String keyStorageName(Machine machine) => switch (machine.keyStorage) {
  'tpm' => 'TPM',
  null => 'Re-enroll needed',
  _ => 'Software',
};
