import 'package:material_ui/material_ui.dart';

import 'controls.dart';
import 'inventory.dart';
import 'metrics.dart';
import 'theme.dart';
import 'widgets.dart';

/// What a machine is made of and what's installed on it, as in the
/// dashboard's InventoryPanel.
class InventoryPane extends StatefulWidget {
  const InventoryPane({
    super.key,
    required this.inventory,
    required this.hardware,
    required this.programs,
    required this.onSave,
    this.note,
  });

  final Inventory inventory;

  /// Which of it they may see.
  final bool hardware, programs;

  /// Saves the programs on show as a spreadsheet.
  final ValueChanged<String> onSave;

  /// How the last saving went.
  final String? note;

  @override
  State<InventoryPane> createState() => _InventoryPaneState();
}

class _InventoryPaneState extends State<InventoryPane> {
  /// All of them is a lot to draw.
  static const _some = 100;

  final _filter = TextEditingController();
  ProgramKey _by = ProgramKey.name;
  bool _descending = false;
  bool _needed = false;
  bool _all = false;

  @override
  void initState() {
    super.initState();
    _filter.addListener(() => setState(() {}));
  }

  @override
  void dispose() {
    _filter.dispose();
    super.dispose();
  }

  void _sort(ProgramKey by) => setState(() {
    _descending = by == _by ? !_descending : by.most;
    _by = by;
  });

  @override
  Widget build(BuildContext context) {
    final Inventory(:programs, :more) = widget.inventory;
    final found = sortPrograms(programs, filter: _filter.text, by: _by, descending: _descending, needed: _needed);
    final shown = _all ? found : found.take(_some).toList();
    final others = programs.where((program) => program.needed).length;
    final total = programs.length - (_needed ? 0 : others);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: 12,
      children: [
        if (widget.hardware) _hardware(),
        if (widget.programs) ..._programs(programs, found, shown, others: others, total: total, more: more),
      ],
    );
  }

  List<Widget> _programs(
    List<Program> programs,
    List<Program> found,
    List<Program> shown, {
    required int others,
    required int total,
    required int more,
  }) => [
    Wrap(
      spacing: 14,
      runSpacing: 8,
      crossAxisAlignment: WrapCrossAlignment.center,
      children: [
        SizedBox(
          width: 280,
          child: Entry(controller: _filter, label: 'Filter programs', hint: 'Filter programs'),
        ),
        if (others > 0)
          Check(
            'With the $others that others need',
            value: _needed,
            onChanged: (needed) => setState(() => _needed = needed),
          ),
        Text(
          '${found.length == total ? '$total' : '${found.length} of $total'} programs',
          style: Hawk.mono.copyWith(color: Hawk.fg2),
        ),
        HawkButton('Save as CSV', onPressed: found.isEmpty ? null : () => widget.onSave(programsCsv(found))),
      ],
    ),
    if (widget.note case final note?) Text(note),
    if (more > 0)
      Text('$more more are installed than fit in the machine\'s answer.', style: const TextStyle(color: Hawk.fg2)),
    LayoutBuilder(
      builder: (context, box) {
        final wide = box.maxWidth >= 640;
        return DecoratedBox(
          decoration: BoxDecoration(border: Border.all(color: Hawk.line)),
          child: Column(
            children: [
              _header(wide: wide),
              for (final program in shown) _row(program, wide: wide),
            ],
          ),
        );
      },
    ),
    if (found.length > shown.length)
      Align(
        alignment: Alignment.centerLeft,
        child: HawkButton(
          'Show the other ${found.length - shown.length}',
          onPressed: () => setState(() => _all = true),
        ),
      ),
  ];

  Widget _hardware() => LayoutBuilder(
    builder: (context, box) {
      final facts = widget.inventory.facts;
      final columns = (box.maxWidth / 250).floor().clamp(1, 4);
      Widget fact((String, List<String>) fact) => Padding(
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          spacing: 3,
          children: [
            Label(fact.$1),
            for (final line in fact.$2) Text(line, style: Hawk.mono.copyWith(fontSize: 13)),
          ],
        ),
      );
      return Table(
        border: TableBorder.all(color: Hawk.line),
        children: [
          for (var row = 0; row < facts.length; row += columns)
            TableRow(
              children: [
                for (var at = row; at < row + columns; at++) at < facts.length ? fact(facts[at]) : const SizedBox(),
              ],
            ),
        ],
      );
    },
  );

  /// Name, version, size and day. A phone has no room for the last.
  Widget _cells({required bool wide, required Widget Function(ProgramKey) cell}) => Padding(
    padding: const EdgeInsets.symmetric(horizontal: 10),
    child: Row(
      spacing: 10,
      children: [
        Expanded(child: cell(ProgramKey.name)),
        SizedBox(width: wide ? 160 : 84, child: cell(ProgramKey.version)),
        SizedBox(width: 70, child: cell(ProgramKey.size)),
        if (wide) SizedBox(width: 90, child: cell(ProgramKey.installed)),
      ],
    ),
  );

  Widget _header({required bool wide}) => Container(
    height: Hawk.isTouch(context) ? 40 : 30,
    color: Hawk.rail,
    child: _cells(
      wide: wide,
      cell: (by) => InkWell(
        onTap: () => _sort(by),
        child: Align(
          alignment: by.most ? Alignment.centerRight : Alignment.centerLeft,
          child: Label(
            '${by.label}${by != _by
                ? ''
                : _descending
                ? ' ↓'
                : ' ↑'}',
          ),
        ),
      ),
    ),
  );

  Widget _row(Program program, {required bool wide}) {
    final quiet = Hawk.mono.copyWith(fontSize: 12, color: Hawk.fg2);
    Widget text(String text, {TextStyle? style, bool right = false}) => Text(
      text.isEmpty ? '—' : text,
      maxLines: 1,
      overflow: TextOverflow.ellipsis,
      textAlign: right ? TextAlign.right : null,
      style: style,
    );
    return Container(
      height: Hawk.isTouch(context) ? 44 : 32,
      decoration: const BoxDecoration(border: Border(top: Hawk.hairline)),
      child: _cells(
        wide: wide,
        cell: (key) => switch (key) {
          ProgramKey.name => Tooltip(
            message: program.about.isEmpty ? program.name : program.about,
            child: Text.rich(
              TextSpan(
                text: program.name,
                children: [
                  if (program.about.isNotEmpty)
                    TextSpan(
                      text: '  ${program.about}',
                      style: const TextStyle(color: Hawk.fg2),
                    ),
                ],
              ),
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
          ),
          ProgramKey.version => text(program.version, style: quiet),
          ProgramKey.size => text(
            program.size == null ? '' : formatSize(program.size!.toDouble()),
            style: Hawk.mono.copyWith(fontSize: 12),
            right: true,
          ),
          ProgramKey.installed => text(dayOf(program.installed), style: quiet, right: true),
        },
      ),
    );
  }
}
