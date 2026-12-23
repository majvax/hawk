# Session audit log

*Status: events and sign-in alerts built; recordings open.*

**Built:** the relay records events (sign-ins and failures, views with
their length and traffic, the first shell/file/picture use per view, power,
Ctrl+Alt+Del, processes ended, config changes, shares, enrollments, account changes) with
the account and the client address, in `audit_events`, kept
`HAWK_AUDIT_RETENTION_DAYS` (90 by default). Owners see their machines'
Activity, everyone their own account's, the admin everything. Because of
end-to-end encryption the relay sees a shell or file *channel* in use, not
individual shells or transfers, so those are one row per view. A sign-in
from a new address or browser alerts the account, in the dashboard and by
email. Still open: recordings, below.

One page per machine answering "who did what on this, and when" — every
view (start, stop, duration), control grab and release, shell session,
file transfer, clipboard pull, config change, power action, and every
*refused* attempt, each with the account and the resolved client address.
The data mostly already passes through the relay; what's missing is a
durable table and a UI.

The open questions are retention and recording. A line per event is small
and can be kept for months; recording a **dev** shell's input and output,
or a session's video, is a different proposition — it's the most sensitive
data in the system, it has to live somewhere, and "somewhere" is either the
relay (which is otherwise trusted with nothing but ciphertext, and should
stay that way) or the machine itself (where the person being audited can
delete it). The likely answer is events on the relay, optional recordings
on the machine with a retention cap, and no pretence that recordings are
tamper-proof. Worth building because it's what an owner actually wants the
day after sharing a machine with someone, and because it pairs with
alerting: *someone signed into your machine at 03:12 from an address you've
never used.*
