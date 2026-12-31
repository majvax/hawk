import 'package:material_ui/material_ui.dart';

import 'main.dart';
import 'relay.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

/// Who's signed in, as the relay tells it.
/// Relays can't tell how long one is: they only get a key made from it.
const shortestPassword = 10;

class Account {
  Account(this._json);

  final Json _json;

  int get id => _json['id']! as int;
  String get email => _json['email']! as String;

  /// What it may do on the relay itself (relay/src/relay_groups.rs); `*` for
  /// everything. The relay decides: this is for what to show.
  List<String> get _relay => (_json['relay'] as List? ?? const []).cast();
  bool get runsRelay => _relay.isNotEmpty;
  bool mayOnRelay(String permission) => _relay.contains('*') || _relay.contains(permission);

  /// Always so on a relay that doesn't send email.
  bool get emailVerified => _json['emailVerified'] != false;

  /// The relay's admin wants a second factor, and there's none: nothing else
  /// works until there is.
  bool get mfaSetupRequired => _json['mfaSetupRequired'] == true;

  /// Where this relay's passkeys work; null when it has none.
  String? get passkeyDomain => _json['passkeyRpId'] as String?;
}

/// "Firefox on Windows", as in dashboard/src/api.ts.
String describeUserAgent(String? userAgent) {
  if (userAgent == null) return 'Unknown browser';
  const browsers = [
    ('Hawk/', 'Hawk app'),
    ('Edg/', 'Edge'),
    ('OPR/', 'Opera'),
    ('Opera', 'Opera'),
    ('Firefox/', 'Firefox'),
    ('Chrome/', 'Chrome'),
    ('CriOS/', 'Chrome'),
    ('Safari/', 'Safari'),
  ];
  const systems = [
    ('Windows', 'Windows'),
    ('Android', 'Android'),
    ('iPhone', 'iOS'),
    ('iPad', 'iOS'),
    ('iPod', 'iOS'),
    ('Mac OS X', 'macOS'),
    ('Macintosh', 'macOS'),
    ('CrOS', 'ChromeOS'),
    ('Linux', 'Linux'),
  ];
  String? find(List<(String, String)> names) => names.where((name) => userAgent.contains(name.$1)).firstOrNull?.$2;
  final (browser, system) = (find(browsers), find(systems));
  if (browser == null && system == null) return userAgent.length > 60 ? userAgent.substring(0, 60) : userAgent;
  return [browser ?? 'Unknown browser', ?system].join(' on ');
}

/// What was new about a sign-in.
String newInSignIn({required bool address, required bool browser}) => switch ((address, browser)) {
  (true, true) => 'a new address and browser',
  (true, false) => 'a new address',
  _ => 'a new browser',
};

/// Asks the relay for things, one at a time, and says why it couldn't.
mixin Asking<T extends StatefulWidget> on State<T> {
  Client get client;

  bool busy = false;
  String? error;

  /// Null when it failed, or wasn't confirmed.
  Future<R?> doing<R>(Future<R> Function() act) async {
    setState(() {
      busy = true;
      error = null;
    });
    try {
      return await confirmed(context, client, act);
    } catch (failure) {
      if (mounted) setState(() => error = describe(failure));
      return null;
    } finally {
      if (mounted) setState(() => busy = false);
    }
  }

  /// Whether it went through.
  Future<bool> sending(String method, String path, [Json? body]) async =>
      await doing(() async {
        await client.send(method, path, body);
        return true;
      }) ??
      false;
}

/// A part of a page: what it's for beside it, or above when there's no room.
class Section extends StatelessWidget {
  const Section(this.title, {super.key, this.about = '', required this.children});

  final String title;
  final String about;
  final List<Widget> children;

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, constraints) {
      final aside = Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 6,
        children: [
          Text(title, style: Theme.of(context).textTheme.titleMedium),
          if (about.isNotEmpty) Text(about, style: const TextStyle(fontSize: 12, color: Hawk.fg2, height: 1.5)),
        ],
      );
      final main = Column(crossAxisAlignment: CrossAxisAlignment.stretch, spacing: 12, children: children);
      return Container(
        padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 20),
        decoration: const BoxDecoration(border: Border(bottom: Hawk.hairline)),
        child: constraints.maxWidth < Hawk.wide
            ? Column(crossAxisAlignment: CrossAxisAlignment.stretch, spacing: 14, children: [aside, main])
            : Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                spacing: 32,
                children: [
                  SizedBox(width: 280, child: aside),
                  Expanded(
                    child: Align(
                      alignment: Alignment.topLeft,
                      child: ConstrainedBox(constraints: const BoxConstraints(maxWidth: 760), child: main),
                    ),
                  ),
                ],
              ),
      );
    },
  );
}

/// One of a [Rows]: what it is, the particulars, and what can be done to it.
/// Several actions are a [Wrap], which goes below when there's no room beside.
typedef Item = ({String title, Widget? tag, String details, Widget? action});

/// A list, for what's a table in the dashboard.
class Rows extends StatelessWidget {
  const Rows(this.items, {super.key});

  final List<Item> items;

  @override
  Widget build(BuildContext context) => LayoutBuilder(builder: (_, constraints) => _list(constraints.maxWidth < 600));

  Widget _list(bool narrow) => DecoratedBox(
    decoration: BoxDecoration(border: Border.all(color: Hawk.line)),
    child: Column(
      children: [
        for (final (index, item) in items.indexed)
          Container(
            padding: const EdgeInsets.fromLTRB(12, 9, 8, 9),
            decoration: BoxDecoration(border: Border(top: index == 0 ? BorderSide.none : Hawk.hairline)),
            child: Row(
              spacing: 10,
              children: [
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    spacing: 3,
                    children: [
                      Wrap(
                        spacing: 8,
                        runSpacing: 4,
                        crossAxisAlignment: WrapCrossAlignment.center,
                        children: [
                          Text(item.title, style: const TextStyle(fontWeight: FontWeight.w500)),
                          ?item.tag,
                        ],
                      ),
                      if (item.details.isNotEmpty)
                        Text(item.details, style: Hawk.mono.copyWith(fontSize: 11, color: Hawk.fg3, height: 1.5)),
                      if (narrow && item.action is Wrap) item.action!,
                    ],
                  ),
                ),
                if (!(narrow && item.action is Wrap)) ?item.action,
              ],
            ),
          ),
      ],
    ),
  );
}

/// It went well.
class DoneNote extends StatelessWidget {
  const DoneNote(this.text, {super.key});

  final String text;

  @override
  Widget build(BuildContext context) => Semantics(
    liveRegion: true,
    child: Row(
      spacing: 10,
      children: [
        const Tag('Done', tone: Hawk.ok),
        Expanded(
          child: Text(text, style: const TextStyle(color: Hawk.fg2)),
        ),
      ],
    ),
  );
}

/// Across the page, over everything else.
class Notice extends StatelessWidget {
  const Notice(this.text, {super.key, required this.actions});

  final String text;
  final List<Widget> actions;

  @override
  Widget build(BuildContext context) => Semantics(
    liveRegion: true,
    child: Container(
      width: double.infinity,
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
      decoration: const BoxDecoration(
        color: Hawk.raise,
        border: Border(
          bottom: Hawk.hairline,
          left: BorderSide(color: Hawk.warn, width: 2),
        ),
      ),
      child: Wrap(
        spacing: 12,
        runSpacing: 8,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: [
          Text(text, style: const TextStyle(height: 1.5)),
          Wrap(spacing: 8, runSpacing: 4, children: actions),
        ],
      ),
    ),
  );
}
