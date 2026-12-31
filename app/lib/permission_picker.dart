import 'package:material_ui/material_ui.dart';

import 'accounts.dart';
import 'controls.dart';
import 'permissions.dart';
import 'theme.dart';
import 'widgets.dart';

/// What someone may do on a machine: one of a few ready-made sets, in plain
/// words, or a tick for each thing. As in dashboard/src/pages/PermissionPicker.tsx.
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

  /// The ticks were asked for, while it's still what a set has, or nothing.
  bool _own = false;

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

  void _pick(List<String> set) {
    setState(() => _own = false);
    onChanged(set);
  }

  void _remove(String name) {
    setState(() => _added.remove(name));
    onChanged(withoutAccount(value, name));
  }

  @override
  Widget build(BuildContext context) {
    final fits = widget.fits;
    final accounts = accountSections({...accountsIn(value), ..._added}.toList()..sort(), fits);
    final all = setsFor(fits);
    final chosen = all.where((set) => same(value, set.$2)).firstOrNull?.$1;
    final custom = _own || (chosen == null && value.isNotEmpty);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: 14,
      children: [
        Levels(
          options: [
            for (final (name, set) in all)
              (name: name, hint: setHints[name]!, onPick: set.every(_canGive) ? () => _pick(set) : null),
            (
              name: 'Custom',
              hint: 'Choose each thing, and as which of the computer\'s accounts',
              onPick: () => setState(() => _own = true),
            ),
          ],
          chosen: custom ? 'Custom' : chosen,
        ),
        if (custom) ...[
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

/// One of a few, each with what it means.
class Levels extends StatelessWidget {
  const Levels({super.key, required this.options, required this.chosen});

  /// Without [onPick] it can't be.
  final List<({String name, String hint, VoidCallback? onPick})> options;
  final String? chosen;

  @override
  Widget build(BuildContext context) => Align(
    alignment: Alignment.centerLeft,
    child: Container(
      constraints: const BoxConstraints(maxWidth: 560),
      decoration: BoxDecoration(border: Border.all(color: Hawk.line)),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [for (final (index, option) in options.indexed) _option(option, first: index == 0)],
      ),
    ),
  );

  Widget _option(({String name, String hint, VoidCallback? onPick}) option, {required bool first}) {
    final (:name, :hint, :onPick) = option;
    final on = name == chosen;
    return Semantics(
      checked: on,
      inMutuallyExclusiveGroup: true,
      enabled: onPick != null,
      child: Material(
        color: on ? Hawk.raise : Colors.transparent,
        child: InkWell(
          onTap: onPick,
          child: Container(
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
            decoration: BoxDecoration(
              border: Border(
                top: first ? BorderSide.none : Hawk.hairline,
                left: BorderSide(color: on ? Hawk.fg : Colors.transparent, width: 2),
              ),
            ),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              spacing: 10,
              children: [
                Padding(
                  padding: const EdgeInsets.only(top: 3),
                  child: Container(
                    width: 13,
                    height: 13,
                    padding: const EdgeInsets.all(3),
                    decoration: BoxDecoration(
                      shape: BoxShape.circle,
                      border: Border.all(color: on ? Hawk.fg : Hawk.lineStrong),
                    ),
                    child: on
                        ? const DecoratedBox(
                            decoration: BoxDecoration(shape: BoxShape.circle, color: Hawk.fg),
                          )
                        : null,
                  ),
                ),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        name,
                        style: TextStyle(fontWeight: FontWeight.w500, color: onPick == null ? Hawk.fg3 : Hawk.fg),
                      ),
                      Text(
                        onPick == null ? 'That\'s more than you have yourself' : hint,
                        style: const TextStyle(fontSize: 11.5, color: Hawk.fg3),
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
