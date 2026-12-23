import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'main.dart';
import 'sign_in_page.dart';
import 'src/rust/api.dart';
import 'view_page.dart';

/// The account's machines. Keeps the connection for the view page too.
class MachinesPage extends StatefulWidget {
  const MachinesPage({super.key, required this.client});

  final Client client;

  @override
  State<MachinesPage> createState() => _MachinesPageState();
}

class _MachinesPageState extends State<MachinesPage> {
  final _events = StreamController<AppEvent>.broadcast();
  final _connected = ValueNotifier(false);
  StreamSubscription<AppEvent>? _connection;
  late final AppLifecycleListener _lifecycle;
  List<Machine> _machines = const [];

  @override
  void initState() {
    super.initState();
    _connect();
    _lifecycle = AppLifecycleListener(onResume: widget.client.retryNow);
  }

  @override
  void dispose() {
    _lifecycle.dispose();
    unawaited(_connection?.cancel());
    unawaited(_events.close());
    _connected.dispose();
    super.dispose();
  }

  void _connect() {
    _connection = widget.client.run().listen((event) {
      switch (event) {
        case AppEvent_Connected():
          _connected.value = true;
        case AppEvent_Reconnecting():
          _connected.value = false;
        case AppEvent_Machines(:final machines):
          setState(() => _machines = machines);
        case AppEvent_SignedOut(:final reason):
          _leave(reason);
        default:
          break;
      }
      _events.add(event);
    });
  }

  void _leave(String? reason) {
    if (!mounted) return;
    Navigator.pushAndRemoveUntil(
      context,
      MaterialPageRoute<void>(builder: (_) => SignInPage(message: reason)),
      (_) => false,
    );
  }

  Future<void> _signOut() async {
    try {
      await widget.client.logOut();
    } catch (error) {
      // The relay couldn't be told, but the session is forgotten here.
      debugPrint(describe(error));
    }
    _leave(null);
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(
        title: const Text('PCs'),
        actions: [IconButton(onPressed: _signOut, icon: const Icon(Icons.logout), tooltip: 'Sign out')],
      ),
      body: ValueListenableBuilder(
        valueListenable: _connected,
        builder: (context, connected, _) => Column(
          children: [
            if (!connected) const LinearProgressIndicator(),
            Expanded(
              child: _machines.isEmpty && connected
                  ? const Center(child: Text('No PCs yet. Add one from the web dashboard.'))
                  : ListView(children: [for (final machine in _machines) _tile(machine)]),
            ),
          ],
        ),
      ),
    );
  }

  Widget _tile(Machine machine) {
    final usable = machine.online && machine.canView;
    return ListTile(
      leading: Icon(Icons.desktop_windows, color: machine.online ? Colors.green : null),
      title: Text(machine.name),
      subtitle: Text(machine.role == 'owner' ? 'Yours' : '${machine.owner} (${machine.role})'),
      enabled: usable,
      onTap: () => Navigator.push(
        context,
        MaterialPageRoute<void>(
          builder: (_) => ViewPage(client: widget.client, machine: machine, events: _events.stream),
        ),
      ),
    );
  }
}
