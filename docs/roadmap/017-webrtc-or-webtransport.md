# WebRTC or WebTransport for the stream

Video rides WebSockets, which means TCP, which means a single lost packet
stalls every frame queued behind it while it's retransmitted — on a clean
link this never shows, and on hotel Wi-Fi or mobile data it's the whole
experience. A datagram transport (WebRTC's `RTCDataChannel` in unreliable
mode, or WebTransport over HTTP/3) would drop a late frame instead of
waiting for it, which is what a live stream wants, and brings real
congestion control and receiver feedback with it — the ingredients adaptive
bitrate needs.

The cost is that it's the single largest change in the system. The relay
stops being a byte pipe and becomes an SFU-shaped thing with ICE, DTLS and
SRTP (or raw datagrams it has to pace itself); the outbound-only property
has to be preserved deliberately, with the relay as the only candidate so
no peer-to-peer path and no third-party STUN/TURN sneaks in; and E2EE has
to survive the move, which means SFrame or the equivalent rather than
leaning on DTLS, because the relay must stay unable to read frames.
WebTransport is the cleaner design and the narrower browser support;
WebRTC is uglier and works everywhere, including the Firefox-for-Android
path that currently needs an MSE fallback. Keeping the WebSocket transport
as a fallback is non-negotiable either way, which means two paths to
maintain — the reason this isn't scheduled rather than any doubt that it's
the right destination.
