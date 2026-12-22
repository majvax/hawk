# Machine analytics

*Status: built: history on the machine, not the relay.*

Built as the **Analytics** and **Processes** tabs, with one change from the
plan below: the history stays **on the machine** (one point a second for an
hour, one a minute for `history_days`, in `ProgramData\HawkService\metrics`)
and reaches the dashboard over the end-to-end encrypted session, so the relay
sees none of it. Who may read it is a signed `analytics=1` in the owner's
grant, which the machine checks. Not built yet: temperatures, the relay-side
alerts below (they'd need the relay to see the numbers), sparklines in the
machine list, and ending a process. The original plan:

The dashboard knows whether a machine is online and nothing else about it.
The service already holds an authenticated control channel; sampling the
machine's health over it is nearly free and useful exactly when the screen
stream isn't running.

* **What's sampled:** CPU (total and per-core, plus package temperature
  where it's readable), memory (used/available/committed), per-volume disk
  space and I/O throughput, GPU (utilisation, VRAM, temperature — D3DKMT
  counters as the portable floor, NVML/ADL where the vendor runtime is
  present), network throughput per adapter, uptime, battery, and the top
  few processes by CPU and working set.
* **Rates:** ~1 Hz while someone has the machine's page open, one sample
  every 10–30 s otherwise. Kilobytes a minute, so it stays on while nobody
  is watching the screen — which is the point.
* **Retention:** a ring buffer on the machine covers a stream gap; the
  relay keeps a downsampled history in SQLite (1 s for an hour, 1 min for a
  week, 5 min for a few months) so the charts have a past without the
  database growing without bound. Retention and sampling are config, and
  telemetry can be switched off per machine.
* **Charts:** sparklines in the machine list, a full panel per machine —
  time series for CPU/RAM/GPU/network, a filled gauge per volume, the
  process table beside them. Same accent colour and light/dark treatment as
  the rest of the dashboard, no chart junk, and readable at a glance on a
  phone.
* **Alerts** fall out of this almost for free: disk nearly full, a machine
  that has stopped reporting, sustained load, a thermal ceiling.
