# From a terminal

`hawk` is Hawk without a window: your machines, and a terminal on each, from the terminal
you're in. It signs in to your relay like the dashboard and the app do. Use it on **your own
computer**, for now on Linux.

![hawk with five machines: their state, whose they are, their tags and their version, with the keys to use at the bottom](images/hawk.png)

It isn't in the releases yet. Until then, build it from Hawk's source with
[Rust](https://rustup.rs): `cargo build --release -p hawk-cli` makes `target/release/hawk`.

## Sign in

```
hawk login relay.example.com
```

It asks for your email, your password and, with two-factor, a code. If your relay's
certificate is its own, add its pin: `--pin …`. `hawk` can't use
passkeys yet: if they're all your account has, enter a recovery code.

You stay signed in until `hawk logout`, or until the session ends. The session and your
account's key are kept in your computer's keyring, as the app keeps its own. Without a
keyring they're forgotten when `hawk` ends. To keep them in a file that only you can read, set
`HAWK_KEEP_IN` to its path.

**Don't sign in on the relay's server.** Your account's key would be beside the relay, and
whoever breaks into it could open your machines. To manage the relay there, use
[`hawk-relay manage`](/docs/relay#manage-it-from-the-terminal).

## All on one screen

`hawk` alone shows your machines and keeps them up to date.

| Key | |
|---|---|
| `↑` `↓` | Choose a machine |
| `Enter` | Open a terminal on it, or go back to the one you left there |
| `n` | Open a new one, even if you left one |
| `/` | Search names, owners and tags. `Esc` shows all again |
| `r` | Try the relay again now, when it can't be reached |
| `q` | Quit |

## A terminal on a machine

```
hawk shell office
```

The name can be just its start, if no other machine's starts the same. Everything you type
goes to the machine, `Ctrl+C` too, except **`F12`**: it leaves the terminal and lets it run on
there. Run the same command again, or open the machine's **Terminal** in the dashboard or the
app, and it's back with its recent output. `exit` ends it.

If the connection drops, `hawk` waits and goes back to the same terminal once it can. What you
type meanwhile isn't sent.

It opens as whoever is signed in there. If nobody is, and you may use several accounts, it
asks which. To choose:

| | |
|---|---|
| `--as kim` | As the account `kim`. `--as system` is SYSTEM on Windows and root on Linux |
| `--shell NAME` | Another shell than the machine's usual one |
| `--new` | A new one, even if you left one there |

What's allowed is the same as [in the dashboard](/docs/using#terminal).

## In scripts

`hawk machines` prints the list, and `hawk machines --json` prints it for programs:

```
hawk machines --json | jq -r '.[] | select(.online | not) | .name'
```

`hawk login` takes the password from its input when that isn't a terminal. `hawk shell` ends
with the exit code of the shell, and needs a terminal itself.
