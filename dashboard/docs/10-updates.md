# Updates

Every part of Hawk updates from the same place: a **release feed** of
signed manifests, one per channel, that lists each file of the newest
release with its SHA-256. A file is only ever installed when its hash
matches a manifest whose signature checks out against the key the install
trusts. Nothing ever moves backwards: an old release, even a validly
signed one, is never installed over a newer one.

## What updates how

| Part | How | Where to set it |
|---|---|---|
| Agent | `hawk-setup` (installed beside it) checks once a day, and installs when the policy says so or when you press **Update** in the dashboard. If the new agent doesn't come back up, it rolls back. | `[[update]]` in the machine's [config file](/docs/machine-config) |
| Relay and dashboard | A daily systemd timer runs `hawk-setup update relay`. The database is backed up before each update, and the previous version and database come back if the new relay doesn't answer `/healthz`. | `/etc/hawk/update.toml` |
| `hawk`, in a terminal | Its full window says when a new version is out, and `hawk update` installs it. See [hawk in a terminal](#hawk-in-a-terminal). | |
| App | It looks when it starts, then once a day. On Windows, on Android and as an AppImage it installs updates itself, without an administrator. Installed from the `PKGBUILD`, it says an update is out and pacman installs it (each release has a new `PKGBUILD`). See [The app](#the-app). | The app's **Settings → App updates** |

## Policies

- **`notify`** (the default): look, and say so. A machine shows **Update
  to …** in its owner's dashboard; the relay writes it to its log
  (`journalctl -u hawk-update`); the app shows a banner. Nothing installs
  until someone says so.
- **`auto`**: look, and install. The app fetches it as you work and installs
  it when you close the app, so it never restarts in the middle of a session.
- **`off`**: never look.

On a machine:

```toml
[[update]]
policy = "notify"   # off | notify | auto
channel = "stable"  # stable | beta
check_hours = 24
```

On the relay, `/etc/hawk/update.toml`:

```toml
[update]
policy = "notify"
channel = "stable"
```

Or by hand, any time: `hawk-setup update agent` on a machine (with `sudo` on Linux), `hawk-setup
update relay` on the server, and `--check` to only look.

An update restarts the agent, which ends the shells and scripts that are running there. On a
Linux machine, what an update from the dashboard or by itself did is in `journalctl -u
hawk-agent-update`.

## The app

![The app says that a new version is out, with buttons to install it or read what's new. Below, its settings for updates](images/app-updates.png)

**Install and restart** fetches the new version, checks it, closes the app and
opens it again. **Later** hides the message until you next open the app.

In **Settings → App updates**, under **When there's a new version**:

| | |
|---|---|
| **Tell me** | It says so, and you choose when. This is how it starts. |
| **Install it** | It's fetched as you work, and installed when you close the app. |
| **Don't look** | Look by hand there, or never. |

The app keeps you signed in through an update. On Windows it's installed for
you alone, in `%LOCALAPPDATA%\Programs\Hawk`. An AppImage is replaced where it
is, so keep it in a folder you can write to.

### On an Android phone

<img src="images/app-updates-phone.png" width="300" alt="On a phone: Hawk 1.1.0 is ready, with a button to install it">

**Install** closes the app; open it again after. The first time, Android asks
you to allow Hawk to install apps, then whether to update it. Later ones need
only the one press.

In place of **Install it** there's **Fetch it**: the new version is fetched as
you work, also on mobile data, and waits for you to press **Install**. The app
never closes itself while you're using it.

Android only takes a version signed with the same key as the one you have. A
test build isn't: uninstall it first, and sign in again.

## hawk in a terminal

`hawk update`, with no machine's name, updates [`hawk`](/docs/hawk) itself. It fetches the new version,
checks it, and only replaces the one you have once the new one runs on your computer. You stay signed in.

![The full window of hawk. At the bottom it says that hawk 1.1.0 is out, and to quit and run hawk update](images/hawk-update.png)

| | |
|---|---|
| `hawk update --check` | Only says whether there's a newer one |
| `hawk update --channel beta` | Gets a release candidate. It then stays on beta until the next stable release |
| `hawk update --from FOLDER` | Takes it from a folder with a downloaded release, for a computer without internet: `hawk-stable.json` and its `.minisig` from the release feed, and the file for your computer |

If it's in a folder that's not yours, such as `/usr/local/bin`, run it with `sudo`, or on Windows in
a terminal that's an administrator's. `hawk` looks for a new version each time its full window opens,
and never as part of a command. To have it not look, set `HAWK_LOOK_FOR_UPDATES=off`.

## Channels

**stable** gets releases like `1.2.0`. **beta** also gets release
candidates like `1.3.0-rc.1`, and every stable release too.

## Forks and your own builds

Each build looks at the feed of the repository it was built from, and
trusts the key that repository's releases are signed with. A fork's
release workflow builds installs that follow the fork, with nothing to
change but its own signing key.

To point an existing install at another feed, set `manifest_url` and
`public_key` next to `policy`. For the app, set **Another feed** in its
settings: the address, and the key. `manifest_url` is a URL with `{channel}`
in it, e.g.
`https://github.com/you/hawk/releases/download/feed/hawk-{channel}.json`,
and `public_key` is a minisign public key.

## Versions that don't match

The dashboard, the relay and the machines speak a versioned protocol. When
the relay is older or newer than the dashboard, the dashboard says so at
the top of the page, and which one to update.
