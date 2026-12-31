import 'package:material_ui/material_ui.dart';

import 'accounts.dart';
import 'local_files.dart';
import 'main.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

export 'local_files.dart' show Downloads;

String formatBytes(int bytes) => switch (bytes) {
  < 1024 => '$bytes B',
  < 1024 * 1024 => '${(bytes / 1024).toStringAsFixed(1)} KB',
  < 1024 * 1024 * 1024 => '${(bytes / 1024 / 1024).toStringAsFixed(1)} MB',
  _ => '${(bytes / 1024 / 1024 / 1024).toStringAsFixed(2)} GB',
};

String _formatTime(int seconds) {
  final time = DateTime.fromMillisecondsSinceEpoch(seconds * 1000);
  String two(int number) => number.toString().padLeft(2, '0');
  return '${time.year}-${two(time.month)}-${two(time.day)} ${two(time.hour)}:${two(time.minute)}';
}

/// Files going to and from the machine, and what's in its drop folder, as in
/// dashboard/src/pages/FilesPanel.tsx.
class FilesPane extends StatelessWidget {
  const FilesPane({
    super.key,
    required this.client,
    required this.files,
    required this.downloads,
    required this.connected,
    required this.see,
    required this.get,
    required this.send,
    required this.any,
    required this.signIn,
  });

  final Client client;

  /// Null until the machine has said.
  final FilesNow? files;
  final Downloads downloads;
  final bool connected;

  /// What of it they may, as the account that's chosen.
  final bool see, get, send;

  /// They may do something with any person's.
  final bool any;

  /// With those of an account they know the password of; null if not.
  final SignIn? signIn;

  Future<void> _try(BuildContext context, Future<void> Function() act) async {
    try {
      await act();
    } catch (error) {
      if (!context.mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(describe(error))));
    }
  }

  Future<void> _send() async => sendFiles(client, await localFiles.open());

  @override
  Widget build(BuildContext context) {
    final files = this.files;
    final accounts = [
      for (final OfferedAccount(:id, :name) in files?.accounts ?? const <OfferedAccount>[]) (id: id, name: name),
    ];
    void choose(String account) => client.chooseFiles(account: account);
    // Nothing before they sign in to one.
    if (signIn case final signIn? when !see && !get && !send) {
      return Center(
        child: SingleChildScrollView(
          padding: const EdgeInsets.all(16),
          child: Column(
            spacing: 16,
            children: [
              const Text(
                'Sign in to one of the computer\'s accounts to use its files.',
                textAlign: TextAlign.center,
                style: TextStyle(color: Hawk.fg2),
              ),
              SignInEntry(onSignIn: signIn, onDone: choose, enabled: connected),
            ],
          ),
        ),
      );
    }
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Container(
          padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 8),
          decoration: const BoxDecoration(border: Border(bottom: Hawk.hairline)),
          child: Row(
            spacing: 8,
            children: [
              Expanded(
                child: Text(
                  files?.dir ?? 'The machine\'s drop folder',
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: Hawk.mono.copyWith(fontSize: 11.5, color: Hawk.fg2),
                ),
              ),
              if (see) HawkButton('Refresh', look: Look.ghost, onPressed: connected ? client.listFiles : null),
              if (send)
                HawkButton('Send files', look: Look.accent, onPressed: connected ? () => _try(context, _send) : null),
            ],
          ),
        ),
        if (files != null && (accounts.length > 1 || any || signIn != null))
          Padding(
            padding: const EdgeInsets.fromLTRB(14, 10, 14, 0),
            child: AccountPicker(
              label: 'Whose files',
              value: files.account,
              offered: accounts,
              any: any,
              onChanged: connected ? choose : null,
              onSignIn: signIn,
            ),
          ),
        Expanded(
          child: ListView(
            children: [
              if (files != null && files.transfers.isNotEmpty) ...[
                const _Heading('Transfers'),
                for (final transfer in files.transfers) _row(transfer),
              ],
              const _Heading('On the machine'),
              if (files?.error case final error?) _Note(error),
              if (!see)
                const _Note('You may send files, but not see what\'s on the machine.')
              else if (files != null && files.dir != null && files.remote.isEmpty)
                _Note(
                  [
                    'Nothing here yet.',
                    if (send) 'Files sent to the machine land in this folder.',
                    if (get) 'Anything put in it can be downloaded from here.',
                  ].join(' '),
                ),
              for (final file in files?.remote ?? const <RemoteFile>[])
                _Row(
                  name: file.name,
                  about: '${formatBytes(file.size)}   ${_formatTime(file.modified)}',
                  actions: [
                    if (get)
                      HawkButton(
                        'Download',
                        small: true,
                        onPressed: connected ? () => _try(context, () => downloads.start(file)) : null,
                      ),
                  ],
                ),
            ],
          ),
        ),
      ],
    );
  }

  Widget _row(Transfer transfer) {
    final percent = transfer.size == 0 ? 100 : transfer.moved * 100 ~/ transfer.size;
    final savedAs = transfer.savedAs;
    final status = switch (transfer.state) {
      TransferState.queued => 'Queued',
      TransferState.hashing => 'Checking',
      TransferState.waiting => 'Starting',
      TransferState.moving => '$percent%',
      TransferState.interrupted => 'Paused until the view is back',
      TransferState.done when transfer.placed is Placed_Waiting => 'Dropping',
      TransferState.done when transfer.placed is Placed_There => 'Dropped where you let go',
      TransferState.done when transfer.placed is Placed_Not =>
        'In this folder: ${(transfer.placed! as Placed_Not).field0}',
      TransferState.done when transfer.up && savedAs != null && savedAs != transfer.name => 'Saved as $savedAs',
      TransferState.done => 'Saved',
      TransferState.failed => transfer.message ?? 'Failed',
      TransferState.cancelled => 'Cancelled',
    };
    final failed = transfer.state == TransferState.failed;
    // What wasn't sent of a folder.
    final but = transfer.state == TransferState.done && transfer.message != null ? ', ${transfer.message}' : '';
    final over = failed || transfer.state == TransferState.done || transfer.state == TransferState.cancelled;
    return _Row(
      icon: transfer.up ? Icons.arrow_upward : Icons.arrow_downward,
      iconLabel: transfer.up ? 'To the machine' : 'From the machine',
      name: transfer.name,
      about: [formatBytes(transfer.size), ?accountName(transfer.account), '$status$but'].join('   '),
      tone: failed ? Hawk.err : null,
      progress: transfer.state == TransferState.moving ? percent / 100 : null,
      actions: [
        if (failed && transfer.retryable)
          HawkButton('Retry', small: true, onPressed: () => client.retryTransfer(id: transfer.id)),
        over
            ? HawkButton(
                'Dismiss',
                small: true,
                look: Look.ghost,
                onPressed: () {
                  downloads.forget(transfer.id);
                  client.dismissTransfer(id: transfer.id);
                },
              )
            : HawkButton(
                'Cancel',
                small: true,
                look: Look.ghost,
                onPressed: () => client.cancelTransfer(id: transfer.id),
              ),
      ],
    );
  }
}

class _Heading extends StatelessWidget {
  const _Heading(this.text);

  final String text;

  @override
  Widget build(BuildContext context) => Padding(padding: const EdgeInsets.fromLTRB(14, 14, 14, 8), child: Label(text));
}

class _Note extends StatelessWidget {
  const _Note(this.text);

  final String text;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 8),
    child: Text(text, style: const TextStyle(color: Hawk.fg2, height: 1.5)),
  );
}

class _Row extends StatelessWidget {
  const _Row({
    required this.name,
    required this.about,
    required this.actions,
    this.icon,
    this.iconLabel,
    this.tone,
    this.progress,
  });

  final String name;
  final String about;
  final List<Widget> actions;
  final IconData? icon;
  final String? iconLabel;
  final Color? tone;
  final double? progress;

  @override
  Widget build(BuildContext context) => Container(
    padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 8),
    decoration: const BoxDecoration(border: Border(bottom: Hawk.hairline)),
    child: Row(
      spacing: 10,
      children: [
        if (icon != null) Icon(icon, size: 16, color: Hawk.fg2, semanticLabel: iconLabel),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            spacing: 3,
            children: [
              Text(name, maxLines: 1, overflow: TextOverflow.ellipsis),
              Text(about, style: Hawk.mono.copyWith(fontSize: 11.5, color: tone ?? Hawk.fg3)),
              if (progress != null)
                LinearProgressIndicator(value: progress, minHeight: 2, color: Hawk.accent, backgroundColor: Hawk.line),
            ],
          ),
        ),
        ...actions,
      ],
    ),
  );
}
