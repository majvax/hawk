import 'metrics.dart';
import 'relay.dart';

/// What a machine is made of and what's installed on it, as in
/// dashboard/src/analytics/inventory.ts: change them together.
class Inventory {
  Inventory(Json json)
    : os = _text(json['os']),
      arch = _text(json['arch']),
      computer = [_text(json['maker']), _text(json['model'])].where((part) => part.isNotEmpty).join(' '),
      board = _text(json['board']),
      firmware = _text(json['firmware']),
      cpu = _text((json['cpu'] as Json?)?['name']),
      cores = _whole((json['cpu'] as Json?)?['cores']) ?? 0,
      threads = _whole((json['cpu'] as Json?)?['threads']) ?? 0,
      memory = (_whole(json['memory']) ?? 0).toDouble(),
      graphics = [for (final name in json['graphics'] as List? ?? const []) _text(name)],
      disks = [
        for (final disk in (json['disks'] as List? ?? const []).whereType<Json>())
          '${_text(disk['model']).isEmpty ? 'Disk' : _text(disk['model'])}, '
                  '${formatSize((_whole(disk['size']) ?? 0).toDouble())} ${_kinds[disk['kind']] ?? ''}'
              .trimRight(),
      ],
      programs = [for (final program in (json['programs'] as List? ?? const []).whereType<Json>()) Program(program)],
      more = _whole(json['more']) ?? 0;

  static const _kinds = {'nvme': 'NVMe', 'ssd': 'SSD', 'hdd': 'Hard disk'};

  final String os;
  final String arch;
  final String computer;
  final String board;
  final String firmware;
  final String cpu;
  final int cores;
  final int threads;
  final double memory;
  final List<String> graphics;
  final List<String> disks;
  final List<Program> programs;

  /// Those that didn't fit in the answer.
  final int more;

  /// What there's something to say about.
  List<(String, List<String>)> get facts => [
    for (final (label, lines) in [
      ('Computer', [computer]),
      ('System', [os, arch]),
      ('Processor', [cpu, '$cores cores, $threads threads']),
      ('Memory', [formatSize(memory)]),
      ('Graphics', graphics),
      ('Disks', disks),
      ('Board', [board]),
      ('Firmware', [firmware]),
    ])
      if (lines.any((line) => line.isNotEmpty)) (label, lines),
  ];
}

String _text(Object? value) => value is String ? value : '';
int? _whole(Object? value) => value is num ? value.round() : null;

class Program {
  Program(Json json)
    : name = _text(json['name']),
      version = _text(json['version']),
      about = _text(json['about']),
      from = _text(json['from']),
      size = _whole(json['size']),
      installed = _whole(json['installed']),
      needed = json['needed'] == true;

  final String name;
  final String version;

  /// What it is, or who made it.
  final String about;

  /// "windows", "pacman", "apt", "rpm" or "flatpak".
  final String from;

  /// Bytes on disk.
  final int? size;

  /// Unix seconds.
  final int? installed;

  /// Nobody asked for it: another one needs it.
  final bool needed;
}

enum ProgramKey {
  name('Name'),
  version('Version'),
  size('Size', most: true),
  installed('Installed', most: true);

  const ProgramKey(this.label, {this.most = false});

  final String label;

  /// The most of it is of interest first.
  final bool most;
}

/// Compares the numbers in them as numbers: 1.9 is before 1.10.
int compareVersions(String a, String b) {
  final parts = RegExp(r'\d+|\D+');
  final (left, right) = (parts.allMatches(a).toList(), parts.allMatches(b).toList());
  for (var at = 0; at < left.length && at < right.length; at++) {
    final (one, other) = (left[at][0]!, right[at][0]!);
    final (first, second) = (BigInt.tryParse(one), BigInt.tryParse(other));
    final order = first != null && second != null ? first.compareTo(second) : one.compareTo(other);
    if (order != 0) return order;
  }
  return left.length.compareTo(right.length);
}

/// Those that match, by name or what they're about, in order. One whose size
/// or day isn't known comes last either way.
List<Program> sortPrograms(
  List<Program> all, {
  String filter = '',
  ProgramKey by = ProgramKey.name,
  bool descending = false,
  bool needed = true,
}) {
  final wanted = filter.trim().toLowerCase();
  bool matches(Program program) =>
      (needed || !program.needed) &&
      (program.name.toLowerCase().contains(wanted) || program.about.toLowerCase().contains(wanted));
  int byName(Program a, Program b) => a.name.toLowerCase().compareTo(b.name.toLowerCase());
  int unknownLast(int? a, int? b) {
    if (a == null || b == null) return (a == null ? 1 : 0) - (b == null ? 1 : 0);
    return descending ? b.compareTo(a) : a.compareTo(b);
  }

  int compare(Program a, Program b) => switch (by) {
    ProgramKey.name => descending ? byName(b, a) : byName(a, b),
    ProgramKey.version => descending ? compareVersions(b.version, a.version) : compareVersions(a.version, b.version),
    ProgramKey.size => unknownLast(a.size, b.size),
    ProgramKey.installed => unknownLast(a.installed, b.installed),
  };
  return [...all.where(matches)]..sort((a, b) {
    final order = compare(a, b);
    return order != 0 ? order : byName(a, b);
  });
}

/// "2026-12-27", or nothing.
String dayOf(int? seconds) => seconds == null
    ? ''
    : DateTime.fromMillisecondsSinceEpoch(seconds * 1000, isUtc: true).toIso8601String().substring(0, 10);

/// For a spreadsheet, which would take a cell that starts like a formula for
/// one.
String programsCsv(List<Program> programs) {
  String cell(String text) {
    final safe = text.startsWith(RegExp(r'[=+\-@\t\r]')) ? "'$text" : text;
    return safe.contains(RegExp(r'[",\r\n]')) ? '"${safe.replaceAll('"', '""')}"' : safe;
  }

  return [
    ['Name', 'Version', 'About', 'From', 'Bytes', 'Installed', 'Needed by another'],
    for (final one in programs)
      [
        cell(one.name),
        cell(one.version),
        cell(one.about),
        cell(one.from),
        '${one.size ?? ''}',
        dayOf(one.installed),
        if (one.needed) 'yes' else 'no',
      ],
  ].map((row) => '${row.join(',')}\r\n').join();
}

String csvName(String machine) => '${machine.replaceAll(RegExp('[^A-Za-z0-9.-]+'), '-')}-programs.csv';
