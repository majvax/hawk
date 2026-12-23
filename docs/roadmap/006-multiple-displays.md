# Multiple displays

Today capture takes one output. A machine with two or three screens should
let the viewer choose, or see them all.

**Built so far:** the machine lists its displays and reports changes, a
viewer with control picks one, or all of them in one picture, from a
to-scale layout without the session restarting, pointer input names its display, hot-plug and mode changes are
followed live, rotated screens arrive upright (the GPU's video processor
turns them), and `displays.shareable` is `all` or `primary`. One stream
is shared, so everyone watching sees the same display.

**Not built:** DPI and refresh rate in the list, and two viewers on
different screens at once.

The design:

* The service enumerates DXGI adapters and outputs and reports each one's
  geometry, origin in the virtual desktop, rotation, DPI and refresh rate.
  The dashboard shows a to-scale layout of the screens; the viewer clicks
  one, or picks **All displays** for a stitched virtual-desktop capture.
* One `IDXGIOutputDuplication` and one encoder per selected output;
  switching displays doesn't restart the session, and two viewers can watch
  different screens of the same machine at once.
* **Input has to carry the display.** Pointer positions are a fraction of a
  monitor, which is only unambiguous once the message says *which* monitor;
  the helper maps it through that output's origin into absolute
  virtual-desktop coordinates. Without this, a second monitor puts the
  cursor on the first one.
* Hot-plug, resolution changes, rotation and a laptop lid closing all
  invalidate a duplication (`DXGI_ERROR_ACCESS_LOST`); the helper
  re-enumerates and re-duplicates, and the dashboard's layout updates live
  rather than freezing on a screen that no longer exists.
* `displays.shareable` in the config keeps a screen private — a second
  monitor that never leaves the room even when the machine is shared.
