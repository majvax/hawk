# Clipboard sync and file transfer

*Status: built.*

The two things people reach for within a minute of getting a remote
desktop, and the two with the sharpest privacy and privilege edges.

**Clipboard (built).** Text (`CF_UNICODETEXT`), and pictures as PNG. The
directions are *not* symmetrical:

* **Viewer → machine** (paste into the machine) requires **control**; it's
  an input event in everything but name.
* **Machine → viewer** is a leak if it streams: the machine's user copies a
  password manager entry and it lands on a watcher's machine without anyone
  deciding to send it. So the default is **pull**: the viewer presses
  *Get clipboard*, and that single read is logged. **sync** (every copy on
  the machine is pushed to viewers allowed to read it) is something the
  machine's owner opts into.
* Capped at 256 KB of UTF-8, rate-limited by the relay, and reading and
  pasting are each a permission of their own.
* **Pictures** follow the same rules (the same two permissions, pull or sync
  out), and `images = false` keeps the
  clipboard to text. They travel as PNG, the one image format browsers put
  on their clipboard: the machine sends the `PNG` format an app put there
  as it is, or encodes `CF_DIBV5` / `CF_DIB` (24- or 32-bit, either way up;
  an alpha that's zero throughout counts as opaque) with WIC. A pasted
  picture goes on as `PNG`, `CF_DIBV5` with its alpha, and a 24-bit
  `CF_DIB` laid over white for the apps that ignore alpha. When the
  clipboard holds text too (cells, a slide), the text goes. At most 8 MB
  of PNG and 8K pixels (and 16384 on a side); a larger picture is skipped
  with a note, never cut.
* A picture doesn't fit a clipboard message, and one 8 MB message would
  hold up everything queued behind it on the socket for seconds. So it
  goes in 64 KB chunks over an image channel of its own, four
  unacknowledged at a time either way: the relay queues the machine's with
  file data, behind input, events and video, and what a viewer pastes
  waits behind no more than a quarter megabyte of it. The relay budgets it
  apart from text, which stays as quick as it was. Machines and dashboards
  older than protocol 9 keep text alone, with no errors either side.

It's set in the machine's own `C:\ProgramData\HawkAgent\config.toml`,
read when the service starts, or by the owner from the machine's Config
tab (see *Synced configuration file*):

```toml
[[clipboard]]
mode = "pull"        # off | pull | sync
max_size = 262144    # bytes of UTF-8, at most 262144
images = true        # pictures too, as PNG of up to 8 MB
```

A missing file, or one with no `[[clipboard]]` table, means these defaults.
A file that doesn't parse, an unknown mode, or a second `[[clipboard]]`
table turns the clipboard **off** and logs why. A typo never opens up more
than the defaults would.

How it works:

* The clipboard belongs to the interactive session, so hawk-capture is the
  one that touches it. It does this on a thread of its own, with a
  message-only window and `AddClipboardFormatListener`; that thread stays
  on the default desktop while capture and input follow the secure one. It
  talks to the service over a third SYSTEM-only pipe (`hawk-clip-*`, framed
  as in `agent/windows/common/clipboard_pipe.hpp`). That pipe is only created when the
  config doesn't say `off`, and the listener only runs in `sync` mode.
  hawk-capture only runs while someone is watching, so the clipboard is
  reachable only then too. Each end checks a message's size against its
  kind's cap (256 KB of text, 8 MB of PNG) before reading it.
* Requests are sealed end to end (see [End-to-end encryption](../003-encryption.md)). The machine
  checks every one against the viewer's role and the config, whatever the
  dashboard showed. It logs who did what and how many bytes, never the
  text or the picture.
* On Linux, the helper that shows the desktop does it over `wlr-data-control`
  (`agent/linux/src/screen/clipboard.rs`), with the same settings and limits. There
  a copy lives in the program it was made in, so what a viewer pasted stays in the
  helper until something else is copied, even after they left.
* In sync mode, a copy is reported once the clipboard settles, so one copy
  is one push. What a viewer pasted isn't pushed back. A newer picture
  replaces one still on its way.

**File transfer (built).** Drop files on the screen (or use *Send files*
in the machine's Files tab) to send them; the tab lists the machine's drop
folder to download from. Chunks travel over the viewer's end-to-end
encrypted channel, so the relay stores and sees nothing. Both ways need
**control**, **dev** or the owner; a view share never gets the tab, and the
relay and the machine both refuse it.

* **Into one directory, never an arbitrary path.** A remote write to a path
  the viewer chooses is a privilege escalation with extra steps: the
  Startup folder, or a DLL beside an executable. Uploads land in one drop
  directory (the logged-on user's `Downloads\Hawk` by default). Names are
  sanitised: only the last path component counts, reserved characters and
  device names are replaced, and a name that's taken becomes `name (1).ext`.
* **Where they're let go, by a drag of the machine's own.** Files dropped on
  the screen go on to what's there: the desktop, an Explorer window's folder,
  an app. The path is never the viewer's to name. When they let go, the
  service starts `hawk-capture --drop` as the logged-on user, which looks up
  the window there. Once the files are in the drop directory, it drags them
  from there with OLE, as Explorer would, if the same window (and in
  Explorer, the same folder) is still there. That's no more than the viewer's
  mouse could do, so it takes **control** on top of files: **dev** alone
  can't. If it doesn't work out they stay in the drop directory, and the
  viewer is told why. CI drops files on a real desktop, a folder and programs
  (`scripts/test-drop.ps1`).
* **Folders, as one file.** A folder is sent packed: an index of its paths and
  sizes, then the contents. So thousands of small files take one hash, one
  resumable transfer and no round trip each. Neither side makes an archive to
  send it: the pack is read from the files as it goes. Once it's whole and its
  hash checks out, the machine unpacks it into a hidden folder, which gets its
  name when complete. The index is untrusted: a path with `..`, an empty name
  or sizes that don't add up refuse the whole pack before anything is made, and
  every name in it is sanitised like a file's (`agent/windows/tests/folder.cpp`, run
  by CI). It takes up to 100,000 entries, and `max_size` for all of it, twice
  over on the disk while unpacking. Fetching a folder back isn't built.
* **As the user, not as SYSTEM.** Every file operation runs impersonating
  the logged-on user, so a viewer gets exactly that user's rights in the
  drop folder. A junction the user plants there leads nowhere the user
  couldn't already write.
* **Coming back the other way** is the same drop directory: the machine's
  user puts a file there and the dashboard lists and downloads it. A full
  remote file browser is a separate, larger feature with its own access
  rules, and shouldn't be smuggled in as part of a transfer.
* **SHA-256 per transfer, and resume by offset.** An upload is hashed in the
  browser first and written to a hidden partial file named after its hash
  and size. Offering the same file again (after a dropped connection, say)
  picks up where it stopped, and it only gets its real name once the whole
  thing hashes right. A download is hashed by the machine first and checked
  by the browser at the end; an interrupted one asks for the rest. Partial
  files nobody came back for are removed after a week.
* **Bounded all the way.** Each side keeps 8 chunks of 64 KB
  unacknowledged per transfer, at most 2 transfers each way per viewer and
  6 on the machine. The relay queues file data per dashboard behind events
  and video, dropping what overflows rather than buffering it (the transfer
  stalls and resumes). It also caps how fast one dashboard can push.
* **Logged:** who sent or fetched which file, its size and its hash.
* In Chromium the browser streams a download straight to the file the
  viewer picks; elsewhere it's held in memory and saved at the end.

It's off unless the machine's config turns it on:

```toml
[[files]]
enabled = true
drop_dir = ""            # empty: the logged-on user's Downloads\Hawk
max_size = 1073741824    # bytes per file, either way; at most 64 GiB
```

`drop_dir` may use the user's environment variables. Write it as a TOML
literal string (`'%USERPROFILE%\Desktop\Drop'`) or double the backslashes:
in a `"..."` string, `\D` is an invalid escape and the config won't parse. As
with the clipboard, a config that doesn't parse, or a second `[[files]]`
table, turns file transfer off.

Both pair especially well with the **dev** role: a shell plus a clipboard
plus a file drop covers most of what the GUI was being used for.
