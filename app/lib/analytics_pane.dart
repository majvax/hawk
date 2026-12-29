import 'dart:async';
import 'dart:math';

import 'package:material_ui/material_ui.dart';

import 'chart.dart';
import 'controls.dart';
import 'metrics.dart';
import 'theme.dart';
import 'widgets.dart';

/// How a machine is doing, now and before, as in the dashboard's Analytics tab
/// (dashboard/src/pages/AnalyticsPanel.tsx).
class AnalyticsPane extends StatefulWidget {
  const AnalyticsPane({super.key, required this.metrics, required this.history, required this.onAsk});

  /// Changes in place; whoever has it builds this again.
  final Metrics metrics;

  /// Whether they may see more than what's live.
  final bool history;

  /// Asks the machine for its history.
  final ValueChanged<HistoryRange> onAsk;

  @override
  State<AnalyticsPane> createState() => _AnalyticsPaneState();
}

class _AnalyticsPaneState extends State<AnalyticsPane> {
  /// Null while it follows the machine live.
  HistoryRange? _range;
  Timer? _refresh;

  @override
  void dispose() {
    _refresh?.cancel();
    super.dispose();
  }

  void _show(HistoryRange? range) {
    _refresh?.cancel();
    setState(() => _range = range);
    if (range == null) return;
    widget.onAsk(range);
    _refresh = Timer.periodic(range.refresh, (_) => widget.onAsk(range));
  }

  @override
  Widget build(BuildContext context) {
    final metrics = widget.metrics;
    final (info, latest) = (metrics.info, metrics.latest);
    if (info == null || latest == null) {
      return Text(
        metrics.error ?? 'Waiting for the machine\'s first numbers…',
        style: const TextStyle(color: Hawk.fg2),
      );
    }
    final live = Series.live(metrics.history[HistoryRange.last5m], metrics.samples, latest.at);
    final range = _range;
    final series = range == null ? live : metrics.history[range] ?? const Series();
    TimeChart chart(List<Line> lines, String Function(double) format, [double? top]) => TimeChart(
      times: series.times,
      lines: lines,
      step: series.step,
      span: range?.seconds ?? 300,
      end: range == null ? latest.at : DateTime.now().millisecondsSinceEpoch ~/ 1000,
      format: format,
      top: top,
    );
    Line line(String label, Measure measure, [Color? color]) =>
        (label: label, values: series.of(measure), color: color ?? Hawk.accent);

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: 14,
      children: [
        MetricStrip([
          (label: 'Host', value: info.hostname.isEmpty ? '—' : info.hostname, dot: null),
          (label: 'System', value: info.os, dot: null),
          (label: 'Up for', value: formatUptime(latest.uptime), dot: null),
          (label: 'Processes', value: '${latest.processes}', dot: null),
        ]),
        if (widget.history)
          Align(
            alignment: Alignment.centerLeft,
            child: Segmented<HistoryRange?>(
              options: [
                (null, 'Live'),
                for (final range in info.ranges)
                  if (range != HistoryRange.last5m) (range, range.label),
              ],
              value: _range,
              onChanged: _show,
            ),
          ),
        if (metrics.error case final error?) ErrorNote(error),
        _sparks(live, latest),
        _Grid(
          minimum: 420,
          spacing: 14,
          children: [
            _Card(
              title: 'CPU',
              value: formatPercent(latest.cpu),
              about: '${info.cpu} · ${info.cores} cores, ${info.threads} threads',
              children: [
                chart([line('CPU', Measure.cpu)], formatPercent, 100),
                _cores(latest.cores),
              ],
            ),
            _Card(
              title: 'Memory',
              value: formatPercent(latest.memory),
              about:
                  '${formatSize(latest.memoryUsed)} of ${formatSize(latest.memoryTotal)} · '
                  'committed ${formatSize(latest.committed)} of ${formatSize(latest.commitLimit)}',
              children: [
                chart([line('In use', Measure.memory)], (value) => formatSize(value, digits: 0), latest.memoryTotal),
              ],
            ),
            for (final gpu in latest.gpus)
              _Card(
                title: 'GPU',
                value: formatPercent(gpu.load),
                about: '${gpu.name} · ${formatSize(gpu.used)} of ${formatSize(gpu.total)} VRAM',
                children: [
                  chart([line('GPU', Measure.gpu)], formatPercent, 100),
                  _Usage('Dedicated memory', used: gpu.used, total: gpu.total),
                ],
              ),
            _Card(
              title: 'Network',
              value: '↓ ${formatRate(latest.received)}',
              about: '↑ ${formatRate(latest.sent)}',
              children: [
                chart([line('Received', Measure.received), line('Sent', Measure.sent, Hawk.second)], formatRate),
                _legend(['Received', 'Sent'], latest.adapters),
              ],
            ),
            _Card(
              title: 'Disks',
              value: 'R ${formatRate(latest.read)}',
              about: 'W ${formatRate(latest.written)}',
              children: [
                chart([line('Read', Measure.read), line('Write', Measure.written, Hawk.second)], formatRate),
                for (final volume in latest.volumes)
                  _Usage(
                    volume.label.isEmpty ? volume.name : '${volume.name} ${volume.label}',
                    used: volume.total - volume.free,
                    total: volume.total,
                  ),
              ],
            ),
            _temperatures(latest),
          ],
        ),
      ],
    );
  }

  Widget _sparks(Series live, Sample latest) {
    Widget tile(String label, String value, List<double> values, {double? floor = 0, double? ceiling}) => Container(
      color: Hawk.rail,
      padding: const EdgeInsets.fromLTRB(10, 8, 10, 6),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: 4,
        children: [
          Row(
            children: [
              Expanded(child: Label(label)),
              Text(value, style: Hawk.mono.copyWith(fontSize: 12)),
            ],
          ),
          Sparkline(values, floor: floor, ceiling: ceiling),
        ],
      ),
    );
    List<double> temperatures(double? Function(Sample) of) => [
      for (final sample in widget.metrics.samples) ?of(sample),
    ];
    return Container(
      decoration: BoxDecoration(
        color: Hawk.line,
        border: Border.all(color: Hawk.line),
      ),
      child: _Grid(
        minimum: 150,
        spacing: 1,
        empty: Hawk.rail,
        children: [
          tile('CPU', formatPercent(latest.cpu), live.of(Measure.cpu), ceiling: 100),
          tile('Memory', formatPercent(latest.memory), live.of(Measure.memory), ceiling: latest.memoryTotal),
          if (latest.gpus.isNotEmpty) tile('GPU', formatPercent(latest.gpu), live.of(Measure.gpu), ceiling: 100),
          tile('Received', formatRate(latest.received), live.of(Measure.received)),
          tile('Sent', formatRate(latest.sent), live.of(Measure.sent)),
          tile('Disk read', formatRate(latest.read), live.of(Measure.read)),
          tile('Disk write', formatRate(latest.written), live.of(Measure.written)),
          if (latest.cpuTemperature case final now?)
            tile('CPU temp', formatCelsius(now), temperatures((sample) => sample.cpuTemperature), floor: null),
          if (latest.gpuTemperature case final now?)
            tile('GPU temp', formatCelsius(now), temperatures((sample) => sample.gpuTemperature), floor: null),
        ],
      ),
    );
  }

  Widget _cores(List<double> cores) => Semantics(
    label: 'Load of each logical processor',
    child: SizedBox(
      height: 26,
      child: Row(
        spacing: 2,
        children: [
          for (final load in cores)
            Expanded(
              child: ColoredBox(
                color: Hawk.base,
                child: Align(
                  alignment: Alignment.bottomCenter,
                  child: FractionallySizedBox(
                    heightFactor: load.clamp(2, 100) / 100,
                    widthFactor: 1,
                    child: ColoredBox(color: Hawk.accent),
                  ),
                ),
              ),
            ),
        ],
      ),
    ),
  );

  Widget _legend(List<String> lines, List<String> others) => Wrap(
    spacing: 14,
    runSpacing: 4,
    children: [
      for (final (index, line) in lines.indexed)
        Row(
          mainAxisSize: MainAxisSize.min,
          spacing: 6,
          children: [
            Swatch(index == 0 ? Hawk.accent : Hawk.second),
            Text(line, style: const TextStyle(fontSize: 12, color: Hawk.fg2)),
          ],
        ),
      for (final other in others) Text(other, style: const TextStyle(fontSize: 12, color: Hawk.fg3)),
    ],
  );

  Widget _temperatures(Sample latest) {
    final all = [?latest.cpuTemperature, ?latest.gpuTemperature];
    Widget sensor(String name, double? temperature) => Row(
      children: [
        Expanded(
          child: Text(
            name,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: const TextStyle(color: Hawk.fg2),
          ),
        ),
        Text(
          temperature == null ? 'unavailable' : formatCelsius(temperature),
          style: Hawk.mono.copyWith(color: temperature == null ? Hawk.fg3 : Hawk.fg),
        ),
      ],
    );
    return _Card(
      title: 'Temperatures',
      value: all.isEmpty ? '—' : formatCelsius(all.reduce(max)),
      about: 'The hottest sensor the machine reads',
      children: [
        sensor('CPU (ACPI thermal zone)', latest.cpuTemperature),
        for (final gpu in latest.gpus) sensor(gpu.name, gpu.temperature),
      ],
    );
  }
}

/// As many columns as fit, at least [minimum] wide.
class _Grid extends StatelessWidget {
  const _Grid({required this.minimum, required this.spacing, required this.children, this.empty = Colors.transparent});

  final double minimum;
  final double spacing;
  final List<Widget> children;

  /// Where the last row has no more of them.
  final Color empty;

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) {
      final columns = max(1, ((box.maxWidth + spacing) / (minimum + spacing)).floor());
      return Column(
        spacing: spacing,
        children: [
          for (var row = 0; row < children.length; row += columns)
            IntrinsicHeight(
              child: Row(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                spacing: spacing,
                children: [
                  for (var column = row; column < row + columns; column++)
                    Expanded(child: column < children.length ? children[column] : ColoredBox(color: empty)),
                ],
              ),
            ),
        ],
      );
    },
  );
}

class _Card extends StatelessWidget {
  const _Card({required this.title, required this.value, required this.about, required this.children});

  final String title;
  final String value;
  final String about;
  final List<Widget> children;

  @override
  Widget build(BuildContext context) => Container(
    padding: const EdgeInsets.fromLTRB(14, 12, 14, 14),
    decoration: BoxDecoration(
      color: Hawk.rail,
      border: Border.all(color: Hawk.line),
    ),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: 10,
      children: [
        Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          spacing: 2,
          children: [
            Row(
              crossAxisAlignment: CrossAxisAlignment.baseline,
              textBaseline: TextBaseline.alphabetic,
              children: [
                Expanded(child: Label(title)),
                Text(value, style: Hawk.mono.copyWith(fontSize: 20, fontWeight: FontWeight.w500)),
              ],
            ),
            Text(
              about,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: const TextStyle(fontSize: 12, color: Hawk.fg2),
            ),
          ],
        ),
        ...children,
      ],
    ),
  );
}

/// How full something is.
class _Usage extends StatelessWidget {
  const _Usage(this.label, {required this.used, required this.total});

  final String label;
  final double used;
  final double total;

  @override
  Widget build(BuildContext context) {
    final part = total > 0 ? (used / total).clamp(0.0, 1.0) : 0.0;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: 5,
      children: [
        Row(
          spacing: 8,
          children: [
            Expanded(child: Text(label, maxLines: 1, overflow: TextOverflow.ellipsis)),
            Text(
              '${formatSize(used)} / ${formatSize(total)}',
              style: Hawk.mono.copyWith(fontSize: 11.5, color: Hawk.fg2),
            ),
          ],
        ),
        Meter(
          part,
          tone: switch (part) {
            > 0.92 => Hawk.err,
            > 0.8 => Hawk.warn,
            _ => Hawk.ok,
          },
        ),
      ],
    );
  }
}

/// A thin bar, filled up to [part].
class Meter extends StatelessWidget {
  const Meter(this.part, {super.key, this.tone, this.height = 4});

  final double part;

  /// The accent, unless it says so.
  final Color? tone;
  final double height;

  @override
  Widget build(BuildContext context) => SizedBox(
    height: height,
    child: ColoredBox(
      color: Hawk.line,
      child: FractionallySizedBox(
        alignment: Alignment.centerLeft,
        widthFactor: part.clamp(0, 1),
        child: ColoredBox(color: tone ?? Hawk.accent),
      ),
    ),
  );
}
