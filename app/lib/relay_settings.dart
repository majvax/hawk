import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'account.dart';
import 'controls.dart';
import 'main.dart';
import 'relay.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

const _settings = '/api/admin/settings';

/// One of the relay's settings (relay/src/settings.rs), as it tells it. The
/// relay says what there is, what each can be and what it's called.
class RelaySetting {
  const RelaySetting(this._json);

  final Json _json;

  /// "keeping.activity".
  String get id => _json['id']! as String;

  /// "Keeping".
  String get part => _json['part']! as String;
  String get label => _json['label']! as String;
  String get hint => _json['hint']! as String;
  String get value => _json['value']! as String;

  /// What it is until somebody changes it, in words.
  String get start => _json['start']! as String;
  bool get changed => _json['changed'] == true;

  /// Whether this account may change it.
  bool get may => _json['may'] == true;

  Json get _kind => _json['kind']! as Json;

  /// "switch", "choice", "number" or "networks".
  String get type => _kind['type']! as String;

  /// Of a choice: values, and what they're called.
  List<(String, String)> get options => [
    for (final option in (_kind['options'] as List? ?? const []).cast<List<Object?>>())
      (option[0]! as String, option[1]! as String),
  ];

  /// Of a number: "days".
  String get unit => _kind['unit'] as String? ?? '';

  /// Of a number: what 0 means, "No limit".
  String get zero => _kind['zero'] as String? ?? 'none';

  /// Whether a number can be that.
  bool takes(String text) {
    if (type != 'number') return true;
    final number = int.tryParse(text.trim());
    return number != null && number >= (_kind['least']! as int) && number <= (_kind['most']! as int);
  }

  /// Whether going to [to] deletes some of what's kept, so it's asked twice.
  bool deletes(String to) {
    if (part != 'Keeping' || type != 'number' || unit == 'hours') return false;
    num kept(String text) =>
        text == '0' && _kind['zero'] != null ? double.infinity : num.tryParse(text) ?? double.infinity;
    return kept(to.trim()) < kept(value);
  }
}

/// A list of addresses with one more on it.
String withAddress(String list, String address) => {
  for (final entry in list.split(','))
    if (entry.trim().isNotEmpty) entry.trim(),
  address,
}.join(', ');

/// What the relay is set to, a section for each part, as in
/// dashboard/src/pages/RelaySettings.tsx: change them together.
class RelaySettingsSections extends StatefulWidget {
  const RelaySettingsSections({super.key, required this.client, required this.onChanged, this.user});

  final Client client;

  /// For one account's limits, everyone's being what they start as.
  final int? user;

  /// One of them can change what else is on the page.
  final VoidCallback onChanged;

  @override
  State<RelaySettingsSections> createState() => _RelaySettingsSectionsState();
}

class _RelaySettingsSectionsState extends State<RelaySettingsSections> with Asking {
  Json? _all;

  bool get _own => widget.user != null;
  String get _path => _own ? '/api/admin/users/${widget.user}/limits' : _settings;
  final _typed = <String, TextEditingController>{};

  @override
  Client get client => widget.client;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  @override
  void dispose() {
    for (final one in _typed.values) {
      one.dispose();
    }
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final answer = await client.get(_path);
      if (!mounted) return;
      // An account's are a plain list.
      setState(() => _all = answer is List ? {'settings': answer} : answer as Json?);
    } catch (failure) {
      if (mounted) setState(() => error = describe(failure));
    }
  }

  /// Null for what it is until somebody changes it.
  Future<void> _set(RelaySetting setting, String? value) async {
    // What was typed stays to be put right when the relay refuses it.
    if (!await sending('PUT', _path, {setting.id: value}) || !mounted) return;
    await _load();
    if (!mounted) return;
    widget.onChanged();
    for (final now in _now) {
      if (now.id == setting.id) _typed[now.id]?.text = now.value;
    }
  }

  List<RelaySetting> get _now => [
    for (final one in (_all?['settings'] as List? ?? const []).cast<Json>()) RelaySetting(one),
  ];

  @override
  Widget build(BuildContext context) {
    final parts = (_all?['parts'] as List? ?? const []).cast<Json>();
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (error case final error?) Padding(padding: const EdgeInsets.all(14), child: ErrorNote(error)),
        if (_own)
          for (final setting in _now) Padding(padding: const EdgeInsets.only(bottom: 16), child: _setting(setting)),
        for (final part in parts)
          Section(
            part['name']! as String,
            about: part['about']! as String,
            children: [
              for (final setting in _now)
                if (setting.part == part['name']) _setting(setting),
            ],
          ),
      ],
    );
  }

  Widget _setting(RelaySetting setting) {
    final open = setting.may && !busy;
    Widget start(Widget child) => Align(alignment: Alignment.centerLeft, child: child);
    return Column(
      key: ValueKey(setting.id),
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: 6,
      children: [
        if (setting.type != 'switch') Label(setting.label),
        switch (setting.type) {
          'switch' => start(
            Check(
              setting.label,
              value: setting.value == 'on',
              onChanged: open ? (on) => _set(setting, on ? 'on' : 'off') : null,
            ),
          ),
          'choice' => start(
            Select<String>(
              label: setting.label,
              options: setting.options,
              value: setting.value,
              onChanged: open ? (value) => _set(setting, value) : null,
            ),
          ),
          _ => _field(setting, open: open),
        },
        if (setting.hint.isNotEmpty && !_own) Text(setting.hint, style: _small),
        if (setting.changed)
          Wrap(
            spacing: 8,
            runSpacing: 6,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              Text(
                _own ? 'Its own. Everyone\'s: ${setting.start}.' : 'Changed here. Before: ${setting.start}.',
                style: _small,
              ),
              if (setting.may)
                ConfirmButton(
                  _own ? 'Same as everyone' : 'Undo',
                  key: ValueKey(('undo', setting.id)),
                  confirm: 'Set it back',
                  small: true,
                  onConfirm: busy ? null : () => _set(setting, null),
                ),
            ],
          ),
      ],
    );
  }

  static const _small = TextStyle(fontSize: 11.5, color: Hawk.fg3);

  Widget _field(RelaySetting setting, {required bool open}) {
    final typed = _typed.putIfAbsent(setting.id, () => TextEditingController(text: setting.value));
    final number = setting.type == 'number';
    final address = _all?['address'] as String?;
    void save() => unawaited(_set(setting, typed.text.trim()));
    if (!setting.may) {
      final nothing = number ? '' : 'None';
      return Prose('${setting.value.isEmpty ? nothing : setting.value} ${setting.unit}'.trim());
    }
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: 8,
      children: [
        Entry(
          controller: typed,
          label: setting.label,
          hint: number ? null : 'None. For example 192.168.1.0/24, 203.0.113.9',
          keyboard: number ? TextInputType.number : TextInputType.text,
          onChanged: (_) => setState(() {}),
        ),
        if (number) Text('In ${setting.unit}.${_own ? ' 0: ${setting.zero.toLowerCase()}.' : ''}', style: _small),
        Wrap(
          spacing: 8,
          runSpacing: 8,
          children: [
            if (setting.id == 'security.dashboard-networks' && address != null && !typed.text.contains(address))
              HawkButton(
                'Add yours, $address',
                small: true,
                onPressed: () => setState(() => typed.text = withAddress(typed.text, address)),
              ),
            if (typed.text.trim() != setting.value)
              if (setting.takes(typed.text) && setting.deletes(typed.text))
                ConfirmButton(
                  'Save',
                  key: ValueKey(('save', setting.id)),
                  confirm: 'Delete what\'s over it',
                  small: true,
                  onConfirm: open ? save : null,
                )
              else
                HawkButton(
                  'Save',
                  small: true,
                  look: Look.primary,
                  onPressed: open && setting.takes(typed.text) ? save : null,
                ),
          ],
        ),
      ],
    );
  }
}
