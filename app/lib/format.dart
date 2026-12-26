String _two(int number) => number.toString().padLeft(2, '0');

DateTime _at(int seconds) => DateTime.fromMillisecondsSinceEpoch(seconds * 1000);

/// Seconds since 1970, as a date and time here.
String formatTime(int seconds) {
  final time = _at(seconds);
  return '${time.year}-${_two(time.month)}-${_two(time.day)} ${_two(time.hour)}:${_two(time.minute)}';
}

/// Only the time if it's today.
String formatShortTime(int seconds) {
  final (time, now) = (_at(seconds), DateTime.now());
  final today = time.year == now.year && time.month == now.month && time.day == now.day;
  return today ? '${_two(time.hour)}:${_two(time.minute)}' : formatTime(seconds);
}

String formatAgo(int seconds) {
  final since = DateTime.now().difference(_at(seconds));
  return switch (since) {
    Duration(inMinutes: < 1) => 'just now',
    Duration(inHours: < 1) => '${since.inMinutes}m ago',
    Duration(inDays: < 1) => '${since.inHours}h ago',
    _ => '${since.inDays}d ago',
  };
}

/// "1.2 MB", "340 B".
String formatBytes(int bytes) {
  if (bytes < 1024) return '$bytes B';
  const units = ['KB', 'MB', 'GB', 'TB'];
  var (value, unit) = (bytes / 1024, 0);
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit++;
  }
  return '${value.toStringAsFixed(value < 10 ? 1 : 0)} ${units[unit]}';
}

/// "1h 04m", "3m 12s", "8s".
String formatDuration(int seconds) {
  final time = Duration(seconds: seconds < 0 ? 0 : seconds);
  if (time.inHours > 0) return '${time.inHours}h ${_two(time.inMinutes % 60)}m';
  if (time.inMinutes > 0) return '${time.inMinutes}m ${_two(time.inSeconds % 60)}s';
  return '${time.inSeconds}s';
}
