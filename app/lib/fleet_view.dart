import 'dart:async';
import 'dart:math';
import 'dart:ui' as ui;

import 'package:material_ui/material_ui.dart';

import 'analytics_pane.dart';
import 'controls.dart';
import 'fleet.dart';
import 'format.dart';
import 'metrics.dart';
import 'permissions.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

/// Every machine at a glance, as in dashboard/src/pages/Fleet.tsx: totals, a
/// lane for each machine, all on the same stretch of time, then their disks.
/// Pointing at any chart reads every machine at that moment.
class FleetView extends StatefulWidget {
  const FleetView({
    super.key,
    required this.machines,
    required this.fleet,
    required this.range,
    required this.onRange,
    required this.tone,
    required this.tag,
    required this.access,
    required this.onOpen,
    required this.onConnect,
  });

  final List<Machine> machines;
  final Numbers fleet;
  final HistoryRange range;
  final ValueChanged<HistoryRange> onRange;
  final Color Function(Machine) tone;
  final Widget? Function(Machine) tag;
  final String Function(Machine) access;
  final ValueChanged<Machine> onOpen;
  final ValueChanged<Machine> onConnect;

  @override
  State<FleetView> createState() => _FleetViewState();
}

class _FleetViewState extends State<FleetView> {
  late final Timer _clock;

  /// The slice pointed at, in any lane.
  int? _slot;

  @override
  void initState() {
    super.initState();
    // How long they've been up is in minutes.
    _clock = Timer.periodic(const Duration(seconds: 30), (_) => setState(() {}));
  }

  @override
  void dispose() {
    _clock.cancel();
    super.dispose();
  }

  void _point(int? slot) {
    if (slot != _slot) setState(() => _slot = slot);
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: widget.fleet,
    builder: (context, _) => LayoutBuilder(builder: (context, box) => _page(box.maxWidth)),
  );

  Widget _page(double width) {
    final (machines, fleet, range) = (widget.machines, widget.fleet, widget.range);
    final now = DateTime.now().millisecondsSinceEpoch ~/ 1000;
    final lanes = {
      for (final machine in machines) machine.id: machine.online ? laneOf(fleet[machine.id], range, now) : noLane,
    };
    // One scale for all of them, or a quiet machine would look as busy as the
    // busiest.
    final network = roundBytes(lanes.values.expand((lane) => lane.network).where((rate) => rate.isFinite).fold(0, max));
    final totals = Totals(machines, (machine) => fleet[machine.id]?.latest);
    final columns = width >= 760;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        _tiles(totals, width),
        Padding(
          padding: const EdgeInsets.all(14),
          child: Align(
            alignment: Alignment.centerLeft,
            child: Segmented<HistoryRange>(
              options: [
                for (final range in HistoryRange.values) (range, range == HistoryRange.last5m ? 'Live' : range.label),
              ],
              value: range,
              onChanged: widget.onRange,
            ),
          ),
        ),
        DecoratedBox(
          decoration: const BoxDecoration(border: Border(top: Hawk.hairline)),
          child: columns ? _head(network, now) : const SizedBox.shrink(),
        ),
        for (final machine in machines) _lane(machine, lanes[machine.id]!, network, now, columns: columns),
        if (totals.disks.isNotEmpty) _disks(totals.disks, width),
      ],
    );
  }

  // --- Totals ----------------------------------------------------------------

  Widget _tiles(Totals totals, double width) {
    final online = widget.machines.where((machine) => machine.online).length;
    final all = widget.machines.length;
    final none = totals.reporting == 0;
    final traffic = formatSize(totals.received + totals.sent).split(' ');
    String percent(double part) => none ? '–' : '${(part * 100).round()}';
    final tiles = [
      _Tile(
        'Online',
        '$online',
        unit: 'of $all',
        about: online == all ? 'All of them' : '${all - online} offline',
        part: all > 0 ? online / all : 0,
      ),
      _Tile(
        'CPU',
        percent(totals.cpu / 100),
        unit: none ? null : '%',
        about: switch (totals.busiest) {
          null => 'No numbers yet',
          (:final machine, :final cpu) => 'Busiest: ${machine.name}, ${formatPercent(cpu)}',
        },
        part: totals.cpu / 100,
      ),
      _Tile(
        'Memory',
        percent(totals.memory),
        unit: none ? null : '%',
        about: none ? 'No numbers yet' : '${formatSize(totals.memoryUsed)} of ${formatSize(totals.memoryTotal)}',
        part: totals.memory,
        tone: Hawk.second,
      ),
      _Tile(
        'Storage',
        percent(totals.storage),
        unit: none ? null : '%',
        about: switch (totals.disks.firstOrNull) {
          null => 'No numbers yet',
          (:final machine, :final volume, used: _, :final part) =>
            'Fullest: ${machine.name} ${volume.name}, ${formatPercent(part * 100)}',
        },
        part: totals.storage,
        tone: _fullness(totals.storage),
      ),
      _Tile(
        'Network',
        none ? '–' : traffic.first,
        unit: none ? null : '${traffic.last}/s',
        about: none ? 'No numbers yet' : '${formatRate(totals.received)} in, ${formatRate(totals.sent)} out',
      ),
    ];
    final rows = switch (width) {
      >= 900 => [tiles],
      >= 560 => [tiles.sublist(0, 3), tiles.sublist(3)],
      // A phone is mostly for getting to a machine: only the figures.
      _ => [
        [for (final tile in tiles.sublist(0, 3)) tile.brief],
        [for (final tile in tiles.sublist(3)) tile.brief],
      ],
    };
    return Column(
      children: [
        for (final row in rows)
          DecoratedBox(
            decoration: const BoxDecoration(border: Border(top: Hawk.hairline)),
            child: IntrinsicHeight(
              child: Row(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  for (final (index, tile) in row.indexed)
                    Expanded(
                      child: DecoratedBox(
                        decoration: BoxDecoration(border: Border(left: index == 0 ? BorderSide.none : Hawk.hairline)),
                        child: tile,
                      ),
                    ),
                ],
              ),
            ),
          ),
        const Divider(height: 1, thickness: 1, color: Hawk.line),
      ],
    );
  }

  // --- Machines --------------------------------------------------------------

  static const _nameWidth = 230.0;
  static const _buttonWidth = 84.0;

  /// When the slice pointed at was.
  String? _when(int now) {
    final slot = _slot;
    if (slot == null) return null;
    final span = widget.range.seconds;
    final at = DateTime.fromMillisecondsSinceEpoch((now - span + slot / (slicesShown - 1) * span).round() * 1000);
    String two(int number) => number.toString().padLeft(2, '0');
    final time = '${two(at.hour)}:${two(at.minute)}';
    if (widget.range == HistoryRange.last5m) return '$time:${two(at.second)}';
    return span > 86400 ? '${two(at.month)}-${two(at.day)} $time' : time;
  }

  Widget _head(double network, int now) {
    final when = _when(now);
    Widget column(String name, String scale) => Expanded(
      child: Row(
        spacing: 8,
        children: [
          Label(name),
          Expanded(
            child: Text(
              when ?? '0 to $scale',
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              textAlign: TextAlign.right,
              style: Hawk.mono.copyWith(fontSize: 10, color: Hawk.fg2),
            ),
          ),
        ],
      ),
    );
    return Container(
      height: 30,
      padding: const EdgeInsets.symmetric(horizontal: 14),
      decoration: const BoxDecoration(border: Border(bottom: Hawk.hairline)),
      child: Row(
        spacing: 18,
        children: [
          const SizedBox(width: _nameWidth, child: Label('Machine')),
          column('CPU', '100%'),
          column('Memory', '100%'),
          column('Network', '${formatSize(network, digits: 0)}/s'),
          const SizedBox(width: _buttonWidth),
        ],
      ),
    );
  }

  Widget _lane(Machine machine, Lane lane, double network, int now, {required bool columns}) {
    final sample = machine.online ? widget.fleet[machine.id]?.latest : null;
    final when = _when(now);
    Widget plot(String name, List<double> values, double? latest, double top, Color color) {
      final format = name == 'Network' ? formatRate : formatPercent;
      final slot = _slot;
      final shown = slot == null ? latest : values.elementAtOrNull(slot);
      return Expanded(
        child: Column(
          crossAxisAlignment: columns ? CrossAxisAlignment.end : CrossAxisAlignment.stretch,
          spacing: 4,
          children: [
            if (!columns) Label(slot == null ? name : when!),
            Text(
              shown == null || !shown.isFinite ? '–' : format(shown),
              maxLines: 1,
              style: Hawk.mono.copyWith(fontSize: 13),
            ),
            _Plot(name, values, top: top, color: color, slot: slot, format: format, onPoint: _point),
          ],
        ),
      );
    }

    final name = _name(machine, sample);
    final button = SizedBox(
      width: _buttonWidth,
      child: Align(alignment: Alignment.centerRight, child: _button(machine)),
    );
    final drawn = lane.cpu.any((value) => value.isFinite);
    final charts = [
      if (drawn) ...[
        plot('CPU', lane.cpu, sample?.cpu, 100, Hawk.accent),
        plot('Memory', lane.memory, sample?.memory, 100, Hawk.second),
        plot('Network', lane.network, sample == null ? null : sample.received + sample.sent, network, Hawk.fg2),
      ] else if (columns)
        Expanded(child: _silence(machine)),
    ];
    return Material(
      type: MaterialType.transparency,
      child: InkWell(
        onTap: () => widget.onOpen(machine),
        child: Container(
          constraints: const BoxConstraints(minHeight: 58),
          padding: EdgeInsets.symmetric(horizontal: 14, vertical: columns ? 10 : 14),
          decoration: const BoxDecoration(border: Border(bottom: Hawk.hairline)),
          child: columns
              ? Row(
                  spacing: 18,
                  children: [
                    SizedBox(width: _nameWidth, child: name),
                    ...charts,
                    button,
                  ],
                )
              : Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  spacing: drawn ? 14 : 8,
                  children: [
                    Row(
                      spacing: 12,
                      children: [
                        Expanded(child: name),
                        ?_button(machine),
                      ],
                    ),
                    // Offline is said above.
                    if (drawn) Row(spacing: 14, children: charts) else if (machine.online) _silence(machine),
                  ],
                ),
        ),
      ),
    );
  }

  Widget _name(Machine machine, Sample? sample) {
    final watching = machine.watching ?? const [];
    final about = [
      sample == null ? presence(machine) : 'up ${formatUptime(sample.uptime)}',
      if (!machine.mine || machine.accessEnds != null || machine.singleView) widget.access(machine),
      if (watching.isNotEmpty) 'watched by ${watching.join(', ')}',
    ].join(' · ');
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      spacing: 3,
      children: [
        Row(
          spacing: 9,
          children: [
            Dot(widget.tone(machine)),
            Flexible(
              child: Text(
                machine.name,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(fontSize: 14, fontWeight: FontWeight.w600, color: machine.online ? Hawk.fg : Hawk.fg2),
              ),
            ),
            ?widget.tag(machine),
          ],
        ),
        Tooltip(
          message: machine.hostname,
          child: Text(
            about,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: const TextStyle(fontSize: 11.5, color: Hawk.fg2),
          ),
        ),
      ],
    );
  }

  Widget? _button(Machine machine) => machine.canView || machine.canShell || machine.canUseFiles
      ? HawkButton(
          machine.canView
              ? 'Connect'
              : machine.canShell
              ? 'Terminal'
              : 'Files',
          small: true,
          onPressed: machine.online ? () => widget.onConnect(machine) : null,
        )
      : null;

  /// Why a lane is empty.
  Widget _silence(Machine machine) => Text(switch (machine) {
    Machine(online: false) => 'Offline',
    Machine(fleet: null) => 'Not in your fleet yet: open it to add it',
    Machine(hasMetrics: false) => 'It doesn\'t measure how it\'s doing',
    _ when !machine.may('health.numbers') => 'Its owner hasn\'t shared its numbers with you',
    Machine(singleView: true) => 'Shared for one visit: its numbers are in it',
    _ when widget.fleet.refusal(machine.id) != null => 'No numbers: ${widget.fleet.refusal(machine.id)}',
    _ when !widget.fleet.able => 'Update the relay to see its numbers here',
    _ => 'Waiting for its numbers…',
  }, style: const TextStyle(fontSize: 12, color: Hawk.fg2));

  // --- Disks -----------------------------------------------------------------

  Widget _disks(List<Disk> disks, double width) {
    final columns = max(1, (width - 28) ~/ 300);
    return Padding(
      padding: const EdgeInsets.fromLTRB(14, 18, 14, 20),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: 6,
        children: [
          const Row(
            spacing: 10,
            children: [
              Label('Disks'),
              Text('the fullest first', style: TextStyle(fontSize: 11, color: Hawk.fg2)),
            ],
          ),
          for (var row = 0; row < disks.length; row += columns)
            Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              spacing: 28,
              children: [
                for (var column = 0; column < columns; column++)
                  Expanded(child: row + column < disks.length ? _disk(disks[row + column]) : const SizedBox.shrink()),
              ],
            ),
        ],
      ),
    );
  }

  Widget _disk(Disk disk) {
    final (:machine, :volume, :used, :part) = disk;
    final number = Hawk.mono.copyWith(fontSize: 12);
    return InkWell(
      onTap: () => widget.onOpen(machine),
      child: Padding(
        padding: const EdgeInsets.symmetric(vertical: 10),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          spacing: 6,
          children: [
            Row(
              spacing: 10,
              children: [
                Expanded(
                  child: Text.rich(
                    TextSpan(
                      text: '${machine.name} ',
                      children: [
                        TextSpan(
                          text: volume.label.isEmpty ? volume.name : '${volume.label} (${volume.name})',
                          style: const TextStyle(color: Hawk.fg2),
                        ),
                      ],
                    ),
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(fontSize: 12.5),
                  ),
                ),
                Text(formatPercent(part * 100), style: number),
              ],
            ),
            Meter(part, tone: _fullness(part)),
            Text(
              '${formatSize(volume.free)} free of ${formatSize(volume.total)}',
              style: number.copyWith(fontSize: 11, color: Hawk.fg2),
            ),
          ],
        ),
      ),
    );
  }
}

Color _fullness(double part) => switch (part) {
  > 0.92 => Hawk.err,
  > 0.8 => Hawk.warn,
  _ => Hawk.ok,
};

/// One figure about all of them.
class _Tile extends StatelessWidget {
  const _Tile(this.label, this.value, {this.unit, this.about, this.part, this.tone});

  _Tile get brief => _Tile(label, value, unit: unit, part: part, tone: tone);

  final String label;
  final String value;
  final String? unit;
  final String? about;

  /// As a meter, from 0 to 1.
  final double? part;
  final Color? tone;

  @override
  Widget build(BuildContext context) => Padding(
    padding: EdgeInsets.symmetric(horizontal: 14, vertical: about == null ? 9 : 12),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      spacing: 4,
      children: [
        Label(label),
        Text.rich(
          TextSpan(
            text: value,
            children: [
              if (unit case final unit?)
                TextSpan(
                  text: ' $unit',
                  style: const TextStyle(fontSize: 13, fontWeight: FontWeight.w400, letterSpacing: 0, color: Hawk.fg2),
                ),
            ],
          ),
          maxLines: 1,
          style: TextStyle(fontSize: about == null ? 22 : 30, letterSpacing: -0.7, height: 1.15),
        ),
        if (about case final about?)
          Text(
            about,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: const TextStyle(fontSize: 12, color: Hawk.fg2),
          ),
        if (part case final part?)
          Padding(
            padding: const EdgeInsets.only(top: 6),
            child: Meter(part.clamp(0, 1), tone: tone ?? Hawk.accent, height: 2),
          ),
      ],
    ),
  );
}

/// A lane's chart. The mouse over it, or a finger held on it, points at a slice.
class _Plot extends StatelessWidget {
  const _Plot(
    this.name,
    this.values, {
    required this.top,
    required this.color,
    required this.slot,
    required this.format,
    required this.onPoint,
  });

  final String name;
  final List<double> values;
  final double top;
  final Color color;
  final int? slot;
  final String Function(double) format;
  final ValueChanged<int?> onPoint;

  String get _summary {
    final known = values.where((value) => value.isFinite).toList();
    if (known.isEmpty) return '$name: nothing';
    return '$name: ${format(known.last)}, from ${format(known.reduce(min))} to ${format(known.reduce(max))}';
  }

  @override
  Widget build(BuildContext context) => Semantics(
    label: _summary,
    child: LayoutBuilder(
      builder: (context, box) {
        void read(Offset position) =>
            onPoint((position.dx / box.maxWidth * (slicesShown - 1)).round().clamp(0, slicesShown - 1));
        return MouseRegion(
          cursor: SystemMouseCursors.precise,
          onHover: (event) => read(event.localPosition),
          onExit: (_) => onPoint(null),
          child: GestureDetector(
            // A tap opens the machine, up and down scrolls the page.
            onLongPressStart: (press) => read(press.localPosition),
            onLongPressMoveUpdate: (press) => read(press.localPosition),
            onLongPressEnd: (_) => onPoint(null),
            onHorizontalDragStart: (drag) => read(drag.localPosition),
            onHorizontalDragUpdate: (drag) => read(drag.localPosition),
            onHorizontalDragEnd: (_) => onPoint(null),
            onHorizontalDragCancel: () => onPoint(null),
            child: CustomPaint(size: Size(box.maxWidth, 44), painter: _PlotPainter(values, top, color, slot)),
          ),
        );
      },
    ),
  );
}

class _PlotPainter extends CustomPainter {
  _PlotPainter(this.values, this.top, this.color, this.slot);

  final List<double> values;
  final double top;
  final Color color;
  final int? slot;

  @override
  void paint(Canvas canvas, Size size) {
    canvas.drawLine(Offset(0, size.height), Offset(size.width, size.height), Paint()..color = Hawk.lineStrong);
    if (values.isEmpty) return;
    Offset at(int index) => Offset(
      index / max(1, values.length - 1) * size.width,
      size.height - (top > 0 ? (values[index] / top).clamp(0.0, 1.0) : 0) * size.height,
    );
    final fade = Paint()
      ..shader = ui.Gradient.linear(Offset.zero, Offset(0, size.height), [
        color.withValues(alpha: 0.32),
        color.withValues(alpha: 0.02),
      ]);
    final stroke = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = 1.5
      ..strokeJoin = StrokeJoin.round;
    // A slice without a value breaks the line.
    for (var index = 0; index < values.length; index++) {
      if (!values[index].isFinite) continue;
      final first = at(index);
      final line = Path()..moveTo(first.dx, first.dy);
      var last = first;
      while (index + 1 < values.length && values[index + 1].isFinite) {
        last = at(++index);
        line.lineTo(last.dx, last.dy);
      }
      // One alone is a short dash, or it wouldn't show.
      if (last == first) line.lineTo((last = first.translate(1, 0)).dx, last.dy);
      final area = Path.from(line)
        ..lineTo(last.dx, size.height)
        ..lineTo(first.dx, size.height)
        ..close();
      canvas
        ..drawPath(area, fade)
        ..drawPath(line, stroke);
    }
    final slot = this.slot;
    if (slot == null || slot >= values.length) return;
    final x = slot / (values.length - 1) * size.width;
    canvas.drawLine(Offset(x, -4), Offset(x, size.height), Paint()..color = Hawk.fg3);
    if (!values[slot].isFinite) return;
    canvas
      ..drawCircle(at(slot), 4, Paint()..color = Hawk.base)
      ..drawCircle(at(slot), 2.5, Paint()..color = color);
  }

  @override
  bool shouldRepaint(_PlotPainter old) =>
      old.slot != slot || old.top != top || old.color != color || old.values != values;
}

/// "up 3d 4h", or when it was last there.
String presence(Machine machine) {
  if (!machine.online) return machine.lastSeen == null ? 'Never connected' : 'seen ${formatAgo(machine.lastSeen!)}';
  final since = uptime(machine);
  return since == null || since.inMinutes < 1 ? 'Online' : 'up ${formatUptime(since.inSeconds)}';
}

/// How long it's been connected.
Duration? uptime(Machine machine) => switch (DateTime.tryParse(machine.connectedAt ?? '')) {
  final since? when machine.online => DateTime.now().difference(since),
  _ => null,
};
