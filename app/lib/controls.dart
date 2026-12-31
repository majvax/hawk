import 'dart:async';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'theme.dart';
import 'widgets.dart';

typedef Choice<T> = (T, String);

/// A row of tabs, scrolling sideways when they don't fit.
class HawkTabs<T> extends StatelessWidget {
  const HawkTabs({super.key, required this.tabs, required this.selected, required this.onSelect});

  final List<Choice<T>> tabs;
  final T selected;
  final ValueChanged<T> onSelect;

  @override
  Widget build(BuildContext context) => Container(
    height: Hawk.isTouch(context) ? 44 : 34,
    decoration: const BoxDecoration(border: Border(bottom: Hawk.hairline)),
    child: ListView(
      scrollDirection: Axis.horizontal,
      padding: const EdgeInsets.symmetric(horizontal: 6),
      children: [
        for (final (tab, name) in tabs)
          Semantics(
            selected: tab == selected,
            button: true,
            child: InkWell(
              onTap: () => onSelect(tab),
              child: Container(
                padding: const EdgeInsets.symmetric(horizontal: 12),
                alignment: Alignment.center,
                decoration: BoxDecoration(
                  border: Border(bottom: BorderSide(color: tab == selected ? Hawk.fg : Colors.transparent)),
                ),
                child: Label(name, style: Hawk.label.copyWith(color: tab == selected ? Hawk.fg : Hawk.fg2)),
              ),
            ),
          ),
      ],
    ),
  );
}

/// One of a few, all of them in sight.
class Segmented<T> extends StatelessWidget {
  const Segmented({super.key, required this.options, required this.value, required this.onChanged})
    : label = null,
      refused = const {},
      _snug = false;

  /// Each as wide as its name. Those [refused] can't be picked.
  const Segmented.snug({
    super.key,
    required String this.label,
    required this.options,
    required this.value,
    required this.onChanged,
    this.refused = const {},
  }) : _snug = true;

  /// What it's about, for screen readers.
  final String? label;
  final List<Choice<T>> options;
  final T value;
  final Set<T> refused;
  final ValueChanged<T>? onChanged;
  final bool _snug;

  @override
  Widget build(BuildContext context) {
    final row = Container(
      height: Hawk.controlHeight(context),
      constraints: _snug ? null : BoxConstraints(maxWidth: 120.0 * options.length),
      decoration: BoxDecoration(border: Border.all(color: Hawk.line)),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [for (final one in options) _snug ? _option(one) : Flexible(child: _option(one))],
      ),
    );
    if (!_snug) return row;
    return Semantics(
      label: label,
      container: true,
      explicitChildNodes: true,
      child: FittedBox(fit: BoxFit.scaleDown, alignment: Alignment.centerLeft, child: row),
    );
  }

  Widget _option(Choice<T> one) {
    final (option, name) = one;
    final chosen = option == value;
    final still = onChanged == null || refused.contains(option);
    final button = Semantics(
      inMutuallyExclusiveGroup: true,
      checked: chosen,
      child: Material(
        color: chosen ? (_snug && still ? Hawk.fg2 : Hawk.fg) : Colors.transparent,
        child: InkWell(
          onTap: still || chosen ? null : () => onChanged!(option),
          child: Container(
            padding: const EdgeInsets.symmetric(horizontal: 10),
            alignment: Alignment.center,
            child: Text(
              name,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(
                fontSize: 12,
                color: chosen
                    ? Hawk.base
                    : _snug && still
                    ? Hawk.fg3
                    : Hawk.fg2,
              ),
            ),
          ),
        ),
      ),
    );
    return refused.contains(option)
        ? Tooltip(message: 'Only someone at the machine can set it to this', child: button)
        : button;
  }
}

/// One of many.
class Select<T> extends StatelessWidget {
  const Select({super.key, required this.label, required this.options, required this.value, required this.onChanged});

  final String label;
  final List<Choice<T>> options;
  final T value;
  final ValueChanged<T>? onChanged;

  @override
  Widget build(BuildContext context) => Semantics(
    label: label,
    child: Container(
      height: Hawk.controlHeight(context),
      padding: const EdgeInsets.only(left: 10, right: 4),
      decoration: BoxDecoration(border: Border.all(color: Hawk.line)),
      child: DropdownButtonHideUnderline(
        child: DropdownButton<T>(
          value: value,
          isDense: true,
          dropdownColor: Hawk.rail,
          borderRadius: BorderRadius.zero,
          iconSize: 18,
          style: const TextStyle(fontFamily: Hawk.sans, fontSize: 13, color: Hawk.fg),
          items: [for (final (option, name) in options) DropdownMenuItem(value: option, child: Text(name))],
          onChanged: onChanged == null ? null : (option) => onChanged!(option as T),
        ),
      ),
    ),
  );
}

class Check extends StatelessWidget {
  const Check(this.text, {super.key, required this.value, required this.onChanged, this.label, this.hint});

  final String text;

  /// More about it, below.
  final String? hint;

  /// What it's about, if the text doesn't say.
  final String? label;
  final bool value;
  final ValueChanged<bool>? onChanged;

  @override
  Widget build(BuildContext context) => Semantics(
    checked: value,
    label: label,
    child: InkWell(
      onTap: onChanged == null ? null : () => onChanged!(!value),
      child: ConstrainedBox(
        constraints: BoxConstraints(minHeight: Hawk.controlHeight(context)),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          spacing: 8,
          children: [
            Container(
              width: 14,
              height: 14,
              decoration: BoxDecoration(
                color: value ? Hawk.fg : null,
                border: Border.all(color: value ? Hawk.fg : Hawk.lineStrong),
              ),
              child: value ? const Icon(Icons.check, size: 12, color: Hawk.base) : null,
            ),
            Flexible(
              child: hint == null
                  ? Text(text)
                  : Column(
                      mainAxisSize: MainAxisSize.min,
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(text),
                        Text(hint!, style: const TextStyle(fontSize: 11.5, color: Hawk.fg3)),
                      ],
                    ),
            ),
          ],
        ),
      ),
    ),
  );
}

/// A line to type in, without its name above.
class Entry extends StatelessWidget {
  const Entry({
    super.key,
    required this.controller,
    required this.label,
    this.hint,
    this.keyboard,
    this.onChanged,
    this.onSubmitted,
    this.enabled = true,
    this.secret = false,
  });

  final TextEditingController controller;
  final String label;
  final bool secret;
  final String? hint;
  final TextInputType? keyboard;
  final ValueChanged<String>? onChanged;
  final ValueChanged<String>? onSubmitted;
  final bool enabled;

  @override
  Widget build(BuildContext context) => Semantics(
    label: label,
    child: SizedBox(
      height: Hawk.controlHeight(context),
      child: TextField(
        controller: controller,
        enabled: enabled,
        obscureText: secret,
        autocorrect: false,
        enableSuggestions: false,
        keyboardType: keyboard,
        cursorWidth: 1,
        style: Hawk.mono.copyWith(color: enabled ? Hawk.fg : Hawk.fg2),
        decoration: InputDecoration(
          hintText: hint,
          contentPadding: EdgeInsets.symmetric(horizontal: 10, vertical: Hawk.isTouch(context) ? 13 : 8),
        ),
        onChanged: onChanged,
        onSubmitted: onSubmitted,
      ),
    ),
  );
}

/// Asks for a second press, for a while.
class ConfirmButton extends StatefulWidget {
  const ConfirmButton(
    this.text, {
    super.key,
    required this.confirm,
    required this.onConfirm,
    this.small = false,
    this.plain = false,
  });

  final String text;
  final String confirm;
  final VoidCallback? onConfirm;
  final bool small;

  /// Not red: it takes nothing away.
  final bool plain;

  @override
  State<ConfirmButton> createState() => _ConfirmButtonState();
}

class _ConfirmButtonState extends State<ConfirmButton> {
  Timer? _armed;

  @override
  void dispose() {
    _armed?.cancel();
    super.dispose();
  }

  void _press() {
    if (_armed?.isActive ?? false) {
      _armed!.cancel();
      setState(() => _armed = null);
      return widget.onConfirm?.call();
    }
    setState(() => _armed = Timer(const Duration(seconds: 4), () => setState(() => _armed = null)));
  }

  @override
  Widget build(BuildContext context) => HawkButton(
    _armed == null ? widget.text : widget.confirm,
    look: !widget.plain
        ? Look.danger
        : _armed == null
        ? Look.plain
        : Look.primary,
    small: widget.small,
    onPressed: widget.onConfirm == null ? null : _press,
  );
}

/// A part of a page, under its name.
class Block extends StatelessWidget {
  const Block(this.title, {super.key, required this.children});

  final String title;
  final List<Widget> children;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(bottom: 24),
    child: Column(crossAxisAlignment: CrossAxisAlignment.start, spacing: 10, children: [Label(title), ...children]),
  );
}

/// Something to take elsewhere, such as a code.
class Copyable extends StatefulWidget {
  const Copyable(this.text, {super.key, required this.name, this.big = false});

  final String text;

  /// For screen readers.
  final String name;
  final bool big;

  @override
  State<Copyable> createState() => _CopyableState();
}

class _CopyableState extends State<Copyable> {
  Timer? _copied;

  @override
  void dispose() {
    _copied?.cancel();
    super.dispose();
  }

  Future<void> _copy() async {
    await Clipboard.setData(ClipboardData(text: widget.text));
    if (!mounted) return;
    _copied?.cancel();
    setState(() => _copied = Timer(const Duration(seconds: 2), () => setState(() => _copied = null)));
  }

  @override
  Widget build(BuildContext context) => Container(
    constraints: const BoxConstraints(maxWidth: 640),
    padding: const EdgeInsets.fromLTRB(10, 4, 4, 4),
    decoration: const BoxDecoration(color: Hawk.base, border: Border.fromBorderSide(Hawk.hairline)),
    child: Row(
      spacing: 8,
      children: [
        Expanded(
          child: SelectableText(
            widget.text,
            style: Hawk.mono.copyWith(fontSize: widget.big ? 16 : 12, letterSpacing: widget.big ? 0.6 : null),
          ),
        ),
        Semantics(
          container: true,
          label: 'Copy the ${widget.name}',
          child: HawkButton(_copied == null ? 'Copy' : 'Copied', look: Look.ghost, small: true, onPressed: _copy),
        ),
      ],
    ),
  );
}

/// What a page has to say about itself.
class Prose extends StatelessWidget {
  const Prose(this.text, {super.key});

  final String text;

  @override
  Widget build(BuildContext context) => ConstrainedBox(
    constraints: const BoxConstraints(maxWidth: 640),
    child: Text(text, style: const TextStyle(fontSize: 12, color: Hawk.fg2, height: 1.5)),
  );
}
