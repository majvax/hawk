# Synced configuration file

*Status: built.*

Built: the machine's **Config** tab shows its `config.toml` as a form. The
schema lives in one place, `settings()` in `agent/windows/service/config.cpp`: each
setting's type (on/off, a whole number in a range, one of a list, text),
its default, one line of help, whether it applies live or at the next
start, and whether it's locked by default. The machine sends that schema
with the values over a sealed `config` channel (its own session key), so
the dashboard renders whatever it's sent. Control and the owner read it;
only the owner changes it, elevated: the relay passes a change through the
step-up gate for the owner alone, and the machine checks the role again.
A change names the version (a hash of the file) it was made against; the
machine refuses it if the file changed since, checks each value against
the schema and the `[[locked]]` list, edits only those lines (comments
stay), parses the result with the same rules it starts with, and renames
it over the file. The clipboard settings and `audio.enabled` apply at once
(hawk-capture restarts for a moment); the rest when the service next
starts, and are marked so. The shell, file transfer, the drop folder, the
relay URL and the update feed and key are locked unless the machine's own
`[[locked]]` list says otherwise. Not yet: watching the file for local
edits (the tab shows the file as it is on disk, and a local edit still
needs a restart), and the display, network and encoder settings, which
don't exist yet. The original plan:

Every machine keeps one canonical, human-editable config
(`C:\ProgramData\HawkAgent\config.toml`). The machine is the source of
truth for it; the relay is a mirror and an editor.

* **Schema-described, so the UI is generic.** The machine sends the config
  *and* a description of it — each key's type, range, default, unit, one
  line of help, and whether it's writable remotely. The dashboard's machine
  Settings tab renders that description, so a new setting on the machine
  shows up in the UI without touching the frontend.
* **Flow:** the machine sends config + schema + a version counter on
  connect and after any local edit (it watches the file). A dashboard edit
  goes down the control channel with the version it was based on; the
  machine validates it, writes atomically, applies what it can live,
  reports the effective config and bumps the version. A stale version is
  rejected rather than merged, and the dashboard reloads and says so.
  Settings that need a restart are marked as such.
* **Locally locked keys.** A `[locked]` list in the file names keys the
  relay may only read. Anything that widens access belongs there and
  defaults there: `shell.enabled`, `capture.secure_desktop`,
  `displays.shareable`, `net.allow`/`net.deny`, `relay.url`,
  `relay.pins`. The physical machine always wins over the account that
  shares it.
* **What it holds:** encoder choice (NVENC/QSV/AMF/x264) and its bitrate,
  frame-rate and resolution caps; idle timeout; which displays are
  shareable; the on-machine indicator; telemetry on/off, sampling and
  retention; shell settings; the relay URL and pins; log level and log
  retention.
