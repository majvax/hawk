import 'dart:math';
import 'dart:ui' as ui;

import 'package:material_ui/material_ui.dart';

import 'format.dart';
import 'theme.dart';

typedef Line = ({String label, List<double> values, Color color});

/// 0.83 -> 1, 3.2 -> 5, 1430 -> 2000: a round top for a chart.
double niceCeiling(double value) {
  if (value <= 0) return 1;
  final magnitude = pow(10, (log(value) / ln10).floor()).toDouble();
  for (final step in [1, 2, 2.5, 5, 10]) {
    if (value <= step * magnitude) return step * magnitude;
  }
  return 10 * magnitude;
}

/// Which points belong together: those further apart than a few steps have a
/// gap between them. Only from [start] on.
List<(int, int)> runs(List<int> times, int step, int start) {
  final found = <(int, int)>[];
  int? from;
  for (var index = 0; index < times.length; index++) {
    if (times[index] < start) continue;
    if (from != null && times[index] - times[index - 1] > step * 3) {
      found.add((from, index));
      from = null;
    }
    from ??= index;
  }
  return [...found, if (from != null) (from, times.length)];
}

/// Lines over time, as the dashboard's TimeChart. The mouse or a finger on it
/// reads the values there.
class TimeChart extends StatefulWidget {
  const TimeChart({
    super.key,
    required this.times,
    required this.lines,
    required this.step,
    required this.span,
    required this.end,
    required this.format,
    this.top,
  });

  /// Unix seconds.
  final List<int> times;
  final List<Line> lines;

  /// Seconds between points.
  final int step;

  /// How many seconds it shows, and until when.
  final int span;
  final int end;
  final String Function(double) format;

  /// 100 for percentages; otherwise by the values.
  final double? top;

  @override
  State<TimeChart> createState() => _TimeChartState();
}

class _TimeChartState extends State<TimeChart> {
  static const _height = 132.0;

  /// Where along it, from 0 to 1.
  double? _at;

  int? get _point {
    final at = _at;
    if (at == null || widget.times.isEmpty) return null;
    final time = widget.end - widget.span + at * widget.span;
    var best = 0;
    for (var index = 1; index < widget.times.length; index++) {
      if ((widget.times[index] - time).abs() < (widget.times[best] - time).abs()) best = index;
    }
    final close = max(widget.step * 2, widget.span / 200);
    return (widget.times[best] - time).abs() <= close ? best : null;
  }

  @override
  Widget build(BuildContext context) => SizedBox(
    // Said outside of the builder, which can't be asked how tall it'll be.
    height: _height,
    child: LayoutBuilder(
      builder: (context, box) {
        final width = box.maxWidth;
        void read(Offset position) => setState(() => _at = (position.dx / width).clamp(0, 1));
        void leave() => setState(() => _at = null);
        final point = _point;
        final painter = _ChartPainter(widget, point);
        return Semantics(
          label: widget.lines.map((line) => line.label).join(', '),
          child: MouseRegion(
            onHover: (event) => read(event.localPosition),
            onExit: (_) => leave(),
            child: GestureDetector(
              onTapDown: (tap) => read(tap.localPosition),
              // Up and down scrolls the page.
              onHorizontalDragUpdate: (drag) => read(drag.localPosition),
              onHorizontalDragEnd: (_) => leave(),
              child: Stack(
                clipBehavior: Clip.none,
                children: [
                  CustomPaint(size: Size(width, _height), painter: painter),
                  if (point != null) _tip(point, painter.x(widget.times[point], width), width),
                ],
              ),
            ),
          ),
        );
      },
    ),
  );

  Widget _tip(int point, double x, double width) => Positioned(
    top: 4,
    left: x > width / 2 ? null : x + 10,
    right: x > width / 2 ? width - x + 10 : null,
    child: IgnorePointer(
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 9, vertical: 6),
        decoration: BoxDecoration(
          color: Hawk.raise,
          border: Border.all(color: Hawk.lineStrong),
        ),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          spacing: 2,
          children: [
            Text(formatTime(widget.times[point]), style: Hawk.mono.copyWith(fontSize: 10.5, color: Hawk.fg3)),
            for (final line in widget.lines)
              Row(
                mainAxisSize: MainAxisSize.min,
                spacing: 6,
                children: [
                  Swatch(line.color),
                  Text(line.label, style: const TextStyle(fontSize: 11.5, color: Hawk.fg2)),
                  Text(widget.format(_value(line, point)), style: Hawk.mono.copyWith(fontSize: 11.5)),
                ],
              ),
          ],
        ),
      ),
    ),
  );
}

double _value(Line line, int point) => point < line.values.length ? line.values[point] : 0;

/// A line's colour, beside its name.
class Swatch extends StatelessWidget {
  const Swatch(this.color, {super.key});

  final Color color;

  @override
  Widget build(BuildContext context) => SizedBox.square(dimension: 7, child: ColoredBox(color: color));
}

class _ChartPainter extends CustomPainter {
  _ChartPainter(this.chart, this.point)
    : top =
          chart.top ??
          niceCeiling(
            chart.lines.expand((line) => line.values).fold<double>(0, (most, value) => max(most, value)) * 1.08,
          );

  static const _above = 6.0;
  static const _below = 18.0;

  final TimeChart chart;
  final int? point;
  final double top;

  double x(int time, double width) => (time - (chart.end - chart.span)) / chart.span * width;

  static String _time(int time, int span) {
    final at = DateTime.fromMillisecondsSinceEpoch(time * 1000);
    String two(int number) => number.toString().padLeft(2, '0');
    if (span <= 3600) return '${two(at.hour)}:${two(at.minute)}:${two(at.second)}';
    if (span <= 86400) return '${two(at.hour)}:${two(at.minute)}';
    return '${two(at.month)}-${two(at.day)}';
  }

  @override
  void paint(Canvas canvas, Size size) {
    final plot = size.height - _above - _below;
    double y(double value) => _above + plot - (top > 0 ? min(value, top) / top : 0) * plot;

    void write(String text, double y, {bool right = true}) {
      final words = TextPainter(
        text: TextSpan(
          text: text,
          style: Hawk.mono.copyWith(fontSize: 10, color: Hawk.fg3),
        ),
        textDirection: TextDirection.ltr,
      )..layout();
      words.paint(canvas, Offset(right ? size.width - words.width - 3 : 2, y));
      words.dispose();
    }

    final grid = Paint()..color = Hawk.line;
    for (final part in [0.0, 0.5, 1.0]) {
      final level = _above + plot * (1 - part);
      canvas.drawLine(Offset(0, level), Offset(size.width, level), grid);
      if (part > 0) write(chart.format(top * part), level + 2);
    }

    canvas.save();
    canvas.clipRect(Offset.zero & size);
    final found = runs(chart.times, chart.step, chart.end - chart.span);
    for (final (index, line) in chart.lines.indexed) {
      for (final (from, to) in found) {
        final path = Path()..moveTo(x(chart.times[from], size.width), y(_value(line, from)));
        for (var point = from + 1; point < to; point++) {
          path.lineTo(x(chart.times[point], size.width), y(_value(line, point)));
        }
        final area = Path.from(path)
          ..lineTo(x(chart.times[to - 1], size.width), _above + plot)
          ..lineTo(x(chart.times[from], size.width), _above + plot)
          ..close();
        final fade = ui.Gradient.linear(const Offset(0, _above), Offset(0, _above + plot), [
          line.color.withValues(alpha: index == 0 ? 0.28 : 0.12),
          line.color.withValues(alpha: 0),
        ]);
        canvas.drawPath(area, Paint()..shader = fade);
        canvas.drawPath(path, _stroke(line.color, 1.5));
      }
    }
    canvas.restore();

    write(_time(chart.end - chart.span, chart.span), size.height - 14, right: false);
    write(_time(chart.end, chart.span), size.height - 14);

    if (point case final point? when point < chart.times.length) {
      final at = x(chart.times[point], size.width);
      canvas.drawLine(Offset(at, _above), Offset(at, _above + plot), Paint()..color = Hawk.lineStrong);
      for (final line in chart.lines) {
        final center = Offset(at, y(_value(line, point)));
        canvas.drawCircle(center, 3, Paint()..color = Hawk.base);
        canvas.drawCircle(center, 3, _stroke(line.color, 1.5));
      }
    }
  }

  @override
  bool shouldRepaint(_ChartPainter old) => old.chart != chart || old.point != point;
}

Paint _stroke(Color color, double width) => Paint()
  ..color = color
  ..style = PaintingStyle.stroke
  ..strokeWidth = width
  ..strokeJoin = StrokeJoin.round;

/// The last few minutes, the newest at the right, from [floor] to [ceiling] or
/// between the lowest and the highest.
class Sparkline extends StatelessWidget {
  const Sparkline(this.values, {super.key, this.floor, this.ceiling});

  final List<double> values;
  final double? floor;
  final double? ceiling;

  @override
  Widget build(BuildContext context) => SizedBox(
    height: 28,
    width: double.infinity,
    child: CustomPaint(painter: _SparkPainter(values, floor, ceiling)),
  );
}

class _SparkPainter extends CustomPainter {
  _SparkPainter(this.values, this.floor, this.ceiling);

  final List<double> values;
  final double? floor;
  final double? ceiling;

  @override
  void paint(Canvas canvas, Size size) {
    if (values.length < 2) return;
    final low = floor ?? values.reduce(min);
    final high = max(ceiling ?? values.reduce(max), low);
    final path = Path();
    for (final (index, value) in values.indexed) {
      final part = high > low ? ((value - low) / (high - low)).clamp(0.0, 1.0) : 0.5;
      // Room for the line itself at both ends.
      final (x, y) = (index / (values.length - 1) * size.width, 1 + (1 - part) * (size.height - 2));
      index == 0 ? path.moveTo(x, y) : path.lineTo(x, y);
    }
    canvas.drawPath(path, _stroke(Hawk.accent, 1.25));
  }

  @override
  bool shouldRepaint(_SparkPainter old) => old.values != values;
}
