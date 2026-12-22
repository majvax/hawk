# Attended access

Right now a share is unattended by design: the viewer connects and watches,
and the machine's user isn't asked. That's correct for your own machine and
wrong for someone else's desk. Attended mode makes a watch request a
*request*: the helper shows a prompt in the interactive session naming who
is asking and what role they'd get, and the stream doesn't start until
someone accepts.

It's the natural companion to the [on-machine indicator](014-on-machine-indicator.md)
already planned (and should share its UI), but it carries the harder
problems. The prompt must be drawn by a process in the session, on the
input desktop, and be unspoofable in both directions — a window a local
program can click for you is not consent, and a prompt that can be covered
by a full-screen game is not a notification. The policy also needs a
defined answer for the cases consent can't cover: nobody signed in, the
machine at the lock screen, the user away from the desk, and the owner's
own access (which shouldn't need asking, or the feature is unusable on your
own PC). A timeout that defaults to *deny*, a per-share "always allow from
this person", and a config switch between unattended, attended and
attended-for-shares-only is roughly the shape.
