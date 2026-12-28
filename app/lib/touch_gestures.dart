import 'dart:math';
import 'dart:ui';

// Touch gestures on the live view, from positions and times alone, so that
// every case can be tested. It's dashboard/src/input/touchGestures.ts in Dart,
// tests included: change them together.

/// How the fingers are read.
enum TouchMode {
  /// The screen is a laptop's touchpad. A drag moves the machine's pointer by how
  /// far the finger went (further for a quick flick), a tap clicks where the
  /// pointer is, two fingers tapped right-click, a finger held then dragged
  /// drags, and two fingers dragged scroll.
  trackpad,

  /// The finger is the pointer. A tap clicks there, a drag drags, a long press
  /// right-clicks, and two fingers dragged scroll.
  direct,

  /// Nothing goes to the machine: one finger moves the zoomed picture.
  view,
}

// In every mode, two fingers pinched zoom the picture on this screen (never
// the machine's), and moving them meanwhile moves it.

sealed class GestureAction {
  const GestureAction();
}

/// trackpad: move the pointer by this much of the picture as shown.
final class MoveBy extends GestureAction {
  const MoveBy(this.delta);
  final Offset delta;
}

/// direct: put the pointer under this point.
final class PointAt extends GestureAction {
  const PointAt(this.position);
  final Offset position;
}

final class PressButton extends GestureAction {
  const PressButton({required this.down, this.right = false});
  final bool right;
  final bool down;
}

/// In notches; positive is up and right.
final class TurnWheel extends GestureAction {
  const TurnWheel(this.x, this.y);
  final double x;
  final double y;
}

/// Scale the picture about [from], which ends up at [to].
final class ZoomBy extends GestureAction {
  const ZoomBy(this.factor, this.from, this.to);
  final double factor;
  final Offset from;
  final Offset to;
}

/// view: move the picture by this much.
final class PanBy extends GestureAction {
  const PanBy(this.delta);
  final Offset delta;
}

final class ResetZoom extends GestureAction {
  const ResetZoom();
}

/// How far a finger can wander and still be tapping, or held still.
const tapSlop = 10.0;

/// A press held still this long is a hold.
const holdTime = Duration(milliseconds: 450);

/// Two fingers tapping: both down and up within this long.
const twoTapTime = Duration(milliseconds: 300);

/// A second two-finger tap this soon after the first is a double tap.
const doubleTapTime = Duration(milliseconds: 350);

/// Two fingers pinch once the gap between them changes this much, or scroll
/// once their midpoint moves this far, whichever comes first.
const pinchSlop = 24.0;
const scrollSlop = 12.0;

/// Finger travel for one notch, about three lines of text.
const wheelNotch = 48.0;

/// Scrolling goes out in quarter notches: smooth where the machine's programs take
/// less than a notch, and not a message per pixel.
const wheelStep = 0.25;

/// A slow finger moves the pointer as far as it went, a fast one up to four
/// times as far.
double acceleration(double distance, Duration time) {
  final speed = distance / max(1, time.inMicroseconds / 1000);
  return min(4, 1 + 1.5 * max(0, speed - 0.15));
}

class _Finger {
  _Finger(this.at) : start = at;
  Offset at;
  Offset start;

  bool get still => (at - start).distance <= tapSlop;
}

enum _Phase {
  idle,

  /// One finger down, not yet a tap, a drag or a hold.
  one,
  drag,

  /// One finger held still: the left button is down (trackpad), or the right
  /// click went (direct).
  hold,

  /// Two fingers down, not yet a tap, a scroll or a pinch.
  two,

  /// One of a two-finger tap is up; the other's lift finishes it.
  twoTap,
  scroll,
  pinch,

  /// Over: the fingers still down do nothing until all are up.
  spent,
}

/// Times are the events' own, or [tick]'s.
class TouchGestures {
  TouchGestures(this._mode);

  /// A two-finger tap then waits to see whether another follows, which resets
  /// the zoom, before right-clicking.
  bool zoomed = false;

  TouchMode _mode;
  _Phase _phase = _Phase.idle;
  final _fingers = <int, _Finger>{};

  /// Fingers past the two of a gesture, or landing once it's decided.
  final _ignored = <int>{};
  bool _held = false;
  Duration _downAt = Duration.zero;
  Duration _lastAt = Duration.zero;

  // Two fingers: when the second landed, the gap and the midpoint at the last
  // move, and whether it can still be a tap.
  Duration _twoAt = Duration.zero;
  bool _mayTap = false;
  double _gap = 0;
  Offset _middle = Offset.zero;

  // The axes a scroll is locked to, and the travel not sent yet.
  bool _scrollX = true;
  bool _scrollY = true;
  double _wheelX = 0;
  double _wheelY = 0;

  Duration? _lastTwoTap;

  /// When a right click waiting for a double tap is due, and where.
  Duration? _rightAt;
  Offset _right = Offset.zero;

  /// Whatever was held is let go.
  List<GestureAction> setMode(TouchMode mode) {
    final out = reset();
    _mode = mode;
    return out;
  }

  /// As if every finger had been lifted somewhere that didn't count.
  List<GestureAction> reset() {
    final out = _release();
    _fingers.clear();
    _ignored.clear();
    _phase = _Phase.idle;
    _rightAt = null;
    return out;
  }

  bool get _holding => _phase == _Phase.one && _mode != TouchMode.view;

  /// When [tick] next has something to do.
  Duration? get deadline {
    final hold = _holding ? _downAt + holdTime : null;
    final right = _rightAt;
    if (hold == null || right == null) return hold ?? right;
    return hold < right ? hold : right;
  }

  List<GestureAction> tick(Duration now) {
    final out = <GestureAction>[];
    if (_rightAt case final at? when now >= at) {
      _rightAt = null;
      out.addAll(_rightClick(_right));
    }
    if (_holding && now - _downAt >= holdTime) {
      _phase = _Phase.hold;
      if (_mode == TouchMode.trackpad) {
        _held = true;
        out.add(const PressButton(down: true));
      } else {
        out.addAll(_rightClick(_fingers.values.single.start));
      }
    }
    return out;
  }

  List<GestureAction> down(int id, Offset at, Duration now) {
    final out = tick(now);
    if (_fingers.isEmpty) {
      _fingers[id] = _Finger(at);
      _phase = _Phase.one;
      _downAt = _lastAt = now;
      return out;
    }
    // A second finger makes it two, unless the first is holding a button down
    // (its drag goes on) or the gesture is over.
    if (_fingers.length != 1 || !(_phase == _Phase.one || (_phase == _Phase.drag && !_held))) {
      _ignored.add(id);
      return out;
    }
    final first = _fingers.values.single;
    _fingers[id] = _Finger(at);
    // It starts here for the first finger too.
    first.start = first.at;
    _mayTap = _phase == _Phase.one;
    _phase = _Phase.two;
    _twoAt = now;
    _gap = (at - first.at).distance;
    _middle = (at + first.at) / 2;
    return out;
  }

  List<GestureAction> move(int id, Offset at, Duration now) {
    final out = tick(now);
    final finger = _fingers[id];
    if (finger == null) return out;
    final delta = at - finger.at;
    if (delta == Offset.zero) return out;
    finger.at = at;
    final since = now - _lastAt;
    _lastAt = now;

    switch (_phase) {
      case _Phase.one:
        // All of it since the press counts, so a slow start isn't lost.
        final travel = at - finger.start;
        if (finger.still) break;
        _phase = _Phase.drag;
        switch (_mode) {
          case TouchMode.trackpad:
            out.add(MoveBy(travel * acceleration(travel.distance, now - _downAt)));
          case TouchMode.direct:
            _held = true;
            out.addAll([PointAt(finger.start), const PressButton(down: true), PointAt(at)]);
          case TouchMode.view:
            out.add(PanBy(travel));
        }
      case _Phase.drag:
        out.add(switch (_mode) {
          TouchMode.trackpad => MoveBy(delta * acceleration(delta.distance, since)),
          TouchMode.direct => PointAt(at),
          TouchMode.view => PanBy(delta),
        });
      case _Phase.hold:
        // A long press in direct mode has had its right click.
        if (_mode == TouchMode.trackpad) out.add(MoveBy(delta * acceleration(delta.distance, since)));
      case _Phase.twoTap:
        if (!finger.still) _phase = _Phase.spent;
      case _Phase.two || _Phase.scroll || _Phase.pinch:
        out.addAll(_moveTwo(now));
      case _Phase.idle || _Phase.spent:
    }
    return out;
  }

  List<GestureAction> up(int id, Offset at, Duration now) {
    if (_ignored.remove(id)) return tick(now);
    final out = move(id, at, now);
    if (_fingers.remove(id) == null) return out;

    switch (_phase) {
      case _Phase.one when _mode != TouchMode.view:
        if (_mode == TouchMode.direct) out.add(PointAt(at));
        out.addAll(const [PressButton(down: true), PressButton(down: false)]);
      case _Phase.drag || _Phase.hold:
        out.addAll(_release());
      case _Phase.two when _mayTap && now - _twoAt <= twoTapTime:
        _phase = _Phase.twoTap;
        _right = (at + _fingers.values.single.at) / 2;
        return out;
      case _Phase.twoTap when now - _twoAt <= twoTapTime * 2:
        out.addAll(_twoFingerTap(now));
      default:
    }
    _lifted();
    return out;
  }

  /// The system took the finger: nothing it was doing counts.
  List<GestureAction> cancel(int id, Duration now) {
    final out = tick(now);
    if (_ignored.remove(id) || _fingers.remove(id) == null) return out;
    out.addAll(_release());
    _lifted();
    return out;
  }

  void _lifted() {
    _phase = _fingers.isEmpty ? _Phase.idle : _Phase.spent;
    if (_fingers.isEmpty) _ignored.clear();
  }

  List<GestureAction> _release() {
    if (!_held) return [];
    _held = false;
    return [const PressButton(down: false)];
  }

  List<GestureAction> _rightClick(Offset at) => [
    if (_mode == TouchMode.direct) PointAt(at),
    if (_mode != TouchMode.view) ...const [PressButton(right: true, down: true), PressButton(right: true, down: false)],
  ];

  List<GestureAction> _twoFingerTap(Duration now) {
    final last = _lastTwoTap;
    final again = last != null && now - last <= doubleTapTime;
    _lastTwoTap = again ? null : now;
    if (_mode == TouchMode.view) return again ? const [ResetZoom()] : const [];
    if (!zoomed) return _rightClick(_right);
    if (again && _rightAt != null) {
      _rightAt = null;
      return const [ResetZoom()];
    }
    _rightAt = now + doubleTapTime;
    return const [];
  }

  List<GestureAction> _moveTwo(Duration now) {
    final [a, b] = _fingers.values.toList();
    final gap = (b.at - a.at).distance;
    final middle = (a.at + b.at) / 2;
    if (!a.still || !b.still || now - _twoAt > twoTapTime) _mayTap = false;

    if (_phase == _Phase.two) {
      final startGap = (b.start - a.start).distance;
      final start = (a.start + b.start) / 2;
      final travel = middle - start;
      final pinching = (gap - startGap).abs() > pinchSlop;
      if (!pinching && travel.distance <= scrollSlop) return const [];
      _mayTap = false;
      _middle = start;
      // Watching only, there's nothing to scroll.
      if (pinching || _mode == TouchMode.view) {
        _phase = _Phase.pinch;
        _gap = startGap;
      } else {
        _phase = _Phase.scroll;
        // Mostly one way is that way only, so a slanted swipe doesn't scroll
        // sideways too.
        _scrollX = travel.dx.abs() * 2 > travel.dy.abs();
        _scrollY = travel.dy.abs() * 2 > travel.dx.abs();
        _wheelX = _wheelY = 0;
      }
    }

    if (_phase == _Phase.pinch) {
      final zoom = ZoomBy(_gap > 0 && gap > 0 ? gap / _gap : 1, _middle, middle);
      _gap = gap;
      _middle = middle;
      return [zoom];
    }

    // What's shown follows the fingers, as on a phone: moving them down shows
    // what's above, which is the wheel turned up.
    if (_scrollX) _wheelX -= (middle.dx - _middle.dx) / wheelNotch;
    if (_scrollY) _wheelY += (middle.dy - _middle.dy) / wheelNotch;
    _middle = middle;
    final x = (_wheelX / wheelStep).truncate() * wheelStep;
    final y = (_wheelY / wheelStep).truncate() * wheelStep;
    if (x == 0 && y == 0) return const [];
    _wheelX -= x;
    _wheelY -= y;
    return [TurnWheel(x, y)];
  }
}

/// How the picture is zoomed: scaled about the top left of its room, then
/// moved.
typedef Zoom = ({double scale, Offset offset});

const Zoom noZoom = (scale: 1, offset: Offset.zero);
const mostZoom = 6.0;

/// Scales by [factor], kept in bounds, with what's under [from] landing under
/// [to].
Zoom zoomAbout(Zoom zoom, double factor, Offset from, Offset to) {
  final scale = clampDouble(zoom.scale * factor, 1, mostZoom);
  return (scale: scale, offset: to - (from - zoom.offset) / zoom.scale * scale);
}

/// Keeps the picture ([picture] is where it sits unzoomed) covering its room
/// where it's big enough to, and centred where it isn't.
Zoom clampZoom(Zoom zoom, Size room, Rect picture) {
  double axis(double offset, double size, double start, double extent) {
    final scaled = zoom.scale * extent;
    if (scaled <= size) return (size - scaled) / 2 - zoom.scale * start;
    return clampDouble(offset, size - zoom.scale * (start + extent), 0 - zoom.scale * start);
  }

  return (
    scale: zoom.scale,
    offset: Offset(
      axis(zoom.offset.dx, room.width, picture.left, picture.width),
      axis(zoom.offset.dy, room.height, picture.top, picture.height),
    ),
  );
}

/// Moves the picture so that a point of the room is at least [margin] from its
/// edges.
Zoom followPoint(Zoom zoom, Offset point, Size room, double margin) {
  double shift(double at, double size) {
    final least = min(margin, size / 2);
    return clampDouble(at, least, size - least) - at;
  }

  return (scale: zoom.scale, offset: zoom.offset + Offset(shift(point.dx, room.width), shift(point.dy, room.height)));
}
