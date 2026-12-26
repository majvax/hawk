import 'dart:async';
import 'dart:math';

import 'package:material_ui/material_ui.dart';

import 'analytics_pane.dart';
import 'controls.dart';
import 'metrics.dart';
import 'theme.dart';
import 'widgets.dart';

enum SortBy {
  name('Name'),
  pid('PID'),
  user('User'),
  cpu('CPU', most: true),
  memory('Memory', most: true),
  threads('Threads', most: true);

  const SortBy(this.label, {this.most = false});

  final String label;

  /// The most of it is of interest first.
  final bool most;
}

/// Those that match, by name, user or number, in order.
List<Process> sortProcesses(List<Process> all, {String filter = '', SortBy by = SortBy.cpu, bool descending = true}) {
  final wanted = filter.trim().toLowerCase();
  bool matches(Process process) =>
      process.name.toLowerCase().contains(wanted) ||
      process.user.toLowerCase().contains(wanted) ||
      '${process.pid}' == wanted;
  int compare(Process a, Process b) => switch (by) {
    SortBy.name => a.name.toLowerCase().compareTo(b.name.toLowerCase()),
    SortBy.user => a.user.toLowerCase().compareTo(b.user.toLowerCase()),
    SortBy.pid => a.pid.compareTo(b.pid),
    SortBy.cpu => a.cpu.compareTo(b.cpu),
    SortBy.memory => a.memory.compareTo(b.memory),
    SortBy.threads => a.threads.compareTo(b.threads),
  };
  return [...all.where(matches)]..sort((a, b) {
    final order = descending ? compare(b, a) : compare(a, b);
    // Those alike stay in place from one list to the next.
    return order != 0 ? order : a.pid.compareTo(b.pid);
  });
}

/// What runs on a machine, as in the dashboard's Processes tab. Asks for it
/// again while it's shown.
class ProcessesPane extends StatefulWidget {
  const ProcessesPane({
    super.key,
    required this.metrics,
    required this.canEnd,
    required this.onAsk,
    required this.onEnd,
    this.note,
  });

  final Metrics metrics;

  /// Whether this account may end them at all.
  final bool canEnd;
  final VoidCallback onAsk;

  /// Null while it can't be: another is on its way, or a code is needed.
  final ValueChanged<Process>? onEnd;

  /// How the last one went.
  final String? note;

  @override
  State<ProcessesPane> createState() => _ProcessesPaneState();
}

class _ProcessesPaneState extends State<ProcessesPane> {
  /// All of them is a lot to draw every two seconds.
  static const _some = 100;

  late final Timer _refresh;
  final _filter = TextEditingController();
  SortBy _by = SortBy.cpu;
  bool _descending = true;
  bool _all = false;

  @override
  void initState() {
    super.initState();
    widget.onAsk();
    _refresh = Timer.periodic(const Duration(seconds: 2), (_) => widget.onAsk());
    _filter.addListener(() => setState(() {}));
  }

  @override
  void dispose() {
    _refresh.cancel();
    _filter.dispose();
    super.dispose();
  }

  void _sort(SortBy by) => setState(() {
    _descending = by == _by ? !_descending : by.most;
    _by = by;
  });

  Future<void> _end(Process process) async {
    final name = process.name.isEmpty ? 'this process' : process.name;
    final sure = await ask<bool>(
      context,
      title: 'End $name?',
      body: Text(
        'PID ${process.pid}${process.user.isEmpty ? '' : ', running as ${process.user}'}. It stops at once, as from '
        'Task Manager: anything unsaved in it is lost. The machine refuses the processes Windows and Hawk can\'t run '
        'without.',
      ),
      actions: [
        HawkButton('Cancel', look: Look.ghost, onPressed: () => Navigator.pop(context, false)),
        HawkButton('End process', look: Look.danger, onPressed: () => Navigator.pop(context, true)),
      ],
    );
    if (sure ?? false) widget.onEnd?.call(process);
  }

  @override
  Widget build(BuildContext context) {
    final processes = widget.metrics.processes;
    if (processes == null) {
      return Text(
        widget.metrics.error ?? 'Asking the machine for its processes…',
        style: const TextStyle(color: Hawk.fg2),
      );
    }
    final found = sortProcesses(processes, filter: _filter.text, by: _by, descending: _descending);
    final shown = _all ? found : found.take(_some).toList();
    final cpu = processes.fold<double>(0, (sum, process) => sum + process.cpu);
    final memory = processes.fold<double>(0, (sum, process) => sum + process.memory);
    final heaviest = processes.fold<double>(1, (most, process) => max(most, process.memory));
    final count = found.length == processes.length ? '${found.length}' : '${found.length} of ${processes.length}';
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: 12,
      children: [
        Wrap(
          spacing: 14,
          runSpacing: 8,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            SizedBox(
              width: 280,
              child: Entry(controller: _filter, label: 'Filter processes', hint: 'Filter by name, user or PID'),
            ),
            Text(
              '$count processes · CPU ${formatPercent(cpu)} · ${formatSize(memory)}',
              style: Hawk.mono.copyWith(color: Hawk.fg2),
            ),
          ],
        ),
        if (widget.note case final note?) Text(note),
        LayoutBuilder(
          builder: (context, box) {
            final wide = box.maxWidth >= 640;
            return DecoratedBox(
              decoration: BoxDecoration(border: Border.all(color: Hawk.line)),
              child: Column(
                children: [
                  _header(wide: wide),
                  for (final process in shown) _row(process, heaviest, wide: wide),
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
      ],
    );
  }

  /// Name, PID, user, CPU, memory, threads, and the way to end it. A phone has
  /// no room for them all.
  Widget _cells({required bool wide, required Widget Function(SortBy) cell, required Widget action}) => Padding(
    padding: const EdgeInsets.symmetric(horizontal: 10),
    child: Row(
      spacing: 10,
      children: [
        Expanded(flex: 3, child: cell(SortBy.name)),
        if (wide) SizedBox(width: 58, child: cell(SortBy.pid)),
        if (wide) Expanded(flex: 2, child: cell(SortBy.user)),
        SizedBox(width: wide ? 74 : 56, child: cell(SortBy.cpu)),
        SizedBox(width: 74, child: cell(SortBy.memory)),
        if (wide) SizedBox(width: 70, child: cell(SortBy.threads)),
        if (widget.canEnd) SizedBox(width: 44, child: action),
      ],
    ),
  );

  static bool _isNumber(SortBy by) => by != SortBy.name && by != SortBy.user;

  Widget _header({required bool wide}) => Container(
    height: Hawk.isTouch(context) ? 40 : 30,
    color: Hawk.rail,
    child: _cells(
      wide: wide,
      action: const SizedBox(),
      cell: (by) => InkWell(
        onTap: () => _sort(by),
        child: Align(
          alignment: _isNumber(by) ? Alignment.centerRight : Alignment.centerLeft,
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

  Widget _row(Process process, double heaviest, {required bool wide}) {
    Widget text(String text, {TextStyle? style, bool right = false}) => Text(
      text,
      maxLines: 1,
      overflow: TextOverflow.ellipsis,
      textAlign: right ? TextAlign.right : null,
      style: style,
    );
    Widget measured(String words, double part) => Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: 3,
      children: [
        text(words, style: Hawk.mono.copyWith(fontSize: 12), right: true),
        Meter(part, height: 2),
      ],
    );
    final quiet = Hawk.mono.copyWith(fontSize: 12, color: Hawk.fg2);
    // Those two are Windows itself.
    final onEnd = process.pid == 0 || process.pid == 4 ? null : widget.onEnd;
    return Container(
      key: ValueKey((process.pid, process.started)),
      height: Hawk.isTouch(context) ? 44 : 32,
      decoration: const BoxDecoration(border: Border(top: Hawk.hairline)),
      child: _cells(
        wide: wide,
        cell: (by) => switch (by) {
          SortBy.name => Tooltip(message: process.name, child: text(process.name)),
          SortBy.pid => text('${process.pid}', style: quiet, right: true),
          SortBy.user => text(process.user.isEmpty ? '—' : process.user, style: const TextStyle(color: Hawk.fg2)),
          SortBy.cpu => measured('${process.cpu.toStringAsFixed(1)}%', process.cpu / 100),
          SortBy.memory => measured(formatSize(process.memory), process.memory / heaviest),
          SortBy.threads => text('${process.threads}', style: quiet, right: true),
        },
        action: Semantics(
          label: 'End ${process.name} (PID ${process.pid})',
          button: true,
          child: InkWell(
            onTap: onEnd == null ? null : () => _end(process),
            child: Center(
              child: Label('End', style: Hawk.label.copyWith(color: onEnd == null ? Hawk.fg3 : Hawk.err)),
            ),
          ),
        ),
      ),
    );
  }
}
