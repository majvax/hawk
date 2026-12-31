import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'machine_filter.dart';
import 'main.dart';
import 'relay.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

/// With fewer than this and no tags, there's nothing to look for.
const _many = 6;

/// What the relay takes (relay/src/machines.rs).
const _maxTag = 32;

/// A tag to press.
class TagChip extends StatelessWidget {
  const TagChip(
    this.text, {
    super.key,
    required this.onPressed,
    this.about,
    this.mark,
    this.chosen,
    this.faint = false,
  });

  final String text;
  final VoidCallback? onPressed;

  /// What pressing it does, if its text doesn't say.
  final String? about;

  /// After the text.
  final String? mark;

  /// Null if it isn't one to choose.
  final bool? chosen;
  final bool faint;

  @override
  Widget build(BuildContext context) {
    final on = chosen ?? false;
    final ink = on ? Hawk.base : Hawk.fg2;
    return Semantics(
      button: true,
      selected: chosen,
      label: about,
      excludeSemantics: about != null,
      child: Material(
        color: on ? Hawk.fg : Colors.transparent,
        shape: Border.all(color: on ? Hawk.fg : (faint ? Hawk.line : Hawk.lineStrong)),
        child: InkWell(
          onTap: onPressed,
          child: Padding(
            padding: Hawk.isTouch(context)
                ? const EdgeInsets.symmetric(horizontal: 11, vertical: 9)
                : const EdgeInsets.symmetric(horizontal: 7, vertical: 3),
            child: Text.rich(
              TextSpan(
                text: text,
                children: [
                  if (mark case final mark?)
                    TextSpan(
                      text: '  $mark',
                      style: TextStyle(color: on ? Hawk.base : Hawk.fg3),
                    ),
                ],
              ),
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(fontSize: Hawk.isTouch(context) ? 13 : 11.5, height: 1.2, color: ink),
            ),
          ),
        ),
      ),
    );
  }
}

/// Finds machines by words and tags, if [isUseful].
class FilterBar extends StatefulWidget {
  const FilterBar({super.key, required this.machines, required this.filter, required this.onChanged, this.alerting});

  final List<Machine> machines;
  final MachineFilter filter;
  final ValueChanged<MachineFilter> onChanged;

  /// Whether an alert is on. Without it, only words and tags find them.
  final bool Function(Machine)? alerting;

  bool get isUseful =>
      machines.length >= _many || !filter.isEmpty || machines.any((machine) => machine.tagged.isNotEmpty);

  @override
  State<FilterBar> createState() => _FilterBarState();
}

class _FilterBarState extends State<FilterBar> {
  late final _text = TextEditingController(text: widget.filter.text);

  @override
  void didUpdateWidget(FilterBar old) {
    super.didUpdateWidget(old);
    if (widget.filter.text != _text.text) _text.text = widget.filter.text;
  }

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final filter = widget.filter;
    final tags = tagCounts(widget.machines);
    final only = [
      if (widget.alerting case final alerting?)
        for (final which in Only.values)
          if (MachineFilter(only: which).of(widget.machines, alerting: alerting).length case final count
              when count > 0 || filter.only == which)
            (which, count),
    ];
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: 8,
      children: [
        _SmallField(
          label: 'Find a machine by name, owner or tag',
          hint: 'Find a machine',
          controller: _text,
          onChanged: (text) => widget.onChanged(filter.searching(text)),
        ),
        if (tags.isNotEmpty || only.isNotEmpty || !filter.isEmpty)
          Wrap(
            spacing: 4,
            runSpacing: 4,
            children: [
              for (final (which, count) in only)
                TagChip(
                  which.label,
                  mark: '$count',
                  chosen: filter.only == which,
                  onPressed: () => widget.onChanged(filter.having(filter.only == which ? null : which)),
                ),
              for (final (tag, count) in tags)
                TagChip(
                  tag,
                  mark: '$count',
                  chosen: filter.has(tag),
                  onPressed: () => widget.onChanged(filter.toggling(tag)),
                ),
              if (!filter.isEmpty)
                TagChip('Show all', faint: true, onPressed: () => widget.onChanged(const MachineFilter())),
            ],
          ),
      ],
    );
  }
}

/// A machine's own tags: a press takes one off, and there's one to add more.
class TagEditor extends StatefulWidget {
  const TagEditor({super.key, required this.client, required this.machine, required this.machines});

  final Client client;
  final Machine machine;

  /// All of them, for the tags already in use.
  final List<Machine> machines;

  @override
  State<TagEditor> createState() => _TagEditorState();
}

class _TagEditorState extends State<TagEditor> {
  final _text = TextEditingController();
  bool _adding = false;
  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  List<String> get _tags => widget.machine.tagged;

  /// The new ones come back with the machine.
  Future<void> _save(List<String> tags) async {
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final path = '/api/machines/${Uri.encodeComponent(widget.machine.id)}/tags';
      await widget.client.send('PUT', path, {'tags': tags});
      if (mounted) _text.clear();
    } catch (error) {
      if (mounted) setState(() => _error = describe(error));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  void _add() {
    final tag = _text.text.trim();
    if (tag.isEmpty) {
      setState(() => _adding = false);
    } else if (!_busy) {
      _save([..._tags, tag]);
    }
  }

  @override
  Widget build(BuildContext context) {
    if (widget.machine.tags == null) return const SizedBox.shrink(); // an older relay
    final own = MachineFilter(tags: _tags);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      spacing: 8,
      children: [
        Wrap(
          spacing: 4,
          runSpacing: 4,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            for (final tag in _tags)
              TagChip(
                tag,
                mark: '×',
                about: 'Take the tag $tag off',
                onPressed: _busy ? null : () => _save(toggleTag(_tags, tag)),
              ),
            if (!_adding)
              TagChip('+ Tag', about: 'Add a tag', faint: true, onPressed: () => setState(() => _adding = true))
            else ...[
              SizedBox(
                width: 170,
                child: _SmallField(
                  label: 'New tag, seen only by you',
                  hint: 'New tag',
                  controller: _text,
                  autofocus: true,
                  maxLength: _maxTag,
                  onSubmitted: _add,
                ),
              ),
              // Those in use, to press instead of typing.
              for (final (tag, _) in tagCounts(widget.machines))
                if (!own.has(tag))
                  TagChip(
                    '+ $tag',
                    about: 'Add the tag $tag',
                    faint: true,
                    onPressed: _busy ? null : () => _save([..._tags, tag]),
                  ),
            ],
          ],
        ),
        if (_error case final error?) ErrorNote(error),
      ],
    );
  }
}

class _SmallField extends StatelessWidget {
  const _SmallField({
    required this.label,
    required this.hint,
    required this.controller,
    this.onChanged,
    this.onSubmitted,
    this.autofocus = false,
    this.maxLength,
  });

  final String label;
  final String hint;
  final TextEditingController controller;
  final ValueChanged<String>? onChanged;
  final VoidCallback? onSubmitted;
  final bool autofocus;
  final int? maxLength;

  @override
  Widget build(BuildContext context) {
    final touch = Hawk.isTouch(context);
    return Semantics(
      label: label,
      child: TextField(
        controller: controller,
        autofocus: autofocus,
        autocorrect: false,
        inputFormatters: [if (maxLength case final max?) LengthLimitingTextInputFormatter(max)],
        textInputAction: TextInputAction.done,
        cursorWidth: 1,
        style: Hawk.mono.copyWith(fontSize: touch ? 14 : 12.5),
        decoration: InputDecoration(
          hintText: hint,
          contentPadding: EdgeInsets.symmetric(horizontal: 10, vertical: touch ? 11 : 7),
        ),
        onChanged: onChanged,
        // Kept in focus: there may be more to add.
        onEditingComplete: onSubmitted,
      ),
    );
  }
}
