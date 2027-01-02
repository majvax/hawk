# Testing an install

How to put what's in the repository on a real server the way a release would
be, go through it as somebody new would, and start over. What still has to be
tried this way is in [#108](https://github.com/majvax/hawk/issues/108): tick
what works there, and open an issue for what doesn't.

The guide for a release is [Running the relay](../dashboard/docs/02-relay.md).
Only steps 1 and 2 below are different from it.

## What you need

- A server with systemd that you can wipe, such as a small VPS: Ubuntu 24.04,
  Debian 13 or newer.
- A name that leads to it, `relay.example.com` below. Without one, the
  certificate is self-signed, and browsers warn.
- Port 443 free, and open in the provider's firewall as well. If `ss -ltnp`
  shows nginx or Caddy on it, stop it, or choose
  **Behind nginx, Caddy or another proxy** in setup.
- For mail, a [Resend](../dashboard/docs/02-relay.md#with-resend) key or a
  [Gmail](../dashboard/docs/02-relay.md#with-gmail) app password. It works
  without, but then nobody confirms an address or gets a notice.

## 1. Build it

On your own computer, on the commit to try. It needs `cargo`, `bun` and
`python3`:

```sh
sh scripts/release/test-release.sh
```

It leaves a folder, `target/test-release`:

| | |
|---|---|
| `try` | Runs setup on this folder. What you give it goes to `hawk-setup install relay`, or after `agent` to `hawk-setup install agent` |
| `hawk-setup` | Setup itself |
| `hawk-relay-…tar.gz`, `hawk-beta.json` | The release, and its list of files, signed |
| `key` | The public key it's signed with, made for this build only |
| `hawk-agent-<version>-linux-x64` | The agent for a Linux machine |
| `hawk-<version>-linux-x64` | `hawk`, for a terminal |
| `commit` | What it was built from |

Setup checks the signature as it does a release's. The build doesn't know of
any place to get updates from, so **it's never replaced by itself**.

If the server says `GLIBC_… not found`, its system is older than yours. Install
`musl-tools` and the `x86_64-unknown-linux-musl` target of Rust, and build with
`TARGET=x86_64-unknown-linux-musl` in front, which runs anywhere.

## 2. Copy it to the server

```sh
rsync -a --delete target/test-release/ root@relay.example.com:hawk-test/
```

## 3. Install the relay

On the server, as root:

```sh
./hawk-test/try
```

It asks everything on a full screen, checks each answer, and installs nothing
before the last step. **Esc** goes back. To skip the questions:

```sh
./hawk-test/try --public-url https://relay.example.com --tls letsencrypt --start managed \
  --company "Example Ltd" --sites "Paris, Lyon" --first-admin you@example.com
```

It ends with the **pin** and a **link to create the first account**, which
works once.

Check:

- [ ] A wrong answer is refused in words that help: a name that leads
      elsewhere, a mail server that doesn't answer
- [ ] The address opens in a browser without a warning
- [ ] `./hawk-test/hawk-setup status` says it runs, with the same pin
- [ ] `/opt/hawk/hawk-relay settings` shows what the
      [chosen kind](../dashboard/docs/02-relay.md#what-it-s-for) starts with, and
      so does **Admin**
- [ ] `/opt/hawk/hawk-relay manage` opens, and says the same

## 4. The first accounts

Open the link, make the account, and turn on two-factor. Then invite a second
one from **Admin**, with another address, in a private window.

- [ ] The confirmation email arrives, and isn't in the spam folder
- [ ] As **Managed** or **Public**, nothing works before two-factor is on
- [ ] With a company, the first account's invite arrives by email and refuses
      another address, and **Make it** makes the fleet with its sites
- [ ] As **Managed**, the second person is told what those who run the relay
      see, before they make the account
- [ ] As **Public**, somebody without an invite can ask, and gets in only once
      approved
- [ ] The second person sees no machine of the first

## 5. A machine

**On Linux**, copy the folder there as well, then run this with what **Machines → Add
machine** shows after `install agent`:

```sh
./hawk-test/try agent --relay … --pin … --code …
```

**On Windows**, take the programs from GitHub: on the commit's **windows** run
under *Actions*, the artifact `hawk-windows-x64` has the agent and a
`hawk-setup.exe` with its window. They aren't signed, so setup has to be told
where they are, in a terminal opened as an administrator, with what **Add
machine** shows:

```powershell
.\hawk-setup.exe install agent --relay … --pin … --code … --unsigned-from .
```

Or build them on a PC: see [agent/windows](../agent/windows/README.md) and
[scripts](../scripts/README.md). An agent of rc.9 or before doesn't work with
this relay.

- [ ] It shows up within seconds, in the fleet it was added to
- [ ] Its terminal is refused until it's turned on, and works after that
- [ ] Shared with the second person as **Can watch**, they can watch and
      nothing else
- [ ] With **Own permissions only** ticked on its **Access** tab, somebody
      from a group above loses it at once, and has it back when their group is
      ticked
- [ ] The app does the same as the dashboard

## 6. What only time shows

- [ ] Restart the server: the relay is back, and the machines too
- [ ] The next day, `/opt/hawk/hawk-relay status` shows a backup from today
- [ ] Run `./hawk-test/try` again: it starts from your answers, and accounts,
      machines, settings and the pin are the same

## When something goes wrong

| | |
|---|---|
| The relay's log | `journalctl -u hawk-relay -e` |
| A Linux machine's log | `journalctl -u hawk-agent -e` |
| A new link for the first account | `systemctl restart hawk-relay`, then look in the log |
| The certificate doesn't come | [Certificates](../dashboard/docs/12-certificates.md). Let's Encrypt gives 5 a week for the same name, so while trying things out keep the one you have (`--tls keep`) instead of starting over |

Put `commit` in the issue, with the log's last lines.

## Start over

**This deletes the accounts, the machines, the settings and the pinned key:**

```sh
./hawk-test/hawk-setup uninstall relay --delete-data
```

Without `--delete-data` they stay, and the next install picks them up. On a
Linux machine it's `sudo hawk-setup uninstall agent`.

A real release can be installed over a test one with its own `hawk-setup
install relay`, and keeps everything. A server that was only for trying is
better wiped.
