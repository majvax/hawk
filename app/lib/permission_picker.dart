import 'package:material_ui/material_ui.dart';

import 'accounts.dart';
import 'controls.dart';
import 'permissions.dart';
import 'theme.dart';
import 'widgets.dart';

/// What someone may do on a machine: a ready-made set to start from, and a
/// tick for each thing. As in dashboard/src/pages/PermissionPicker.tsx.
class PermissionPicker extends StatefulWidget {
  const PermissionPicker({
    super.key,
    required this.value,
    required this.fits,
    required this.onChanged,
    this.most,
    this.wide = false,
  });

  final List<String> value;

  /// Whether the machine has a part: what's about the others isn't shown.
  final bool Function(String part) fits;
  final ValueChanged<List<String>> onChanged;

  /// What whoever gives it has: nobody gives more. Everything, if left out.
  final List<String>? most;

  /// For a fleet, and not one machine.
  final bool wide;

  @override
  State<PermissionPicker> createState() => _PermissionPickerState();
}

class _PermissionPickerState extends State<PermissionPicker> {
  final _name = TextEditingController();

  /// Accounts with nothing ticked yet, perhaps.
  final _added = <String>{};
  String? _problem;

  List<String> get value => widget.value;
  ValueChanged<List<String>> get onChanged => widget.onChanged;

  bool _canGive(String permission) => widget.most == null || has(widget.most!, permission);

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  void _add() {
    final name = _name.text.trim();
    if (name.isEmpty) return;
    setState(() {
      _problem = nameProblem(name);
      if (_problem != null) return;
      _added.add(name);
      _name.clear();
    });
  }

  void _remove(String name) {
    setState(() => _added.remove(name));
    onChanged(withoutAccount(value, name));
  }

  @override
  Widget build(BuildContext context) {
    final fits = widget.fits;
    final accounts = accountSections({...accountsIn(value), ..._added}.toList()..sort(), fits);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: 14,
      children: [
        Wrap(
          spacing: 6,
          runSpacing: 6,
          children: [
            for (final (name, set) in setsFor(fits))
              if (set.every(_canGive))
                Semantics(
                  selected: same(value, set),
                  child: HawkButton(
                    name,
                    small: true,
                    look: same(value, set) ? Look.primary : Look.plain,
                    onPressed: () => onChanged(set),
                  ),
                ),
          ],
        ),
        _columns([
          for (final section in sectionsFor(fits, wide: widget.wide))
            [Label(section.name), for (final tick in section.ticks) _tick(tick)],
        ]),
        if (accounts.isNotEmpty) ...[
          const Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            spacing: 4,
            children: [
              Label('As the computer\'s accounts'),
              Text(
                'Terminals, scripts and files are always somebody\'s on the machine. On a server, where nobody is signed '
                'in, name the account.',
                style: _hint,
              ),
            ],
          ),
          _columns([
            for (final section in accounts)
              [
                Label(section.name),
                Text(section.hint, style: _hint),
                for (final tick in section.ticks) _tick(tick),
                if (accountName(section.whose) case final name?)
                  HawkButton('Remove $name', small: true, look: Look.ghost, onPressed: () => _remove(name)),
              ],
          ]),
          Align(
            alignment: Alignment.centerLeft,
            child: AccountEntry(controller: _name, button: 'Add', onDone: _add),
          ),
          if (_problem case final problem?) Text(problem, style: const TextStyle(color: Hawk.warn)),
        ],
      ],
    );
  }

  static const _hint = TextStyle(fontSize: 11.5, color: Hawk.fg3);

  Widget _columns(List<List<Widget>> sections) => LayoutBuilder(
    builder: (context, box) {
      final columns = (box.maxWidth / 300).floor().clamp(1, 3);
      return Wrap(
        spacing: 18,
        runSpacing: 14,
        children: [
          for (final section in sections)
            SizedBox(
              width: (box.maxWidth - 18 * (columns - 1)) / columns,
              child: Column(crossAxisAlignment: CrossAxisAlignment.start, spacing: 4, children: section),
            ),
        ],
      );
    },
  );

  Widget _tick(Tick tick) => Check(
    tick.label,
    hint: tick.hint,
    value: has(value, tick.id),
    // It's in "any account" then, and goes with that.
    onChanged: implied(value, tick.id) || (!has(value, tick.id) && !_canGive(tick.id))
        ? null
        : (on) => onChanged(ticked(value, tick.id, on: on)),
  );
}
