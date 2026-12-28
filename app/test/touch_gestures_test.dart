import 'dart:math';
import 'dart:ui';

import 'package:flutter_test/flutter_test.dart';
import 'package:hawk/touch_gestures.dart';

// dashboard/src/input/touchGestures.test.ts in Dart: change them together.

Duration ms(int time) => Duration(milliseconds: time);

/// Keeps every action, in order.
class Fingers {
  Fingers(TouchMode mode) : gestures = TouchGestures(mode);

  final TouchGestures gestures;
  final actions = <GestureAction>[];
  Duration now = ms(1000);

  void wait(int time) => now += ms(time);
  void down(int id, double x, double y) => actions.addAll(gestures.down(id, Offset(x, y), now));
  void move(int id, double x, double y) => actions.addAll(gestures.move(id, Offset(x, y), now));
  void up(int id, double x, double y) => actions.addAll(gestures.up(id, Offset(x, y), now));
  void cancel(int id) => actions.addAll(gestures.cancel(id, now));
  void tick([Duration time = Duration.zero]) {
    now += time;
    actions.addAll(gestures.tick(now));
  }

  /// In steps, so that its speed is a real drag's.
  void drag(int id, Offset from, Offset to, {int steps = 10, int time = 16}) {
    for (var i = 1; i <= steps; i++) {
      wait(time);
      final at = Offset.lerp(from, to, i / steps)!;
      move(id, at.dx, at.dy);
    }
  }

  void twoTap() {
    down(1, 100, 100);
    down(2, 160, 100);
    wait(60);
    up(1, 100, 100);
    up(2, 160, 100);
  }

  List<String> get kinds => [
    for (final action in actions)
      switch (action) {
        MoveBy() => 'move',
        PointAt(:final position) => 'point ${position.dx.round()} ${position.dy.round()}',
        PressButton(:final right, :final down) => '${right ? 'right' : 'left'} ${down ? 'down' : 'up'}',
        TurnWheel() => 'wheel',
        ZoomBy() => 'zoom',
        PanBy() => 'pan',
        ResetZoom() => 'reset',
      },
  ];

  Iterable<T> of<T extends GestureAction>() => actions.whereType<T>();
  Offset get moved => of<MoveBy>().fold(Offset.zero, (sum, move) => sum + move.delta);
  double get turnedX => of<TurnWheel>().fold(0, (sum, wheel) => sum + wheel.x);
  double get turnedY => of<TurnWheel>().fold(0, (sum, wheel) => sum + wheel.y);

  /// Every button pressed was let go again.
  bool get balanced {
    final held = <bool>{};
    for (final press in of<PressButton>()) {
      if (!(press.down ? held.add(press.right) : held.remove(press.right))) return false;
    }
    return held.isEmpty;
  }
}

void main() {
  const click = ['left down', 'left up'];
  const rightClick = ['right down', 'right up'];

  group('trackpad', () {
    Fingers trackpad() => Fingers(TouchMode.trackpad);

    test('a tap clicks where the pointer is, wobbling or not', () {
      for (final wobble in [0.0, 2.0, tapSlop - 1]) {
        final f = trackpad()..down(1, 100, 100);
        f
          ..wait(30)
          ..move(1, 100 + wobble, 100)
          ..wait(30)
          ..up(1, 100 + wobble, 100);
        expect(f.kinds, click);
      }
    });

    test('a slow drag moves the pointer as far as the finger went, and doesn\'t click', () {
      final f = trackpad()
        ..down(1, 100, 100)
        ..drag(1, const Offset(100, 100), const Offset(130, 140), steps: 20, time: 40)
        ..up(1, 130, 140);
      expect(f.of<PressButton>(), isEmpty);
      expect(f.moved.dx, closeTo(30, 1e-6));
      expect(f.moved.dy, closeTo(40, 1e-6));
    });

    test('a flick goes further than a slow drag', () {
      Fingers over(int time) => trackpad()
        ..down(1, 0, 0)
        ..drag(1, Offset.zero, const Offset(200, 0), steps: 20, time: time)
        ..up(1, 200, 0);
      expect(over(4).moved.dx, greaterThan(over(50).moved.dx * 1.5));
      expect(acceleration(1, ms(100)), 1);
      expect(acceleration(1000, ms(1)), 4);
      expect(acceleration(10, ms(10)), greaterThan(1));
    });

    test('hold then drag holds the left button down along the drag', () {
      final f = trackpad()
        ..down(1, 100, 100)
        ..tick(holdTime);
      expect(f.kinds, ['left down']);
      f
        ..drag(1, const Offset(100, 100), const Offset(160, 100))
        ..up(1, 160, 100);
      expect(f.kinds.where((kind) => kind != 'move'), click);
      expect(f.kinds.last, 'left up');
      expect(f.moved.dx, greaterThan(0));
    });

    test('the hold counts even when no tick came before the next event', () {
      final f = trackpad()
        ..down(1, 100, 100)
        ..wait(460)
        ..move(1, 140, 100)
        ..up(1, 140, 100);
      expect(f.kinds, ['left down', 'move', 'left up']);
    });

    test('a hold lifted without moving is a click', () {
      final f = trackpad()
        ..down(1, 100, 100)
        ..tick(holdTime)
        ..up(1, 100, 100);
      expect(f.kinds, click);
    });

    test('moving first never holds', () {
      final f = trackpad()
        ..down(1, 100, 100)
        ..wait(50)
        ..move(1, 130, 100)
        ..tick(holdTime * 2)
        ..up(1, 130, 100);
      expect(f.of<PressButton>(), isEmpty);
      expect(f.gestures.deadline, isNull);
    });

    test('there\'s a deadline only while one finger is undecided', () {
      final f = trackpad()..down(1, 100, 100);
      expect(f.gestures.deadline, f.now + holdTime);
      f
        ..wait(10)
        ..down(2, 200, 100);
      expect(f.gestures.deadline, isNull);
    });

    test('two fingers tapped together right-click, unless held too long', () {
      for (final (time, kinds) in [(80, rightClick), (600, <String>[])]) {
        final f = trackpad()
          ..down(1, 100, 100)
          ..wait(20)
          ..down(2, 160, 100)
          ..wait(time)
          ..up(1, 100, 100)
          ..wait(20)
          ..up(2, 160, 100);
        expect(f.kinds, kinds);
      }
    });

    test('a two-finger tap whose second finger then drags is no click', () {
      final f = trackpad()
        ..down(1, 100, 100)
        ..down(2, 160, 100)
        ..wait(50)
        ..up(1, 100, 100)
        ..move(2, 200, 100)
        ..up(2, 200, 100);
      expect(f.actions, isEmpty);
    });

    test('two fingers dragged down scroll up, in quarter notches, and click nothing', () {
      final f = trackpad()
        ..down(1, 100, 100)
        ..down(2, 160, 100);
      for (var y = 100.0; y <= 100 + wheelNotch * 2; y += 4) {
        f
          ..wait(16)
          ..move(1, 100, y)
          ..move(2, 160, y);
      }
      f
        ..up(1, 100, 100 + wheelNotch * 2)
        ..up(2, 160, 100 + wheelNotch * 2);
      expect(f.of<TurnWheel>().length, greaterThan(1));
      for (final wheel in f.of<TurnWheel>()) {
        expect(wheel.x, 0);
        expect(wheel.y % wheelStep, 0);
        expect(wheel.y, greaterThan(0));
      }
      expect(f.turnedY, inInclusiveRange(1.25, 2));
      expect(f.of<PressButton>(), isEmpty);
    });

    test('scrolling sideways is the wheel tilted the other way', () {
      final f = trackpad()
        ..down(1, 100, 100)
        ..down(2, 100, 160);
      for (var x = 100.0; x <= 300; x += 10) {
        f
          ..wait(16)
          ..move(1, x, 100)
          ..move(2, x, 160);
      }
      expect(f.turnedY, 0);
      expect(f.turnedX, lessThan(0));
    });

    test('small movements add up instead of being lost', () {
      final f = trackpad()
        ..down(1, 100, 100)
        ..down(2, 160, 100);
      for (var y = 120.0; y <= 180; y++) {
        f
          ..wait(16)
          ..move(1, 100, y)
          ..move(2, 160, y);
      }
      const expected = 80 / wheelNotch;
      expect(f.turnedY, inInclusiveRange(expected - wheelStep * 2, expected));
    });

    test('a second finger while the pointer moves makes it a scroll', () {
      final f = trackpad()
        ..down(1, 100, 100)
        ..drag(1, const Offset(100, 100), const Offset(140, 100))
        ..down(2, 200, 100);
      final moves = f.of<MoveBy>().length;
      for (var y = 100.0; y <= 200; y += 10) {
        f
          ..wait(16)
          ..move(1, 140, y)
          ..move(2, 200, y);
      }
      expect(f.of<MoveBy>().length, moves);
      expect(f.of<TurnWheel>(), isNotEmpty);
    });

    test('lifting one finger ends a scroll: the other does nothing', () {
      final f = trackpad()
        ..down(1, 100, 100)
        ..down(2, 160, 100);
      for (var y = 100.0; y <= 200; y += 10) {
        f
          ..wait(16)
          ..move(1, 100, y)
          ..move(2, 160, y);
      }
      f.up(1, 100, 200);
      final before = f.actions.length;
      f
        ..drag(2, const Offset(160, 200), const Offset(260, 250))
        ..up(2, 260, 250);
      expect(f.actions.length, before);
      // Fresh again afterwards.
      f
        ..wait(100)
        ..down(3, 50, 50)
        ..wait(50)
        ..up(3, 50, 50);
      expect(f.kinds.skip(before), click);
    });

    test('a third finger is ignored', () {
      final f = trackpad()
        ..down(1, 100, 100)
        ..down(2, 160, 100)
        ..down(3, 300, 300)
        ..wait(50)
        ..up(3, 300, 300)
        ..up(1, 100, 100)
        ..up(2, 160, 100);
      expect(f.kinds, rightClick);
    });

    test('a second finger while the button is held is ignored', () {
      final f = trackpad()
        ..down(1, 100, 100)
        ..tick(holdTime)
        ..drag(1, const Offset(100, 100), const Offset(150, 100))
        ..down(2, 300, 300)
        ..move(2, 300, 400)
        ..up(2, 300, 400)
        ..drag(1, const Offset(150, 100), const Offset(200, 100))
        ..up(1, 200, 100);
      expect(f.kinds.where((kind) => kind != 'move'), click);
    });
  });

  group('direct', () {
    Fingers direct() => Fingers(TouchMode.direct);

    test('a tap clicks where the finger is', () {
      final f = direct()
        ..down(1, 40, 50)
        ..wait(60)
        ..up(1, 41, 50);
      expect(f.kinds, ['point 41 50', ...click]);
    });

    test('a drag presses where it started, follows the finger and lets go at the end', () {
      final f = direct()
        ..down(1, 40, 50)
        ..drag(1, const Offset(40, 50), const Offset(140, 50), steps: 5)
        ..up(1, 140, 50);
      expect(f.kinds.take(2), ['point 40 50', 'left down']);
      expect(f.kinds.skip(f.kinds.length - 2), ['point 140 50', 'left up']);
      expect(f.balanced, isTrue);
    });

    test('a long press right-clicks where it is, once', () {
      final f = direct()
        ..down(1, 40, 50)
        ..tick(holdTime)
        ..tick(holdTime)
        ..drag(1, const Offset(40, 50), const Offset(100, 100))
        ..up(1, 100, 100);
      expect(f.kinds, ['point 40 50', ...rightClick]);
    });

    test('two fingers scroll without pressing anything', () {
      final f = direct()
        ..down(1, 100, 100)
        ..wait(30)
        ..down(2, 160, 100);
      for (var y = 100.0; y >= 0; y -= 10) {
        f
          ..wait(16)
          ..move(1, 100, y)
          ..move(2, 160, y);
      }
      f
        ..up(1, 100, 0)
        ..up(2, 160, 0);
      expect(f.kinds.toSet(), {'wheel'});
      expect(f.turnedY, lessThan(0));
    });

    test('a second finger mid-drag is ignored, so the drag ends cleanly', () {
      final f = direct()
        ..down(1, 40, 50)
        ..drag(1, const Offset(40, 50), const Offset(100, 50))
        ..down(2, 200, 200)
        ..drag(2, const Offset(200, 200), const Offset(200, 300))
        ..up(2, 200, 300)
        ..up(1, 100, 50);
      expect(f.of<TurnWheel>(), isEmpty);
      expect(f.balanced, isTrue);
    });
  });

  group('pinch', () {
    test('fingers apart zoom in by the ratio of their gap, about their midpoint', () {
      final f = Fingers(TouchMode.trackpad)
        ..down(1, 100, 100)
        ..down(2, 200, 100)
        ..wait(16)
        ..move(1, 50, 100)
        ..wait(16)
        ..move(2, 250, 100);
      expect(f.kinds.toSet(), {'zoom'});
      expect(f.of<ZoomBy>().fold<double>(1, (all, zoom) => all * zoom.factor), closeTo(2, 1e-6));
      expect(f.of<ZoomBy>().first.from.dx, 150);
      expect(f.of<ZoomBy>().last.to.dx, 150);
    });

    test('once pinching, moving both fingers moves the picture', () {
      final f = Fingers(TouchMode.direct)
        ..down(1, 100, 100)
        ..down(2, 200, 100)
        ..move(1, 100 - pinchSlop, 100)
        ..move(1, 100 - pinchSlop, 200)
        ..move(2, 200, 200);
      expect(f.of<TurnWheel>(), isEmpty);
      expect(f.of<ZoomBy>().last.to.dy, 200);
    });

    test('watching only, two fingers move the picture and nothing reaches the machine', () {
      final two = Fingers(TouchMode.view)
        ..down(1, 100, 100)
        ..down(2, 200, 100);
      for (var y = 100.0; y <= 200; y += 10) {
        two
          ..wait(16)
          ..move(1, 100, y)
          ..move(2, 200, y);
      }
      expect(two.kinds.toSet(), {'zoom'});

      final f = Fingers(TouchMode.view)
        ..down(1, 100, 100)
        ..wait(50)
        ..up(1, 100, 100)
        ..down(2, 100, 100)
        ..tick(holdTime * 2)
        ..up(2, 100, 100)
        ..down(3, 100, 100)
        ..drag(3, const Offset(100, 100), const Offset(200, 200))
        ..up(3, 200, 200)
        ..wait(500)
        ..twoTap();
      expect(f.kinds.toSet(), {'pan'});
    });

    test('lifting a finger stops it: the other does nothing', () {
      final f = Fingers(TouchMode.trackpad)
        ..down(1, 100, 100)
        ..down(2, 200, 100)
        ..wait(16)
        ..move(1, 50, 100)
        ..up(1, 50, 100);
      final before = f.actions.length;
      f
        ..drag(2, const Offset(200, 100), const Offset(300, 300))
        ..up(2, 300, 300);
      expect(f.actions.length, before);
    });
  });

  group('two-finger double tap', () {
    test('resets the zoom when zoomed, without a right click', () {
      final f = Fingers(TouchMode.trackpad)
        ..gestures.zoomed = true
        ..twoTap();
      expect(f.actions, isEmpty);
      expect(f.gestures.deadline, f.now + doubleTapTime);
      f
        ..wait(100)
        ..twoTap()
        ..tick(doubleTapTime * 2);
      expect(f.kinds, ['reset']);
    });

    test('zoomed, a single one right-clicks once it can\'t be a double', () {
      final f = Fingers(TouchMode.trackpad)
        ..gestures.zoomed = true
        ..twoTap()
        ..tick(doubleTapTime);
      expect(f.kinds, rightClick);
      final direct = Fingers(TouchMode.direct)
        ..gestures.zoomed = true
        ..twoTap()
        ..tick(doubleTapTime);
      expect(direct.kinds, ['point 130 100', ...rightClick]);
    });

    test('not zoomed, each right-clicks at once', () {
      final f = Fingers(TouchMode.trackpad)
        ..twoTap()
        ..wait(100)
        ..twoTap();
      expect(f.kinds, [...rightClick, ...rightClick]);
    });

    test('watching only, it resets the zoom if quick enough', () {
      for (final (time, kinds) in [
        (100, ['reset']),
        (550, <String>[]),
      ]) {
        final f = Fingers(TouchMode.view)
          ..twoTap()
          ..wait(time)
          ..twoTap();
        expect(f.kinds, kinds);
      }
    });
  });

  group('no stuck buttons', () {
    test('a finger the system takes lets go, and never clicks', () {
      final drag = Fingers(TouchMode.direct)
        ..down(1, 40, 50)
        ..drag(1, const Offset(40, 50), const Offset(100, 50))
        ..cancel(1);
      expect(drag.kinds.last, 'left up');
      expect(drag.balanced, isTrue);
      final hold = Fingers(TouchMode.trackpad)
        ..down(1, 40, 50)
        ..tick(holdTime)
        ..cancel(1);
      expect(hold.kinds, click);
      final tap = Fingers(TouchMode.trackpad)
        ..down(1, 40, 50)
        ..cancel(1)
        ..tick(holdTime * 2);
      expect(tap.actions, isEmpty);
      final two = Fingers(TouchMode.trackpad)
        ..down(1, 100, 100)
        ..down(2, 160, 100)
        ..cancel(1)
        ..up(2, 160, 100);
      expect(two.actions, isEmpty);
    });

    test('starting over or changing mode lets go', () {
      final f = Fingers(TouchMode.trackpad)
        ..down(1, 40, 50)
        ..tick(holdTime);
      f
        ..actions.addAll(f.gestures.reset())
        // Its later lift is nobody's.
        ..up(1, 40, 50);
      expect(f.kinds, click);
      final direct = Fingers(TouchMode.direct)
        ..down(1, 40, 50)
        ..drag(1, const Offset(40, 50), const Offset(100, 50));
      direct
        ..actions.addAll(direct.gestures.setMode(TouchMode.trackpad))
        ..up(1, 100, 50);
      expect(direct.balanced, isTrue);
    });

    test('any mix of fingers ends with nothing held', () {
      final random = Random(7);
      for (final mode in TouchMode.values) {
        for (var round = 0; round < 200; round++) {
          final f = Fingers(mode);
          final down = <int>{};
          for (var step = 0; step < 30; step++) {
            f.wait(random.nextInt(300));
            final id = random.nextInt(3);
            final (x, y) = (random.nextDouble() * 400, random.nextDouble() * 400);
            if (down.add(id)) {
              f.down(id, x, y);
              continue;
            }
            switch (random.nextDouble()) {
              case < 0.5:
                f.move(id, x, y);
              case < 0.85:
                f.up(id, x, y);
                down.remove(id);
              case < 0.95:
                f.cancel(id);
                down.remove(id);
              default:
                f.tick();
            }
          }
          for (final id in down) {
            f.up(id, 0, 0);
          }
          f.tick(doubleTapTime * 2);
          expect(f.balanced, isTrue);
        }
      }
    });
  });

  group('zoom', () {
    const room = Size(400, 425);
    const picture = Rect.fromLTWH(0, 100, 400, 225);

    test('what\'s under the fingers stays there, or goes where they go', () {
      expect(zoomAbout(noZoom, 2, const Offset(100, 200), const Offset(100, 200)), (
        scale: 2.0,
        offset: const Offset(-100, -200),
      ));
      const zoomed = (scale: 2.0, offset: Offset(-100, -200));
      expect(zoomAbout(zoomed, 1, const Offset(100, 200), const Offset(150, 260)).offset, const Offset(-50, -140));
    });

    test('it stays in bounds', () {
      expect(zoomAbout(noZoom, 0.2, Offset.zero, Offset.zero).scale, 1);
      expect(zoomAbout((scale: 5, offset: Offset.zero), 10, Offset.zero, Offset.zero).scale, mostZoom);
      expect(clampZoom(noZoom, room, picture), noZoom);
      expect(clampZoom((scale: 1, offset: const Offset(30, -40)), room, picture), noZoom);
      Offset at(double x, double y) => clampZoom((scale: 2, offset: Offset(x, y)), room, picture).offset;
      expect(at(500, 500), const Offset(0, -200));
      expect(at(-5000, -5000), const Offset(400 - 800, 425 - 2 * (100 + 225)));
    });

    test('what still fits one way is centred that way', () {
      final zoom = clampZoom((scale: 1.5, offset: Offset.zero), room, picture);
      expect(zoom.offset.dy + 1.5 * 100, closeTo((425 - 337.5) / 2, 1e-6));
    });

    test('it follows a point near the edge', () {
      const zoom = (scale: 2.0, offset: Offset(-100, -100));
      Offset follow(double x, double y) => followPoint(zoom, Offset(x, y), const Size(400, 400), 48).offset;
      expect(follow(200, 200), zoom.offset);
      expect(follow(390, 200), const Offset(-138, -100));
      expect(follow(200, 10), const Offset(-100, -62));
    });
  });
}
