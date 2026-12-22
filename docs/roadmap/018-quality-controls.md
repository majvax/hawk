# Quality controls

*Status: first part built.*

Built: **Quality ▾** in the live view picks a preset for the stream (Auto,
Low 1 Mbit/s at 30 fps, Balanced 4, High 8, Max 16), with the machine's
default in `[[stream]] quality`. Control and the owner choose it, sealed
like input (`hawk-quality-v1`), no step-up; the machine checks the role
again. hawk-service tells hawk-capture over its input pipe, and the
encoder takes a new bitrate mid-stream through `ICodecAPI`
(`CODECAPI_AVEncCommonMeanBitRate`); a new frame rate, or an encoder that
won't take it, opens a new encoder, which starts on a keyframe. Auto runs
in the relay (`relay/src/quality.rs`), where congestion shows
on both legs: each frame's capture time is in the clear, so its transit
over the quickest lately is the machine's uplink queue (pipe, socket,
network), and each viewer's bounded frame queue shows its downlink. AIMD
on those once a second: ×0.7 on congestion with a two-tick hold, +0.3
Mbit/s a tick after three clear ticks, only while the stream uses at least
half its target, inside 0.5–12 Mbit/s, which the machine enforces whatever
the relay sends. One stream for everyone, so the slowest viewer sets the
pace. Not yet: capture scale, the keyframe interval, and per-viewer layers.
The original plan:

Encoder settings are fixed at build time, so a 4K screen over a tethered
phone and a LAN link get the same treatment. What's wanted: presets
(*sharp* / *balanced* / *fast*) mapping to bitrate, frame-rate cap and
capture scale; a live readout of bitrate, frame rate, dropped frames and
round-trip latency, so a bad session is diagnosable instead of mysterious;
and a low-bandwidth mode that degrades deliberately — scale to 1080p or
720p, drop to 10–15 fps, raise the keyframe interval — rather than
stalling, which is how TCP degrades on its own.

The interesting part is doing it automatically. The relay already knows
which viewers are falling behind, because it drops them to the next
keyframe; that signal, fed back to the machine, is most of a control loop:
sustained drops → lower the bitrate, a clean minute → raise it. Done
carelessly that oscillates, and with two viewers on one machine at
different link speeds it has to either track the worst (penalising the good
link) or encode twice (costing the machine). Simulcast or temporal layers
answer it properly and are a bigger piece of work, so the first version is
probably per-viewer presets, an honest readout, and one conservative
automatic step down.
