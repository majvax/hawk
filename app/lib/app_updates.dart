import 'dart:async';
import 'dart:ui' show AppExitResponse, AppExitType;

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'account.dart';
import 'controls.dart';
import 'kept.dart';
import 'main.dart';
import 'src/rust/api.dart' as rust;
import 'src/rust/api.dart' show AppUpdate, UpdateFeed, UpdatesBy;
import 'theme.dart';
import 'widgets.dart';

/// Newer versions of this app. Tests put their own here.
AppUpdates updates = AppUpdates(const Updater());

/// Whether to look for them by itself, and to install what's found.
enum UpdatePolicy { notify, auto, off }

/// What's chosen about them. Empty is as this app was built.
typedef UpdateChoice = ({UpdatePolicy policy, String channel, String url, String key});

/// Looks for them, checks them and puts them in place (rust/src/update.rs).
class Updater {
  const Updater();

  String get version => rust.appVersion();
  UpdatesBy get by => rust.updatesBy();
  Future<AppUpdate?> find(UpdateFeed feed) => rust.findAppUpdate(feed: feed);
  Future<void> fetch(UpdateFeed feed, String version) => rust.fetchAppUpdate(feed: feed, version: version);
  void install({required bool restart}) => rust.installAppUpdate(restart: restart);
  void open(String link) => rust.openLink(link: link);
  void quit() => ServicesBinding.instance.exitApplication(AppExitType.required).ignore();
}

class AppUpdates extends ChangeNotifier {
  AppUpdates(this.updater, {this.every = const Duration(days: 1)});

  final Updater updater;
  final Duration? every;
  Timer? _daily;
  AppLifecycleListener? _closing;

  /// Null if there's none, or it isn't known.
  AppUpdate? found;

  /// It's fetched, and goes in place as the app closes.
  bool ready = false;

  /// Something was looked for, and this is the newest.
  bool newest = false;

  /// Not to be told of again until the app is started anew.
  bool later = false;
  bool busy = false;
  String? problem;

  /// An Android phone has its own ways.
  static bool get here => defaultTargetPlatform != TargetPlatform.android;

  UpdateFeed get _feed {
    final (policy: _, :channel, :url, :key) = kept.updates;
    return UpdateFeed(channel: channel, url: url, publicKey: key);
  }

  /// As the app starts, and again while it stays open.
  void start() {
    if (!here || _closing != null) return;
    if (every case final every?) _daily = Timer.periodic(every, (_) => _look());
    _closing = AppLifecycleListener(onExitRequested: _close);
    unawaited(_look());
  }

  Future<void> _look() async {
    if (kept.updates.policy == UpdatePolicy.off) return;
    await look();
    if (problem case final problem?) {
      debugPrint('No update was looked for: $problem');
      // Nobody asked for it.
      this.problem = null;
      notifyListeners();
    }
    if (kept.updates.policy == UpdatePolicy.auto && found != null && updater.by == UpdatesBy.itself) await _fetch();
  }

  Future<void> _do(Future<void> Function() act) async {
    if (busy) return;
    busy = true;
    problem = null;
    notifyListeners();
    try {
      await act();
    } catch (error) {
      problem = describe(error);
    } finally {
      busy = false;
      notifyListeners();
    }
  }

  Future<void> look() => _do(() async {
    final before = found?.version;
    newest = false;
    found = await updater.find(_feed);
    newest = found == null;
    if (found?.version != before) ready = later = false;
  });

  Future<void> _fetch() => _do(() async {
    if (ready) return;
    await updater.fetch(_feed, found!.version);
    ready = true;
  });

  /// Closes the app, which comes back as the new one.
  Future<void> install() async {
    await _fetch();
    if (!ready || problem != null) return;
    await _do(() async {
      updater.install(restart: true);
      ready = false;
      updater.quit();
    });
  }

  Future<AppExitResponse> _close() async {
    if (ready) {
      try {
        updater.install(restart: false);
      } catch (error) {
        debugPrint('Not updated: ${describe(error)}');
      }
    }
    return AppExitResponse.exit;
  }

  void openNotes() {
    try {
      updater.open(found!.notes!);
    } catch (error) {
      problem = describe(error);
      notifyListeners();
    }
  }

  void notNow() {
    later = true;
    notifyListeners();
  }

  /// Another feed has other versions.
  void choose(UpdateChoice choice) {
    kept.updates = choice;
    found = null;
    ready = newest = later = false;
    problem = null;
    notifyListeners();
  }

  @override
  void dispose() {
    _daily?.cancel();
    _closing?.dispose();
    super.dispose();
  }
}

/// That there's one, where nothing is being watched.
class UpdateNotice extends StatelessWidget {
  const UpdateNotice({super.key});

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: updates,
    builder: (_, _) {
      final AppUpdates(:found, :ready, :busy, :later, :problem, :updater) = updates;
      if (found == null || later) return const SizedBox.shrink();
      final by = updater.by;
      return Notice(
        '${switch (by) {
          UpdatesBy.itself when ready => 'Hawk ${found.version} is ready. It\'s installed when you close the app.',
          UpdatesBy.itself => 'Hawk ${found.version} is out; you have ${updater.version}. Installing it restarts the app.',
          UpdatesBy.packageManager => 'Hawk ${found.version} is out; you have ${updater.version}. Update it with your package manager.',
          UpdatesBy.hand => 'Hawk ${found.version} is out; you have ${updater.version}. This copy was unpacked by hand: get the new '
              'one from the release.',
        }}${problem == null ? '' : ' ($problem)'}',
        actions: [
          if (by == UpdatesBy.itself)
            HawkButton(
              busy
                  ? 'Installing…'
                  : ready
                  ? 'Restart now'
                  : 'Install and restart',
              small: true,
              look: Look.primary,
              onPressed: busy ? null : updates.install,
            ),
          if (found.notes != null) HawkButton('What\'s new', small: true, onPressed: updates.openNotes),
          HawkButton('Later', small: true, look: Look.ghost, onPressed: busy ? null : updates.notNow),
        ],
      );
    },
  );
}

/// How this app is kept up to date.
class UpdateSection extends StatefulWidget {
  const UpdateSection({super.key});

  @override
  State<UpdateSection> createState() => _UpdateSectionState();
}

class _UpdateSectionState extends State<UpdateSection> {
  late final _url = TextEditingController(text: kept.updates.url);
  late final _key = TextEditingController(text: kept.updates.key);

  @override
  void dispose() {
    _url.dispose();
    _key.dispose();
    super.dispose();
  }

  bool get _otherFeed => _url.text.trim() != kept.updates.url || _key.text.trim() != kept.updates.key;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: updates,
    builder: (_, _) {
      final AppUpdates(:found, :ready, :busy, :newest, :problem, :updater) = updates;
      final (:policy, :channel, :url, :key) = kept.updates;
      final by = updater.by;
      return Section(
        'App updates',
        about:
            'This app is version ${updater.version}. New ones are checked against the key Hawk\'s releases are signed '
            'with before anything is installed.',
        children: [
          if (by == UpdatesBy.packageManager)
            const Prose('This copy came from your package manager, which updates it too.')
          else if (by == UpdatesBy.hand)
            const Prose('This copy was unpacked by hand, so it can only tell you of a new one.'),
          const Label('When there\'s a new version'),
          Align(
            alignment: Alignment.centerLeft,
            child: Segmented(
              options: [
                (UpdatePolicy.notify, 'Tell me'),
                if (by == UpdatesBy.itself) (UpdatePolicy.auto, 'Install it'),
                (UpdatePolicy.off, 'Don\'t look'),
              ],
              value: policy,
              onChanged: (policy) => updates.choose((policy: policy, channel: channel, url: url, key: key)),
            ),
          ),
          if (policy == UpdatePolicy.auto && by == UpdatesBy.itself)
            const Prose('It\'s fetched as you work, and installed when you close the app.'),
          const Label('Versions'),
          Align(
            alignment: Alignment.centerLeft,
            child: Segmented(
              options: const [('stable', 'Stable'), ('beta', 'Beta')],
              // As hawk_update has it: only beta has what comes before a release.
              value: channel.isNotEmpty
                  ? channel
                  : updater.version.contains('-')
                  ? 'beta'
                  : 'stable',
              onChanged: (channel) => updates.choose((policy: policy, channel: channel, url: url, key: key)),
            ),
          ),
          const Label('Another feed'),
          const Prose('For the releases of a fork: their address, and the key they\'re signed with.'),
          Entry(
            controller: _url,
            label: 'Release feed',
            hint: 'https://…/hawk-{channel}.json',
            onChanged: (_) => setState(() {}),
          ),
          Entry(
            controller: _key,
            label: 'Release key',
            hint: 'the one this app was built with',
            onChanged: (_) => setState(() {}),
          ),
          if (_otherFeed)
            Align(
              alignment: Alignment.centerLeft,
              child: HawkButton(
                'Save',
                onPressed: () =>
                    updates.choose((policy: policy, channel: channel, url: _url.text.trim(), key: _key.text.trim())),
              ),
            ),
          Wrap(
            spacing: 10,
            runSpacing: 8,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              if (found != null && by == UpdatesBy.itself)
                HawkButton(
                  busy
                      ? 'Installing…'
                      : ready
                      ? 'Restart as ${found.version}'
                      : 'Install ${found.version} and restart',
                  look: Look.primary,
                  onPressed: busy ? null : updates.install,
                )
              else
                HawkButton(busy ? 'Looking…' : 'Look for a new version', onPressed: busy ? null : updates.look),
              if (found?.notes != null) HawkButton('What\'s new', onPressed: updates.openNotes),
              if (newest) const Text('This is the newest.', style: TextStyle(fontSize: 12, color: Hawk.fg2)),
              if (found != null && by != UpdatesBy.itself)
                Text('${found.version} is out.', style: const TextStyle(fontSize: 12, color: Hawk.fg2)),
            ],
          ),
          if (problem != null) ErrorNote(problem),
        ],
      );
    },
  );
}
