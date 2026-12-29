import 'package:file_selector_platform_interface/file_selector_platform_interface.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

import 'main.dart';
import 'src/rust/api.dart';

/// Where a download goes.
typedef Place = ({LocalFile file, Future<void> Function() discard});

typedef Chosen = ({String name, LocalFile file});

/// Starts sending every one that can be, then throws why another couldn't.
/// With [at], they go to that place of the screen (fractions of the picture).
/// To the account that's chosen, or else to [account].
Future<void> sendFiles(Client client, List<Chosen> files, {Offset? at, String? account}) async {
  String? failure;
  final sent = <String>[];
  for (final (:name, :file) in files) {
    try {
      sent.add(await client.upload(name: name, from: file, account: account));
    } catch (error) {
      failure = '$name: ${describe(error)}';
    }
  }
  if (at != null && sent.isNotEmpty) client.placeTransfers(ids: sent, x: at.dx, y: at.dy);
  if (failure != null) throw failure;
}

/// To a file of their choosing. False when they chose none.
Future<bool> saveText(Client client, String name, String text) async {
  final place = await localFiles.save(name);
  if (place == null) return false;
  try {
    await client.writeFile(to: place.file, text: text);
  } catch (_) {
    place.discard().ignore();
    rethrow;
  }
  return true;
}

/// Asks which of this device's files to use, in the system's own dialogs.
abstract class LocalFiles {
  /// Empty when nothing was chosen.
  Future<List<Chosen>> open();

  /// Null when it was called off.
  Future<Place?> save(String name);
}

/// Replaced by the tests.
LocalFiles localFiles = SystemFiles();

class SystemFiles implements LocalFiles {
  /// Android's files have no path: Documents.kt opens them.
  static const _documents = MethodChannel('hawk/documents');
  static final _onAndroid = defaultTargetPlatform == TargetPlatform.android;

  @override
  Future<List<Chosen>> open() async {
    if (_onAndroid) {
      final files = await _documents.invokeListMethod<Map<Object?, Object?>>('open');
      return [
        for (final file in files ?? const <Map<Object?, Object?>>[])
          (name: file['name']! as String, file: LocalFile.descriptor(file['descriptor']! as int)),
      ];
    }
    final files = await FileSelectorPlatform.instance.openFiles();
    return [for (final file in files) (name: file.name, file: LocalFile.path(file.path))];
  }

  @override
  Future<Place?> save(String name) async {
    if (_onAndroid) {
      final file = await _documents.invokeMapMethod<String, Object?>('save', name);
      if (file == null) return null;
      return (
        file: LocalFile.descriptor(file['descriptor']! as int),
        discard: () => _documents.invokeMethod<void>('discard', file['uri']),
      );
    }
    final location = await FileSelectorPlatform.instance.getSaveLocation(
      options: SaveDialogOptions(suggestedName: name),
    );
    // Rust removes what it didn't finish.
    return location == null ? null : (file: LocalFile.path(location.path), discard: () async {});
  }
}

/// Removes what was made for a download that never got complete.
class Downloads {
  Downloads(this.client);

  final Client client;
  final _places = <String, Place>{};

  /// False when no place was chosen.
  Future<bool> start(RemoteFile file) async {
    // The name is the machine's to choose, the folder isn't.
    final name = file.name.split(RegExp(r'[/\\]')).last;
    final place = await localFiles.save(name);
    if (place == null) return false;
    try {
      final id = await client.download(name: file.name, size: file.size, to: place.file);
      _places[id] = place;
    } catch (_) {
      place.discard().ignore();
      rethrow;
    }
    return true;
  }

  void follow(List<Transfer> transfers) {
    for (final transfer in transfers) {
      final over = switch (transfer.state) {
        TransferState.done => true,
        TransferState.cancelled => true,
        TransferState.failed => !transfer.retryable,
        _ => false,
      };
      if (!over) continue;
      final place = _places.remove(transfer.id);
      if (transfer.state != TransferState.done) place?.discard().ignore();
    }
  }

  /// One that failed isn't being tried again.
  void forget(String id) => _places.remove(id)?.discard().ignore();

  /// The view is over, and the transfers with it.
  void dispose() {
    for (final place in _places.values) {
      place.discard().ignore();
    }
    _places.clear();
  }
}
