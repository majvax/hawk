import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:hawk/picture_clipboard.dart';

/// Red, green, blue on top; white, half transparent black, clear below.
const _pixels = [
  [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255],
  [255, 255, 255, 255, 0, 0, 0, 128, 0, 0, 0, 0],
];

Future<Uint8List> _png() async {
  final buffer = await ui.ImmutableBuffer.fromUint8List(Uint8List.fromList(_pixels.expand((row) => row).toList()));
  final raw = ui.ImageDescriptor.raw(buffer, width: 3, height: 2, pixelFormat: ui.PixelFormat.rgba8888);
  final image = (await (await raw.instantiateCodec()).getNextFrame()).image;
  return Uint8List.sublistView((await image.toByteData(format: ui.ImageByteFormat.png))!);
}

Future<List<int>> _rgba(Uint8List file) async {
  final image = (await (await ui.instantiateImageCodec(file)).getNextFrame()).image;
  expect((image.width, image.height), (3, 2));
  return Uint8List.sublistView((await image.toByteData(format: ui.ImageByteFormat.rawStraightRgba))!);
}

Uint8List _header({required int size, required int bits, int compression = 0, int colors = 0}) {
  final header = Uint8List(size);
  ByteData.sublistView(header)
    ..setUint32(0, size, Endian.little)
    ..setInt32(4, 3, Endian.little)
    ..setInt32(8, 2, Endian.little)
    ..setUint16(12, 1, Endian.little)
    ..setUint16(14, bits, Endian.little)
    ..setUint32(16, compression, Endian.little)
    ..setUint32(32, colors, Endian.little);
  return header;
}

const _opaque = [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255, 0, 0, 0, 255, 9, 9, 9, 255];

/// The same from the bottom up, as blue, green, red and a byte nobody sets.
const _bgrx = [255, 255, 255, 0, 0, 0, 0, 0, 9, 9, 9, 0, 0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0, 0];

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  test('a picture for Windows lies on white', () async {
    final dib = await dibOf(await _png());
    expect(dib.length, 40 + 2 * 12);
    expect(await _rgba(bmpOf(dib)), [
      ...[255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255],
      ...[255, 255, 255, 255, 127, 127, 127, 255, 255, 255, 255, 255],
    ]);
  });

  test('the bitmaps Windows programs copy', () async {
    final masks = Uint8List(12);
    ByteData.sublistView(masks)
      ..setUint32(0, 0xff0000, Endian.little)
      ..setUint32(4, 0xff00, Endian.little)
      ..setUint32(8, 0xff, Endian.little);
    final five = _header(size: 124, bits: 32, compression: 3)..setRange(40, 52, masks);
    final palette = [0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0, 0, 255, 255, 255, 0, 0, 0, 0, 0, 9, 9, 9, 0];
    for (final (name, dib) in [
      ('32 bits', [..._header(size: 40, bits: 32), ..._bgrx]),
      ('with masks after it', [..._header(size: 40, bits: 32, compression: 3), ...masks, ..._bgrx]),
      ('with masks in it', [...five, ..._bgrx]),
      ('with a palette', [..._header(size: 40, bits: 8, colors: 6), ...palette, 3, 4, 5, 0, 0, 1, 2, 0]),
    ]) {
      expect(await _rgba(bmpOf(Uint8List.fromList(dib))), _opaque, reason: name);
    }
    expect(() => bmpOf(Uint8List(10)), throwsFormatException);
  });

  test('what isn\'t PNG becomes it', () async {
    final messenger = TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
    final written = <Object?>[];
    Uint8List? held;
    messenger.setMockMethodCallHandler(const MethodChannel('hawk/clipboard'), (call) async {
      if (call.method == 'read') return held;
      written.add(call.arguments);
      return null;
    });
    expect(await readPicture(), null);
    final png = await _png();
    held = png;
    expect(await readPicture(), png);
    held = bmpOf(await dibOf(png));
    expect((await readPicture())!.sublist(1, 4), 'PNG'.codeUnits);
    held = Uint8List.fromList('not a picture'.codeUnits);
    await expectLater(readPicture(), throwsA(isA<PlatformException>()));

    debugDefaultTargetPlatformOverride = TargetPlatform.windows;
    held = await dibOf(png);
    expect((await readPicture())!.sublist(1, 4), 'PNG'.codeUnits);
    await writePicture(png);
    debugDefaultTargetPlatformOverride = null;
    await writePicture(png);
    expect((written[0]! as List).length, 2);
    expect(written[1], png);
  });
}
