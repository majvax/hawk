# ghostty-web for the terminal

[ghostty-web](https://github.com/coder/ghostty-web) is Ghostty's terminal
engine compiled to WebAssembly, behind an API close to that of xterm.js,
which draws the shells today. Trying it is mostly a change of import in
`dashboard/src/pages/ShellPanel.tsx`.

Compared on 2026-12-23, in Edge on an RTX 3090, against its preview build
`0.4.0-next.56`, at 120 × 40:

| | xterm.js 5.5 (today) | xterm.js + WebGL | ghostty-web |
|---|---|---|---|
| Plain text | 57 MB/s | 59 MB/s | 150–170 MB/s |
| 16 colours | 42 MB/s | 47 MB/s | 69 MB/s |
| A random 24-bit colour per word | 43 MB/s | 13 MB/s | 73 MB/s |
| CPU per full-screen redraw | 4.2 ms | 1.4 ms | 9 ms |

* **For it.** Faster on bulk output, joined emoji and skin tones drawn right,
  Hindi drawn better.
* **Against it.** Twice the CPU when a full-screen program redraws, which is
  what Claude Code and Vim do all day. The stable release, 0.4.0, crashes
  within 40 KB of joined emoji (👩‍💻); the preview didn't. Neither draws
  ligatures (`=>`) or joins Arabic letters.
* **The speed wouldn't show as things are.** It confirms a write on the next
  frame, so the 256 KB a shell may have unacknowledged holds it to about
  15 MB/s. Switching means a larger window, or confirming sooner.

So it stays xterm.js for now. Look again when a stable release has the crash
fixed, and at the
[WebGL renderer](https://github.com/coder/ghostty-web/issues/155) proposed
for it, which would go at the redraw cost. Check again then: Shift+Enter
(`dashboard/src/shell/shiftEnter.ts`), accents and input methods, replaying a
shell's past, and the size of the download (0.4.0 is about 1.1 MB before
compression).

Native libghostty is a separate question, for a terminal outside the
browser. It wasn't measured.
