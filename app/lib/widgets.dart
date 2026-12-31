import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'theme.dart';

/// The hawk, as in assets/icon.svg.
class Logo extends StatelessWidget {
  const Logo({super.key, required this.size});

  final double size;

  @override
  Widget build(BuildContext context) => CustomPaint(size: Size(size, size * 795 / 810), painter: const _LogoPainter());
}

class _LogoPainter extends CustomPainter {
  const _LogoPainter();

  @override
  void paint(Canvas canvas, Size size) {
    final body = Path()
      ..moveTo(191, 194)
      ..lineTo(338, 276)
      ..lineTo(338, 460)
      ..lineTo(460, 523)
      ..lineTo(460, 382)
      ..cubicTo(425, 333, 406, 259, 389, 194)
      ..lineTo(571, 262)
      ..cubicTo(640, 289, 713, 325, 762, 359)
      ..cubicTo(801, 386, 822, 422, 832, 462)
      ..cubicTo(877, 486, 902, 519, 902, 563)
      ..cubicTo(902, 602, 886, 632, 859, 656)
      ..cubicTo(860, 622, 844, 599, 811, 583)
      ..cubicTo(765, 561, 707, 555, 638, 565)
      ..lineTo(638, 775)
      ..lineTo(460, 890)
      ..lineTo(460, 664)
      ..lineTo(339, 595)
      ..lineTo(339, 827)
      ..lineTo(191, 725)
      ..close();
    canvas
      ..scale(size.width / 810, size.height / 795)
      ..translate(-140, -145)
      ..drawPath(body, Paint()..color = Hawk.fg);
  }

  @override
  bool shouldRepaint(_LogoPainter oldDelegate) => false;
}

class Wordmark extends StatelessWidget {
  const Wordmark({super.key, required this.size, this.spacing = 0.32});

  final double size;

  /// Between letters, for each unit of size.
  final double spacing;

  @override
  Widget build(BuildContext context) => Text(
    'HAWK',
    style: TextStyle(fontSize: size, fontWeight: FontWeight.w700, letterSpacing: size * spacing, height: 1.2),
  );
}

/// A small heading, in capitals. Screen readers get it as it's written.
class Label extends StatelessWidget {
  const Label(this.text, {super.key, this.style = Hawk.label});

  final String text;
  final TextStyle style;

  @override
  Widget build(BuildContext context) =>
      Text(text.toUpperCase(), semanticsLabel: text, maxLines: 1, overflow: TextOverflow.ellipsis, style: style);
}

class Dot extends StatelessWidget {
  const Dot(this.tone, {super.key});

  final Color tone;

  @override
  Widget build(BuildContext context) => SizedBox.square(dimension: 6, child: ColoredBox(color: tone));
}

class Tag extends StatelessWidget {
  const Tag(this.text, {super.key, this.tone, this.solid = false});

  final String text;
  final Color? tone;
  final bool solid;

  @override
  Widget build(BuildContext context) {
    final tone = this.tone;
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 3),
      decoration: BoxDecoration(
        color: solid ? tone : null,
        border: Border.all(color: tone == null ? Hawk.lineStrong : (solid ? tone : Hawk.tint(tone, 0.4))),
      ),
      child: Label(
        text,
        style: Hawk.label.copyWith(
          fontSize: 9.5,
          letterSpacing: 0.95,
          height: 1.1,
          color: !solid
              ? tone ?? Hawk.fg2
              : tone == Hawk.accent
              ? Hawk.onAccent
              : Hawk.base,
        ),
      ),
    );
  }
}

enum Look {
  plain,

  /// The one thing to do here.
  primary,

  /// Opens a live session.
  accent,

  /// Beside the others, without a frame.
  ghost,

  /// Can't be undone.
  danger,
}

class HawkButton extends StatelessWidget {
  const HawkButton(this.text, {super.key, required this.onPressed, this.look = Look.plain, this.small = false});

  final String text;
  final VoidCallback? onPressed;
  final Look look;
  final bool small;

  @override
  Widget build(BuildContext context) {
    final (Color? fill, Color ink, Color edge) = switch (look) {
      Look.plain => (null, Hawk.fg, Hawk.lineStrong),
      Look.primary => (Hawk.fg, Hawk.base, Hawk.fg),
      Look.accent => (Hawk.accent, Hawk.onAccent, Hawk.accent),
      Look.ghost => (null, Hawk.fg2, Colors.transparent),
      Look.danger => (null, Hawk.err, Hawk.tint(Hawk.err, 0.45)),
    };
    T when<T>(Set<WidgetState> states, {required T disabled, required T active, required T rest}) {
      if (states.contains(WidgetState.disabled)) return disabled;
      const active_ = {WidgetState.hovered, WidgetState.pressed};
      return states.any(active_.contains) ? active : rest;
    }

    final lit = fill == null ? Hawk.hover : Color.lerp(fill, Colors.white, 0.28)!;
    final height = Hawk.controlHeight(context) - (small ? 8 : 0);
    return TextButton(
      onPressed: onPressed,
      style: ButtonStyle(
        minimumSize: WidgetStatePropertyAll(Size(0, height)),
        padding: WidgetStatePropertyAll(EdgeInsets.symmetric(horizontal: small ? 8 : 12)),
        tapTargetSize: Hawk.isTouch(context) ? MaterialTapTargetSize.padded : MaterialTapTargetSize.shrinkWrap,
        visualDensity: VisualDensity.standard,
        textStyle: WidgetStatePropertyAll(
          TextStyle(
            fontFamily: Hawk.sans,
            fontSize: small ? 10 : 11,
            fontWeight: FontWeight.w600,
            letterSpacing: small ? 0.8 : 0.88,
          ),
        ),
        overlayColor: const WidgetStatePropertyAll(Colors.transparent),
        backgroundColor: WidgetStateProperty.resolveWith(
          (states) => when(states, disabled: Colors.transparent, active: lit, rest: fill ?? Colors.transparent),
        ),
        foregroundColor: WidgetStateProperty.resolveWith(
          (states) => when(states, disabled: Hawk.fg3, active: look == Look.ghost ? Hawk.fg : ink, rest: ink),
        ),
        shape: WidgetStateProperty.resolveWith((states) {
          final color = states.contains(WidgetState.focused)
              ? (look == Look.accent ? Hawk.fg : Hawk.accent)
              : when(states, disabled: Hawk.line, active: fill == null ? Hawk.fg3 : lit, rest: edge);
          return RoundedRectangleBorder(side: BorderSide(color: color));
        }),
      ),
      child: Text(text.toUpperCase(), semanticsLabel: text, maxLines: 1, softWrap: false),
    );
  }
}

/// A text field under its name.
class Field extends StatelessWidget {
  const Field({
    super.key,
    required this.label,
    required this.controller,
    required this.onSubmitted,
    this.hint,
    this.keyboard,
    this.autofill,
    this.secret = false,
    this.autofocus = false,
    this.last = false,
    this.lines = 1,
  });

  final String label;
  final TextEditingController controller;
  final VoidCallback onSubmitted;
  final String? hint;
  final TextInputType? keyboard;
  final String? autofill;
  final bool secret;
  final bool autofocus;

  /// Enter sends the form instead of going to the next field.
  final bool last;

  /// How many it has room for. With several, Enter goes to the next.
  final int lines;

  @override
  Widget build(BuildContext context) {
    final touch = Hawk.isTouch(context);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: 6,
      children: [
        ExcludeSemantics(child: Label(label)),
        Semantics(
          label: label,
          child: TextField(
            controller: controller,
            autofocus: autofocus,
            autocorrect: false,
            enableSuggestions: false,
            obscureText: secret,
            minLines: lines,
            maxLines: lines == 1 ? 1 : 10,
            keyboardType: lines == 1 ? keyboard : TextInputType.multiline,
            autofillHints: autofill == null ? null : [autofill!],
            textInputAction: lines > 1
                ? TextInputAction.newline
                : last
                ? TextInputAction.done
                : TextInputAction.next,
            cursorWidth: 1,
            style: Hawk.mono.copyWith(fontSize: touch ? 15 : 12.5),
            decoration: InputDecoration(
              hintText: hint,
              contentPadding: EdgeInsets.symmetric(horizontal: 10, vertical: touch ? 13 : 8),
            ),
            onSubmitted: last ? (_) => onSubmitted() : null,
          ),
        ),
      ],
    );
  }
}

class ErrorNote extends StatelessWidget {
  const ErrorNote(this.text, {super.key});

  final String text;

  @override
  Widget build(BuildContext context) => Semantics(
    liveRegion: true,
    child: Container(
      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
      decoration: BoxDecoration(
        color: Hawk.tint(Hawk.err, 0.07, Hawk.base),
        border: Border.all(color: Hawk.tint(Hawk.err, 0.45)),
      ),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 10,
        children: [
          const Padding(
            padding: EdgeInsets.only(top: 1),
            child: Tag('Error', tone: Hawk.err),
          ),
          Expanded(child: Text(text)),
        ],
      ),
    ),
  );
}

/// One figure of a [MetricStrip].
typedef Metric = ({String label, String value, Color? dot});

/// A row of named figures, split by hairlines, and more rows if it must.
class MetricStrip extends StatelessWidget {
  const MetricStrip(this.metrics, {super.key});

  final List<Metric> metrics;

  @override
  Widget build(BuildContext context) => DecoratedBox(
    decoration: const BoxDecoration(
      border: Border(top: Hawk.hairline, bottom: Hawk.hairline),
    ),
    child: LayoutBuilder(
      builder: (context, constraints) {
        final columns = (constraints.maxWidth / 120).floor().clamp(1, metrics.length);
        return Column(
          children: [
            for (var row = 0; row < metrics.length; row += columns)
              DecoratedBox(
                decoration: BoxDecoration(border: Border(top: row == 0 ? BorderSide.none : Hawk.hairline)),
                child: Row(
                  children: [
                    for (var column = 0; column < columns; column++)
                      Expanded(
                        child: DecoratedBox(
                          decoration: BoxDecoration(
                            border: Border(left: column == 0 ? BorderSide.none : Hawk.hairline),
                          ),
                          child: row + column < metrics.length
                              ? _metric(metrics[row + column])
                              : const SizedBox(height: 50),
                        ),
                      ),
                  ],
                ),
              ),
          ],
        );
      },
    ),
  );

  Widget _metric(Metric metric) => Container(
    height: 50,
    padding: const EdgeInsets.symmetric(horizontal: 12),
    child: Column(
      mainAxisAlignment: MainAxisAlignment.center,
      crossAxisAlignment: CrossAxisAlignment.start,
      spacing: 3,
      children: [
        Label(metric.label),
        Row(
          spacing: 7,
          children: [
            if (metric.dot != null) Dot(metric.dot!),
            Expanded(
              child: Text(
                metric.value,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: Hawk.mono.copyWith(fontSize: 13),
              ),
            ),
          ],
        ),
      ],
    ),
  );
}

/// Bars across the top and bottom: cells split by hairlines.
class Bar extends StatelessWidget {
  const Bar({super.key, required this.height, required this.children, this.bottom = false, this.edge = Hawk.line});

  final double height;
  final List<Widget> children;
  final bool bottom;
  final Color edge;

  @override
  Widget build(BuildContext context) {
    final side = BorderSide(color: edge);
    return Container(
      height: height,
      decoration: BoxDecoration(
        color: Hawk.rail,
        border: bottom ? Border(top: side) : Border(bottom: side),
      ),
      child: Row(crossAxisAlignment: CrossAxisAlignment.stretch, children: children),
    );
  }
}

class BarCell extends StatelessWidget {
  const BarCell({super.key, required this.child, this.onTap, this.end = false, this.color, this.padding = 10});

  final Widget child;
  final VoidCallback? onTap;

  /// At the end of the bar: its hairline is on the other side.
  final bool end;
  final Color? color;
  final double padding;

  @override
  Widget build(BuildContext context) {
    final cell = Container(
      padding: EdgeInsets.symmetric(horizontal: padding),
      alignment: Alignment.center,
      decoration: BoxDecoration(
        border: Border(left: end ? Hawk.hairline : BorderSide.none, right: end ? BorderSide.none : Hawk.hairline),
      ),
      child: child,
    );
    return Material(
      color: color ?? Colors.transparent,
      child: onTap == null ? cell : InkWell(onTap: onTap, child: cell),
    );
  }
}

/// Asks something in the app's own look. Null when it's dismissed.
Future<T?> ask<T>(BuildContext context, {required String title, required Widget body, required List<Widget> actions}) =>
    showDialog<T>(
      context: context,
      builder: (_) => HawkDialog(title: title, body: body, actions: actions),
    );

class HawkDialog extends StatelessWidget {
  const HawkDialog({super.key, required this.title, required this.body, this.actions = const [], this.width = 400});

  final double width;
  final String title;
  final Widget body;
  final List<Widget> actions;

  @override
  Widget build(BuildContext context) => Dialog(
    child: ConstrainedBox(
      constraints: BoxConstraints(maxWidth: width),
      child: Padding(
        padding: const EdgeInsets.all(20),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          spacing: 16,
          children: [
            Text(title, style: Theme.of(context).textTheme.titleMedium),
            // A phone on its side has little room.
            Flexible(child: SingleChildScrollView(child: body)),
            if (actions.isNotEmpty) Row(mainAxisAlignment: MainAxisAlignment.end, spacing: 8, children: actions),
          ],
        ),
      ),
    ),
  );
}

/// Light text on the system's bars, which the app draws behind.
const systemBars = SystemUiOverlayStyle(
  statusBarColor: Colors.transparent,
  statusBarIconBrightness: Brightness.light,
  systemNavigationBarColor: Hawk.rail,
  systemNavigationBarIconBrightness: Brightness.light,
);
