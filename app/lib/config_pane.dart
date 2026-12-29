import 'package:material_ui/material_ui.dart';

import 'controls.dart';
import 'machine_config.dart';
import 'recommended.dart';
import 'theme.dart';
import 'widgets.dart';

/// A machine's config as a form made from what it says of itself, as in
/// dashboard/src/pages/ConfigPanel.tsx.
class ConfigPane extends StatefulWidget {
  const ConfigPane({
    super.key,
    required this.config,
    this.byRelay = const {},
    required this.editable,
    required this.saving,
    required this.onSave,
  });

  final MachineConfig config;

  /// What the relay recommends on top of Hawk.
  final Map<String, String> byRelay;
  final bool editable;

  /// The last change waits for its answer.
  final bool saving;
  final ValueChanged<Map<String, Object?>> onSave;

  @override
  State<ConfigPane> createState() => _ConfigPaneState();
}

class _ConfigPaneState extends State<ConfigPane> {
  final _draft = <String, Object?>{};
  final _typed = <String, TextEditingController>{};

  /// The last change waits for a restart, at least part of it.
  bool _needsRestart = false;

  @override
  void didUpdateWidget(ConfigPane old) {
    super.didUpdateWidget(old);
    // A change that was refused stays, to be put right.
    if (old.config != widget.config && widget.config.saved) _discard();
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
    for (final setting in widget.config.settings) {
      _typed[setting.key]?.text = '${setting.value}';
    }
  }

  void _set(Setting setting, Object? value) => setState(() => _draft[setting.key] = value);

  @override
  Widget build(BuildContext context) {
    final config = widget.config;
    final changes = config.changes(_draft);
    final invalid = config.settings.any(
      (setting) => changes.containsKey(setting.key) && setting.problemWith(changes[setting.key]) != null,
    );
    void save() {
      _needsRestart = config.settings.any((setting) => changes.containsKey(setting.key) && !setting.live);
      widget.onSave(changes);
    }

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (config.error.isNotEmpty)
          Padding(padding: const EdgeInsets.only(bottom: 16), child: ErrorNote(config.error)),
        if (config.saved && changes.isEmpty)
          Padding(
            padding: const EdgeInsets.only(bottom: 16),
            child: Text(
              'Saved on the machine.${_needsRestart ? ' What\'s marked "after restart" takes effect when its agent '
                        'next starts.' : ''}',
              style: const TextStyle(color: Hawk.ok),
            ),
          ),
        if (!config.writable && config.settings.isNotEmpty)
          const Padding(padding: EdgeInsets.only(bottom: 16), child: Prose('You can see these, not change them.')),
        if (_more() case final more when more.isNotEmpty)
          Block('More than recommended', children: [for (final one in more) _looser(one)]),
        for (final MapEntry(key: table, value: settings) in config.tables.entries)
          Block(
            table,
            children: [for (final setting in settings) _row(setting, changed: changes.containsKey(setting.key))],
          ),
        if (widget.editable)
          Wrap(
            spacing: 8,
            runSpacing: 8,
            children: [
              HawkButton(
                widget.saving
                    ? 'Saving…'
                    : changes.length > 1
                    ? 'Save ${changes.length} changes'
                    : 'Save',
                look: Look.primary,
                onPressed: changes.isEmpty || invalid || widget.saving ? null : save,
              ),
              HawkButton(
                'Discard',
                look: Look.ghost,
                onPressed: changes.isEmpty || widget.saving ? null : () => setState(_discard),
              ),
            ],
          ),
      ],
    );
  }

  /// What a fleet decides was agreed to there, so it's nothing to warn of.
  List<Looser> _more() {
    final settings = {for (final one in widget.config.settings) one.key: one};
    final now = settings.map((key, one) => MapEntry(key, '${one.value}'));
    return [
      for (final one in looserThan(now, widget.byRelay))
        if (settings[one.key]!.fleet == null) one,
    ];
  }

  /// Where it allows more than is recommended, and the way back.
  Widget _looser(Looser one) {
    final (:key, :label, :name, :opens, :recommended, :byRelay) = one;
    final setting = widget.config.settings.firstWhere((setting) => setting.key == key);
    final value = setting.type == SettingType.boolean ? recommended == 'true' : recommended;
    final can = widget.editable && !widget.saving && !setting.fixed && !setting.refused.contains(value);
    final relays = byRelay ? ' Your relay recommends “${recommendedName(key, recommended)}”.' : '';
    return Container(
      width: double.infinity,
      padding: const EdgeInsets.only(top: 10),
      decoration: const BoxDecoration(border: Border(top: Hawk.hairline)),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 6,
        children: [
          Text('$label: ${name.toLowerCase()}'),
          Text('$opens$relays', style: const TextStyle(fontSize: 12, height: 1.45, color: Hawk.fg2)),
          if (can)
            HawkButton(
              'Set to ${recommendedName(key, recommended).toLowerCase()}',
              small: true,
              onPressed: _draft[key] == value ? null : () => _set(setting, value),
            ),
        ],
      ),
    );
  }

  Widget _row(Setting setting, {required bool changed}) {
    final value = _draft.containsKey(setting.key) ? _draft[setting.key] : setting.value;
    final problem = changed ? setting.problemWith(value) : null;
    final name = Wrap(
      spacing: 8,
      runSpacing: 4,
      crossAxisAlignment: WrapCrossAlignment.center,
      children: [
        Text(setting.name, style: Hawk.mono),
        if (changed) Tag('Changed', tone: Hawk.accent),
        if (setting.locked)
          const Tooltip(
            message: 'Only someone at the machine can change this (its config\'s [locked] list)',
            child: Tag('Locked'),
          ),
        if (setting.fleet case final fleet?)
          Tooltip(message: 'Set for the whole fleet: change it on the Fleets page', child: Tag('From $fleet'))
        else if (setting.fixed && !setting.locked && widget.config.writable)
          setting.byFleet(widget.config.settings)
              ? const Tooltip(
                  message:
                      'It lets people do more. This machine waits before that counts, so it\'s set for its fleet, on the '
                      'Fleets page',
                  child: Tag('By its fleet, or there'),
                )
              : const Tooltip(
                  message:
                      'It lets people do more. That\'s for someone at the machine, or takes “Loosen settings” where the '
                      'machine has remote.loosen on auto',
                  child: Tag('Only at the machine'),
                ),
        if (!setting.live)
          const Tooltip(
            message: 'Takes effect when the machine\'s agent next starts',
            child: Tag('After restart', tone: Hawk.idle),
          ),
      ],
    );
    final lasting = changed && problem == null && setting.oneWay(value);
    final about = Text(
      lasting
          ? 'From here you can\'t set it back to ${setting.describe(setting.value)}.'
          : problem ?? '${setting.description} Default: ${setting.describe(setting.standard)}.'.trim(),
      style: TextStyle(fontSize: 12, height: 1.45, color: problem == null && !lasting ? Hawk.fg2 : Hawk.warn),
    );
    final control = _control(setting, value, enabled: widget.editable && !setting.fixed && !widget.saving);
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
