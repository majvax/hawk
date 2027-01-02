import 'package:material_ui/material_ui.dart';

import 'controls.dart';
import 'enrollment.dart';
import 'format.dart';
import 'joining.dart';
import 'local_files.dart';
import 'main.dart';
import 'profile_picker.dart';
import 'recommended.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

/// How to add a machine with a code, and whether it's here yet. As in
/// dashboard/src/pages/Machines.tsx.
class AddMachine extends StatefulWidget {
  const AddMachine({
    super.key,
    required this.client,
    required this.code,
    required this.into,
    required this.added,
    required this.check,
    required this.onOpen,
    required this.onMany,
    required this.onDone,
  });

  final Client client;
  final NewCode code;

  /// The fleet it goes in, by name, if it was chosen.
  final String? into;

  /// The machine that used the code, if one did.
  final Machine? added;
  final KeyCheck? check;
  final VoidCallback onOpen;

  /// To where one file for many machines is made. Null from there.
  final VoidCallback? onMany;
  final VoidCallback onDone;

  @override
  State<AddMachine> createState() => _AddMachineState();
}

class _AddMachineState extends State<AddMachine> {
  String? _error;
  bool _saved = false;
  Profile _profile = profiles.first;
  late final Future<Joining> _joining = widget.client.joining();

  Future<void> _save() async {
    setState(() => _error = null);
    try {
      final settings = ownOf(_profile, await recommendedBy(widget.client));
      final (:name, :text) = setupFile(widget.code, relayHost(widget.client), settings);
      final saved = await saveText(widget.client, name, text);
      if (mounted && saved) setState(() => _saved = true);
    } catch (error) {
      if (mounted) setState(() => _error = describe(error));
    }
  }

  @override
  Widget build(BuildContext context) {
    final code = widget.code;
    final relay = relayHost(widget.client);
    return Container(
      decoration: const BoxDecoration(
        color: Hawk.rail,
        border: Border(bottom: Hawk.hairline),
      ),
      padding: const EdgeInsets.all(14),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 16,
        children: [
          Row(
            children: [
              Expanded(
                child: Text(
                  'Add a machine${widget.into == null ? '' : ' to ${widget.into}'}',
                  style: Theme.of(context).textTheme.titleLarge,
                ),
              ),
              HawkButton('Done', small: true, onPressed: widget.onDone),
            ],
          ),
          // The code is used up once the machine is here.
          if (widget.added case final added?)
            ..._arrived(added)
          else ...[
            if (widget.onMany case final onMany?)
              Wrap(
                spacing: 10,
                runSpacing: 6,
                crossAxisAlignment: WrapCrossAlignment.center,
                children: [
                  const Prose('Adding many? One setup file does for all of them.'),
                  HawkButton('Make it under Fleets', small: true, onPressed: onMany),
                ],
              ),
            _step(1, [
              Prose(
                'Enrollment code. It works once and expires at ${formatTime(code.expiresAt)}. It won\'t be shown again.',
              ),
              Copyable(code.code, name: 'code', big: true),
            ]),
            _step(2, [
              const Prose(
                'What the machine is for. It fills in what it allows from the start, in the file and the commands below. '
                'Someone at the machine can change all of it.',
              ),
              ProfilePicker(
                value: _profile,
                onPick: (profile) => setState(() {
                  _profile = profile;
                  _saved = false;
                }),
              ),
            ]),
            _step(3, [
              const Prose(
                'On the PC, put this file in the same folder as hawk-setup.exe from the release, and run it: the values '
                'below are filled in. Until the code is used or expires, whoever has the file can add a machine to your '
                'fleet.',
              ),
              Row(
                spacing: 10,
                children: [
                  HawkButton('Save the setup file', look: Look.primary, onPressed: _save),
                  if (_saved) const Tag('Saved', tone: Hawk.ok),
                ],
              ),
              if (_error case final error?) ErrorNote(error),
              const Prose(
                'Or enter them yourself. The code never reaches the relay: it lets your machine and this app check each '
                'other\'s keys.',
              ),
              const Label('Relay'),
              Copyable(relay, name: 'relay'),
              if (code.pin case final pin?) ...[const Label('Key pin'), Copyable(pin, name: 'key pin')],
              const Prose('Or from an elevated terminal, for a script or a PC without a screen:'),
              Copyable(installCommand(code, relay, _profile), name: 'command for Windows'),
              const Prose('On Linux, in the folder with hawk-setup:'),
              Copyable(
                installCommand(code, relay, _profile, program: 'sudo ./hawk-setup install agent'),
                name: 'command for Linux',
              ),
              if (code.pin != null)
                const Prose(
                  'The pin makes the machine accept only this relay\'s TLS key, even from a certificate it would '
                  'otherwise trust.',
                ),
            ]),
            _step(4, const [
              Prose(
                'The machine shows up here once it connects, and this app adds it to the fleet, once its key matches the code. That can take a fresh code from your authenticator.',
              ),
              Row(
                mainAxisSize: MainAxisSize.min,
                spacing: 8,
                children: [
                  Dot(Hawk.warn),
                  Text('Waiting for it', style: TextStyle(fontSize: 12, color: Hawk.fg2)),
                ],
              ),
            ]),
            FutureBuilder(
              future: _joining,
              builder: (context, joining) => switch (joining.data) {
                final said? => OperatorsSeeNote(said.operators, adding: true),
                null => const SizedBox.shrink(),
              },
            ),
          ],
        ],
      ),
    );
  }

  List<Widget> _arrived(Machine added) => [
    Wrap(
      spacing: 10,
      runSpacing: 6,
      crossAxisAlignment: WrapCrossAlignment.center,
      children: [
        Text(added.name, style: const TextStyle(fontWeight: FontWeight.w500)),
        const Text('is connected.', style: TextStyle(color: Hawk.fg2)),
        added.fleet == null ? const Tag('Not added yet', tone: Hawk.warn) : const Tag('In the fleet', tone: Hawk.ok),
      ],
    ),
    if (widget.check == KeyCheck.mismatch)
      const ErrorNote(mismatchWarning)
    else
      HawkButton('Open ${added.name}', look: Look.accent, onPressed: widget.onOpen),
  ];

  Widget _step(int number, List<Widget> children) => Row(
    crossAxisAlignment: CrossAxisAlignment.start,
    spacing: 12,
    children: [
      Text('$number', style: Hawk.mono.copyWith(fontSize: 12, height: 1.5, color: Hawk.fg3)),
      Expanded(
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, spacing: 10, children: children),
      ),
    ],
  );
}

const mismatchWarning =
    'This key doesn\'t match the enrollment code you made, so it may not be your machine. Don\'t trust it: remove the '
    'machine and enroll it again with a new code.';
