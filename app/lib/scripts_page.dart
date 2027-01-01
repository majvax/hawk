import 'dart:async';
import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import 'accounts.dart';
import 'controls.dart';
import 'local_files.dart';
import 'machine_filter.dart';
import 'permissions.dart' hide summary;
import 'main.dart';
import 'saved_scripts.dart';
import 'schedules.dart';
import 'script_results.dart';
import 'scripts.dart';
import 'src/rust/api.dart';
import 'tags.dart';
import 'theme.dart';
import 'widgets.dart';

const List<Choice<int>> _limits = [
  (1, '1 minute'),
  (10, '10 minutes'),
  (30, '30 minutes'),
  (60, '1 hour'),
  (240, '4 hours'),
  (1440, '24 hours'),
];

/// For a machine that's off.
const List<Choice<Duration>> _waits = [
  (Duration(days: 1), 'a day'),
  (Duration(days: 3), '3 days'),
  (Duration(days: 7), 'a week'),
];

String _waitLabel(Duration? wait) => _waits.where((one) => one.$1 == wait).firstOrNull?.$2 ?? 'a day';

/// Whether a machine that's back has its script: soon, then less often.
const _askAgain = Duration(milliseconds: 1500), _askAgainAtMost = Duration(seconds: 30);

/// Shown of an entry before it's opened: its last lines, or those that match.
const _previewLines = 3, _matchingLines = 8;

String _plural(int count, String one, [String? more]) => '$count ${count == 1 ? one : more ?? '${one}s'}';

Color _toneOf(Bucket bucket) => switch (bucket) {
  Bucket.failed => Hawk.err,
  Bucket.running => Hawk.accent,
  Bucket.waiting => Hawk.warn,
  Bucket.done => Hawk.ok,
};

/// A script being written.
class ScriptForm {
  final script = TextEditingController(), name = TextEditingController();
  int minutes = 10;
  String account = 'user';

  /// With which account it was given, and only until this is sent.
  (String, String)? _secret;
  String? get password => _secret?.$1 == account ? _secret?.$2 : null;
  Future<String> usePassword(String account, String password) async {
    _secret = (account, password);
    return account;
  }

  Duration wait = _waits.first.$1;

  /// The kind chosen, if any was.
  String? language;
  final picked = <String>{};
  MachineFilter filter = const MachineFilter();

  /// To run by itself, and when.
  bool scheduled = false;
  When when = const When();
  bool catchUp = true;

  /// The schedule being changed, if one is, and the machines that have it.
  Schedule? editing;
  Set<String> had = const {};

  /// Which of the saved ones this is.
  String? savedId;

  /// What a saved one took the place of.
  (Terms, String?)? before;

  /// As it would be sent, or saved.
  Terms terms({required String language}) {
    final text = script.text.replaceAll(RegExp(r'\r\n?'), '\n');
    final title = name.text.trim();
    return (
      name: title.isEmpty ? nameOf(text) : title,
      language: language,
      minutes: minutes,
      account: account,
      script: text,
    );
  }

  /// The machines chosen stay, and when it runs.
  void _fill(Terms terms, String? id) {
    script.text = terms.script;
    name.text = terms.name;
    minutes = terms.minutes;
    account = terms.account;
    language = terms.language;
    savedId = id;
  }

  void use(Kept kept) {
    final lost = script.text.trim().isNotEmpty && script.text != kept.terms.script;
    before = lost ? (terms(language: language ?? kept.terms.language), savedId) : null;
    _fill(kept.terms, kept.id);
  }

  void putBack() {
    if (before case (final terms, final id)?) _fill(terms, id);
    before = null;
  }

  void edit(Schedule schedule, String text, Iterable<String> machines) {
    clear();
    script.text = text;
    name.text = schedule.name;
    minutes = schedule.minutes;
    account = schedule.account;
    language = schedule.language;
    scheduled = true;
    when = schedule.when;
    catchUp = schedule.catchUp;
    editing = schedule;
    had = machines.toSet();
    picked.addAll(had);
  }

  void clear() {
    script.clear();
    name.clear();
    minutes = 10;
    account = 'user';
    _secret = null;
    scheduled = false;
    when = const When();
    catchUp = true;
    editing = null;
    had = const {};
    savedId = null;
    before = null;
    picked.clear();
  }

  void dispose() {
    script.dispose();
    name.dispose();
  }
}

/// Write a script, choose the machines, and read what they all said on one
/// page, as in dashboard/src/pages/Scripts.tsx.
class ScriptsPage extends StatefulWidget {
  const ScriptsPage({
    super.key,
    required this.client,
    required this.runner,
    required this.saved,
    required this.form,
    required this.machines,
    required this.wide,
  });

  final Client client;
  final ScriptRunner runner;
  final SavedScripts saved;
  final ScriptForm form;

  /// Those this account may open a shell on.
  final List<Machine> machines;
  final bool wide;

  @override
  State<ScriptsPage> createState() => _ScriptsPageState();
}

enum _View { sent, schedules, saved }

String _when(DateTime at) => at.toLocal().toString().substring(0, 16);

class _ScriptsPageState extends State<ScriptsPage> {
  final _resultsKey = GlobalKey();
  final _search = TextEditingController();
  final _formKey = GlobalKey();
  String? _open;
  String? _error;
  String? _copiesError, _waitingError;
  Timer? _asking;
  Duration _delay = _askAgain;
  _View _chosen = _View.sent;
  bool _saving = false;
  String? _saveError;

  @override
  void initState() {
    super.initState();
    unawaited(widget.saved.load());
    unawaited(_find());
    _runner.addListener(_askInTime);
  }

  /// Which can be left one, and what waits, change with who's there.
  @override
  void didUpdateWidget(ScriptsPage old) {
    super.didUpdateWidget(old);
    Set<String> there(ScriptsPage page) => {for (final machine in page.machines) '${machine.id} ${machine.online}'};
    if (setEquals(there(widget), there(old))) return;
    unawaited(_findWaiting());
    _askInTime();
  }

  Future<void> _find() async {
    await _findWaiting();
    if (mounted) await _findCopies();
  }

  /// For as long as one is to say how it went.
  void _askInTime() {
    if (!_runner.isExpecting(widget.machines)) {
      _asking?.cancel();
      _asking = null;
      _delay = _askAgain;
      return;
    }
    _asking ??= Timer(_delay, () async {
      final next = _delay * 1.5;
      _delay = next < _askAgainAtMost ? next : _askAgainAtMost;
      await _find();
      _asking = null;
      if (mounted) _askInTime();
    });
  }

  /// What waits for machines that are off.
  Future<void> _findWaiting() async {
    try {
      await _runner.loadWaiting(widget.machines);
      if (mounted) setState(() => _waitingError = null);
    } catch (error) {
      if (mounted) {
        setState(() => _waitingError = 'What waits for machines that are off couldn\'t be read: ${describe(error)}');
      }
    }
  }

  /// How it went on machines that are off now.
  Future<void> _findCopies() async {
    try {
      await _runner.loadCopies(widget.machines);
      if (!mounted) return;
      setState(() => _copiesError = null);
      if (_shownOf(_runner.sent) case final sent?) _runner.readCopies(sent);
    } catch (error) {
      if (mounted) {
        setState(() => _copiesError = 'What the relay has of earlier ones couldn\'t be read: ${describe(error)}');
      }
    }
  }

  SentScript? _shownOf(List<SentScript> all) => all.where((sent) => sent.id == _open).firstOrNull ?? all.firstOrNull;

  Future<void> _removeCopies(SentScript sent) async {
    try {
      await _runner.removeCopies(sent);
      if (mounted) setState(() => _error = null);
    } catch (error) {
      if (mounted) setState(() => _error = describe(error));
    }
  }

  _View get _view => _chosen == _View.saved && !widget.saved.supported ? _View.sent : _chosen;

  ScriptRunner get _runner => widget.runner;
  ScriptForm get _form => widget.form;

  @override
  void dispose() {
    _runner.removeListener(_askInTime);
    _asking?.cancel();
    _search.dispose();
    super.dispose();
  }

  List<String> _takes(Machine machine) => _runner.takes[machine.id] ?? const [];

  void _show(String id) => setState(() {
    if (_open != id) _search.clear();
    _open = id;
  });

  /// One machine is what was pressed; more are named first.
  Future<void> _review(ScriptOrder order) async {
    Machine? first;
    if (order.machines.length > 1 || (order.plan?.remove.isNotEmpty ?? false)) {
      final answer = await showDialog<({Machine? first})>(context: context, builder: (_) => _Review(order));
      if (answer == null || !mounted) return;
      first = answer.first;
    }
    if (order.plan == null) {
      _show(_runner.run(order, first: first));
      setState(() => _chosen = _View.sent);
    } else {
      _runner.schedule(order);
      setState(() {
        _chosen = _View.schedules;
        _form.clear();
      });
    }
    await _scrollTo(_resultsKey);
  }

  /// On a phone the results are under everything that was just filled in.
  Future<void> _scrollTo(GlobalKey key) async {
    if (widget.wide) return;
    await WidgetsBinding.instance.endOfFrame;
    if (key.currentContext case final context? when context.mounted) {
      await Scrollable.ensureVisible(context, duration: const Duration(milliseconds: 200));
    }
  }

  List<Machine> _online(Iterable<String> ids) => [
    for (final machine in widget.machines)
      if (machine.online && ids.contains(machine.id)) machine,
  ];

  Future<void> _edit(ScheduleGroup group) async {
    final from = _online(group.having).firstOrNull;
    if (from == null) return;
    try {
      final script = await _runner.scriptOf(group.schedule.id, from);
      if (!mounted) return;
      setState(() {
        _error = null;
        _form.edit(group.schedule, script, group.having);
      });
      await _scrollTo(_formKey);
    } catch (error) {
      if (mounted) setState(() => _error = describe(error));
    }
  }

  void _showRun(ScheduleGroup group) {
    final id = group.latestId;
    if (id == null) return;
    _show(id);
    setState(() => _chosen = _View.sent);
    _runner.find(id, _online(group.having));
  }

  Future<void> _use(Kept kept) async {
    setState(() {
      _saveError = null;
      _form.use(kept);
    });
    await _scrollTo(_formKey);
  }

  Future<void> _keep(Terms terms, Kept? replaces) async {
    setState(() {
      _saving = true;
      _saveError = null;
    });
    try {
      final id = await widget.saved.save(terms, replaces: replaces);
      _form.savedId = id;
    } catch (error) {
      _saveError = describe(error);
    }
    if (mounted) setState(() => _saving = false);
  }

  Future<void> _forget(String id) async {
    try {
      await widget.saved.remove(id);
      if (mounted) setState(() => _error = null);
    } catch (error) {
      if (mounted) setState(() => _error = describe(error));
    }
  }

  void _again(SentScript sent) {
    final failed = {
      for (final result in sent.results)
        if (result.bucket == Bucket.failed) result.machineId,
    };
    final machines = [
      for (final machine in widget.machines)
        if (failed.contains(machine.id) &&
            unable(machine, language: sent.language, account: sent.account, takes: _takes(machine)) == null)
          machine,
    ];
    if (machines.isEmpty) return;
    unawaited(
      _review(
        ScriptOrder(
          name: sent.name,
          language: sent.language,
          minutes: sent.minutes,
          account: sent.account,
          script: sent.script!,
          wait: sent.wait ?? _waits.first.$1,
          machines: machines,
        ),
      ),
    );
  }

  Future<void> _save(SentScript sent) async {
    final name = sent.name
        .replaceAll(RegExp(r'[^\p{L}\p{N}._-]+', unicode: true), '-')
        .replaceAll(RegExp(r'^[-.]+|[-.]+$'), '');
    final day = sent.at.toIso8601String().substring(0, 10);
    try {
      await saveText(widget.client, '${name.isEmpty ? 'script' : name}-$day.txt', report(sent));
      if (mounted) setState(() => _error = null);
    } catch (error) {
      if (mounted) setState(() => _error = describe(error));
    }
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge([_runner, widget.saved]),
    builder: (context, _) {
      final composer = _Composer(
        key: _formKey,
        form: _form,
        machines: widget.machines,
        takes: _takes,
        saved: widget.saved,
        saving: _saving,
        saveError: _saveError,
        onSave: _keep,
        onReview: _review,
        onChanged: () => setState(() {}),
      );
      final results = Column(
        key: _resultsKey,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: 14,
        children: [
          _choice(),
          ...switch (_view) {
            _View.sent => _results(),
            _View.schedules => _schedules(),
            _View.saved => _saved(),
          },
        ],
      );
      const padding = EdgeInsets.fromLTRB(14, 16, 14, 24);
      if (!widget.wide) {
        return SingleChildScrollView(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Padding(padding: padding, child: composer),
              const Divider(height: 1),
              // Room to be scrolled to the top, before there's much in it.
              ConstrainedBox(
                constraints: BoxConstraints(minHeight: MediaQuery.sizeOf(context).height),
                child: Padding(padding: padding, child: results),
              ),
            ],
          ),
        );
      }
      return Row(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Container(
            width: 380,
            decoration: const BoxDecoration(border: Border(right: Hawk.hairline)),
            child: SingleChildScrollView(padding: padding, child: composer),
          ),
          Expanded(
            child: SingleChildScrollView(padding: padding, child: results),
          ),
        ],
      );
    },
  );

  Widget _choice() => Wrap(
    spacing: 8,
    runSpacing: 8,
    alignment: WrapAlignment.spaceBetween,
    crossAxisAlignment: WrapCrossAlignment.center,
    children: [
      Segmented(
        options: [
          (_View.sent, 'Sent'),
          (_View.schedules, 'Schedules'),
          if (widget.saved.supported) (_View.saved, 'Saved'),
        ],
        value: _view,
        onChanged: (view) {
          // Again each time: another device may have saved one.
          if (view == _View.saved) unawaited(widget.saved.load());
          setState(() {
            _chosen = view;
            _error = null;
          });
        },
      ),
      if (_view != _View.saved)
        HawkButton(
          _runner.looking
              ? 'Asking the machines…'
              : _view == _View.schedules
              ? 'Find schedules'
              : 'Find earlier ones',
          small: true,
          onPressed: _runner.looking
              ? null
              : () {
                  if (_view == _View.schedules) return _runner.findSchedules(widget.machines);
                  _runner.lookBack(widget.machines);
                  unawaited(_find());
                },
        ),
    ],
  );

  List<Widget> _saved() {
    final saved = widget.saved;
    final all = saved.all;
    return [
      if (_error ?? saved.problem case final error?) ErrorNote(error),
      if (all == null) ...[
        if (saved.problem == null) const Text('Reading your scripts…', style: TextStyle(color: Hawk.fg2)),
      ] else if (all.isEmpty && saved.unreadable.isEmpty)
        const Text(
          'Nothing saved yet. Write a script and choose Save for later: it\'s here on every device you sign in to, and only you can read it.',
          style: TextStyle(color: Hawk.fg2, height: 1.5),
        )
      else
        _SavedList(all, unreadable: saved.unreadable, onUse: _use, onRemove: _forget),
    ];
  }

  List<Widget> _schedules() {
    final groups = _runner.schedules;
    return [
      if (_error case final error?) ErrorNote(error),
      if (groups.isEmpty)
        Text(
          _runner.askedForSchedules && !_runner.looking
              ? 'None of your machines that answered has a schedule. To make one, write a script and choose On a schedule.'
              : 'Schedules are kept by the machines themselves. Find them to see what runs on yours, and when.',
          style: const TextStyle(color: Hawk.fg2, height: 1.5),
        ),
      for (final group in groups)
        _ScheduleEntry(
          group,
          key: ValueKey(group.schedule.id),
          online: _online(group.having),
          wide: widget.wide,
          onRun: group.latestId == null ? null : () => _showRun(group),
          onEdit: () => _edit(group),
          onPause: (paused) => _runner.pause(group.schedule.id, _online(group.having), paused: paused),
          onRemove: () => _runner.unschedule(group.schedule.id, _online(group.having)),
        ),
    ];
  }

  List<Widget> _results() {
    final all = _runner.sent;
    final sent = _shownOf(all);
    return [
      if (_waitingError case final error?) ErrorNote(error),
      if (_copiesError case final error?) ErrorNote(error),
      if (all.length > 1) _list(all, sent!),
      if (sent == null)
        const Text(
          'Nothing sent from here yet. Machines keep their last hundred runs: find earlier ones to read them again.',
          style: TextStyle(color: Hawk.fg2, height: 1.5),
        )
      else
        ..._details(sent),
    ];
  }

  Widget _list(List<SentScript> all, SentScript open) => Container(
    constraints: const BoxConstraints(maxHeight: 176),
    decoration: const BoxDecoration(border: Border.fromBorderSide(Hawk.hairline)),
    child: ListView.builder(
      shrinkWrap: true,
      padding: EdgeInsets.zero,
      itemCount: all.length,
      itemBuilder: (context, index) {
        final sent = all[index];
        final tone = countOf(sent.results, Bucket.running) > 0
            ? Hawk.accent
            : countOf(sent.results, Bucket.failed) > 0
            ? Hawk.err
            : countOf(sent.results, Bucket.waiting) > 0
            ? Hawk.warn
            : sent.results.isEmpty
            ? Hawk.idle
            : Hawk.ok;
        return Semantics(
          selected: sent == open,
          button: true,
          child: Material(
            color: sent == open ? Hawk.raise : Colors.transparent,
            child: InkWell(
              onTap: () {
                _show(sent.id);
                if (sent.script == null) _runner.read(sent);
              },
              child: Padding(
                padding: EdgeInsets.symmetric(horizontal: 10, vertical: Hawk.isTouch(context) ? 12 : 7),
                child: Row(
                  spacing: 10,
                  children: [
                    Dot(tone),
                    Expanded(child: Text(sent.name, maxLines: 1, overflow: TextOverflow.ellipsis)),
                    Text(summary(sent.results), style: const TextStyle(fontSize: 12, color: Hawk.fg2)),
                    if (widget.wide) Text(_when(sent.at), style: Hawk.mono.copyWith(fontSize: 11.5, color: Hawk.fg3)),
                  ],
                ),
              ),
            ),
          ),
        );
      },
    ),
  );

  List<Widget> _details(SentScript sent) {
    final results = sent.results;
    final text = _search.text;
    final groups = grouped(search(results, text));
    final running = countOf(results, Bucket.running);
    final waiting = countOf(results, Bucket.waiting);
    final failed = countOf(results, Bucket.failed);
    final names = {for (final machine in widget.machines) machine.id: machine.name};
    final rest = [for (final id in sent.rest) names[id] ?? 'a machine that\'s gone'];
    return [
      Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 2,
        children: [
          Text(sent.name, style: Theme.of(context).textTheme.titleLarge),
          Text(
            [
              '${languageLabel(sent.language)}${asWhom(sent.account, sent.language)}',
              _when(sent.at),
              if (!sent.mine) 'sent by someone it\'s shared with',
              if (sent.schedule != null) 'on a schedule',
            ].join(' · '),
            style: Hawk.mono.copyWith(fontSize: 11.5, color: Hawk.fg3),
          ),
        ],
      ),
      Wrap(
        spacing: 8,
        runSpacing: 8,
        children: [
          if (running + waiting > 0)
            ConfirmButton(
              running > 0 ? 'Stop' : 'Take it back',
              confirm: '${running > 0 ? 'Stop on' : 'Take it back from'} ${_plural(running + waiting, 'machine')}?',
              small: true,
              onConfirm: () => _runner.stop(sent),
            ),
          if (failed > 0 && sent.script != null)
            HawkButton(
              'Send again to the ${failed == 1 ? 'one' : failed} that failed',
              small: true,
              onPressed: () => _again(sent),
            ),
          HawkButton('Save as a file', small: true, onPressed: results.isEmpty ? null : () => _save(sent)),
          if (_runner.isCopied(sent))
            ConfirmButton(
              'Remove the copy',
              confirm: 'Remove the relay\'s copy?',
              small: true,
              onConfirm: () => _removeCopies(sent),
            ),
        ],
      ),
      if (_error case final error?) ErrorNote(error),
      Semantics(
        liveRegion: true,
        child: Wrap(
          spacing: 20,
          runSpacing: 8,
          children: [
            for (final bucket in Bucket.values)
              if (countOf(results, bucket) case final count when count > 0 || bucket != Bucket.waiting)
                Row(
                  mainAxisSize: MainAxisSize.min,
                  spacing: 7,
                  children: [
                    Dot(count == 0 ? Hawk.idle : _toneOf(bucket)),
                    Text('$count ${bucket.name}', style: TextStyle(color: count == 0 ? Hawk.fg3 : Hawk.fg)),
                  ],
                ),
          ],
        ),
      ),
      if (results.length > 1)
        Entry(
          controller: _search,
          label: 'Search the output',
          hint: 'Search the output',
          onChanged: (_) => setState(() {}),
        ),
      if (rest.isNotEmpty)
        _Notice(
          'Not sent yet to ${rest.join(', ')}.',
          button: ConfirmButton(
            'Run on the other ${rest.length == 1 ? 'one' : rest.length}',
            confirm: 'Run on ${_plural(rest.length, 'machine')}?',
            small: true,
            onConfirm: () => _runner.runRest(sent, widget.machines),
          ),
        ),
      if (results.any((result) => !result.loaded))
        _Notice(
          'Some of the output hasn\'t been read yet.',
          button: HawkButton('Read it', small: true, onPressed: () => _runner.read(sent)),
        ),
      for (final entry in groups)
        _GroupEntry(entry, key: ValueKey((sent.id, entry.results.first.machineId)), search: text),
      if (groups.isEmpty && results.isNotEmpty)
        const Text('Nothing in any output matches.', style: TextStyle(color: Hawk.fg2)),
    ];
  }
}

class _Notice extends StatelessWidget {
  const _Notice(this.text, {required this.button});

  final String text;
  final Widget button;

  @override
  Widget build(BuildContext context) => Container(
    padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
    decoration: BoxDecoration(
      color: Hawk.rail,
      border: Border.all(color: Hawk.lineStrong),
    ),
    child: Wrap(
      spacing: 12,
      runSpacing: 8,
      alignment: WrapAlignment.spaceBetween,
      crossAxisAlignment: WrapCrossAlignment.center,
      children: [Text(text), button],
    ),
  );
}

class _SavedList extends StatefulWidget {
  const _SavedList(this.all, {required this.unreadable, required this.onUse, required this.onRemove});

  final List<Kept> all;
  final List<String> unreadable;
  final ValueChanged<Kept> onUse;
  final ValueChanged<String> onRemove;

  @override
  State<_SavedList> createState() => _SavedListState();
}

class _SavedListState extends State<_SavedList> {
  final _search = TextEditingController();

  @override
  void dispose() {
    _search.dispose();
    super.dispose();
  }

  Widget _remove(String id) => ConfirmButton(
    'Remove',
    key: ValueKey(id),
    confirm: 'Remove for good?',
    small: true,
    onConfirm: () => widget.onRemove(id),
  );

  Widget _row(Widget about, List<Widget> buttons, {bool first = false}) => Container(
    padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
    decoration: BoxDecoration(border: first ? null : const Border(top: Hawk.hairline)),
    child: Row(
      spacing: 8,
      children: [
        Expanded(child: about),
        ...buttons,
      ],
    ),
  );

  @override
  Widget build(BuildContext context) {
    final sought = _search.text.trim().toLowerCase();
    final shown = [
      for (final kept in widget.all)
        if ('${kept.terms.name}\n${kept.terms.script}'.toLowerCase().contains(sought)) kept,
    ];
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: 14,
      children: [
        if (widget.all.length > 6)
          Entry(
            controller: _search,
            label: 'Find saved scripts',
            hint: 'Find saved scripts',
            onChanged: (_) => setState(() {}),
          ),
        Container(
          decoration: BoxDecoration(
            color: Hawk.rail,
            border: Border.all(color: Hawk.line),
          ),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              for (final kept in shown)
                _row(_about(kept.terms, kept.at), first: kept == shown.first, [
                  HawkButton('Use', small: true, onPressed: () => widget.onUse(kept)),
                  _remove(kept.id),
                ]),
              for (final id in widget.unreadable)
                _row(
                  const Text(
                    'One that can\'t be opened: it\'s damaged, or was saved with another key.',
                    style: TextStyle(color: Hawk.fg2),
                  ),
                  first: shown.isEmpty && id == widget.unreadable.first,
                  [_remove(id)],
                ),
              if (shown.isEmpty && widget.all.isNotEmpty)
                const Padding(
                  padding: EdgeInsets.all(12),
                  child: Text('No saved script matches.', style: TextStyle(color: Hawk.fg3)),
                ),
            ],
          ),
        ),
      ],
    );
  }

  Widget _about(Terms terms, DateTime at) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    spacing: 2,
    children: [
      Text(
        terms.name,
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
        style: const TextStyle(fontWeight: FontWeight.w600),
      ),
      Text(
        '${languageLabel(terms.language)}${asWhom(terms.account, terms.language)} · saved ${_when(at).substring(0, 10)}',
        style: const TextStyle(fontSize: 12, color: Hawk.fg3),
      ),
      Text(
        terms.script.trim().split('\n').first,
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
        style: Hawk.mono.copyWith(fontSize: 12, color: Hawk.fg2),
      ),
    ],
  );
}

class _Composer extends StatelessWidget {
  const _Composer({
    super.key,
    required this.form,
    required this.machines,
    required this.takes,
    required this.saved,
    required this.saving,
    required this.saveError,
    required this.onSave,
    required this.onReview,
    required this.onChanged,
  });

  final ScriptForm form;
  final List<Machine> machines;

  /// The kinds one can be left while it's off.
  final List<String> Function(Machine machine) takes;
  final SavedScripts saved;
  final bool saving;
  final String? saveError;
  final void Function(Terms terms, Kept? replaces) onSave;
  final ValueChanged<ScriptOrder> onReview;
  final VoidCallback onChanged;

  void _change(VoidCallback change) {
    change();
    onChanged();
  }

  @override
  Widget build(BuildContext context) {
    final offered = [
      for (final language in languages)
        // One that's in the form already stays offered: it isn't another kind of
        // script because the machines that run it have gone offline.
        if (language.id == form.language ||
            machines.any((machine) => (machine.online ? machine.scripts : takes(machine)).contains(language.id)))
          language,
    ];
    final kind =
        offered.where((language) => language.id == form.language).firstOrNull ?? offered.firstOrNull ?? languages.first;
    final account = form.account;
    final scheduled = form.scheduled;
    String? why(Machine machine) => unable(
      machine,
      language: kind.id,
      account: account,
      password: form.password,
      scheduled: scheduled,
      takes: takes(machine),
    );
    final editing = form.editing;
    // One that's offline keeps the schedule as it was.
    final remove = [
      for (final machine in machines)
        if (machine.online && form.had.contains(machine.id) && !form.picked.contains(machine.id)) machine,
    ];
    final never = scheduled && form.when.isNever;

    final filter = FilterBar(
      machines: machines,
      filter: form.filter,
      onChanged: (filter) => _change(() => form.filter = filter),
    );
    final shown = form.filter.of(machines);
    final able = [
      for (final machine in shown)
        if (why(machine) == null) machine.id,
    ];
    // Only what can still be sent to: one may have gone offline since.
    final targets = [
      for (final machine in machines)
        if (form.picked.contains(machine.id) && why(machine) == null) machine,
    ];
    final off = targets.where((machine) => !machine.online).length;
    final all = able.isNotEmpty && able.every(form.picked.contains);
    final terms = form.terms(language: kind.id);
    final script = terms.script;
    final size = utf8.encode(script).length;
    final usable = script.trim().isNotEmpty && size <= maxScriptBytes;
    final ready = targets.isNotEmpty && usable && !never;
    final source = saved[form.savedId];
    final unchanged = source?.terms == terms;

    void submit() {
      onReview(
        ScriptOrder(
          name: terms.name,
          language: kind.id,
          minutes: form.minutes,
          account: account,
          password: form.password,
          script: script,
          wait: form.wait,
          machines: targets,
          plan: scheduled
              ? SchedulePlan(
                  when: form.when,
                  catchUp: form.catchUp,
                  id: editing?.id,
                  paused: editing?.paused ?? false,
                  remove: remove,
                )
              : null,
        ),
      );
    }

    final verb = editing != null
        ? 'Save on'
        : scheduled
        ? 'Schedule on'
        : off > 0 && off == targets.length
        ? 'Leave it for'
        : 'Run on';
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: 16,
      children: [
        if (editing != null)
          _Notice(
            'Changing the schedule ${editing.name}${editing.paused ? ', which stays paused' : ''}.',
            button: HawkButton('Leave it as it is', small: true, onPressed: () => _change(form.clear)),
          ),
        if (form.before != null)
          _Notice(
            'This took the place of what you were writing.',
            button: HawkButton('Put it back', small: true, onPressed: () => _change(form.putBack)),
          ),
        if (offered.length > 1)
          _named(
            'Kind of script',
            Select(
              label: 'Kind of script',
              options: [for (final language in offered) (language.id, language.label)],
              value: kind.id,
              onChanged: (language) => _change(() => form.language = language),
            ),
          ),
        _named(
          'Script',
          Semantics(
            label: 'Script',
            child: TextField(
              controller: form.script,
              minLines: 8,
              maxLines: 16,
              autocorrect: false,
              enableSuggestions: false,
              keyboardType: TextInputType.multiline,
              cursorWidth: 1,
              style: Hawk.mono.copyWith(height: 1.5),
              decoration: InputDecoration(
                hintText: switch (kind.id) {
                  'shell' => 'df -h /',
                  'cmd' => 'ipconfig /all',
                  _ => 'Get-PSDrive C',
                },
                contentPadding: const EdgeInsets.all(10),
              ),
              onChanged: (_) => onChanged(),
            ),
          ),
          hint: '${kind.hint}. It gets no input: nothing can be typed while it runs.',
        ),
        _named(
          'Name',
          Entry(
            controller: form.name,
            label: 'Name',
            hint: script.trim().isEmpty ? 'Optional' : nameOf(script),
            onChanged: (_) => onChanged(),
          ),
        ),
        _named(
          'Stop it after',
          Select(
            label: 'Stop it after',
            options: _limits,
            value: form.minutes,
            onChanged: (minutes) => _change(() => form.minutes = minutes),
          ),
        ),
        _named(
          'Run it as',
          AccountPicker(
            // Another form's, if what was typed there wasn't used.
            key: ObjectKey(form),
            label: 'Run it as',
            offered: [
              (id: 'user', name: null),
              for (final name in accountsIn(machines.expand((machine) => machine.permissions)))
                (id: 'account:$name', name: name),
              (id: 'system', name: '${systemName(kind.id)}, where a machine allows it'),
            ],
            value: account,
            any: machines.any((machine) => machine.may('scripts.run@any')),
            onChanged: (account) => _change(() => form.account = account),
            onSignIn: machines.any((machine) => withPassword(machine.permissions, 'scripts.run'))
                ? form.usePassword
                : null,
            signInButton: 'Use it',
          ),
        ),
        if (form.password != null)
          const Text(
            'Each machine checks the password when the script is sent. It isn\'t kept, so it\'s only for machines that '
            'are on, and not for schedules.',
            style: TextStyle(color: Hawk.fg2, height: 1.5),
          ),
        if (editing == null)
          _named(
            'When',
            Align(
              alignment: Alignment.centerLeft,
              child: Segmented(
                options: const [(false, 'Now'), (true, 'On a schedule')],
                value: scheduled,
                onChanged: (scheduled) => _change(() => form.scheduled = scheduled),
              ),
            ),
          ),
        if (scheduled) ...[
          _WhenPicker(form.when, onChanged: (when) => _change(() => form.when = when)),
          Check(
            'If a machine is off then, run it once it\'s back',
            value: form.catchUp,
            onChanged: (catchUp) => _change(() => form.catchUp = catchUp),
          ),
          const Text(
            'By each machine\'s own clock. The machines keep the schedule and run it without the relay.',
            style: TextStyle(fontSize: 11.5, color: Hawk.fg3, height: 1.4),
          ),
        ],
        Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          spacing: 8,
          children: [
            Row(
              children: [
                const Expanded(child: Label('Machines')),
                HawkButton(
                  all ? 'None of these' : 'All ${able.length} of these',
                  small: true,
                  onPressed: able.isEmpty
                      ? null
                      : () => _change(() => all ? form.picked.removeAll(able) : form.picked.addAll(able)),
                ),
              ],
            ),
            if (filter.isUseful) filter,
            Container(
              padding: const EdgeInsets.symmetric(vertical: 4),
              decoration: BoxDecoration(border: Border.all(color: Hawk.lineStrong)),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  for (final machine in shown)
                    _MachineRow(
                      machine,
                      why: why(machine),
                      picked: form.picked.contains(machine.id),
                      onPick: (on) => _change(() => on ? form.picked.add(machine.id) : form.picked.remove(machine.id)),
                    ),
                  if (shown.isEmpty)
                    const Padding(
                      padding: EdgeInsets.all(10),
                      child: Text('No machine matches.', style: TextStyle(color: Hawk.fg3)),
                    ),
                ],
              ),
            ),
          ],
        ),
        if (off > 0)
          _named(
            'For those that are off, it waits up to',
            Select(
              label: 'For those that are off, it waits up to',
              options: _waits,
              value: form.wait,
              onChanged: (wait) => _change(() => form.wait = wait),
            ),
            hint: 'On your relay, which can\'t read it. It runs once the machine is back.',
          ),
        if (size > maxScriptBytes) ErrorNote('The script is ${(size / 1024).ceil()} KB, and can be 64 KB at most.'),
        HawkButton(
          switch (targets) {
            [] => 'Choose machines to run it on',
            _ when never => 'Choose days to run it on',
            [final only] => '$verb ${only.name}',
            _ => '$verb ${targets.length} machines…',
          },
          look: Look.primary,
          onPressed: ready ? submit : null,
        ),
        if (saved.supported)
          Wrap(
            spacing: 8,
            runSpacing: 8,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              HawkButton(
                saving
                    ? 'Saving…'
                    : unchanged
                    ? 'Saved'
                    : source == null
                    ? 'Save for later'
                    : 'Save the changes',
                small: true,
                onPressed: usable && !saving && !unchanged ? () => onSave(terms, source) : null,
              ),
              if (source != null && !unchanged)
                HawkButton(
                  'Save as a new one',
                  small: true,
                  onPressed: usable && !saving ? () => onSave(terms, null) : null,
                ),
              if (source != null)
                Text(
                  source.terms.name,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: const TextStyle(fontSize: 12, color: Hawk.fg3),
                ),
            ],
          ),
        if (saveError case final error?) ErrorNote(error),
      ],
    );
  }
}

Widget _named(String name, Widget control, {String? hint}) => Column(
  crossAxisAlignment: CrossAxisAlignment.stretch,
  spacing: 6,
  children: [
    ExcludeSemantics(child: Label(name)),
    control,
    if (hint != null) Text(hint, style: const TextStyle(fontSize: 11.5, color: Hawk.fg3, height: 1.4)),
  ],
);

class _WhenPicker extends StatelessWidget {
  const _WhenPicker(this.when, {required this.onChanged});

  final When when;
  final ValueChanged<When> onChanged;

  Future<void> _pickTime(BuildContext context) async {
    final time = await showTimePicker(
      context: context,
      initialTime: TimeOfDay(hour: when.hour, minute: when.minute),
    );
    if (time != null) onChanged(when.copyWith(hour: time.hour, minute: time.minute));
  }

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    spacing: 16,
    children: [
      _named(
        'How often',
        Select(
          label: 'How often',
          options: const [('days', 'On days of the week'), ('month', 'Once a month'), ('hours', 'Every few hours')],
          value: when.every,
          onChanged: (every) => onChanged(when.copyWith(every: every)),
        ),
      ),
      if (when.every == 'days')
        Wrap(
          spacing: 6,
          runSpacing: 6,
          children: [
            for (final (day, name) in week)
              TagChip(
                name,
                chosen: when.days.contains(day),
                onPressed: () => onChanged(
                  when.copyWith(
                    days: when.days.contains(day)
                        ? [...when.days.where((other) => other != day)]
                        : ([...when.days, day]..sort()),
                  ),
                ),
              ),
          ],
        ),
      if (when.every == 'month')
        _named(
          'Day of the month',
          Select(
            label: 'Day of the month',
            options: [for (var day = 1; day <= 31; day++) (day, day > 28 ? '$day, or the last' : '$day')],
            value: when.day,
            onChanged: (day) => onChanged(when.copyWith(day: day)),
          ),
        ),
      if (when.every == 'hours') ...[
        _named(
          'Hours apart',
          Select(
            label: 'Hours apart',
            options: [for (final hours in hoursApart) (hours, hours == 1 ? 'Every hour' : 'Every $hours hours')],
            value: when.hours,
            onChanged: (hours) => onChanged(when.copyWith(hours: hours)),
          ),
        ),
        _named(
          'Minutes past the hour',
          Select(
            label: 'Minutes past the hour',
            options: [for (var minute = 0; minute < 60; minute++) (minute, '$minute')],
            value: when.minute,
            onChanged: (minute) => onChanged(when.copyWith(minute: minute)),
          ),
        ),
      ] else
        Row(
          spacing: 10,
          children: [
            const Label('At'),
            HawkButton(when.time, onPressed: () => _pickTime(context)),
          ],
        ),
    ],
  );
}

/// A schedule, and how it is on each machine that has it.
class _ScheduleEntry extends StatelessWidget {
  const _ScheduleEntry(
    this.group, {
    super.key,
    required this.online,
    required this.wide,
    required this.onRun,
    required this.onEdit,
    required this.onPause,
    required this.onRemove,
  });

  final ScheduleGroup group;

  /// Of the machines that have it, those that can be told something.
  final List<Machine> online;
  final bool wide;
  final VoidCallback? onRun;
  final VoidCallback onEdit, onRemove;
  final ValueChanged<bool> onPause;

  @override
  Widget build(BuildContext context) {
    final schedule = group.schedule;
    final paused = group.machines.any((one) => one.schedule?.paused ?? false);
    final reachable = online.isNotEmpty;
    return Container(
      decoration: BoxDecoration(
        color: Hawk.rail,
        border: Border.all(color: Hawk.line),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Padding(
            padding: const EdgeInsets.all(12),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              spacing: 4,
              children: [
                Text(schedule.name, style: const TextStyle(fontWeight: FontWeight.w600)),
                Text(
                  [
                    schedule.when.described,
                    '${languageLabel(schedule.language)}${asWhom(schedule.account, schedule.language)}',
                    if (schedule.catchUp) 'made up for if missed',
                  ].join(' · '),
                  style: Hawk.mono.copyWith(fontSize: 11.5, color: Hawk.fg3),
                ),
                const SizedBox(height: 4),
                Wrap(
                  spacing: 8,
                  runSpacing: 8,
                  children: [
                    if (onRun != null) HawkButton('See its last run', small: true, onPressed: onRun),
                    HawkButton('Change', small: true, onPressed: reachable ? onEdit : null),
                    HawkButton(
                      paused ? 'Resume' : 'Pause',
                      small: true,
                      onPressed: reachable ? () => onPause(!paused) : null,
                    ),
                    ConfirmButton(
                      'Remove',
                      confirm: 'Remove from ${_plural(online.length, 'machine')}?',
                      small: true,
                      onConfirm: reachable ? onRemove : null,
                    ),
                  ],
                ),
              ],
            ),
          ),
          Container(
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
            decoration: const BoxDecoration(
              color: Hawk.base,
              border: Border(top: Hawk.hairline),
            ),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [for (final one in group.machines) _planned(one)],
            ),
          ),
        ],
      ),
    );
  }

  Widget _planned(Planned one) {
    final schedule = one.schedule;
    final latest = schedule?.latest;
    final tone = one.message != null
        ? Hawk.err
        : latest == null
        ? Hawk.idle
        : _toneOf(latest.bucket);
    final went = latest != null
        ? [latest.outcome, if (latest.started case final at?) _when(at)].join(', ')
        : schedule == null
        ? null
        : 'Hasn\'t run yet';
    final next =
        one.message ??
        (one.busy
            ? 'Telling it…'
            : online.every((machine) => machine.id != one.machineId)
            ? 'offline'
            : schedule?.paused ?? false
            ? 'paused'
            : schedule?.next == null
            ? null
            : 'next ${_when(schedule!.next!)}');
    final differs = one.message == null && schedule != null && schedule.terms != group.schedule.terms
        ? 'Differs: ${schedule.when.described}. Change it to have the same on all.'
        : null;
    final about = [
      if (went != null) Text(went, style: const TextStyle(color: Hawk.fg2)),
      if (next != null) Text(next, style: const TextStyle(color: Hawk.fg3)),
    ];
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 4),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 10,
        children: [
          Padding(padding: const EdgeInsets.only(top: 7), child: Dot(tone)),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                if (wide)
                  Row(
                    spacing: 10,
                    children: [
                      Expanded(
                        child: Text(one.machine, style: const TextStyle(fontWeight: FontWeight.w600)),
                      ),
                      ...about,
                    ],
                  )
                else ...[
                  Text(one.machine, style: const TextStyle(fontWeight: FontWeight.w600)),
                  ...about,
                ],
                if (differs != null) Text(differs, style: const TextStyle(color: Hawk.fg3)),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

class _MachineRow extends StatelessWidget {
  const _MachineRow(this.machine, {required this.why, required this.picked, required this.onPick});

  final Machine machine;

  /// Why it can't be chosen, if so.
  final String? why;
  final bool picked;
  final ValueChanged<bool> onPick;

  @override
  Widget build(BuildContext context) {
    final on = picked && why == null;
    return Semantics(
      checked: on,
      enabled: why == null,
      child: InkWell(
        onTap: why == null ? () => onPick(!picked) : null,
        child: Container(
          constraints: BoxConstraints(minHeight: Hawk.isTouch(context) ? 44 : 28),
          padding: const EdgeInsets.symmetric(horizontal: 10),
          child: Row(
            spacing: 8,
            children: [
              Container(
                width: 14,
                height: 14,
                decoration: BoxDecoration(
                  color: on ? Hawk.fg : null,
                  border: Border.all(color: on ? Hawk.fg : (why == null ? Hawk.lineStrong : Hawk.line)),
                ),
                child: on ? const Icon(Icons.check, size: 12, color: Hawk.base) : null,
              ),
              Dot(machine.online ? Hawk.ok : Hawk.idle),
              Flexible(
                child: Text(
                  machine.name,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(color: why == null ? Hawk.fg : Hawk.fg3),
                ),
              ),
              if (why ?? (machine.online ? null : 'off, can wait') case final note?)
                Expanded(
                  child: Text(
                    note,
                    textAlign: TextAlign.right,
                    style: const TextStyle(fontSize: 11.5, color: Hawk.fg3),
                  ),
                ),
            ],
          ),
        ),
      ),
    );
  }
}

/// The machines by name, never only how many: most harm comes from an honest
/// script sent to the wrong ones.
class _Review extends StatefulWidget {
  const _Review(this.order);

  final ScriptOrder order;

  @override
  State<_Review> createState() => _ReviewState();
}

class _ReviewState extends State<_Review> {
  late final _here = [
    for (final machine in widget.order.machines)
      if (machine.online) machine,
  ];
  late String? _first = _here.firstOrNull?.id;

  @override
  Widget build(BuildContext context) {
    final ScriptOrder(:machines, :name, :language, :account, :plan, :wait) = widget.order;
    final off = machines.length - _here.length;
    final on = _plural(machines.length, 'machine');
    final how = plan == null ? '' : '. ${plan.when.described}, by its own clock';
    void answer({Machine? first}) => Navigator.pop(context, (first: first));
    return HawkDialog(
      title: plan == null
          ? '${_here.isEmpty ? 'Leave it for' : 'Run on'} $on?'
          : plan.id == null
          ? 'Schedule on $on?'
          : 'Change it on $on?',
      body: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: 12,
        children: [
          Text(
            '"$name" will run${asWhom(account, language)} on each of these$how:',
            style: const TextStyle(height: 1.5),
          ),
          Container(
            constraints: const BoxConstraints(maxHeight: 220),
            decoration: BoxDecoration(border: Border.all(color: Hawk.lineStrong)),
            child: ListView(
              shrinkWrap: true,
              padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
              children: [
                for (final machine in machines)
                  Padding(
                    padding: const EdgeInsets.symmetric(vertical: 3),
                    child: Row(
                      spacing: 8,
                      children: [
                        Dot(machine.online ? Hawk.ok : Hawk.idle),
                        Flexible(child: Text(machine.name)),
                        if (!machine.online) const Text('off', style: TextStyle(color: Hawk.fg3)),
                        if (!machine.mine)
                          Flexible(
                            child: Text(
                              machine.owner,
                              overflow: TextOverflow.ellipsis,
                              style: const TextStyle(color: Hawk.fg3),
                            ),
                          ),
                      ],
                    ),
                  ),
              ],
            ),
          ),
          if (off > 0)
            Text(
              '${_here.isEmpty ? 'They\'re off' : '${_plural(off, 'of them is', 'of them are')} off'}: it waits up to '
              '${_waitLabel(wait)} for each, and runs once it\'s back.',
              style: const TextStyle(height: 1.5),
            ),
          if (plan != null && plan.remove.isNotEmpty)
            Text('It will be removed from ${plan.remove.map((machine) => machine.name).join(', ')}.'),
          if (plan == null && _here.isNotEmpty) ...[
            const Label('Try it on one first'),
            Select(
              label: 'Try it on one first',
              options: [for (final machine in _here) (machine.id, machine.name)],
              value: _first!,
              onChanged: (first) => setState(() => _first = first),
            ),
            HawkButton(
              'Try it there',
              look: Look.primary,
              onPressed: () => answer(first: machines.firstWhere((machine) => machine.id == _first)),
            ),
          ],
        ],
      ),
      actions: [
        HawkButton('Cancel', look: Look.ghost, onPressed: () => Navigator.pop(context)),
        if (plan == null && _here.isEmpty)
          HawkButton('Leave it for them', look: Look.primary, onPressed: answer)
        else if (plan == null)
          HawkButton('Run on all ${machines.length} now', onPressed: answer)
        else
          HawkButton(plan.id == null ? 'Schedule it' : 'Save it', look: Look.primary, onPressed: answer),
      ],
    );
  }
}

/// Machines that said the same: what one said, and all of each once opened.
class _GroupEntry extends StatefulWidget {
  const _GroupEntry(this.entry, {super.key, required this.search});

  final ResultGroup entry;
  final String search;

  @override
  State<_GroupEntry> createState() => _GroupEntryState();
}

class _GroupEntryState extends State<_GroupEntry> {
  bool _open = false;

  @override
  Widget build(BuildContext context) {
    final (:bucket, :title, :results) = widget.entry;
    final first = results.first;
    final single = results.length == 1;
    final tone = _toneOf(bucket);
    return Container(
      decoration: BoxDecoration(
        color: Hawk.rail,
        border: Border.all(color: bucket == Bucket.failed ? Hawk.tint(tone, 0.45) : Hawk.line),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Semantics(
            button: true,
            expanded: _open,
            child: InkWell(
              onTap: () => setState(() => _open = !_open),
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 9),
                child: Row(
                  spacing: 10,
                  children: [
                    Dot(tone),
                    Expanded(
                      child: Text.rich(
                        TextSpan(
                          text: title,
                          style: const TextStyle(fontWeight: FontWeight.w600),
                          children: [
                            TextSpan(
                              text: '   ${results.map((result) => result.machine).join(', ')}',
                              style: const TextStyle(fontWeight: FontWeight.w400, color: Hawk.fg2),
                            ),
                          ],
                        ),
                      ),
                    ),
                    if (single ? first.took : _plural(results.length, 'machine') case final about?)
                      Text(about, style: Hawk.mono.copyWith(fontSize: 11.5, color: Hawk.fg3)),
                    Icon(_open ? Icons.remove : Icons.add, size: 14, color: Hawk.fg3),
                  ],
                ),
              ),
            ),
          ),
          if (first.message case final message?) _note(message),
          if (_open)
            for (final result in results) ...[
              if (!single)
                Container(
                  padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
                  decoration: const BoxDecoration(border: Border(top: Hawk.hairline)),
                  child: Text.rich(
                    TextSpan(
                      text: result.machine,
                      style: const TextStyle(fontWeight: FontWeight.w600),
                      children: [
                        TextSpan(
                          text: '   ${[result.outcome, ?result.took].join(', ')}',
                          style: const TextStyle(fontWeight: FontWeight.w400, color: Hawk.fg3),
                        ),
                      ],
                    ),
                  ),
                ),
              _whole(result),
            ]
          // A few going at once each show their own, once opened.
          else if ((bucket != Bucket.running && bucket != Bucket.waiting) || single)
            _preview(first),
        ],
      ),
    );
  }

  Widget _note(String text) => Padding(
    padding: const EdgeInsets.fromLTRB(12, 0, 12, 10),
    child: Text(text, style: const TextStyle(color: Hawk.fg2)),
  );

  Widget _preview(ScriptResult result) {
    final found = matching(result.output, widget.search);
    if (found.isNotEmpty) {
      final more = found.length - _matchingLines;
      return _Output([...found.take(_matchingLines), if (more > 0) '$more more'].join('\n'));
    }
    final (lines, before) = lastLines(result.output, _previewLines);
    if (lines.isNotEmpty) return _Output([if (before > 0 || result.cut) '…', ...lines].join('\n'));
    const never = {Phase.refused, Phase.failed, Phase.left};
    final silent = result.loaded && !never.contains(result.phase) && result.bucket != Bucket.running;
    return silent ? _note('It printed nothing.') : const SizedBox.shrink();
  }

  Widget _whole(ScriptResult result) {
    final output = plain(result.output).trimRight();
    if (output.isEmpty) return _note(result.loaded ? 'Nothing printed.' : 'Not read yet.');
    return _Output(result.cut ? 'The start wasn\'t kept.\n$output' : output, whole: true);
  }
}

class _Output extends StatefulWidget {
  const _Output(this.text, {this.whole = false});

  final String text;

  /// All of it, in a box of its own that follows what's still coming.
  final bool whole;

  @override
  State<_Output> createState() => _OutputState();
}

class _OutputState extends State<_Output> {
  final _scroll = ScrollController();

  @override
  void initState() {
    super.initState();
    _follow();
  }

  @override
  void didUpdateWidget(_Output old) {
    super.didUpdateWidget(old);
    // Unless they've scrolled up to read.
    if (old.text != widget.text && _scroll.hasClients && _scroll.position.extentAfter < 24) _follow();
  }

  @override
  void dispose() {
    _scroll.dispose();
    super.dispose();
  }

  void _follow() => WidgetsBinding.instance.addPostFrameCallback((_) {
    if (mounted && _scroll.hasClients) _scroll.jumpTo(_scroll.position.maxScrollExtent);
  });

  @override
  Widget build(BuildContext context) {
    const padding = EdgeInsets.symmetric(horizontal: 12, vertical: 10);
    final text = SelectableText(widget.text, style: Hawk.mono.copyWith(fontSize: 12, height: 1.5));
    return Container(
      constraints: widget.whole ? const BoxConstraints(maxHeight: 420) : null,
      decoration: const BoxDecoration(
        color: Hawk.base,
        border: Border(top: Hawk.hairline),
      ),
      child: widget.whole
          ? SingleChildScrollView(controller: _scroll, padding: padding, child: text)
          : Padding(padding: padding, child: text),
    );
  }
}
