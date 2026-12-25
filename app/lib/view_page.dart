import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'key_codes.dart';
import 'main.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

/// One PC's screen, with touch or the mouse as its pointer.
class ViewPage extends StatefulWidget {
  const ViewPage({super.key, required this.client, required this.machine, required this.events});

  final Client client;
  final Machine machine;
  final Stream<AppEvent> events;

  @override
  State<ViewPage> createState() => _ViewPageState();
}

class _ViewPageState extends State<ViewPage> {
  static const _video = MethodChannel('hawk/video');

  /// What the hidden text field always holds, so there's something for
  /// Backspace to delete.
  static const _blank = '\u200b\u200b';

  static const _reconnecting = 'Lost the relay. Reconnecting…';
  static const _offline = 'This PC is offline.';

  late final StreamSubscription<AppEvent> _events;
  final _screenFocus = FocusNode();
  final _typingFocus = FocusNode();
  final _typing = TextEditingController(text: _blank);
  int? _texture;
  Size _size = const Size(1920, 1080);
  Stats? _stats;
  String? _notice;

  /// Until pictures show again: decoding is tried again by itself.
  String? _videoFailure;
  bool _canControl = false;
  bool _elevated = false;

  /// Buttons the machine was told are down, by the mouse or a drag.
  int _buttons = 0;
  final _keys = <PhysicalKeyboardKey, String>{};

  @override
  void initState() {
    super.initState();
    _events = widget.events.listen(_onEvent);
    unawaited(_start());
  }

  @override
  void dispose() {
    unawaited(_events.cancel());
    _releaseAll();
    widget.client.stop();
    _screenFocus.dispose();
    _typingFocus.dispose();
    _typing.dispose();
    super.dispose();
  }

  Future<void> _start() async {
    try {
      final texture = await _video.invokeMethod<int>('texture');
      if (!mounted) return;
      setState(() => _texture = texture);
    } on PlatformException catch (error) {
      if (mounted) setState(() => _notice = 'This device can\'t show the video: ${error.message}');
      return;
    } on MissingPluginException {
      if (mounted) setState(() => _notice = 'The app can\'t show a screen on this system yet.');
      return;
    }
    widget.client.watch(machine: widget.machine.id);
  }

  void _onEvent(AppEvent event) {
    switch (event) {
      case AppEvent_Watching(:final canControl):
        setState(() {
          _canControl = canControl;
          _notice = null;
        });
      case AppEvent_Elevated(:final elevated):
        setState(() => _elevated = elevated);
      case AppEvent_VideoSize(:final width, :final height):
        setState(() => _size = Size(width.toDouble(), height.toDouble()));
        unawaited(_video.invokeMethod<void>('resize', {'width': width, 'height': height}));
      case AppEvent_Stats(:final stats):
        setState(() {
          _stats = stats;
          if (stats.shown > 0) _videoFailure = null;
        });
      case AppEvent_VideoFailed(:final reason):
        setState(() => _videoFailure = 'This device can\'t show the video: $reason');
      case AppEvent_Offline():
        setState(() => _notice = _offline);
      case AppEvent_Refused(:final reason):
        setState(() => _notice = reason);
      case AppEvent_Reconnecting():
        setState(() => _notice = _reconnecting);
      case AppEvent_Machines(:final machines):
        // Connected again, but there may be nothing to come back to.
        final online = machines.any((machine) => machine.id == widget.machine.id && machine.online);
        if (_notice == _reconnecting && !online) setState(() => _notice = _offline);
      case AppEvent_Connected() || AppEvent_SignedOut():
        break;
    }
  }

  // --- Pointer ---------------------------------------------------------------

  void _moveTo(Offset position, Size area) {
    widget.client.moveMouse(x: position.dx / area.width, y: position.dy / area.height);
  }

  void _click(MouseButton button) {
    widget.client.pressButton(button: button, down: true);
    widget.client.pressButton(button: button, down: false);
  }

  /// Tells the machine about each mouse button that changed.
  void _setButtons(int buttons) {
    const known = {
      kPrimaryMouseButton: MouseButton.left,
      kSecondaryMouseButton: MouseButton.right,
      kMiddleMouseButton: MouseButton.middle,
    };
    for (final MapEntry(key: bit, value: button) in known.entries) {
      if ((buttons ^ _buttons) & bit != 0) {
        widget.client.pressButton(button: button, down: buttons & bit != 0);
      }
    }
    _buttons = buttons;
  }

  void _onMouse(PointerEvent event, Size area) {
    if (event.kind != PointerDeviceKind.mouse) return;
    if (event is PointerDownEvent) _screenFocus.requestFocus();
    _moveTo(event.localPosition, area);
    _setButtons(event is PointerUpEvent || event is PointerCancelEvent ? 0 : event.buttons);
  }

  void _onScroll(PointerSignalEvent event) {
    if (event is! PointerScrollEvent) return;
    // The machine needs whole notches: Windows programs may ignore less. On
    // Windows, Flutter makes one 100 physical pixels (at the usual three
    // lines), then divides by the display's scale; on Android it's 64 logical.
    final notch = defaultTargetPlatform == TargetPlatform.windows ? 100 / View.of(context).devicePixelRatio : 64.0;
    widget.client.turnWheel(x: event.scrollDelta.dx / notch, y: -event.scrollDelta.dy / notch);
  }

  // --- Keyboard --------------------------------------------------------------

  KeyEventResult _onKey(FocusNode node, KeyEvent event) {
    if (event is KeyUpEvent) {
      final code = _keys.remove(event.physicalKey);
      if (code == null) return KeyEventResult.ignored;
      widget.client.pressKey(code: code, down: false);
      return KeyEventResult.handled;
    }
    final code = keyCodes[event.physicalKey];
    if (code == null) return KeyEventResult.ignored;
    _keys[event.physicalKey] = code;
    widget.client.pressKey(code: code, down: true);
    return KeyEventResult.handled;
  }

  /// So that nothing stays held on the machine.
  void _releaseAll() {
    for (final code in _keys.values) {
      widget.client.pressKey(code: code, down: false);
    }
    _keys.clear();
    _setButtons(0);
  }

  void _press(String code) {
    widget.client.pressKey(code: code, down: true);
    widget.client.pressKey(code: code, down: false);
  }

  /// The on-screen keyboard edits a field that's put back after each change;
  /// the difference is what was typed.
  void _onTyped(String text) {
    if (_typing.value.composing.isValid && !_typing.value.composing.isCollapsed) return;
    final kept = text.startsWith(_blank) ? _blank.length : text.runes.takeWhile((rune) => rune == 0x200b).length;
    for (var missing = kept; missing < _blank.length; missing++) {
      _press('Backspace');
    }
    final lines = text.substring(kept).split('\n');
    for (final (index, line) in lines.indexed) {
      if (index > 0) _press('Enter');
      if (line.isNotEmpty) widget.client.typeText(text: line);
    }
    _typing.value = const TextEditingValue(
      text: _blank,
      selection: TextSelection.collapsed(offset: _blank.length),
    );
  }

  void _toggleKeyboard() {
    if (_typingFocus.hasFocus) {
      _typingFocus.unfocus();
    } else {
      _typingFocus.requestFocus();
    }
  }

  Future<void> _unlock() async {
    final code = await showDialog<String>(context: context, builder: (_) => const _CodeDialog());
    if (code == null) return;
    try {
      await widget.client.stepUp(code: code);
    } catch (error) {
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(describe(error))));
    }
  }

  // --- Layout ----------------------------------------------------------------

  @override
  Widget build(BuildContext context) {
    final controlling = _canControl && _elevated;
    final notice = _notice ?? _videoFailure;
    return Scaffold(
      backgroundColor: Hawk.rail,
      body: SafeArea(
        child: Column(
          children: [
            _bar(controlling: controlling),
            Expanded(
              child: ColoredBox(
                color: Colors.black,
                child: Stack(
                  children: [
                    Center(
                      child: AspectRatio(
                        aspectRatio: _size.aspectRatio,
                        child: controlling ? _controlled() : _picture(),
                      ),
                    ),
                    if (notice != null) Center(child: _note(notice)),
                    // Off the screen, for the on-screen keyboard to type into.
                    Positioned(left: -200, width: 100, child: _typingField()),
                  ],
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }

  /// Above the picture rather than over it: its corners are where the
  /// machine's own menus are.
  Widget _bar({required bool controlling}) {
    final wide = MediaQuery.sizeOf(context).width >= Hawk.wide;
    const strong = TextStyle(fontSize: 10, fontWeight: FontWeight.w600, letterSpacing: 1.2, color: Hawk.fg);
    Widget button(String text, String tooltip, VoidCallback onTap, {IconData? icon}) => Tooltip(
      message: tooltip,
      child: BarCell(
        end: true,
        padding: 12,
        onTap: onTap,
        child: icon == null ? Label(text, style: strong) : Icon(icon, size: 18, semanticLabel: tooltip),
      ),
    );
    final live = _notice == null && _stats != null;
    return Bar(
      height: Hawk.isTouch(context) ? 48 : 34,
      edge: controlling ? Hawk.accent : Hawk.line,
      children: [
        Tooltip(
          message: 'Disconnect',
          child: BarCell(
            padding: 12,
            onTap: () => Navigator.maybePop(context),
            child: const Icon(Icons.arrow_back, size: 18, semanticLabel: 'Disconnect'),
          ),
        ),
        if (live)
          BarCell(
            color: controlling ? Hawk.accent : null,
            child: Label(
              controlling ? 'Control' : 'Live',
              style: strong.copyWith(color: controlling ? Hawk.base : Hawk.accent),
            ),
          ),
        Expanded(
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 10),
            child: Align(
              alignment: Alignment.centerLeft,
              child: Text.rich(
                TextSpan(
                  text: widget.machine.name,
                  children: [
                    if (_stats case final stats? when wide)
                      TextSpan(
                        text: '    ${_numbers(stats)}',
                        style: const TextStyle(color: Hawk.fg2),
                      ),
                  ],
                ),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: Hawk.mono.copyWith(fontSize: 11.5),
              ),
            ),
          ),
        ),
        if (_canControl && !_elevated)
          button('Take control', 'Confirm it\'s you, then use its mouse and keyboard', _unlock),
        if (controlling) ...[
          button('Esc', 'Escape', () => _press('Escape')),
          button('', 'Windows key', () => _press('MetaLeft'), icon: Icons.window),
          button('', 'Keyboard', _toggleKeyboard, icon: Icons.keyboard),
        ],
      ],
    );
  }

  Widget _note(String text) => Container(
    margin: const EdgeInsets.all(16),
    padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 12),
    decoration: BoxDecoration(
      color: Hawk.rail,
      border: Border.all(color: Hawk.lineStrong),
    ),
    child: Text(text, textAlign: TextAlign.center),
  );

  Widget _picture() =>
      _texture == null ? const SizedBox() : Texture(textureId: _texture!, filterQuality: FilterQuality.medium);

  Widget _controlled() {
    const touch = {PointerDeviceKind.touch, PointerDeviceKind.stylus};
    return LayoutBuilder(
      builder: (context, constraints) {
        final area = constraints.biggest;
        return Focus(
          focusNode: _screenFocus,
          onKeyEvent: _onKey,
          onFocusChange: (focused) {
            if (!focused) _releaseAll();
          },
          child: Listener(
            onPointerDown: (event) => _onMouse(event, area),
            onPointerMove: (event) => _onMouse(event, area),
            onPointerUp: (event) => _onMouse(event, area),
            onPointerCancel: (event) => _onMouse(event, area),
            onPointerHover: (event) => _onMouse(event, area),
            onPointerSignal: _onScroll,
            child: GestureDetector(
              supportedDevices: touch,
              onTapUp: (details) {
                _moveTo(details.localPosition, area);
                _click(MouseButton.left);
              },
              onLongPressStart: (details) {
                _moveTo(details.localPosition, area);
                _click(MouseButton.right);
              },
              onPanStart: (details) {
                _moveTo(details.localPosition, area);
                _setButtons(kPrimaryMouseButton);
              },
              onPanUpdate: (details) => _moveTo(details.localPosition, area),
              onPanEnd: (_) => _setButtons(0),
              onPanCancel: () => _setButtons(0),
              child: _picture(),
            ),
          ),
        );
      },
    );
  }

  Widget _typingField() {
    return TextField(
      controller: _typing,
      focusNode: _typingFocus,
      autocorrect: false,
      enableSuggestions: false,
      keyboardType: TextInputType.multiline,
      maxLines: null,
      onChanged: _onTyped,
    );
  }

  String _numbers(Stats stats) => [
    '${stats.shown}/${stats.received} fps',
    '${(stats.kbps / 1000).toStringAsFixed(1)} Mbit/s',
    'decode ${stats.decodeMs.toStringAsFixed(1)} ms',
    if (stats.roundTripMs case final trip?) 'round trip ${trip.toStringAsFixed(0)} ms',
  ].join('  ');
}

class _CodeDialog extends StatefulWidget {
  const _CodeDialog();

  @override
  State<_CodeDialog> createState() => _CodeDialogState();
}

class _CodeDialogState extends State<_CodeDialog> {
  final _code = TextEditingController();

  @override
  void dispose() {
    _code.dispose();
    super.dispose();
  }

  void _submit() => Navigator.pop(context, _code.text.trim());

  @override
  Widget build(BuildContext context) => HawkDialog(
    title: 'Confirm it\'s you',
    body: Field(
      label: 'Code from your authenticator app',
      controller: _code,
      keyboard: TextInputType.number,
      autofill: AutofillHints.oneTimeCode,
      autofocus: true,
      last: true,
      onSubmitted: _submit,
    ),
    actions: [
      HawkButton('Cancel', look: Look.ghost, onPressed: () => Navigator.pop(context)),
      HawkButton('Take control', look: Look.primary, onPressed: _submit),
    ],
  );
}
