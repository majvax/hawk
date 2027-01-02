# `hawk`

The client in a terminal: it signs in to a relay as an account, as the
dashboard and the app do, and runs on that person's own computer. How to use it
is in [dashboard/docs/14-hawk.md](../dashboard/docs/14-hawk.md); what it will do
is in [issue #113](https://github.com/majvax/hawk/issues/113).

It's not `hawk-relay manage`, which runs on the relay's server as its
administrator, though `hawk relay` shows the same pages to an account that may. `hawk` holds an account's key, so it must not run there.

| | |
|---|---|
| `src/main.rs` | The commands |
| `src/screen.rs` | `hawk` alone: the machines on one screen |
| `src/shell.rs` | A terminal on a machine, in this one |
| `src/run.rs` | `hawk run`: which machines, what to run, and showing it |
| `src/runner.rs` | One script on several machines, or a question to them: what's said and heard, without a network |
| `src/history.rs`, `src/runs.rs` | What ran before, and what waits for machines that are off: `hawk runs`, and the same on a screen |
| `src/schedules.rs`, `src/schedule_page.rs`, `src/schedule_form.rs` | Scripts that run by themselves: `hawk schedule`, and the same on a screen |
| `src/results.rs` | What they said, the same together, as on the dashboard |
| `src/page.rs`, `src/pick.rs` | In the full window: a machine's page, and choosing a script |
| `src/machine.rs` | What's on a machine's page as plain commands: `hawk show`, `processes`, `settings`, `set`, `power` and the others |
| `src/alerts.rs`, `src/alerts/commands.rs` | What a machine tells its owner, on its page and as `hawk alerts` and `hawk alert`, and the ways to be told: `hawk ways` |
| `src/health.rs`, `src/activity.rs` | How a machine is doing, as it says, and what happened on it, as the relay does |
| `src/config.rs` | A machine's settings: what each can be, who decides, and what to heed |
| `src/add.rs` | New machines: the code, what to install them with, and checking their key |
| `src/sharing.rs`, `src/access.rs` | Who has a machine: `hawk access`, `share` and `unshare`, and the same on its page |
| `src/fleet.rs`, `src/settings.rs` | Fleets and the machines in them, and what a fleet sets for all of them: `hawk fleet`, `move`, `rename` and `remove` |
| `src/groups.rs` | Groups, and what waits for a second person: `hawk group`, `proposals`, `agree` and `refuse` |
| `src/setup_files.rs`, `src/own.rs`, `src/hand_over.rs` | For a whole fleet: setup files that add many machines, who reaches it from above, and its next owner |
| `src/fleets.rs`, `src/fleet_forms.rs` | All of that on one screen |
| `src/relay.rs` | Running the relay from afar: `hawk relay`. The pages are shared with `hawk-relay manage`, in [`client/src/relay_pages`](../client/src/relay_pages) |
| `src/update.rs` | `hawk update` of itself, from the signed feed that [`updater/`](../updater/README.md) reads |
| `src/form.rs` | What a share and a group both ask for: what they may do, and for how long |
| `src/permissions.rs`, `src/times.rs` | What there is to allow, as the dashboard has it, and until when |
| `src/change.rs` | What changes a machine: it asks first, and waits for a fresh code |
| `src/ui.rs` | What the screens share |
| `src/files.rs` | `hawk files`, `send` and `get`, with what the client has for that |
| `src/progress.rs` | The line on how it goes |
| `src/tty.rs` | This terminal: what's typed, F12, and putting it back as it was |
| `src/link.rs` | The connection to the relay, over [`client/`](../client/README.md) |
| `src/account.rs`, `src/kept.rs` | Signing in, and what's kept in the keyring |
| `src/machines.rs` | Finding and listing machines |

It runs on Linux and Windows. What they do differently is in `src/system/`. Releases have it
as one file for each (`.github/workflows/release.yml`).

```
cargo test -p hawk-cli
cargo build -p hawk-relay -p hawk-agent
HAWK_RELAY_BIN=target/debug/hawk-relay HAWK_AGENT_BIN=target/debug/hawk-agent cargo test -p hawk-cli -- --ignored
```

The last one runs `hawk` in a terminal of its own with a real relay and agent.
It opens shells and runs scripts as you, on this computer.
