import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'controls.dart';
import 'fleet_settings.dart';
import 'groups.dart';
import 'profile_picker.dart';
import 'proposals.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

/// What a fleet says of its machines' settings, to change with one signature,
/// as in dashboard/src/pages/FleetSettings.tsx.
class FleetSettingsBlock extends StatefulWidget {
  const FleetSettingsBlock({
    super.key,
    required this.client,
    required this.fleet,
    required this.id,
    required this.busy,
    required this.onSave,
  });

  final Client client;
  final Fleet fleet;
  final String id;
  final bool busy;

  /// Null if it didn't go through.
  final Future<Made?> Function(FleetSaid said) onSave;

  @override
  State<FleetSettingsBlock> createState() => _FleetSettingsBlockState();
}

class _FleetSettingsBlockState extends State<FleetSettingsBlock> {
  FleetSaid? _draft;
  Map<String, String> _byRelay = const {};

  @override
  void initState() {
    super.initState();
    unawaited(
      recommendedBy(widget.client).then((byRelay) {
        if (mounted) setState(() => _byRelay = byRelay);
      }),
    );
  }

  Future<void> _save(FleetSaid said) async {
    if (await widget.onSave(said) != null && mounted) setState(() => _draft = null);
  }

  @override
  Widget build(BuildContext context) {
    final (fleet, id) = (widget.fleet, widget.id);
    final now = saidBy(fleet.inner(id));
    final said = _draft ?? now;
    final changes = fleet.saying(id, now, said);
    final (mayChange, mayLoosen) = (fleet.may('fleet:$id', 'config.change'), fleet.may('fleet:$id', 'config.loosen'));
    final refused = loosens(said, now) && !mayLoosen;
    final unknown = others(said);
    return Block(
      'Settings',
      children: [
        const Prose(
          'For every machine in it, also those added later. What a fleet inside says counts more there, and what isn\'t '
          'set is each machine\'s own.',
        ),
        if (mayChange) ...[
          const Label('What they\'re for'),
          ProfilePicker(
            value: profileSaid(said, _byRelay),
            none: 'Each fills some of these in, to look at before you save.',
            onPick: widget.busy ? null : (profile) => setState(() => _draft = withProfile(said, profile, _byRelay)),
          ),
        ],
        for (final (:name, :settings) in fleetOptions) ...[
          Padding(
            padding: const EdgeInsets.only(top: 6),
            child: Text(name, style: const TextStyle(fontWeight: FontWeight.w500)),
          ),
          for (final option in settings) _row(option, now, said, mayChange: mayChange, mayLoosen: mayLoosen),
        ],
        if (unknown.isNotEmpty)
          Prose('Also set, by a newer Hawk: ${[for (final key in unknown) '$key = ${said[key]!.value}'].join(', ')}.'),
        if (changes.isNotEmpty)
          Container(
            width: double.infinity,
            padding: const EdgeInsets.fromLTRB(12, 8, 12, 8),
            decoration: const BoxDecoration(
              border: Border(left: BorderSide(color: Hawk.fg, width: 2)),
            ),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              spacing: 6,
              children: [
                for (final (:text, :weight) in changes)
                  Text(
                    text +
                        switch (weight) {
                          Weight.none => '',
                          Weight.looser =>
                            ' This can let people do more. Machines that keep that to themselves don\'t take it, and '
                                'those that wait do later.',
                          Weight.forGood => ' Going back takes someone at each of them.',
                        },
                    style: TextStyle(height: 1.45, color: weight == Weight.none ? Hawk.fg : Hawk.warn),
                  ),
              ],
            ),
          ),
        TakesAnother.change(
          widget.client,
          fleet,
          'settings',
          changes.isEmpty || refused ? null : [('id', id), ('settings', writeSettings(said))],
        ),
        if (refused)
          const Text(
            'Letting people do more takes “Loosen settings”, which you don\'t have here.',
            style: TextStyle(color: Hawk.warn),
          ),
        if (mayChange)
          Wrap(
            spacing: 8,
            runSpacing: 8,
            children: [
              HawkButton(
                widget.busy ? 'Signing…' : 'Save the settings',
                look: Look.primary,
                onPressed: widget.busy || changes.isEmpty || refused ? null : () => _save(said),
              ),
              HawkButton(
                'Discard',
                look: Look.ghost,
                onPressed: widget.busy || changes.isEmpty ? null : () => setState(() => _draft = null),
              ),
            ],
          ),
      ],
    );
  }

  Widget _row(FleetOption option, FleetSaid now, FleetSaid said, {required bool mayChange, required bool mayLoosen}) {
    final FleetOption(:key, :label, :values, :hint, :looser, :forGood) = option;
    final value = said[key]?.value;
    final above = widget.fleet.inherited(widget.id, key);
    final control = Select<String?>(
      label: label,
      options: [
        (null, above == null ? 'Each machine\'s own' : 'As in ${above.from}: ${valueName(key, above.value)}'),
        if (value != null && !values.any((one) => one.$1 == value)) (value, value),
        for (final (one, name) in values)
          if (one != looser || mayLoosen || one == value || one == now[key]?.value) (one, name),
      ],
      value: value,
      onChanged: mayChange && !widget.busy ? (next) => setState(() => _draft = withSetting(said, key, next)) : null,
    );
    final about = [?hint, if (forGood) 'Only someone at each machine can set it back'].join('. ');
    return Container(
      width: double.infinity,
      padding: const EdgeInsets.only(top: 8),
      decoration: const BoxDecoration(border: Border(top: Hawk.hairline)),
      child: Wrap(
        spacing: 14,
        runSpacing: 6,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: [
          SizedBox(width: 190, child: Text(label)),
          control,
          if (about.isNotEmpty) Text(about, style: const TextStyle(fontSize: 12, color: Hawk.fg2)),
        ],
      ),
    );
  }
}
