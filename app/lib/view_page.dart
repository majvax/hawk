import 'dart:async';
import 'dart:convert';

import 'package:desktop_drop/desktop_drop.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'accounts.dart';
import 'displays.dart';
import 'files_pane.dart';
import 'full_screen.dart';
import 'local_files.dart';
import 'key_codes.dart';
import 'kept.dart';
import 'live_tabs.dart';
import 'main.dart';
import 'metrics.dart';
import 'outputs.dart';
import 'picture_clipboard.dart';
import 'power.dart';
import 'quality.dart';
import 'relay.dart';
import 'shells.dart';
import 'permissions.dart';
import 'src/rust/api.dart';
import 'terminal_pane.dart';
import 'theme.dart';
import 'touch_gestures.dart';
import 'touch_view.dart';
import 'widgets.dart';

enum Pane {
  screen('Screen', Icons.desktop_windows_outlined),
  terminal('Terminal', Icons.terminal),
  files('Files', Icons.folder_outlined),
  analytics('Analytics', Icons.monitor_heart_outlined);

  const Pane(this.label, this.icon);

  final String label;
  final IconData icon;
}

/// An open machine: its screen, with touch or the mouse as its pointer; and
/// its terminal, its files or its health, beside it where there's room, or
/// alone. Without the screen, the machine captures nothing.
class ViewPage extends StatefulWidget {
  const ViewPage({
    super.key,
    required this.client,
    required this.machine,
    required this.events,
    this.pane = Pane.screen,
    this.sampling = false,
  });

  final Client client;
  final Machine machine;
  final Stream<AppEvent> events;

  /// What it starts on. A machine without a screen has only the others.
  final Pane pane;

  /// The page below needs the machine's numbers meanwhile.
  final bool sampling;

  @override
  State<ViewPage> createState() => _ViewPageState();
}

class _ViewPageState extends State<ViewPage> {
  static const _video = MethodChannel('hawk/video');

  /// What the hidden text field always holds, so there's something for
  /// Backspace to delete.
  static const _blank = '\u200b\u200b';

  static const _reconnecting = 'Lost the relay. Reconnecting…';
  static const _offline = 'This machine is offline.';

  /// What a machine takes at once (dashboard/src/protocol.ts).
  static const _mostText = 256 * 1024;

  /// The text and the keys reach the machine separately, and the keys must
  /// not be first (dashboard/src/input/useRemoteInput.ts).
  static const _beforePasting = Duration(milliseconds: 200);

  late final StreamSubscription<AppEvent> _events;
  late final AppLifecycleListener _lifecycle;
  final _screenFocus = FocusNode();
  final _typingFocus = FocusNode();
  final _typing = TextEditingController(text: _blank);
  int? _texture;

  /// Asked for, and whether with its screen.
  bool _opened = false;
  bool _streaming = false;

  /// What shows: at least one of the two.
  late bool _screen = widget.pane == Pane.screen && widget.machine.canView;
  late Pane? _side = _screen
      ? null
      : widget.pane == Pane.screen
      ? Pane.terminal
      : widget.pane;
  LiveTab _health = LiveTab.analytics;

  /// There's room for both.
  bool get _wide => MediaQuery.sizeOf(context).width >= Hawk.wide;
  bool get _onScreen => _screen && (_wide || _side == null);
  Size _size = const Size(1920, 1080);
  Stats? _stats;
  String? _notice;

  /// Why the screen can't show at all, on this device.
  String? _noScreen;
  late final _shells = Shells(widget.client);
  late final _downloads = Downloads(widget.client);
  FilesNow? _files;

  /// What the machine lets this view do. It checks each time: this only
  /// decides what makes sense to show.
  List<String> _permissions = const [];
  bool _can(String permission) => has(_permissions, permission);

  /// The machine's folder and what goes there and back.
  bool _filesOn = false;
  bool _dropping = false;

  /// The files held over it would go right there.
  bool _placing = false;

  /// They're over what's beside the screen, or in its place.
  bool _aside = false;
  final _sideKey = GlobalKey();
  final _pictureKey = GlobalKey();
  final _touchKey = GlobalKey<TouchViewState>();
  bool _zoomed = false;

  /// On a computer, once a finger has been on the picture.
  bool _touched = false;
  bool get _byTouch => _touched || Hawk.isTouch(context);

  /// The keys a phone's keyboard lacks are showing, as it is.
  bool _typingShown = false;

  /// Held for the next key.
  final _latched = <String>{};

  /// The transfers whose drop is known to have failed.
  final _told = <String>{};
  bool _watching = false;
  bool _shellOn = false;
  bool _metricsOn = false;

  /// Whose files are shown.
  String get _account => _files?.account ?? 'user';

  /// With its password, if it takes one: it's only ever chosen once that was
  /// right.
  static bool _mayAs(List<String> all, String name, String account) =>
      has(all, '$name@$account') || takesPassword(all, name, account);
  bool _canAs(String name, String account) => _mayAs(_permissions, name, account);
  late final _signIns = {
    for (final files in [false, true])
      files: SignIns(
        (id, account, password) => widget.client.signIn(files: files, id: id, account: account, password: password),
      ),
  };
  bool get _canShell => _shellOn && hasAsAny(_permissions, 'terminal.open');

  List<PcDisplay> _displays = const [];
  String _display = '';

  /// Until pictures show again: decoding is tried again by itself.
  String? _videoFailure;

  // No picture a while after it was asked for.
  Timer? _awaiting;
  bool _noPicture = false;

  /// There's something here that takes a fresh code, other than control.
  bool get _waits =>
      widget.machine.canPower ||
      widget.machine.canPressSas ||
      (_filesOn && _can('files.send@user')) ||
      (widget.machine.listsOutputs && _can('screen.sound'));

  bool get _canControl => _can('screen.control');
  bool _elevated = false;

  /// The machine's clipboard is shared at all.
  bool _clipboard = false;
  bool get _canRead => _clipboard && _can('clipboard.read');
  bool get _canPaste => _clipboard && _can('clipboard.paste');

  /// So can pictures on it.
  bool _pictures = false;
  bool _pasting = false;

  /// Told why not, or null once the picture is there.
  Completer<String?>? _picturePasted;

  /// Runs while the machine's clipboard is asked for.
  Timer? _asked;

  /// Runs while Ctrl+Alt+Del waits for its answer.
  Timer? _sasAsked;

  /// The stream's preset, once the machine has said.
  String? _quality;

  /// What it can play on, once asked.
  final _outputs = ValueNotifier<AppEvent_Outputs?>(null);

  /// Buttons the machine was told are down, by the mouse or a drag.
  int _buttons = 0;
  final _keys = <PhysicalKeyboardKey, String>{};

  @override
  void initState() {
    super.initState();
    _events = widget.events.listen(_onEvent);
    _typingFocus.addListener(() => _showTyping(_typingFocus.hasFocus));
    _setSound();
    // A phone in a pocket shouldn't go on playing; a minimised window may.
    _lifecycle = AppLifecycleListener(
      onHide: () {
        if (Hawk.isTouch(context)) widget.client.mute(muted: true);
      },
      onShow: _setSound,
    );
    unawaited(_start());
  }

  @override
  void dispose() {
    _picturePasted?.complete('the view was closed');
    _asked?.cancel();
    _awaiting?.cancel();
    _sasAsked?.cancel();
    _dropSignIns();
    _lifecycle.dispose();
    unawaited(_events.cancel());
    _releaseAll();
    _shells.dispose();
    _downloads.dispose();
    widget.client.stop();
    unawaited(setFullScreen(on: false));
    _outputs.dispose();
    _screenFocus.dispose();
    _typingFocus.dispose();
    _typing.dispose();
    super.dispose();
  }

  Future<void> _start() async {
    if (widget.machine.canView) await _prepareScreen();
    if (!mounted || (_texture == null && !widget.machine.canShell && !widget.machine.canUseFiles)) return;
    _streaming = _screen && _texture != null;
    _opened = true;
    widget.client.watch(machine: widget.machine.id, wants: _streaming ? Wants.screen : Wants.tools);
  }

  Future<void> _prepareScreen() async {
    try {
      final texture = await _video.invokeMethod<int>('texture');
      if (!mounted) return;
      setState(() => _texture = texture);
    } on PlatformException catch (error) {
      if (mounted) setState(() => _noScreen = 'This device can\'t show the video: ${error.message}');
    } on MissingPluginException {
      if (mounted) setState(() => _noScreen = 'The app can\'t show a screen on this system yet.');
    }
  }

  void _setSound() => widget.client.mute(muted: kept.muted);

  void _toggleSound() => setState(() {
    kept.muted = !kept.muted;
    _setSound();
  });

  Future<void> _toggleFullScreen() async {
    try {
      await setFullScreen(on: !fullScreen.value);
    } on MissingPluginException {
      _say('The app can\'t fill the screen on this system yet.');
    }
  }

  Future<String> _signInToShell(String account, String password) async {
    final known = await _signIns[false]!.ask(account, password);
    _shells.requestChoices();
    return known;
  }

  void _connectShells() => _shells.connected = _watching && _canShell && _elevated;

  List<Pane> get _panes => [
    if (widget.machine.canView) Pane.screen,
    if (widget.machine.canShell) Pane.terminal,
    if (widget.machine.canUseFiles) Pane.files,
    if (healthOf(widget.machine).isNotEmpty) Pane.analytics,
  ];

  bool _isOn(Pane pane) => pane == Pane.screen ? _onScreen : _side == pane;

  /// Shows it or not, or in place of the other where there's no room for both.
  void _toggle(Pane pane) {
    final (screen, side) = switch (pane) {
      Pane.screen => _wide ? (!_screen, _side) : (true, null),
      _ => _wide ? (_screen, _side == pane ? null : pane) : (false, pane),
    };
    // Something has to be open.
    if (!screen && side == null) return;
    _releaseAll();
    _typingFocus.unfocus();
    final files = side == Pane.files && _side != side;
    setState(() {
      _screen = screen;
      _side = side;
      if (!screen) _stats = null;
    });
    // Unseen, the machine captures nothing.
    if (_opened && _texture != null && _streaming != screen) {
      _streaming = screen;
      widget.client.showScreen(machine: widget.machine.id, shown: screen);
      _awaitPicture();
    }
    // What it had when the view began may be old by now.
    if (files && _watching && _filesOn && _elevated) widget.client.listFiles();
  }

  void _show(Pane pane) {
    if (!_isOn(pane)) _toggle(pane);
  }

  void _onEvent(AppEvent event) {
    switch (event) {
      case AppEvent_Watching(
        :final permissions,
        :final shell,
        :final clipboard,
        :final pictures,
        :final files,
        :final metrics,
      ):
        if (widget.sampling && metrics) widget.client.askMetrics(op: MetricsOp.subscribe);
        setState(() {
          _permissions = permissions;
          _shells.anyAccount = _can('terminal.open@any');
          _shells.signIn = withPassword(permissions, 'terminal.open') ? _signInToShell : null;
          _shellOn = shell;
          _clipboard = clipboard;
          _pictures = pictures;
          _filesOn = files;
          _metricsOn = metrics;
          _notice = null;
          _watching = true;
          _canShell ? _connectShells() : _shells.turnedOff();
        });
        _awaitPicture();
        _askOutputs();
      case AppEvent_Elevated(:final elevated):
        setState(() {
          _elevated = elevated;
          _connectShells();
        });
      case AppEvent_Shell(:final op, :final header, :final data):
        _shells.handle(op, header, data);
      case AppEvent_SignedIn(:final id, :final account, :final problem):
        for (final asked in _signIns.values) {
          asked.answer(id: id, account: account, problem: problem);
        }
      case AppEvent_Files(:final files):
        _downloads.follow(files.transfers);
        _followDrops(files.transfers);
        setState(() => _files = files);
      case AppEvent_VideoSize(:final width, :final height):
        setState(() => _size = Size(width.toDouble(), height.toDouble()));
        unawaited(_video.invokeMethod<void>('resize', {'width': width, 'height': height}));
      case AppEvent_Displays(:final displays, :final current):
        setState(() {
          _displays = displays;
          _display = current;
        });
        // Said each time its stream starts over, which may be for its sound.
        _askOutputs();
      case AppEvent_Quality(:final preset):
        setState(() => _quality = preset);
      case AppEvent_Outputs():
        setState(() => _outputs.value = event);
      case AppEvent_Sas(:final failure):
        _sasAsked?.cancel();
        _say(
          failure == null
              ? 'Pressed Ctrl+Alt+Del: the machine shows its sign-in or security screen.'
              : 'Ctrl+Alt+Del wasn\'t pressed. $failure',
        );
      case AppEvent_Stats(:final stats):
        setState(() {
          _stats = stats;
          if (stats.shown > 0) {
            _videoFailure = null;
            _noPicture = false;
            _awaiting?.cancel();
          }
        });
      case AppEvent_VideoFailed(:final reason):
        setState(() => _videoFailure = 'This device can\'t show the video: $reason');
      case AppEvent_SoundFailed(:final reason):
        _say('This device can\'t play the sound: $reason');
      case AppEvent_Clipboard(:final text, :final pushed):
        unawaited(_onClipboard(text, pushed: pushed));
      case AppEvent_Picture(:final png, :final pushed):
        unawaited(_onPicture(png, pushed: pushed));
      case AppEvent_PictureComing():
        _asked?.cancel();
        _say('Getting a picture from the machine…');
      case AppEvent_PictureTooLarge(:final pushed):
        if (!pushed) _asked?.cancel();
        _say(
          '${pushed ? 'The picture copied on the machine' : 'The picture on the machine\'s clipboard'} is too large to send: '
          'the most is 8 MB, and 8K.',
        );
      case AppEvent_PicturePasted(:final failure):
        _picturePasted?.complete(failure);
        _picturePasted = null;
      case AppEvent_Offline():
        _stopped(_offline);
      case AppEvent_Refused(:final reason):
        _stopped(reason);
      case AppEvent_Reconnecting():
        _stopped(_reconnecting);
      case AppEvent_Machines(:final machines):
        // Connected again, but there may be nothing to come back to.
        final online = machines.any((machine) => machine.id == widget.machine.id && machine.online);
        if (_notice == _reconnecting && !online) setState(() => _notice = _offline);
      // For the machine's own page.
      case AppEvent_Metrics() || AppEvent_Config() || AppEvent_ProcessEnded():
      // For the overview.
      case AppEvent_NumbersReady() || AppEvent_Numbers() || AppEvent_NoNumbers():
      case AppEvent_Connected() || AppEvent_SignedOut() || AppEvent_OwnerSeen() || AppEvent_ListSeen():
        break;
    }
  }

  /// Past ten seconds something's wrong on the machine, rather than slow.
  void _awaitPicture() {
    _awaiting?.cancel();
    _noPicture = false;
    if (!_streaming) return;
    _awaiting = Timer(const Duration(seconds: 10), () => setState(() => _noPicture = true));
  }

  void _stopped(String notice) => setState(() {
    _notice = notice;
    _awaiting?.cancel();
    _noPicture = false;
    // The next view says again whether it's confirmed, before or after it's
    // let in.
    _watching = _elevated = _clipboard = _pictures = false;
    _displays = const [];
    _quality = null;
    _outputs.value = null;
    _connectShells();
    _dropSignIns();
  });

  void _dropSignIns() {
    for (final asked in _signIns.values) {
      asked.drop();
    }
  }

  void _say(String text) => ScaffoldMessenger.of(context)
    ..clearSnackBars()
    ..showSnackBar(SnackBar(content: Text(text)));

  // --- Clipboard -------------------------------------------------------------

  /// Puts what's on this device's clipboard on the machine's, and pastes it
  /// there. With nothing here, `own` pastes what the machine has already.
  Future<void> _paste({bool own = false}) async {
    if (_pasting) return;
    _pasting = true;
    try {
      final text = (await Clipboard.getData(Clipboard.kTextPlain))?.text ?? '';
      if (!mounted) return;
      final picture = text.isEmpty && _pictures ? await readPicture() : null;
      if (!mounted) return;
      if (text.isEmpty && picture == null && !own) {
        return _say(_pictures ? 'Your clipboard has no text or picture.' : 'Your clipboard has no text.');
      }
      final size = utf8.encode(text).length;
      if (size > _mostText) {
        return _say(
          'Your clipboard holds ${size ~/ 1024} KB of text. A machine takes ${_mostText ~/ 1024} KB at most.',
        );
      }
      if (text.isNotEmpty) {
        widget.client.paste(text: text);
        await Future<void>.delayed(_beforePasting);
      }
      if (picture != null) {
        if (!await _sendPicture(picture)) return;
        await Future<void>.delayed(_beforePasting);
      }
      if (!mounted) return;
      // Only control presses the keys: for the others it's there to paste.
      if (!_elevated || !_canControl) return _say('It\'s on the machine\'s clipboard now.');
      // Ctrl may have been let go of since.
      final held = _keys.containsValue('ControlLeft') || _keys.containsValue('ControlRight');
      if (!held) widget.client.pressKey(code: 'ControlLeft', down: true);
      _press('KeyV');
      if (!held) widget.client.pressKey(code: 'ControlLeft', down: false);
    } on PlatformException catch (error) {
      if (mounted) _say('Your clipboard can\'t be read: ${error.message}');
    } finally {
      _pasting = false;
    }
  }

  /// Whether it's on the machine's clipboard now.
  Future<bool> _sendPicture(Uint8List png) async {
    _say('Sending the picture to the machine…');
    final pasted = _picturePasted = Completer();
    String? failure;
    try {
      await widget.client.pastePicture(png: png);
      failure = await pasted.future;
    } catch (error) {
      failure = describe(error);
    }
    if (!mounted) return false;
    _say(failure == null ? 'The picture is on the machine\'s clipboard.' : 'The picture wasn\'t pasted: $failure.');
    return failure == null;
  }

  Future<void> _onPicture(Uint8List png, {required bool pushed}) async {
    if (!pushed) _asked?.cancel();
    try {
      await writePicture(png);
      if (mounted) {
        _say(
          pushed
              ? 'Picture copied on the machine, and to your clipboard.'
              : 'The machine\'s picture is on your clipboard now.',
        );
      }
    } on PlatformException catch (error) {
      if (mounted) _say('The machine\'s picture can\'t be put on your clipboard: ${error.message}');
    }
  }

  void _askForClipboard() {
    widget.client.readClipboard();
    _asked?.cancel();
    _asked = Timer(const Duration(seconds: 5), () => _say('The machine didn\'t send its clipboard.'));
  }

  Future<void> _onClipboard(String text, {required bool pushed}) async {
    if (!pushed) _asked?.cancel();
    if (text.isEmpty) {
      if (!pushed) _say('The machine\'s clipboard has no text${_pictures ? ' or picture' : ''}.');
      return;
    }
    try {
      await Clipboard.setData(ClipboardData(text: text));
      if (!mounted) return;
      _say(pushed ? 'Copied on the machine, and to your clipboard.' : 'The machine\'s clipboard is on yours now.');
    } on PlatformException catch (error) {
      if (mounted) _say('The machine\'s clipboard can\'t be put on yours: ${error.message}');
    }
  }

  // --- Pointer ---------------------------------------------------------------

  void _moveTo(Offset position, Size area) {
    widget.client.moveMouse(x: position.dx / area.width, y: position.dy / area.height);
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
    if (event.kind == PointerDeviceKind.touch) return;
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
    final held = HardwareKeyboard.instance;
    final other = held.isAltPressed || held.isShiftPressed || held.isMetaPressed;
    if (_canPaste && code == 'KeyV' && held.isControlPressed && !other) {
      if (event is KeyDownEvent) unawaited(_paste(own: true));
      return KeyEventResult.handled;
    }
    // This computer keeps Ctrl+Alt+Del for itself, so it's this, as elsewhere.
    if (widget.machine.canPressSas && code == 'End' && held.isControlPressed && held.isAltPressed) {
      if (event is KeyDownEvent) _pressSas();
      return KeyEventResult.handled;
    }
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

  /// With what's held for it.
  void _press(String code) {
    final held = _takeLatched()..remove(code);
    for (final modifier in held) {
      widget.client.pressKey(code: modifier, down: true);
    }
    widget.client.pressKey(code: code, down: true);
    widget.client.pressKey(code: code, down: false);
    for (final modifier in held.reversed) {
      widget.client.pressKey(code: modifier, down: false);
    }
  }

  List<String> _takeLatched() {
    final held = _latched.toList();
    if (held.isNotEmpty) setState(_latched.clear);
    return held;
  }

  /// Holds a modifier for the next key. A second time, it's pressed on its own:
  /// Win alone opens Start.
  void _latch(String modifier) {
    if (_latched.contains(modifier)) return _press(modifier);
    setState(() => _latched.add(modifier));
  }

  void _type(String text) {
    // Shift alone does nothing more: the character has its case already.
    final held = _takeLatched();
    if (held.any((modifier) => modifier != 'ShiftLeft')) {
      final first = text.characters.first;
      widget.client.pressShortcut(text: first, held: held);
      text = text.substring(first.length);
    }
    if (text.isNotEmpty) widget.client.typeText(text: text);
  }

  /// The on-screen keyboard edits a field that's put back after each change;
  /// the difference is what was typed.
  void _onTyped(String text) {
    // A shortcut can't wait for the word to be done.
    if (_latched.isEmpty && _typing.value.composing.isValid && !_typing.value.composing.isCollapsed) return;
    final kept = text.startsWith(_blank) ? _blank.length : text.runes.takeWhile((rune) => rune == 0x200b).length;
    for (var missing = kept; missing < _blank.length; missing++) {
      _press('Backspace');
    }
    final lines = text.substring(kept).split('\n');
    for (final (index, line) in lines.indexed) {
      if (index > 0) _press('Enter');
      if (line.isNotEmpty) _type(line);
    }
    _typing.value = const TextEditingValue(
      text: _blank,
      selection: TextSelection.collapsed(offset: _blank.length),
    );
  }

  void _toggleKeyboard() => _typingFocus.hasFocus ? _typingFocus.unfocus() : _typingFocus.requestFocus();

  void _showTyping(bool shown) {
    if (!mounted || shown == _typingShown) return;
    setState(() {
      _typingShown = shown;
      _latched.clear();
    });
  }

  /// Android puts its keyboard away without a word.
  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final inset = MediaQuery.viewInsetsOf(context).bottom;
    if (inset == 0 && _inset > 0) _typingFocus.unfocus();
    _inset = inset;
  }

  double _inset = 0;

  Future<void> _unlock() async {
    final code = await showDialog<String>(context: context, builder: (_) => const CodeDialog());
    if (code == null) return;
    try {
      await widget.client.stepUp(code: code);
    } catch (error) {
      if (!mounted) return;
      _say(describe(error));
    }
  }

  Future<void> _chooseDisplay() async {
    final id = await showDialog<String>(
      context: context,
      builder: (_) => DisplaysDialog(displays: _displays, current: _display),
    );
    // What was held down is on the display before.
    if (id == null || id == _display || !mounted) return;
    _releaseAll();
    widget.client.selectDisplay(id: id);
  }

  Future<void> _chooseQuality() async {
    final quality = await showDialog<Quality>(
      context: context,
      builder: (_) => QualityDialog(current: _quality ?? ''),
    );
    if (quality != null && quality.name != _quality) widget.client.selectQuality(preset: quality.name);
  }

  /// Also whether it sends its sound at all.
  void _askOutputs() {
    if (_watching && _onScreen && widget.machine.listsOutputs && _can('screen.sound')) widget.client.askOutputs();
  }

  /// One that has no sound to send, such as a Linux machine, lists no outputs.
  bool get _silent => _watching && (!widget.machine.listsOutputs || _outputs.value?.sound == false);

  Future<void> _chooseOutput() async {
    widget.client.askOutputs();
    final id = await showDialog<String>(
      context: context,
      builder: (_) =>
          OutputsDialog(answer: _outputs, hint: _elevated ? null : 'Confirm it\'s you first to choose another.'),
    );
    if (id != null && mounted && id != _outputs.value?.selected) widget.client.selectOutput(id: id);
  }

  Future<void> _choosePower() async {
    final chosen = await showDialog<Object>(
      context: context,
      builder: (_) => PowerDialog(machine: widget.machine, keys: _onScreen),
    );
    if (chosen == null || !mounted) return;
    // It may have gone while the question was up.
    if (!_watching || !_elevated) return _say('The machine isn\'t connected right now.');
    if (chosen is! Power) return _pressSas();
    widget.client.power(action: chosen.action);
    _say(chosen.sent(widget.machine.name));
  }

  void _pressSas() {
    widget.client.pressSas();
    _sasAsked?.cancel();
    _sasAsked = Timer(const Duration(seconds: 5), () => _say('The machine didn\'t answer Ctrl+Alt+Del.'));
  }

  // --- Dropped files ---------------------------------------------------------

  /// Where on the machine's screen files held there would go; null when it's to the
  /// drop folder.
  Offset? _placeOf(Offset position) {
    final picture = _onScreen ? _pictureKey.currentContext?.findRenderObject() as RenderBox? : null;
    if (!(_files?.places ?? false) || !_can('files.drop') || !_elevated || picture == null) return null;
    final at = picture.globalToLocal(position);
    if (!(Offset.zero & picture.size).contains(at)) return null;
    return Offset(at.dx / picture.size.width, at.dy / picture.size.height);
  }

  void _onDrag(DropEventDetails drag) {
    final place = _placeOf(drag.globalPosition);
    // The machine's own pointer shows what they'd be dropped on.
    if (place != null) widget.client.moveMouse(x: place.dx, y: place.dy);
    final aside = _isAside(drag.globalPosition);
    if (_dropping && _placing == (place != null) && _aside == aside) return;
    setState(() {
      _dropping = true;
      _aside = aside;
      _placing = place != null;
    });
  }

  /// Says so when files didn't get where they were let go: that they did can
  /// be seen.
  void _followDrops(List<Transfer> transfers) {
    for (final transfer in transfers) {
      if (transfer.placed case Placed_Not(:final field0) when _told.add(transfer.id)) {
        _say('${transfer.name} went to the machine\'s drop folder instead: $field0.');
      }
    }
  }

  bool _isAside(Offset position) {
    final side = _sideKey.currentContext?.findRenderObject() as RenderBox?;
    return side != null && (Offset.zero & side.size).contains(side.globalToLocal(position));
  }

  /// Dropping files on the view sends them: to where they're let go on the
  /// screen if they can, or else to the drop folder.
  /// Whose folder they go to: on the files, null, for the account that's chosen
  /// there. The screen is the signed-in user's.
  String? get _dropsTo => _side == Pane.files && _aside ? null : 'user';

  Future<void> _onDrop(List<DropItem> dropped, Offset position) async {
    if (dropped.isEmpty) return;
    _aside = _isAside(position);
    final place = _placeOf(position);
    if (!widget.machine.canUseFiles || (_watching && !_canAs('files.send', _dropsTo ?? _account))) {
      return _say('Files can\'t be sent to this machine from here.');
    }
    if (!_watching) return _say('The machine isn\'t connected right now.');
    if (!_filesOn) return _show(Pane.files); // It says why.
    if (!_elevated) {
      _show(Pane.files);
      return _say('Confirm it\'s you, then drop them again.');
    }
    try {
      await sendFiles(
        widget.client,
        [for (final item in dropped) (name: item.name, file: LocalFile.path(item.path))],
        at: place,
        account: _dropsTo,
      );
      if (!mounted || (place == null && _side == Pane.files)) return;
      final what = dropped.length == 1 ? dropped.single.name : '${dropped.length} items';
      _say(place != null ? 'Sending $what there.' : 'Sending $what to the drop folder: see Files.');
    } catch (error) {
      if (mounted) _say(describe(error));
    }
  }

  // --- Layout ----------------------------------------------------------------

  @override
  Widget build(BuildContext context) {
    final controlling = _canControl && _elevated;
    final late =
        '${widget.machine.name} still hasn\'t sent a picture. Its screen may be off, or can\'t be captured. '
        'Its terminal and files don\'t need it.';
    final notice = _notice ?? _noScreen ?? _videoFailure ?? (_noPicture && _onScreen ? late : null);
    return Scaffold(
      backgroundColor: Hawk.rail,
      body: DropTarget(
        // Android's have no path, and phones have the button.
        enable: defaultTargetPlatform != TargetPlatform.android,
        onDragEntered: _onDrag,
        onDragUpdated: _onDrag,
        onDragExited: (_) => setState(() => _dropping = false),
        onDragDone: (drop) => _onDrop(drop.files, drop.globalPosition),
        child: Stack(
          children: [
            _content(controlling: controlling, notice: notice),
            if (_dropping &&
                widget.machine.hasFiles &&
                _mayAs(widget.machine.permissions, 'files.send', _dropsTo ?? _account))
              Positioned.fill(child: _dropHint()),
          ],
        ),
      ),
    );
  }

  Widget _dropHint() => IgnorePointer(
    child: Container(
      margin: const EdgeInsets.all(6),
      alignment: Alignment.center,
      decoration: BoxDecoration(
        color: _placing ? null : Hawk.base.withValues(alpha: 0.7),
        border: Border.all(color: Hawk.accent),
      ),
      child: _placing ? null : Text('Drop to send to ${widget.machine.name}'),
    ),
  );

  Widget _content({required bool controlling, required String? notice}) => SafeArea(
    child: Column(
      children: [
        _bar(controlling: controlling),
        Expanded(
          child: LayoutBuilder(
            builder: (context, constraints) {
              final both = _onScreen && _side != null;
              return Row(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  if (_onScreen)
                    Expanded(
                      key: const ValueKey('screen'),
                      child: _stage(controlling: controlling, notice: notice),
                    ),
                  if (both) _divider(constraints.maxWidth),
                  if (_side case final side?)
                    _sized(both ? constraints.maxWidth * kept.beside.clamp(_least, _most) : null, side),
                ],
              );
            },
          ),
        ),
      ],
    ),
  );

  Widget _sized(double? width, Pane side) {
    final child = KeyedSubtree(
      key: _sideKey,
      child: switch (side) {
        Pane.files => _filesPane(),
        Pane.analytics => _healthPane(),
        _ => _shell(),
      },
    );
    return width == null ? Expanded(child: child) : SizedBox(width: width, child: child);
  }

  /// How much of the width what's beside the screen may have.
  static const _least = 0.2;
  static const _most = 0.75;

  /// Dragged to share the width.
  Widget _divider(double width) => MouseRegion(
    cursor: SystemMouseCursors.resizeColumn,
    child: GestureDetector(
      key: const ValueKey('divider'),
      behavior: HitTestBehavior.opaque,
      onHorizontalDragUpdate: (drag) =>
          setState(() => kept.beside = (kept.beside - drag.delta.dx / width).clamp(_least, _most)),
      child: Container(
        width: Hawk.isTouch(context) ? 14 : 7,
        color: Hawk.rail,
        alignment: Alignment.center,
        child: Container(width: 1, color: Hawk.lineStrong),
      ),
    ),
  );

  Widget _stage({required bool controlling, required String? notice}) => Column(
    children: [
      Expanded(
        child: ColoredBox(
          color: Colors.black,
          child: Stack(
            children: [
              Positioned.fill(
                child: TouchView(
                  key: _touchKey,
                  client: widget.client,
                  mode: controlling ? _touchMode : TouchMode.view,
                  aspectRatio: _size.aspectRatio,
                  onTouch: () {
                    if (!_touched) setState(() => _touched = true);
                    // Unless that would put the keyboard away.
                    if (controlling && !_typingFocus.hasFocus) _screenFocus.requestFocus();
                  },
                  onZoomed: (zoomed) => setState(() => _zoomed = zoomed),
                  picture: KeyedSubtree(key: _pictureKey, child: controlling ? _controlled() : _picture()),
                ),
              ),
              if (notice != null) Center(child: _note(notice)),
              // Off the screen, for the on-screen keyboard to type into.
              Positioned(left: -200, width: 100, child: _typingField()),
            ],
          ),
        ),
      ),
      if (_texture != null && _byTouch) ?_touchBar(controlling: controlling),
    ],
  );

  /// How fingers drive it: as chosen, or as fits the screen they're on.
  TouchMode get _touchMode =>
      (kept.trackpad ?? MediaQuery.sizeOf(context).shortestSide < 600) ? TouchMode.trackpad : TouchMode.direct;

  /// Under the picture, as in the dashboard.
  Widget? _touchBar({required bool controlling}) {
    Widget cell(String text, String tooltip, VoidCallback onTap, {bool? on, bool key = false, IconData? icon}) {
      final ink = on ?? false ? Hawk.base : Hawk.fg;
      return Semantics(
        toggled: on,
        child: Tooltip(
          message: tooltip,
          child: ConstrainedBox(
            constraints: const BoxConstraints(minWidth: 44),
            child: BarCell(
              onTap: onTap,
              color: on ?? false ? Hawk.accent : null,
              padding: 12,
              child: icon != null
                  ? Icon(icon, size: 18, color: ink, semanticLabel: text)
                  : key
                  ? Text(text, style: Hawk.mono.copyWith(color: ink))
                  : Label(
                      text,
                      style: TextStyle(fontSize: 10, fontWeight: FontWeight.w600, letterSpacing: 1.2, color: ink),
                    ),
            ),
          ),
        ),
      );
    }

    void choose({required bool trackpad}) => setState(() => kept.trackpad = trackpad);
    Widget press(String name, String code, {IconData? icon}) =>
        cell(name, name, () => _press(code), key: true, icon: icon);
    Widget hold(String name, String code) => cell(
      name,
      '$name for the next key; twice for $name alone',
      () => _latch(code),
      on: _latched.contains(code),
      key: true,
    );
    // While typing, a phone has only room for the keys.
    final tight = _typingShown && MediaQuery.sizeOf(context).width < Hawk.wide;
    final cells = [
      if (controlling && !tight) ...[
        cell(
          'Trackpad',
          'Drag to move the pointer, tap to click',
          () => choose(trackpad: true),
          on: _touchMode == TouchMode.trackpad,
        ),
        cell('Touch', 'Tap where you want to click', () => choose(trackpad: false), on: _touchMode == TouchMode.direct),
      ],
      if (controlling)
        cell(
          'Keyboard',
          'Type on the machine',
          _toggleKeyboard,
          on: _typingShown,
          icon: tight ? Icons.keyboard_hide_outlined : null,
        ),
      if (_zoomed) cell('Fit', 'Or tap twice with two fingers', () => _touchKey.currentState?.resetZoom()),
      if (controlling && _typingShown) ...[
        press('Esc', 'Escape'),
        press('Tab', 'Tab'),
        hold('Ctrl', 'ControlLeft'),
        hold('Alt', 'AltLeft'),
        hold('Shift', 'ShiftLeft'),
        hold('Win', 'MetaLeft'),
        press('Left', 'ArrowLeft', icon: Icons.keyboard_arrow_left),
        press('Up', 'ArrowUp', icon: Icons.keyboard_arrow_up),
        press('Down', 'ArrowDown', icon: Icons.keyboard_arrow_down),
        press('Right', 'ArrowRight', icon: Icons.keyboard_arrow_right),
      ],
    ];
    if (cells.isEmpty) return null;
    return Bar(
      height: 44,
      bottom: true,
      edge: controlling ? Hawk.accent : Hawk.line,
      children: [
        Expanded(
          child: ListView(scrollDirection: Axis.horizontal, children: cells),
        ),
      ],
    );
  }

  /// Above the picture rather than over it: its corners are where the
  /// machine's own menus are.
  Widget _bar({required bool controlling}) {
    final wide = _wide;
    // For the names of what can be shown, rather than their pictures.
    final roomy = MediaQuery.sizeOf(context).width >= 1100;
    const strong = TextStyle(fontSize: 10, fontWeight: FontWeight.w600, letterSpacing: 1.2, color: Hawk.fg);
    Widget button(String text, String tooltip, VoidCallback? onTap, {IconData? icon}) => Tooltip(
      message: tooltip,
      child: BarCell(
        end: true,
        padding: 12,
        onTap: onTap,
        child: icon == null
            ? Label(text, style: strong)
            : Icon(icon, size: 18, semanticLabel: tooltip, color: onTap == null ? Hawk.fg3 : null),
      ),
    );

    /// Stays pressed while it shows.
    Widget toggle(Pane pane) {
      final on = _isOn(pane);
      return Semantics(
        toggled: on,
        child: Tooltip(
          message: pane.label,
          child: BarCell(
            end: true,
            padding: 12,
            color: on ? Hawk.raise : null,
            onTap: () => _toggle(pane),
            child: roomy
                ? Label(pane.label, style: strong.copyWith(color: on ? Hawk.fg : Hawk.fg2))
                : Icon(pane.icon, size: 18, semanticLabel: pane.label, color: on ? Hawk.accent : Hawk.fg),
          ),
        ),
      );
    }

    final onScreen = _onScreen;
    final live =
        _notice == null &&
        switch (_side) {
          _ when onScreen => _stats != null,
          Pane.files => _watching && _filesOn && _elevated,
          Pane.analytics => _watching && _metricsOn,
          _ => _shells.connected,
        };
    final driving = controlling && onScreen;
    return Bar(
      height: Hawk.isTouch(context) ? 48 : 34,
      edge: driving ? Hawk.accent : Hawk.line,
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
            color: driving ? Hawk.accent : null,
            child: Label(
              driving ? 'Control' : 'Live',
              style: strong.copyWith(color: driving ? Hawk.onAccent : Hawk.accent),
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
                    if (_stats case final stats? when wide && onScreen)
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
        if (_canControl && !_elevated && onScreen)
          button('Take control', 'Confirm it\'s you, then use its mouse and keyboard', _unlock)
        else if (_waits && !_elevated && onScreen)
          button('Confirm it\'s you', 'For what else you may do here', _unlock),
        if (driving && !_byTouch) ...[
          button('Esc', 'Escape', () => _press('Escape')),
          button('', 'Windows key', () => _press('MetaLeft'), icon: Icons.window),
        ],
        if (_texture != null && onScreen && wide && widget.machine.may('screen.sound'))
          _silent
              ? button('', 'No sound: this machine doesn\'t send it', null, icon: Icons.volume_mute_outlined)
              : kept.muted
              ? button('', 'Sound off', _toggleSound, icon: Icons.volume_off_outlined)
              : button('', 'Sound on', _toggleSound, icon: Icons.volume_up_outlined),
        if (_panes.length > 1)
          for (final pane in _panes)
            // On a phone, what else there is; the rest of it under More.
            if (wide || (!_isOn(pane) && !_isInMore(pane))) toggle(pane),
        if (wide)
          ValueListenableBuilder(
            valueListenable: fullScreen,
            builder: (_, full, _) => full
                ? button('', 'Exit full screen', _toggleFullScreen, icon: Icons.fullscreen_exit)
                : button('', 'Full screen', _toggleFullScreen, icon: Icons.fullscreen),
          ),
        ?_more(wide: wide),
      ],
    );
  }

  /// Over the screen a phone's bar has other things to show.
  bool _isInMore(Pane pane) => !_wide && _onScreen && (pane == Pane.files || pane == Pane.analytics);

  /// What there's no room for in the bar.
  Widget? _more({required bool wide}) {
    PopupMenuItem<void> item(IconData icon, String text, VoidCallback? onTap) => PopupMenuItem(
      onTap: onTap,
      enabled: onTap != null,
      height: Hawk.isTouch(context) ? 48 : 34,
      child: Row(spacing: 12, children: [Icon(icon, size: 18), Text(text)]),
    );
    final items = [
      for (final pane in _panes)
        if (_isInMore(pane)) item(pane.icon, pane.label, () => _toggle(pane)),
      if (_onScreen && _displays.length > 1 && _canControl) item(Icons.monitor, 'Choose the display', _chooseDisplay),
      if (_onScreen && _quality != null && _canControl) item(Icons.tune, 'Quality', _chooseQuality),
      if (_onScreen && _canPaste) item(Icons.content_paste, 'Paste my clipboard', _paste),
      if (_onScreen && _canRead) item(Icons.content_copy, 'Copy the machine\'s clipboard to mine', _askForClipboard),
      if (_onScreen && _texture != null && !wide && widget.machine.may('screen.sound'))
        _silent
            ? item(Icons.volume_mute_outlined, 'No sound: this machine doesn\'t send it', null)
            : kept.muted
            ? item(Icons.volume_up_outlined, 'Turn the sound on', _toggleSound)
            : item(Icons.volume_off_outlined, 'Turn the sound off', _toggleSound),
      if (_onScreen && _watching && widget.machine.listsOutputs && _can('screen.sound'))
        item(Icons.speaker_outlined, 'Sound output', _chooseOutput),
      if (!wide)
        fullScreen.value
            ? item(Icons.fullscreen_exit, 'Exit full screen', _toggleFullScreen)
            : item(Icons.fullscreen, 'Full screen', _toggleFullScreen),
      if (_watching && _elevated && (widget.machine.canPower || widget.machine.canPressSas))
        item(Icons.power_settings_new, 'Power', _choosePower),
    ];
    if (items.isEmpty) return null;
    return PopupMenuButton(
      tooltip: 'More',
      position: PopupMenuPosition.under,
      itemBuilder: (_) => items,
      child: const BarCell(end: true, padding: 12, child: Icon(Icons.more_vert, size: 18, semanticLabel: 'More')),
    );
  }

  Widget _shell() => _guarded(
    allowed: _canShell,
    off: hasAsAny(_permissions, 'terminal.open')
        ? 'This machine doesn\'t allow shells. Its owner can turn them on in its config.'
        : 'You may not open terminals on this machine.',
    locked: 'Opening a shell needs a fresh code from your authenticator.',
    child: ColoredBox(
      color: const Color(0xFF050606),
      child: TerminalPane(shells: _shells, machine: widget.machine.id),
    ),
  );

  Widget _healthPane() {
    final kinds = healthOf(widget.machine);
    final kind = kinds.contains(_health) ? _health : kinds.first;
    return ColoredBox(
      color: Hawk.base,
      child: SingleChildScrollView(
        padding: const EdgeInsets.all(14),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          spacing: 14,
          children: [
            if (kinds.length > 1)
              HealthPicker(machine: widget.machine, value: kind, onChanged: (kind) => setState(() => _health = kind)),
            LiveTabs.over(
              (watching: _watching, elevated: _elevated, metrics: _metricsOn),
              client: widget.client,
              machine: widget.machine,
              events: widget.events,
              tab: kind,
              sampling: widget.sampling,
            ),
          ],
        ),
      ),
    );
  }

  Widget _filesPane() => _guarded(
    allowed: _filesOn,
    off: widget.machine.canUseFiles
        ? 'This machine doesn\'t allow file transfer. Its owner can turn it on in its config.'
        : 'You may not use files on this machine.',
    locked: 'Transferring files needs a fresh code from your authenticator.',
    child: FilesPane(
      client: widget.client,
      files: _files,
      downloads: _downloads,
      connected: _watching && _filesOn && _elevated,
      see: _canAs('files.see', _account),
      get: _canAs('files.get', _account),
      send: _canAs('files.send', _account),
      any: ['see', 'get', 'send'].any((what) => _can('files.$what@any')),
      signIn: ['see', 'get', 'send'].any((what) => withPassword(_permissions, 'files.$what'))
          ? _signIns[true]!.ask
          : null,
    ),
  );

  /// What's in the screen's place, once the machine and the second factor
  /// let it. Until the machine has said, and when the view drops, it stays.
  Widget _guarded({required bool allowed, required String off, required String locked, required Widget child}) {
    final notice = _notice;
    final blocked = switch (null) {
      _ when !_watching => null,
      _ when !allowed => off,
      _ when !_elevated => locked,
      _ => null,
    };
    if (blocked != null) {
      return Center(
        child: Padding(
          padding: const EdgeInsets.all(16),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            spacing: 14,
            children: [
              Text(
                blocked,
                textAlign: TextAlign.center,
                style: const TextStyle(color: Hawk.fg2),
              ),
              if (allowed) HawkButton('Confirm', look: Look.accent, onPressed: _unlock),
            ],
          ),
        ),
      );
    }
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (notice != null)
          Container(
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
            decoration: const BoxDecoration(
              color: Hawk.rail,
              border: Border(bottom: Hawk.hairline),
            ),
            child: Text(notice),
          ),
        Expanded(child: child),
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
            child: _picture(),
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
    if (stats.soundMs case final sound?) 'sound ${sound.toStringAsFixed(0)} ms',
  ].join('  ');
}
