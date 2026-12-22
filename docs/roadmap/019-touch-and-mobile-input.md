# Touch and mobile input

*Status: built for the browser.*

Done for the browser: fingers on the live view have their own mapping
(`touchGestures.ts`) instead of the mouse handler's, in two modes. In
*trackpad* mode a drag moves the pointer relatively, with acceleration,
which is what makes a small target on a 1440p screen hittable through a
6-inch window; in *direct* mode the finger is the pointer. A pinch zooms
the picture client-side (no extra bandwidth), and the phone's keyboard
types through a hidden text box whose changes are replayed on the
machine, with a sticky row for `Esc`, `Tab`, the arrows and the
modifiers.

The layout question that kept this out of the plan is answered by not
asking it: typed text travels as characters (a `text` input event) and the
machine types them with `KEYEVENTF_UNICODE`, so AZERTY, QWERTZ or any IME
comes out as typed. Named keys (Enter, Tab, Backspace, the arrows) are
sent as physical keys. A shortcut made with the sticky modifiers goes as a
*chord* (modifiers and one character), and the machine presses the key
that types that character in the layout of the window in front
(`VkKeyScanEx`), since an app reacts to `Ctrl+C` as a key, not as a
character: `Ctrl` then `a` is `Ctrl+A` on AZERTY too. A Tauri build for iOS
and Android is a separate decision again (store review, background
limits).
