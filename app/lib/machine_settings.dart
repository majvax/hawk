import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'account.dart';
import 'add_machine.dart';
import 'controls.dart';
import 'enrollment.dart';
import 'groups.dart';
import 'kept.dart';
import 'machine_alerts.dart';
import 'machine_config.dart';
import 'main.dart';
import 'permissions.dart' hide Section;
import 'plain_settings.dart';
import 'profile_picker.dart';
import 'recommended.dart';
import 'relay.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

/// A machine that isn't in a fleet yet: everyone trusts what it signs only
/// through its fleet's list, and it lets nobody in before it's there. As in
/// dashboard/src/pages/MachineAccess.tsx.
class NewMachine extends StatefulWidget {
  const NewMachine({super.key, required this.client, required this.machine, this.check});

  final Client client;
  final Machine machine;
  final KeyCheck? check;

  @override
  State<NewMachine> createState() => _NewMachineState();
}

class _NewMachineState extends State<NewMachine> with Asking {
  /// Where it can go when its code was made elsewhere, by path, and what's
  /// chosen.
  List<({String id, String path})> _places = const [];
  String? _into;

  @override
  Client get client => widget.client;
  Machine get _machine => widget.machine;

  @override
  void initState() {
    super.initState();
    unawaited(_look());
  }

  Future<void> _look() async {
    if (widget.check != null || _machine.enrollFleet == null) return;
    try {
      final all = (await client.fleets()).all;
      final fleet = all.where((fleet) => fleet.id == _machine.enrollFleet).firstOrNull;
      if (!mounted || fleet == null) return;
      setState(() {
        _places = [
          for (final node in fleet.tree)
            if (fleet.may('fleet:${node.id}', 'machines.add')) (id: node.id, path: fleet.pathOf(node.id)),
        ];
        _into = _places.firstOrNull?.id;
      });
    } catch (failure) {
      if (mounted) setState(() => error = describe(failure));
    }
  }

  /// Where its code was for, if it was made here, or what's chosen. What comes
  /// of it is in the machine list that follows.
  void _add(String key) {
    final made = switch (_machine.enrollCode) {
      final hash? => kept.code(hash),
      null => null,
    };
    final (fleet, into) = made == null ? (_machine.enrollFleet, _into) : (made.fleet, made.into);
    if (fleet == null || into == null) {
      return setState(() => error = 'You may not add machines to the fleet its code was for.');
    }
    unawaited(doing(() => client.addMachine(fleet: fleet, into: into, machine: _machine.id, key: key)));
  }

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      if (_machine.publicKey case final key?)
        Padding(
          padding: const EdgeInsets.fromLTRB(14, 14, 14, 0),
          child: Block(
            'End-to-end encryption',
            children: [
              const Label('Machine key'),
              SelectableText(client.fingerprint(key: key), style: Hawk.mono),
              ..._adding(key),
              if (error case final error?) ErrorNote(error),
            ],
          ),
        ),
      Section(
        'This machine',
        children: [_Remove(client: client, machine: _machine)],
      ),
    ],
  );

  List<Widget> _adding(String key) => switch (widget.check) {
    KeyCheck.mismatch => const [ErrorNote(mismatchWarning)],
    KeyCheck.matches => [
      const Prose(
        'It\'s the machine that used your enrollment code. Adding it to the fleet takes a fresh code from your '
        'authenticator; until then nobody has access, you included.',
      ),
      HawkButton('Add it', look: Look.primary, onPressed: busy ? null : () => _add(key)),
    ],
    _ => [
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
      HawkButton('The fingerprints match: add it', onPressed: busy ? null : () => _add(key)),
    ],
  };
}

/// What there is to save of a machine's settings, for the bar below its page:
/// that stays in sight, however far down the page goes.
typedef Unsaved = ({
  int changes,
  bool invalid,
  bool saving,
  String? failure,
  String? done,
  VoidCallback onSave,
  VoidCallback onDiscard,
});

class SaveBar extends StatelessWidget {
  const SaveBar(this.unsaved, {super.key});

  final Unsaved unsaved;

  @override
  Widget build(BuildContext context) {
    final (:changes, :invalid, :saving, :failure, :done, :onSave, :onDiscard) = unsaved;
    final text =
        failure ??
        done ??
        (invalid
            ? 'One of them can\'t be saved as it is.'
            : '${changes == 1 ? 'One change' : '$changes changes'}, not saved yet.');
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
      decoration: const BoxDecoration(
        color: Hawk.rail,
        border: Border(top: Hawk.hairline),
      ),
      child: Row(
        spacing: 8,
        children: [
          Expanded(
            child: Text(
              text,
              style: TextStyle(
                color: failure != null || invalid
                    ? Hawk.warn
                    : done != null
                    ? Hawk.ok
                    : null,
              ),
            ),
          ),
          if (changes > 0) ...[
            HawkButton('Discard', look: Look.ghost, onPressed: saving ? null : onDiscard),
            HawkButton(saving ? 'Saving…' : 'Save', look: Look.primary, onPressed: invalid || saving ? null : onSave),
          ],
        ],
      ),
    );
  }
}

/// What the machine was last told, once it has it.
class Saved {
  const Saved({required this.restart});

  /// Some of it counts when its agent next starts.
  final bool restart;
}

/// A machine's settings, as in dashboard/src/pages/MachineSettings.tsx: the few
/// that matter first, in plain words and marked with who decides them, and the
/// rest under Advanced, as its config file has them. The machine describes
/// each and checks every change itself.
class MachineSettings extends StatefulWidget {
  const MachineSettings({
    super.key,
    required this.client,
    required this.machine,
    required this.config,
    required this.note,
    required this.byRelay,
    required this.alerts,
    required this.saving,
    required this.saved,
    required this.failure,
    required this.onSave,
    required this.onAlerts,
    required this.unsaved,
  });

  final Client client;
  final Machine machine;

  /// Null until the machine has told; [note] says why not.
  final MachineConfig? config;
  final Widget? note;

  /// What the relay recommends on top of Hawk.
  final Map<String, String> byRelay;

  /// Those the machine checks itself, once it has told.
  final MachineAlerts? alerts;

  /// The last change waits for its answer.
  final bool saving;
  final Saved? saved;
  final String? failure;
  final ValueChanged<Map<String, Object?>> onSave;

  /// To the alerts; null while they show, and this doesn't.
  final VoidCallback? onAlerts;
  final ValueNotifier<Unsaved?> unsaved;

  @override
  State<MachineSettings> createState() => _MachineSettingsState();
}

class _MachineSettingsState extends State<MachineSettings> {
  final _draft = <String, Object?>{};
  final _typed = <String, TextEditingController>{};
  bool _advanced = false;

  /// What it was last said to be for.
  Profile? _picked;

  /// Something was changed since the last save.
  bool _touched = false;

  Machine get _machine => widget.machine;
  MachineConfig? get _config => widget.config;
  bool get _editable => _machine.may('config.change') && (_config?.writable ?? false) && !widget.saving;

  @override
  void didUpdateWidget(MachineSettings old) {
    super.didUpdateWidget(old);
    // A change that was refused stays, to be put right.
    if (widget.saved != null && old.saved != widget.saved) {
      _discard();
      _touched = false;
    }
  }

  @override
  void dispose() {
    for (final field in _typed.values) {
      field.dispose();
    }
    super.dispose();
  }

  void _discard() {
    _draft.clear();
    for (final setting in _config?.settings ?? const <Setting>[]) {
      _typed[setting.key]?.text = '${setting.value}';
    }
  }

  void _set(Setting setting, Object? value) => setState(() {
    _draft[setting.key] = value;
    _touched = true;
  });

  void _tell(Map<String, Object?> changes) {
    final config = _config;
    final failure = widget.failure ?? ((config?.settings.isEmpty ?? true) ? null : _said(config!.error));
    final done = widget.saved == null || _touched || changes.isNotEmpty
        ? null
        : 'Saved on the machine.${widget.saved!.restart ? ' What\'s marked "after restart" counts when its agent next '
                    'starts.' : ''}';
    final Unsaved? now = changes.isEmpty && failure == null && done == null
        ? null
        : (
            changes: changes.length,
            invalid: config!.settings.any(
              (setting) => changes.containsKey(setting.key) && setting.problemWith(changes[setting.key]) != null,
            ),
            saving: widget.saving,
            failure: failure,
            done: done,
            onSave: () => widget.onSave(changes),
            onDiscard: () => setState(_discard),
          );
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) widget.unsaved.value = now;
    });
  }

  static String? _said(String text) => text.isEmpty ? null : text;

  @override
  Widget build(BuildContext context) {
    final config = _config;
    final settings = config?.settings ?? const <Setting>[];
    final changes = config?.changes(_draft) ?? const <String, Object?>{};
    _tell(changes);
    List<Widget> rows(List<PlainSetting> plain) => [
      for (final (one, setting) in shownOf(plain, settings, _draft)) _plainRow(one, setting, changes),
    ];
    final (lets, decide, update) = (rows(allows), rows(decides), rows(updates));
    final hears = _machine.mine || (_machine.hasMetrics && _machine.may('alerts.see'));
    final about = [
      'To anyone with access, whatever their share says.',
      if (config != null && !config.writable) 'You can see these, not change them.',
      if (settings.any((one) => one.fleet != null)) 'What a fleet sets is changed on the Fleets page.',
    ].join(' ');
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (widget.note case final note?) Section('What it allows', children: [note]),
        if (config != null && settings.isEmpty && config.error.isNotEmpty)
          Padding(padding: const EdgeInsets.all(14), child: ErrorNote(config.error)),
        if (lets.isNotEmpty && config!.writable && _machine.may('config.change'))
          Section(
            'What it\'s for',
            about: 'Fills in the settings below, to look at before you save.',
            children: [_profile(settings)],
          ),
        if (lets.isNotEmpty) Section('What it allows', about: about, children: lets),
        if (decide.isNotEmpty)
          Section(
            'Changes from afar',
            about: 'With nobody at the machine. Making one of these stricter can only be undone there.',
            children: decide,
          ),
        if (hears)
          Section(
            'Alerts',
            about: 'Told whether or not an app is open.',
            children: [
              _AlertsRow(
                // They may have changed by the time it's back.
                key: ValueKey(widget.onAlerts == null),
                client: widget.client,
                machine: _machine,
                alerts: widget.alerts,
                onOpen: widget.onAlerts,
              ),
            ],
          ),
        if (update.isNotEmpty)
          Section(
            'Updates',
            about: [
              if (_machine.version case final version?) 'It has Hawk $version.',
              if (_machine.update case final update?) '$update is out.',
            ].join(' '),
            children: update,
          ),
        Section(
          'This machine',
          children: [
            if (_machine.may('machine.rename')) _Name(client: widget.client, machine: _machine),
            _Key(client: widget.client, machine: _machine),
            if (_machine.may('machines.remove')) _Remove(client: widget.client, machine: _machine),
          ],
        ),
        if (settings.isNotEmpty) ..._rest(config!, changes),
      ],
    );
  }

  /// One that can't be had from here in full stays chosen for as long as what
  /// it did fill in is there, and says what it left.
  Widget _profile(List<Setting> settings) {
    final picked = _picked;
    final got = picked == null ? null : filled(picked, settings, widget.byRelay);
    final stands =
        got != null &&
        settings.every((one) => !got.draft.containsKey(one.key) || got.draft[one.key] == valueIn(_draft, one));
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      spacing: 8,
      children: [
        ProfilePicker(
          value: stands ? picked : profileIn(settings, _draft, widget.byRelay),
          onPick: _editable
              ? (profile) => setState(() {
                  _picked = profile;
                  _draft.addAll(filled(profile, settings, widget.byRelay).draft);
                  _touched = true;
                })
              : null,
        ),
        if (stands && got.left.isNotEmpty)
          Text(
            'These can\'t be changed to fit it from here: ${got.left.join(', ')}. Each says below who can.',
            style: const TextStyle(fontSize: 12, height: 1.5, color: Hawk.warn),
          ),
      ],
    );
  }

  Widget _plainRow(PlainSetting plain, Setting setting, Map<String, Object?> changes) {
    final options = optionsOf(plain, setting);
    final settings = _config!.settings;
    return SettingRow(
      plain.label,
      hint: plain.hint,
      changed: changes.containsKey(setting.key),
      notes: [
        ?decidedBy(settings, setting, writable: _config!.writable),
        ?warningOf(settings, setting, _draft, widget.byRelay),
      ],
      child: Segmented<String>.snug(
        label: plain.label,
        options: [for (final one in options) (one.value, one.name)],
        value: '${valueIn(_draft, setting)}',
        refused: {
          for (final one in options)
            if (one.refused) one.value,
        },
        onChanged: _editable && !setting.fixed ? (value) => _set(setting, fromText(setting, value)) : null,
      ),
    );
  }

  /// The rest of its config file, by its own names.
  List<Widget> _rest(MachineConfig config, Map<String, Object?> changes) {
    final settings = advancedOf(config.settings);
    // What's changed there stays in sight.
    final open = _advanced || settings.any((one) => changes.containsKey(one.key));
    final tables = <String, List<Setting>>{};
    for (final setting in settings) {
      tables.putIfAbsent(setting.table, () => []).add(setting);
    }
    return [
      Padding(
        padding: const EdgeInsets.all(14),
        child: Wrap(
          spacing: 12,
          runSpacing: 8,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            HawkButton('Advanced', onPressed: () => setState(() => _advanced = !open)),
            Text('${settings.length} more, as in its config file', style: const TextStyle(color: Hawk.fg2)),
          ],
        ),
      ),
      if (open)
        Padding(
          padding: const EdgeInsets.fromLTRB(14, 6, 14, 14),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              for (final MapEntry(key: table, value: some) in tables.entries)
                Block(
                  table,
                  children: [for (final setting in some) _row(setting, changed: changes.containsKey(setting.key))],
                ),
              Block('The machine\'s ID', children: [SelectableText(_machine.id, style: Hawk.mono)]),
            ],
          ),
        ),
    ];
  }

  Widget _row(Setting setting, {required bool changed}) {
    final config = _config!;
    final value = valueIn(_draft, setting);
    final problem = changed ? setting.problemWith(value) : null;
    final lasting = changed && problem == null && setting.oneWay(value);
    final decided = decidedBy(config.settings, setting, writable: config.writable);
    final name = Wrap(
      spacing: 8,
      runSpacing: 4,
      crossAxisAlignment: WrapCrossAlignment.center,
      children: [
        Text(setting.name, style: Hawk.mono),
        if (changed) Tag('Changed', tone: Hawk.accent),
        if (!setting.live)
          const Tooltip(
            message: 'Takes effect when the machine\'s agent next starts',
            child: Tag('After restart', tone: Hawk.idle),
          ),
      ],
    );
    final about = Text(
      [
        lasting
            ? 'From here you can\'t set it back to ${setting.describe(setting.value)}.'
            : problem ?? '${setting.description} Default: ${setting.describe(setting.standard)}.'.trim(),
        if (decided != null) '$decided.',
      ].join('\n'),
      style: TextStyle(fontSize: 12, height: 1.45, color: problem == null && !lasting ? Hawk.fg2 : Hawk.warn),
    );
    final control = _control(setting, value, enabled: _editable && !setting.fixed);
    return Container(
      width: double.infinity,
      padding: const EdgeInsets.only(top: 10),
      decoration: const BoxDecoration(border: Border(top: Hawk.hairline)),
      child: LayoutBuilder(
        builder: (context, box) => box.maxWidth < 700
            ? Column(crossAxisAlignment: CrossAxisAlignment.start, spacing: 8, children: [name, control, about])
            : Row(
                spacing: 14,
                children: [
                  SizedBox(width: 220, child: name),
                  SizedBox(
                    width: 220,
                    child: Align(alignment: Alignment.centerLeft, child: control),
                  ),
                  Expanded(child: about),
                ],
              ),
      ),
    );
  }

  Widget _control(Setting setting, Object? value, {required bool enabled}) {
    switch (setting.type) {
      case SettingType.boolean:
        return Check(
          value == true ? 'On' : 'Off',
          label: setting.key,
          value: value == true,
          onChanged: enabled ? (on) => _set(setting, on) : null,
        );
      case SettingType.choice:
        final now = '$value';
        return Select<String>(
          label: setting.key,
          options: [
            // One the file leaves out, or that isn't on the list, still shows.
            if (!setting.choices.contains(now)) (now, now.isEmpty ? '(not set)' : now),
            for (final choice in setting.choices)
              if (choice == setting.value || !setting.refused.contains(choice)) (choice, choice),
          ],
          value: now,
          onChanged: enabled ? (choice) => _set(setting, choice) : null,
        );
      case SettingType.integer || SettingType.text:
        final number = setting.type == SettingType.integer;
        return Entry(
          controller: _typed.putIfAbsent(setting.key, () => TextEditingController(text: '${setting.value}')),
          label: setting.key,
          keyboard: number ? TextInputType.number : null,
          onChanged: enabled ? (text) => _set(setting, number ? int.tryParse(text.trim()) : text) : null,
          enabled: enabled,
        );
    }
  }
}

/// What it is, what's to say of it below, and its control beside.
class SettingRow extends StatelessWidget {
  const SettingRow(
    this.label, {
    super.key,
    required this.hint,
    this.notes = const [],
    this.changed = false,
    required this.child,
  });

  final String label;
  final String hint;

  /// To heed.
  final List<String> notes;
  final bool changed;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    const small = TextStyle(fontSize: 12, height: 1.45, color: Hawk.fg2);
    final text = Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      spacing: 3,
      children: [
        Row(
          spacing: 8,
          children: [
            Flexible(child: Text(label)),
            if (changed) Tag('Changed', tone: Hawk.accent),
          ],
        ),
        Text(hint, style: small),
        for (final note in notes) Text(note, style: small.copyWith(color: Hawk.warn)),
      ],
    );
    return LayoutBuilder(
      builder: (context, box) => box.maxWidth < 560
          ? Column(crossAxisAlignment: CrossAxisAlignment.start, spacing: 8, children: [text, child])
          : Row(
              spacing: 24,
              children: [
                Expanded(child: text),
                child,
              ],
            ),
    );
  }
}

class _AlertsRow extends StatefulWidget {
  const _AlertsRow({
    super.key,
    required this.client,
    required this.machine,
    required this.alerts,
    required this.onOpen,
  });

  final Client client;
  final Machine machine;
  final MachineAlerts? alerts;
  final VoidCallback? onOpen;

  @override
  State<_AlertsRow> createState() => _AlertsRowState();
}

class _AlertsRowState extends State<_AlertsRow> {
  /// The relay's own: that it's offline.
  Json? _offline;

  @override
  void initState() {
    super.initState();
    if (widget.machine.mine) unawaited(_load());
  }

  Future<void> _load() async {
    try {
      final rule = await widget.client.get('/api/machines/${Uri.encodeComponent(widget.machine.id)}/offline-alert');
      if (mounted && rule is Json) setState(() => _offline = rule);
    } on RelayError {
      // An older one has none.
    }
  }

  @override
  Widget build(BuildContext context) {
    final mine = widget.machine.mine;
    final text = rulesText(_offline, widget.alerts, owner: mine);
    return SettingRow(
      mine ? 'Tell me when' : 'Its owner is told when',
      hint: text.isNotEmpty
          ? text
          : widget.alerts == null
          ? 'Not known until it\'s connected'
          : 'Nothing yet',
      child: HawkButton(mine || widget.machine.may('alerts.change') ? 'Change' : 'See', onPressed: widget.onOpen),
    );
  }
}

class _Name extends StatefulWidget {
  const _Name({required this.client, required this.machine});

  final Client client;
  final Machine machine;

  @override
  State<_Name> createState() => _NameState();
}

class _NameState extends State<_Name> with Asking {
  late final _name = TextEditingController(text: widget.machine.name)..addListener(() => setState(() {}));

  @override
  Client get client => widget.client;

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final name = _name.text.trim();
    final same = name.isEmpty || name == widget.machine.name;
    void rename() {
      if (same || busy) return;
      unawaited(sending('PATCH', '/api/machines/${Uri.encodeComponent(widget.machine.id)}', {'name': name}));
    }

    return SettingRow(
      'Name',
      hint: 'As it\'s listed here. On its network it\'s ${widget.machine.hostname}.',
      notes: [?error],
      child: Row(
        mainAxisSize: MainAxisSize.min,
        spacing: 8,
        children: [
          SizedBox(
            width: 200,
            child: Entry(controller: _name, label: 'Name', onSubmitted: (_) => rename()),
          ),
          HawkButton('Rename', onPressed: same || busy ? null : rename),
        ],
      ),
    );
  }
}

/// The key it has in its fleet's list, which has the last word on it.
class _Key extends StatefulWidget {
  const _Key({required this.client, required this.machine});

  final Client client;
  final Machine machine;

  @override
  State<_Key> createState() => _KeyState();
}

class _KeyState extends State<_Key> {
  String? _listed;
  String? _error;

  @override
  void initState() {
    super.initState();
    unawaited(_look());
  }

  Future<void> _look() async {
    try {
      final key = await widget.client.machineKey(fleet: widget.machine.fleet!, machine: widget.machine.id);
      if (mounted) setState(() => _listed = key ?? '');
    } catch (error) {
      if (mounted) setState(() => _error = describe(error));
    }
  }

  @override
  Widget build(BuildContext context) => SettingRow(
    'Its key',
    hint:
        'As its fleet\'s list has it. Every connection is checked against it. '
        'Kept in: ${keyStorageName(widget.machine)}.',
    notes: [?_error],
    child: SelectableText(switch (_listed) {
      null => '…',
      '' => 'not in the list',
      final key => widget.client.fingerprint(key: key),
    }, style: Hawk.mono),
  );
}

/// Machines being removed from here: whoever does it isn't told they're gone.
final removing = <String>{};

class _Remove extends StatefulWidget {
  const _Remove({required this.client, required this.machine});

  final Client client;
  final Machine machine;

  @override
  State<_Remove> createState() => _RemoveState();
}

class _RemoveState extends State<_Remove> with Asking {
  @override
  Client get client => widget.client;

  void _remove() => unawaited(
    doing(() async {
      final Machine(:fleet, :id) = widget.machine;
      removing.add(id);
      try {
        fleet == null
            ? await client.send('DELETE', '/api/machines/${Uri.encodeComponent(id)}')
            : await client.removeMachine(fleet: fleet, machine: id);
      } catch (_) {
        removing.remove(id);
        rethrow;
      }
    }),
  );

  @override
  Widget build(BuildContext context) => SettingRow(
    'Remove it',
    hint: 'Disconnects it and ends everyone\'s access. It needs a new enrollment code to come back.',
    notes: [?error],
    child: ConfirmButton('Remove', confirm: 'Confirm removal', onConfirm: busy ? null : _remove),
  );
}

/// Where it keeps its key.
String keyStorageName(Machine machine) => switch (machine.keyStorage) {
  'tpm' => 'TPM',
  null => 'Re-enroll needed',
  _ => 'Software',
};
