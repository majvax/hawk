# Audio

*Status: built.*

Built: hawk-capture captures the default render endpoint with WASAPI
loopback on a thread of its own. It asks Windows to convert to 48 kHz
stereo float, and converts the device's mix format itself where Windows
won't. It encodes Opus (libopus, 20 ms frames, 96 kbit/s) and writes the
packets down the capture pipe with an audio flag, on the video's clock.
The service seals them into the stream like frames (flag `0x02` in the
clear). The relay passes them on without waiting for a keyframe, but only
after it has said `start_capture { audio: true }`, so an older relay's
dashboards never get them. The dashboard decodes them with a WebCodecs
`AudioDecoder` and schedules them back to back on an `AudioContext`, with
an 80 ms cushion. It drops late packets to stay under 400 ms. Without an
`AudioDecoder` (Firefox for Android) the packets are muxed into fragmented
MP4 (an `Opus` track with its `dOps`) and played by an `<audio>` element
through a MediaSource of its own, not a second track beside the video's,
so a quiet spell can't stall the picture; it jumps forward when it falls
400 ms behind. A default device change is followed, silence isn't sent,
and `[[audio]] enabled` turns it off. Packets are stamped from WASAPI's
own QPC position, so the stamp is when the sound played, not when it was
read. **Sync to sound** in the live view trades latency for sync: a 150 ms
cushion, and each picture held (300 ms at most) until the sound of the
same instant is heard; on MSE the `<video>`'s rate is steered toward the
sound's clock instead. With no sound heard (quiet, muted) the picture runs
free. `?debug` shows the gap as `a/v`. **Sound ▾** lists the machine's
active render endpoints (the service enumerates them itself, over a sealed
`audio` channel with its own session key); control or the owner, elevated,
can pick one, which restarts hawk-capture with `--audio-device`. The
choice lasts for the stream and is never saved; a chosen device that goes
away falls back to the default until it's back. A Linux machine does all of
this too, from PulseAudio or PipeWire ([its README](../../agent/linux/README.md#the-sound)).
The original plan:

* **Capture:** WASAPI loopback (`IAudioClient` with
  `AUDCLNT_STREAMFLAGS_LOOPBACK`) on the default render endpoint, encoded as
  **Opus** — 48 kHz stereo, 20 ms frames, 96–128 kbit/s. Against a few
  megabits of H.264 that is free, so it can simply be on.
* **Which session.** Audio endpoints belong to the logon session, and the
  capture helper already runs *inside* it (as SYSTEM, following the input
  desktop), so loopback keeps working while the screen is locked or a UAC
  prompt is up — the user session goes on playing even though its desktop
  isn't the one on screen. There is nothing to capture before anyone signs
  in, and nothing to capture on a machine with no audio device; both report
  as "no audio" rather than failing the session.
* **Playback:** Opus through WebCodecs `AudioDecoder` into a WebAudio
  graph. The MSE fallback path (Firefox for Android) gets Opus muxed into
  fragmented MP4, the same shape the video fallback already uses.
* **Keeping it in sync.** Frames already carry a capture timestamp; audio
  packets get a timestamp from the same clock, the player holds a small
  jitter buffer (60–100 ms) and slews video presentation to the audio
  clock, which is the one a listener notices drifting. A **prefer latency /
  prefer sync** toggle, because interactive control wants the buffer as
  small as it can be and watching something wants it stable.
* **Silence costs nothing.** Loopback hands over silence rather than
  stopping, so the helper detects it and sends a gap marker instead of
  packets; a quiet machine uses no audio bandwidth at all.
* **One direction only.** Viewer microphone → machine speakers would need a
  virtual audio *device* on the machine, which means a signed kernel-mode
  driver and an install story far heavier than the rest of the system. Out
  of scope deliberately, not forgotten.
* Gated as part of watching (so **view** is enough), switchable off per
  machine with `audio.enabled`, with a device picker when the machine has
  several render endpoints, and muteable client-side. The **dev** role has
  no stream, so no audio.
