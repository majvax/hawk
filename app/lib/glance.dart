import 'dart:math';

import 'package:material_ui/material_ui.dart';

import 'analytics_pane.dart';
import 'fleet.dart';
import 'fleet_view.dart';
import 'live_tabs.dart';
import 'metrics.dart';
import 'permissions.dart';
import 'processes_pane.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

typedef Fact = (String, Widget);

/// The overview of a machine's page, as in dashboard/src/pages/MachinePage.tsx:
/// its numbers with the last hour behind them, its busiest processes, and
/// what it is.
class GlancePane extends StatefulWidget {
  const GlancePane({
    super.key,
    required this.machine,
    required this.metrics,
    required this.note,
    required this.details,
    required this.facts,
    required this.onDetail,
  });

  final Machine machine;

  /// Null until the machine sends them.
  final Metrics? metrics;

  /// Why it doesn't.
  final Widget? note;

  /// Those there are.
  final List<LiveTab> details;
  final List<Fact> Function(Metrics?) facts;
  final ValueChanged<LiveTab> onDetail;

  /// What the numbers are the last of.
  static HistoryRange rangeFor(Machine machine) =>
      machine.may('health.history') ? HistoryRange.last1h : HistoryRange.last5m;

  @override
  State<GlancePane> createState() => _GlancePaneState();
}

class _GlancePaneState extends State<GlancePane> {
  static const _busiest = 6;

  int? _slot;

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) {
      final wide = box.maxWidth >= 760;
      final latest = widget.details.contains(LiveTab.analytics) ? widget.metrics?.latest : null;
      final halves = [if (widget.metrics != null && widget.details.contains(LiveTab.processes)) _processes(), _facts()];
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (widget.note case final note?) Padding(padding: const EdgeInsets.all(14), child: note),
          if (latest != null) ...[_tiles(latest, wide: wide), _more()],
          Padding(
            padding: const EdgeInsets.fromLTRB(14, 0, 14, 20),
            child: wide && halves.length > 1
                ? Row(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    spacing: 32,
                    children: [for (final half in halves) Expanded(child: half)],
                  )
                : Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: halves),
          ),
        ],
      );
    },
  );

  Widget _tiles(Sample latest, {required bool wide}) {
    final range = GlancePane.rangeFor(widget.machine);
    final now = DateTime.now().millisecondsSinceEpoch ~/ 1000;
    final lane = laneOf(widget.metrics, range, now);
    final info = widget.metrics?.info;
    Widget plot(String name, List<double> values, double value, double top, Color color, String about) {
      final format = name == 'Network' ? formatRate : formatPercent;
      final slot = _slot;
      final shown = slot == null ? value : values.elementAtOrNull(slot);
      return _tile(
        slot == null ? name : timeOf(slot, range, now)!,
        children: [
          Text(
            shown == null || !shown.isFinite ? '–' : format(shown),
            maxLines: 1,
            style: const TextStyle(fontSize: 26, letterSpacing: -0.5, height: 1.15),
          ),
          Plot(
            name,
            values,
            top: top,
            color: color,
            slot: slot,
            format: format,
            onPoint: (slot) {
              if (slot != _slot) setState(() => _slot = slot);
            },
            height: 56,
          ),
          Text(
            about,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: const TextStyle(fontSize: 12, color: Hawk.fg2),
          ),
        ],
      );
    }

    final traffic = lane.network.where((rate) => rate.isFinite).fold(1024.0, max);
    final tiles = [
      plot('Processor', lane.cpu, latest.cpu, 100, Hawk.accent, switch (info) {
        MachineInfo(:final cores, :final threads) when cores > 0 => '$cores cores, $threads threads',
        _ => '',
      }),
      plot(
        'Memory',
        lane.memory,
        latest.memory,
        100,
        Hawk.second,
        '${formatSize(latest.memoryUsed)} of ${formatSize(latest.memoryTotal)}',
      ),
      plot(
        'Network',
        lane.network,
        latest.received + latest.sent,
        traffic,
        Hawk.fg2,
        '${formatRate(latest.received)} in, ${formatRate(latest.sent)} out',
      ),
      _tile(latest.volumes.length == 1 ? 'Disk' : 'Disks', children: _disks(latest)),
    ];
    return Column(
      children: [
        for (final row in wide ? [tiles] : [tiles.sublist(0, 2), tiles.sublist(2)])
          DecoratedBox(
            decoration: const BoxDecoration(border: Border(bottom: Hawk.hairline)),
            child: Table(
              border: const TableBorder(verticalInside: Hawk.hairline),
              children: [TableRow(children: row)],
            ),
          ),
      ],
    );
  }

  Widget _tile(String label, {required List<Widget> children}) => Padding(
    padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 12),
    child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, spacing: 6, children: [Label(label), ...children]),
  );

  List<Widget> _disks(Sample latest) {
    double used(Volume volume) => (volume.total - volume.free) / volume.total;
    final volumes = [
      for (final volume in latest.volumes)
        if (volume.total > 0) volume,
    ]..sort((a, b) => used(b).compareTo(used(a)));
    return [
      for (final volume in volumes.take(3))
        Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          spacing: 4,
          children: [
            Row(
              spacing: 8,
              children: [
                Expanded(
                  child: Text(
                    volume.label.isEmpty ? volume.name : '${volume.label} (${volume.name})',
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(fontSize: 12.5),
                  ),
                ),
                Text(formatPercent(used(volume) * 100), style: Hawk.mono.copyWith(fontSize: 12)),
              ],
            ),
            Meter(used(volume), tone: fullness(used(volume))),
            Text(
              '${formatSize(volume.free)} free',
              maxLines: 1,
              style: Hawk.mono.copyWith(fontSize: 11, color: Hawk.fg2),
            ),
          ],
        ),
    ];
  }

  Widget _more() => Container(
    padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
    decoration: const BoxDecoration(border: Border(bottom: Hawk.hairline)),
    child: Row(
      spacing: 12,
      children: [
        Expanded(
          child: Text(
            'Graphics, temperatures and every disk'
            '${widget.machine.may('health.history') ? ', up to 90 days back' : ''}',
            style: const TextStyle(color: Hawk.fg2),
          ),
        ),
        HawkButton('Analytics', small: true, onPressed: () => widget.onDetail(LiveTab.analytics)),
      ],
    ),
  );

  Widget _head(String label, String? more, LiveTab leads) => Padding(
    padding: const EdgeInsets.only(top: 12, bottom: 2),
    child: Row(
      children: [
        Expanded(child: Label(label)),
        if (more != null)
          HawkButton(more, small: true, look: Look.ghost, onPressed: () => widget.onDetail(leads))
        else
          SizedBox(height: Hawk.controlHeight(context) - 8),
      ],
    ),
  );

  static Widget _line(List<Widget> children) => Container(
    constraints: const BoxConstraints(minHeight: 32),
    padding: const EdgeInsets.symmetric(vertical: 6),
    decoration: const BoxDecoration(border: Border(top: Hawk.hairline)),
    child: Row(spacing: 12, children: children),
  );

  Widget _processes() {
    final all = widget.metrics?.processes;
    final number = Hawk.mono.copyWith(fontSize: 12);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        _head('Busiest processes', all == null ? 'All of them' : 'All ${all.length}', LiveTab.processes),
        for (final process in sortProcesses(all ?? const []).take(_busiest))
          _line([
            Expanded(child: Text(process.name, maxLines: 1, overflow: TextOverflow.ellipsis)),
            Text('${process.cpu.toStringAsFixed(1)}%', style: number),
            SizedBox(
              width: 72,
              child: Text(
                formatSize(process.memory),
                textAlign: TextAlign.right,
                style: number.copyWith(color: Hawk.fg2),
              ),
            ),
          ]),
      ],
    );
  }

  Widget _facts() => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      _head(
        'The machine',
        widget.details.contains(LiveTab.inventory) ? 'Hardware and programs' : null,
        LiveTab.inventory,
      ),
      for (final (label, value) in widget.facts(widget.metrics))
        _line([
          SizedBox(
            width: 130,
            child: Text(label, style: const TextStyle(color: Hawk.fg2)),
          ),
          Expanded(child: value),
        ]),
    ],
  );
}
