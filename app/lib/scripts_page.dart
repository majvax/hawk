import 'dart:async';
import 'dart:convert';

import 'package:material_ui/material_ui.dart';

import 'controls.dart';
import 'local_files.dart';
import 'machine_filter.dart';
import 'main.dart';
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

/// Shown of an entry before it's opened: its last lines, or those that match.
const _previewLines = 3, _matchingLines = 8;

String _plural(int count, String one) => '$count $one${count == 1 ? '' : 's'}';

Color _toneOf(Bucket bucket) => switch (bucket) {
  Bucket.failed => Hawk.err,
  Bucket.running => Hawk.accent,
  Bucket.done => Hawk.ok,
};

/// A script being written.
class ScriptForm {
  final script = TextEditingController(), name = TextEditingController();
  int minutes = 10;
  bool system = false;

  /// The kind chosen, if any was.
  String? language;
  final picked = <String>{};
  MachineFilter filter = const MachineFilter();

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
    required this.form,
    required this.machines,
    required this.wide,
  });

  final Client client;
  final ScriptRunner runner;
  final ScriptForm form;

  /// Those this account may open a shell on.
  final List<Machine> machines;
  final bool wide;

  @override
  State<ScriptsPage> createState() => _ScriptsPageState();
}

class _ScriptsPageState extends State<ScriptsPage> {
  final _resultsKey = GlobalKey();
  final _search = TextEditingController();
  String? _open;
  String? _error;

  ScriptRunner get _runner => widget.runner;
  ScriptForm get _form => widget.form;

  @override
  void dispose() {
    _search.dispose();
    super.dispose();
  }

  void _show(String id) => setState(() {
    if (_open != id) _search.clear();
    _open = id;
  });

  /// One machine is what was pressed; more are named first.
  Future<void> _review(ScriptOrder order) async {
    Machine? first;
    if (order.machines.length > 1) {
      final answer = await showDialog<({Machine? first})>(context: context, builder: (_) => _Review(order));
      if (answer == null || !mounted) return;
      first = answer.first;
    }
    _show(_runner.run(order, first: first));
    // On a phone they're under everything that was just filled in.
    if (widget.wide) return;
    await WidgetsBinding.instance.endOfFrame;
    if (_resultsKey.currentContext case final context? when context.mounted) {
      await Scrollable.ensureVisible(context, duration: const Duration(milliseconds: 200));
    }
  }

  void _again(SentScript sent) {
    final failed = {
      for (final result in sent.results)
        if (result.bucket == Bucket.failed) result.machineId,
    };
    final machines = [
      for (final machine in widget.machines)
        if (failed.contains(machine.id) && unable(machine, language: sent.language, system: sent.system) == null)
          machine,
    ];
    if (machines.isEmpty) return;
    unawaited(
      _review(
        ScriptOrder(
          name: sent.name,
          language: sent.language,
          minutes: sent.minutes,
          system: sent.system,
          script: sent.script!,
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
    listenable: _runner,
    builder: (context, _) {
      final composer = _Composer(
        form: _form,
        machines: widget.machines,
        onReview: _review,
        onChanged: () => setState(() {}),
      );
      final results = Column(
        key: _resultsKey,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: 14,
        children: _results(),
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

  List<Widget> _results() {
    final all = _runner.sent;
    final sent = all.where((sent) => sent.id == _open).firstOrNull ?? all.firstOrNull;
    return [
      Row(
        children: [
          const Expanded(child: Label('Sent')),
          HawkButton(
            _runner.looking ? 'Asking the machines…' : 'Find earlier ones',
            small: true,
            onPressed: _runner.looking ? null : () => _runner.lookBack(widget.machines),
          ),
        ],
      ),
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

  static String _when(DateTime at) => at.toLocal().toString().substring(0, 16);

  List<Widget> _details(SentScript sent) {
    final results = sent.results;
    final text = _search.text;
    final groups = grouped(search(results, text));
    final running = countOf(results, Bucket.running);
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
              '${languageLabel(sent.language)}${sent.system ? ' as SYSTEM' : ''}',
              _when(sent.at),
              if (!sent.mine) 'sent by someone it\'s shared with',
            ].join(' · '),
            style: Hawk.mono.copyWith(fontSize: 11.5, color: Hawk.fg3),
          ),
        ],
      ),
      Wrap(
        spacing: 8,
        runSpacing: 8,
        children: [
          if (running > 0)
            ConfirmButton(
              'Stop',
              confirm: 'Stop on ${_plural(running, 'machine')}?',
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
              if (countOf(results, bucket) case final count)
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
          'Some of the output is still on the machines.',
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

class _Composer extends StatelessWidget {
  const _Composer({required this.form, required this.machines, required this.onReview, required this.onChanged});

  final ScriptForm form;
  final List<Machine> machines;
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
        if (machines.any((machine) => machine.scripts.contains(language.id))) language,
    ];
    final kind =
        offered.where((language) => language.id == form.language).firstOrNull ?? offered.firstOrNull ?? languages.first;
    final system = form.system && kind.id != 'shell';
    String? why(Machine machine) => unable(machine, language: kind.id, system: system);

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
    final all = able.isNotEmpty && able.every(form.picked.contains);
    final script = form.script.text.replaceAll(RegExp(r'\r\n?'), '\n');
    final size = utf8.encode(script).length;
    final ready = targets.isNotEmpty && script.trim().isNotEmpty && size <= maxScriptBytes;

    void submit() {
      final name = form.name.text.trim();
      onReview(
        ScriptOrder(
          name: name.isEmpty ? nameOf(script) : name,
          language: kind.id,
          minutes: form.minutes,
          system: system,
          script: script,
          machines: targets,
        ),
      );
    }

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: 16,
      children: [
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
        if (kind.id != 'shell')
          _named(
            'Run it as',
            Select(
              label: 'Run it as',
              options: const [(false, 'Whoever is signed in'), (true, 'SYSTEM, on your own PCs that allow it')],
              value: system,
              onChanged: (system) => _change(() => form.system = system),
            ),
          ),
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
        if (size > maxScriptBytes) ErrorNote('The script is ${(size / 1024).ceil()} KB, and can be 64 KB at most.'),
        HawkButton(
          switch (targets) {
            [] => 'Choose machines to run it on',
            [final only] => 'Run on ${only.name}',
            _ => 'Run on ${targets.length} machines…',
          },
          look: Look.primary,
          onPressed: ready ? submit : null,
        ),
      ],
    );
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
              if (why case final why?)
                Expanded(
                  child: Text(
                    why,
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
  late String _first = widget.order.machines.first.id;

  @override
  Widget build(BuildContext context) {
    final ScriptOrder(:machines, :name, :system) = widget.order;
    void answer({Machine? first}) => Navigator.pop(context, (first: first));
    return HawkDialog(
      title: 'Run on ${machines.length} machines?',
      body: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: 12,
        children: [
          Text('"$name" will run${system ? ' as SYSTEM' : ''} on each of these:', style: const TextStyle(height: 1.5)),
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
                        const Dot(Hawk.ok),
                        Flexible(child: Text(machine.name)),
                        if (machine.role != 'owner')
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
          const Label('Try it on one first'),
          Select(
            label: 'Try it on one first',
            options: [for (final machine in machines) (machine.id, machine.name)],
            value: _first,
            onChanged: (first) => setState(() => _first = first),
          ),
          HawkButton(
            'Try it there',
            look: Look.primary,
            onPressed: () => answer(first: machines.firstWhere((machine) => machine.id == _first)),
          ),
        ],
      ),
      actions: [
        HawkButton('Cancel', look: Look.ghost, onPressed: () => Navigator.pop(context)),
        HawkButton('Run on all ${machines.length} now', onPressed: answer),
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
          else if (bucket != Bucket.running || single)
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
    final silent = result.loaded && result.phase != Phase.refused && result.bucket != Bucket.running;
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
