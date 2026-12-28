import 'dart:async';
import 'dart:ui' show clampDouble;

import 'package:flutter/gestures.dart';
import 'package:material_ui/material_ui.dart';

import 'src/rust/api.dart';
import 'touch_gestures.dart';

/// The machine's picture in the room there is, driven by fingers. A mouse or a pen
/// on it is the [picture]'s own to deal with.
class TouchView extends StatefulWidget {
  const TouchView({
    super.key,
    required this.client,
    required this.mode,
    required this.aspectRatio,
    required this.picture,
    this.onTouch,
    this.onZoomed,
  });

  final Client client;
  final TouchMode mode;
  final double aspectRatio;
  final Widget picture;
  final VoidCallback? onTouch;
  final ValueChanged<bool>? onZoomed;

  @override
  State<TouchView> createState() => TouchViewState();
}

class TouchViewState extends State<TouchView> {
  /// How close to an edge the pointer gets, zoomed in, before the picture moves
  /// along with it.
  static const _margin = 48.0;

  late final _gestures = TouchGestures(widget.mode);
  Zoom _zoom = noZoom;
  Size _room = Size.zero;

  /// Where the picture sits, unzoomed.
  Rect _picture = Rect.zero;

  /// The machine's pointer, as fractions of the picture. The stream doesn't show it,
  /// so it's drawn.
  Offset _pointer = const Offset(0.5, 0.5);

  /// A finger has been here: with only a mouse, there's nothing to draw.
  bool _touched = false;
  Timer? _due;

  /// The picture as shown.
  Rect get _shown => _zoom.offset + _picture.topLeft * _zoom.scale & _picture.size * _zoom.scale;
  Offset get _pointerAt => _shown.topLeft + Offset(_pointer.dx * _shown.width, _pointer.dy * _shown.height);

  void resetZoom() => setState(() => _show(noZoom));

  @override
  void didUpdateWidget(TouchView oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.mode != widget.mode) _run(_gestures.setMode(widget.mode));
  }

  @override
  void dispose() {
    _due?.cancel();
    // Nothing stays pressed on the machine.
    _run(_gestures.reset());
    super.dispose();
  }

  void _show(Zoom zoom) {
    final next = clampZoom(zoom, _room, _picture);
    final before = _gestures.zoomed;
    _zoom = next.scale <= 1.001 ? noZoom : next;
    _gestures.zoomed = _zoom != noZoom;
    if (_gestures.zoomed != before) widget.onZoomed?.call(!before);
  }

  void _aim(Offset pointer) => _pointer = Offset(clampDouble(pointer.dx, 0, 1), clampDouble(pointer.dy, 0, 1));

  void _sendPointer() => widget.client.moveMouse(x: _pointer.dx, y: _pointer.dy);

  /// [now] is by the events' clock.
  void _act(List<GestureAction> actions, Duration now) {
    if (!mounted) return;
    if (actions.isNotEmpty) setState(() => _run(actions));
    _due?.cancel();
    if (_gestures.deadline case final at?) {
      _due = Timer(at > now ? at - now : Duration.zero, () => _act(_gestures.tick(at), at));
    }
  }

  void _run(List<GestureAction> actions) {
    for (final action in actions) {
      switch (action) {
        case MoveBy(:final delta):
          _aim(_pointer + Offset(delta.dx / _shown.width, delta.dy / _shown.height));
          _sendPointer();
          if (_gestures.zoomed) _show(followPoint(_zoom, _pointerAt, _room, _margin));
        case PointAt(:final position):
          final at = position - _shown.topLeft;
          _aim(Offset(at.dx / _shown.width, at.dy / _shown.height));
          _sendPointer();
        case PressButton(:final right, :final down):
          // It goes where it's drawn, whatever moved the machine's meanwhile.
          if (down && widget.mode == TouchMode.trackpad) _sendPointer();
          widget.client.pressButton(button: right ? MouseButton.right : MouseButton.left, down: down);
        case TurnWheel(:final x, :final y):
          if (widget.mode == TouchMode.trackpad) _sendPointer();
          widget.client.turnWheel(x: x, y: y);
        case ZoomBy(:final factor, :final from, :final to):
          _show(zoomAbout(_zoom, factor, from, to));
        case PanBy(:final delta):
          _show((scale: _zoom.scale, offset: _zoom.offset + delta));
        case ResetZoom():
          _show(noZoom);
      }
    }
  }

  bool _isFinger(PointerEvent event) => event.kind == PointerDeviceKind.touch;

  void _onDown(PointerDownEvent event) {
    if (!_isFinger(event)) return;
    if (!_touched) setState(() => _touched = true);
    widget.onTouch?.call();
    _act(_gestures.down(event.pointer, event.localPosition, event.timeStamp), event.timeStamp);
  }

  void _onMove(PointerMoveEvent event) {
    if (!_isFinger(event)) return;
    _act(_gestures.move(event.pointer, event.localPosition, event.timeStamp), event.timeStamp);
  }

  void _onUp(PointerUpEvent event) {
    if (!_isFinger(event)) return;
    _act(_gestures.up(event.pointer, event.localPosition, event.timeStamp), event.timeStamp);
  }

  void _onCancel(PointerCancelEvent event) {
    if (!_isFinger(event)) return;
    _act(_gestures.cancel(event.pointer, event.timeStamp), event.timeStamp);
  }

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, constraints) {
      _room = constraints.biggest;
      final fitted = applyBoxFit(BoxFit.contain, Size(widget.aspectRatio, 1), _room).destination;
      _picture = Alignment.center.inscribe(fitted, Offset.zero & _room);
      // The room may have changed: turned, or with the keyboard up.
      _zoom = _gestures.zoomed ? clampZoom(_zoom, _room, _picture) : noZoom;
      return Listener(
        behavior: HitTestBehavior.opaque,
        onPointerDown: _onDown,
        onPointerMove: _onMove,
        onPointerUp: _onUp,
        onPointerCancel: _onCancel,
        child: ClipRect(
          child: Stack(
            children: [
              Positioned.fromRect(rect: _shown, child: widget.picture),
              if (_touched && widget.mode == TouchMode.trackpad)
                Positioned(
                  left: _pointerAt.dx,
                  top: _pointerAt.dy,
                  child: const IgnorePointer(
                    child: CustomPaint(size: Size(12, 18), painter: _Arrow()),
                  ),
                ),
            ],
          ),
        ),
      );
    },
  );
}

/// The dashboard's (dashboard/src/pages/Machines.tsx).
class _Arrow extends CustomPainter {
  const _Arrow();

  @override
  void paint(Canvas canvas, Size size) {
    final path = Path()
      ..addPolygon(const [
        Offset(0.5, 0.5),
        Offset(0.5, 14.5),
        Offset(4, 11.2),
        Offset(6.4, 16.8),
        Offset(8.6, 15.9),
        Offset(6.3, 10.4),
        Offset(11, 10.4),
      ], true);
    canvas
      ..drawPath(path, Paint()..color = Colors.white)
      ..drawPath(
        path,
        Paint()
          ..style = PaintingStyle.stroke
          ..strokeJoin = StrokeJoin.round,
      );
  }

  @override
  bool shouldRepaint(_Arrow old) => false;
}
