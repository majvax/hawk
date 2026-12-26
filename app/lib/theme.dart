import 'package:material_ui/material_ui.dart';

/// The web dashboard's design (dashboard/src/styles.css): flat, dark and
/// square. Depth comes from stepping the surface's tone and from hairlines,
/// never from shadows or rounding. Keep the values in step with it.
abstract final class Hawk {
  static const base = Color(0xFF08090A);
  static const rail = Color(0xFF0F1113);
  static const raise = Color(0xFF171A1D);
  static const hover = Color(0xFF1C2023);
  static const line = Color(0xFF24282C);
  static const lineStrong = Color(0xFF353B41);

  static const fg = Color(0xFFF1F3F5);
  static const fg2 = Color(0xFF9CA3AF);
  static const fg3 = Color(0xFF525861);

  /// What's live or taking input, and nothing else.
  static Color get accent => look.value;

  /// The accent, which each chooses for themselves.
  static final look = ValueNotifier(accents.first.$1);

  /// Clear of the colors below, so that none reads as a status. The first is
  /// the usual one. As in dashboard/src/theme.ts.
  static const accents = [
    (Color(0xFF00D5DF), 'Cyan'),
    (Color(0xFFFB7185), 'Rose'),
    (Color(0xFFA3E635), 'Green'),
    (Color(0xFFA78BFA), 'Violet'),
    (Color(0xFF60A5FA), 'Blue'),
    (Color(0xFFFB923C), 'Orange'),
  ];

  /// What reads best on it.
  static Color get onAccent {
    final light = accent.computeLuminance() + 0.05;
    return light / 0.05 >= 1.05 / light ? base : const Color(0xFFFFFFFF);
  }

  /// Beside the accent in a chart.
  static const second = Color(0xFFA78BFA);
  static const ok = Color(0xFF10B981);
  static const warn = Color(0xFFF59E0B);
  static const err = Color(0xFFEF4444);
  static const idle = Color(0xFF64748B);

  static const sans = 'IBM Plex Sans';
  static const monoFamily = 'IBM Plex Mono';

  /// Narrower than this, one thing shows at a time.
  static const wide = 860.0;

  static const hairline = BorderSide(color: line);

  /// Field names, column heads, tabs.
  static const label = TextStyle(fontSize: 10, fontWeight: FontWeight.w600, letterSpacing: 1.2, color: fg2);

  static const mono = TextStyle(
    fontFamily: monoFamily,
    fontSize: 12.5,
    letterSpacing: 0,
    color: fg,
    fontFeatures: [FontFeature.tabularFigures()],
  );

  /// [tone] over the background, as thin as a border or a wash of it is.
  static Color tint(Color tone, double strength, [Color under = line]) => Color.lerp(under, tone, strength)!;

  /// How tall a control is: enough for a finger where there's one.
  static double controlHeight(BuildContext context) => isTouch(context) ? 44 : 30;

  static bool isTouch(BuildContext context) => switch (Theme.of(context).platform) {
    TargetPlatform.android || TargetPlatform.iOS => true,
    _ => false,
  };
}

ThemeData hawkTheme() {
  final scheme = ColorScheme.dark(
    primary: Hawk.fg,
    onPrimary: Hawk.base,
    secondary: Hawk.accent,
    onSecondary: Hawk.base,
    surface: Hawk.base,
    onSurface: Hawk.fg,
    onSurfaceVariant: Hawk.fg2,
    outline: Hawk.lineStrong,
    outlineVariant: Hawk.line,
    error: Hawk.err,
    onError: Hawk.base,
  );
  OutlineInputBorder border(Color color) => OutlineInputBorder(
    borderRadius: BorderRadius.zero,
    borderSide: BorderSide(color: color),
  );
  return ThemeData(
    colorScheme: scheme,
    fontFamily: Hawk.sans,
    scaffoldBackgroundColor: Hawk.base,
    canvasColor: Hawk.base,
    dividerColor: Hawk.line,
    hoverColor: Hawk.hover,
    focusColor: Hawk.hover,
    highlightColor: Hawk.raise,
    splashFactory: NoSplash.splashFactory,
    textTheme: const TextTheme(
      titleLarge: TextStyle(fontSize: 16, letterSpacing: 0, fontWeight: FontWeight.w600, color: Hawk.fg, height: 1.4),
      titleMedium: TextStyle(fontSize: 14, letterSpacing: 0, fontWeight: FontWeight.w600, color: Hawk.fg, height: 1.4),
      bodyLarge: TextStyle(fontSize: 13, letterSpacing: 0, color: Hawk.fg, height: 1.4),
      bodyMedium: TextStyle(fontSize: 13, letterSpacing: 0, color: Hawk.fg, height: 1.4),
      bodySmall: TextStyle(fontSize: 11.5, letterSpacing: 0, color: Hawk.fg3, height: 1.4),
    ),
    textSelectionTheme: TextSelectionThemeData(
      cursorColor: Hawk.fg,
      selectionColor: Hawk.accent.withAlpha(0x66),
      selectionHandleColor: Hawk.accent,
    ),
    inputDecorationTheme: InputDecorationThemeData(
      isDense: true,
      filled: true,
      fillColor: Hawk.base,
      hoverColor: Hawk.base,
      hintStyle: Hawk.mono.copyWith(color: Hawk.fg3),
      border: border(Hawk.line),
      enabledBorder: border(Hawk.line),
      focusedBorder: border(Hawk.fg2),
    ),
    dialogTheme: const DialogThemeData(
      backgroundColor: Hawk.rail,
      elevation: 0,
      shape: RoundedRectangleBorder(side: BorderSide(color: Hawk.lineStrong)),
    ),
    datePickerTheme: const DatePickerThemeData(
      backgroundColor: Hawk.rail,
      elevation: 0,
      shape: RoundedRectangleBorder(side: BorderSide(color: Hawk.lineStrong)),
      dayShape: WidgetStatePropertyAll(RoundedRectangleBorder()),
      yearShape: WidgetStatePropertyAll(RoundedRectangleBorder()),
    ),
    timePickerTheme: const TimePickerThemeData(
      backgroundColor: Hawk.rail,
      elevation: 0,
      shape: RoundedRectangleBorder(side: BorderSide(color: Hawk.lineStrong)),
      dialBackgroundColor: Hawk.base,
      dialHandColor: Hawk.fg,
      dialTextColor: Hawk.fg,
      hourMinuteShape: RoundedRectangleBorder(side: Hawk.hairline),
      dayPeriodShape: RoundedRectangleBorder(),
    ),
    snackBarTheme: const SnackBarThemeData(
      backgroundColor: Hawk.raise,
      elevation: 0,
      contentTextStyle: TextStyle(fontFamily: Hawk.sans, fontSize: 13, color: Hawk.fg),
      shape: Border(top: BorderSide(color: Hawk.lineStrong)),
    ),
    popupMenuTheme: const PopupMenuThemeData(
      color: Hawk.rail,
      elevation: 0,
      menuPadding: EdgeInsets.zero,
      shape: RoundedRectangleBorder(side: BorderSide(color: Hawk.lineStrong)),
      labelTextStyle: WidgetStatePropertyAll(TextStyle(fontFamily: Hawk.sans, fontSize: 13, color: Hawk.fg)),
    ),
    tooltipTheme: const TooltipThemeData(
      decoration: BoxDecoration(
        color: Hawk.raise,
        border: Border.fromBorderSide(BorderSide(color: Hawk.lineStrong)),
      ),
      textStyle: TextStyle(fontFamily: Hawk.sans, fontSize: 11.5, color: Hawk.fg),
    ),
  );
}
