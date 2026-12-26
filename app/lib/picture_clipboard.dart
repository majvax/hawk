import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

/// Pictures on this device's clipboard, which Flutter only has text of. Its
/// other sides are linux/runner/clipboard_channel.cc,
/// windows/runner/picture_clipboard.cpp and Pictures.kt. What travels to a
/// machine and back is PNG.
const _clipboard = MethodChannel('hawk/clipboard');

/// As PNG. Null if there's no picture.
Future<Uint8List?> readPicture() async {
  final bytes = await _clipboard.invokeMethod<Uint8List>('read');
  if (bytes == null || bytes.isEmpty) return null;
  if (_isPng(bytes)) return bytes;
  try {
    return await _png(defaultTargetPlatform == TargetPlatform.windows ? bmpOf(bytes) : bytes);
  } on Exception {
    throw PlatformException(code: 'clipboard', message: 'its picture is of a kind the app doesn\'t know');
  }
}

Future<void> writePicture(Uint8List png) async => _clipboard.invokeMethod<void>(
  'write',
  defaultTargetPlatform == TargetPlatform.windows ? [png, await dibOf(png)] : png,
);

bool _isPng(Uint8List bytes) =>
    bytes.length > 8 && listEquals(bytes.sublist(0, 8), const [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);

Future<T> _decoded<T>(Uint8List bytes, Future<T> Function(ui.Image image) use) async {
  final codec = await ui.instantiateImageCodec(bytes);
  try {
    final image = (await codec.getNextFrame()).image;
    try {
      return await use(image);
    } finally {
      image.dispose();
    }
  } finally {
    codec.dispose();
  }
}

Future<Uint8List> _png(Uint8List bytes) =>
    _decoded(bytes, (image) async => Uint8List.sublistView((await image.toByteData(format: ui.ImageByteFormat.png))!));

/// What Windows has on its clipboard is a BMP file without the file's header,
/// which says where the pixels start.
@visibleForTesting
Uint8List bmpOf(Uint8List dib) {
  if (dib.length < 40) throw const FormatException('no bitmap header');
  final about = ByteData.sublistView(dib);
  final header = about.getUint32(0, Endian.little);
  final bits = about.getUint16(14, Endian.little);
  final compression = about.getUint32(16, Endian.little);
  final colors = switch (about.getUint32(32, Endian.little)) {
    0 when bits <= 8 => 1 << bits,
    final used => used,
  };
  // The oldest header has the colors' masks after it, the newer ones in it.
  final masks = switch (compression) {
    3 when header == 40 => 12,
    6 when header == 40 => 16,
    _ => 0,
  };
  final file = ByteData(14)
    ..setUint16(0, 0x424d)
    ..setUint32(2, 14 + dib.length, Endian.little)
    ..setUint32(10, 14 + header + masks + 4 * colors, Endian.little);
  return (BytesBuilder(copy: false)
        ..add(Uint8List.sublistView(file))
        ..add(dib))
      .takeBytes();
}

/// For the many Windows apps that paste nothing else: 24 bits, from the bottom
/// up, with what's transparent laid over white.
@visibleForTesting
Future<Uint8List> dibOf(Uint8List png) => _decoded(png, (image) async {
  final pixels = (await image.toByteData(format: ui.ImageByteFormat.rawStraightRgba))!;
  return compute(_dib, (image.width, image.height, Uint8List.sublistView(pixels)));
});

Uint8List _dib((int, int, Uint8List) picture) {
  final (width, height, rgba) = picture;
  final stride = (width * 3 + 3) & ~3;
  final dib = Uint8List(40 + stride * height);
  ByteData.sublistView(dib)
    ..setUint32(0, 40, Endian.little)
    ..setInt32(4, width, Endian.little)
    ..setInt32(8, height, Endian.little)
    ..setUint16(12, 1, Endian.little)
    ..setUint16(14, 24, Endian.little)
    ..setUint32(20, stride * height, Endian.little);
  for (var y = 0, from = 0; y < height; y++) {
    var to = 40 + stride * (height - 1 - y);
    for (var x = 0; x < width; x++, from += 4) {
      final alpha = rgba[from + 3], white = 255 * (255 - alpha) + 127;
      dib[to++] = (rgba[from + 2] * alpha + white) ~/ 255;
      dib[to++] = (rgba[from + 1] * alpha + white) ~/ 255;
      dib[to++] = (rgba[from] * alpha + white) ~/ 255;
    }
  }
  return dib;
}
