import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'controls.dart';
import 'enrollment.dart';
import 'format.dart';
import 'groups.dart';
import 'local_files.dart';
import 'main.dart';
import 'people.dart';
import 'profile_picker.dart';
import 'proposals.dart';
import 'recommended.dart';
import 'relay.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

// Setup files for many machines: each has an enrolment key that adds machines
// to this fleet and does nothing else. The list says which there are; what's in
// a file is there once, where it's made. As in
// dashboard/src/pages/SetupFiles.tsx.

const _day = 24 * 3600;
const _howLong = [
  (_day, 'a day'),
  (7 * _day, 'a week'),
  (30 * _day, '30 days'),
  (90 * _day, '90 days'),
  (365 * _day, 'a year'),
];

/// Turning on terminals and the rest later, by `remote.loosen` in a machine's
/// config.
const _later = [
  (
    'auto',
    'At once',
    'You, and whoever may change this fleet\'s settings, can turn them on for all of these machines.',
  ),
  ('wait', 'A day later', 'The same, but it counts a day later: time to stop it if it wasn\'t one of you.'),
  ('machine', 'Never', 'Somebody has to turn them on at each computer.'),
];

/// On a fleet's page, for who may add machines there.
class SetupFilesBlock extends StatefulWidget {
  const SetupFilesBlock(
    this.fleet, {
    super.key,
    required this.id,
    required this.client,
    required this.busy,
    required this.onChange,
    required this.onChanged,
  });

  final Fleet fleet;
  final String id;
  final Client client;
  final bool busy;
  final MakeChange onChange;

  /// The list has one more.
  final Future<void> Function() onChanged;

  @override
  State<SetupFilesBlock> createState() => _SetupFilesBlockState();
}

class _SetupFilesBlockState extends State<SetupFilesBlock> {
  final _name = TextEditingController(), _machines = TextEditingController();
  bool _open = false, _working = false, _saved = false;
  int _seconds = 30 * _day;

  /// Not chosen for anyone: it can't be widened later without going to each.
  String? _loosen;
  Profile _profile = profiles.first;
  SetupFile? _file;
  String? _error;

  @override
  void initState() {
    super.initState();
    for (final text in [_name, _machines]) {
      text.addListener(() => setState(() {}));
    }
  }

  @override
  void dispose() {
    _name.dispose();
    _machines.dispose();
    super.dispose();
  }

  bool get _busy => widget.busy || _working;
  int get _most => int.tryParse(_machines.text.trim()) ?? 0;
  bool get _ready => !_busy && _name.text.trim().isNotEmpty && _most >= 1 && _loosen != null;

  void _start() => setState(() {
    _name.clear();
    _machines.clear();
    _seconds = 30 * _day;
    _loosen = _error = null;
    _profile = profiles.first;
    _open = true;
  });

  Future<void> _make() async {
    if (!_ready) return;
    setState(() {
      _working = true;
      _error = null;
    });
    try {
      final own = ownOf(_profile, await recommendedBy(widget.client));
      if (!mounted) return;
      final file = await confirmed(
        context,
        widget.client,
        () => widget.client.newSetupFile(
          fleet: widget.fleet.id,
          into: widget.id,
          name: _name.text.trim(),
          machines: _most,
          until: unixSeconds() + _seconds,
          settings: {...own, 'remote.loosen': _loosen!},
          relay: relayHost(widget.client),
        ),
      );
      if (file == null) return;
      await widget.onChanged();
      if (!mounted) return;
      setState(() {
        _file = file;
        _open = _saved = false;
      });
    } catch (error) {
      if (mounted) setState(() => _error = describe(error));
    } finally {
      if (mounted) setState(() => _working = false);
    }
  }

  Future<void> _save(SetupFile file) async {
    setState(() => _error = null);
    try {
      final saved = await saveText(widget.client, setupFileName(relayHost(widget.client)), file.text);
      if (mounted && saved) setState(() => _saved = true);
    } catch (error) {
      if (mounted) setState(() => _error = describe(error));
    }
  }

  @override
  Widget build(BuildContext context) {
    final keys = [
      for (final key in widget.fleet.keys)
        if (key.into == widget.id) key,
    ]..sort((a, b) => b.until.compareTo(a.until));
    return Block(
      'Setup files for many machines',
      children: [
        if (keys.isEmpty && !_open && _file == null)
          const Text('None. One file adds many machines, for a deployment tool or an image.', style: _quiet),
        for (final key in keys) _key(key),
        if (keys.any((key) => key.works)) const Prose('Stopping one leaves the machines it added where they are.'),
        if (_open) ..._form(),
        if (_file case final file?) ..._made(file),
        if (_error case final error?) ErrorNote(error),
        if (!_open && _file == null) HawkButton('New file', onPressed: _busy ? null : _start),
      ],
    );
  }

  Widget _key(FleetKey key) {
    final now = unixSeconds();
    final why = key.used >= key.machines
        ? 'Used up'
        : key.until <= now
        ? 'Over'
        : 'Its maker may no longer add machines';
    return Row(
      spacing: 12,
      children: [
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            spacing: 2,
            children: [
              Wrap(
                spacing: 8,
                crossAxisAlignment: WrapCrossAlignment.center,
                children: [
                  Text(key.name, style: const TextStyle(fontWeight: FontWeight.w500)),
                  if (!key.works) Tag(why, tone: Hawk.warn),
                ],
              ),
              Text(
                '${key.used} of ${counted(key.machines, 'machine')}, until ${formatTime(key.until)}, by '
                '${key.by == widget.fleet.me ? 'you' : key.byAddress}',
                style: _quiet,
              ),
            ],
          ),
        ),
        ConfirmButton(
          key.works ? 'Stop' : 'Remove',
          small: true,
          confirm: key.works ? 'Stop ${key.name}?' : 'Remove ${key.name}?',
          onConfirm: _busy ? null : () => unawaited(widget.onChange('remove-key', [('id', key.id)])),
        ),
      ],
    );
  }

  List<Widget> _form() => [
    ConstrainedBox(
      constraints: const BoxConstraints(maxWidth: 420),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: 10,
        children: [
          Field(label: 'Name', hint: 'Laptops, January', controller: _name, autofocus: true, onSubmitted: _make),
          Field(
            label: 'Machines, at most',
            hint: '500',
            controller: _machines,
            keyboard: TextInputType.number,
            last: true,
            onSubmitted: _make,
          ),
          const Label('Works for'),
          Select<int>(
            label: 'Works for',
            options: _howLong,
            value: _seconds,
            onChanged: _busy ? null : (seconds) => setState(() => _seconds = seconds),
          ),
        ],
      ),
    ),
    const Label('What they\'re for'),
    ProfilePicker(value: _profile, onPick: _busy ? null : (profile) => setState(() => _profile = profile)),
    const Label('Turning on terminals, files and the rest later, for all of them from here'),
    Segmented<String?>(
      options: [for (final (value, name, _) in _later) (value, name)],
      value: _loosen,
      onChanged: _busy ? null : (value) => setState(() => _loosen = value),
    ),
    Prose(
      _later.where((one) => one.$1 == _loosen).firstOrNull?.$3 ?? 'What\'s off at the start can be turned on later. Choose now: with "Never", changing it later means going to each computer.',
    ),
    Said(
      'Whoever has the file can add a machine to ${widget.fleet.nameOf(widget.id)}, and see from there who is in the '
      'fleet. It can\'t be used to see or control the others.',
    ),
    Wrap(
      spacing: 8,
      runSpacing: 8,
      children: [
        HawkButton(_busy ? 'Signing…' : 'Make the file', look: Look.primary, onPressed: _ready ? _make : null),
        HawkButton('Cancel', look: Look.ghost, onPressed: _busy ? null : () => setState(() => _open = false)),
      ],
    ),
  ];

  List<Widget> _made(SetupFile file) {
    final name = setupFileName(relayHost(widget.client));
    return [
      if (file.made == Made.proposed) const Said('It works once somebody else agrees to it.'),
      const Prose(
        'The file is ready. Save it now: it can\'t be shown again. Keep it where only those who set up computers can read '
        'it, and stop it here when they\'re done.',
      ),
      Row(
        spacing: 10,
        children: [
          HawkButton('Save the setup file', look: Look.primary, onPressed: () => _save(file)),
          if (_saved) const Tag('Saved', tone: Hawk.ok),
        ],
      ),
      const Prose(
        'On each computer, with the file in the same folder, as an administrator. Running it again changes nothing on one '
        'that\'s in the fleet already:',
      ),
      Copyable('hawk-setup install agent --setup-file $name', name: 'command for Windows'),
      const Prose('On Linux:'),
      Copyable('sudo ./hawk-setup install agent --setup-file $name', name: 'command for Linux'),
      const Prose('They show up in the fleet by themselves, with nothing to approve.'),
      HawkButton('Done', onPressed: () => setState(() => _file = null)),
    ];
  }
}

const _quiet = TextStyle(color: Hawk.fg2);
