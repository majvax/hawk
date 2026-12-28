//! Pictures to and from the machine's clipboard, by the protocol in
//! agent/windows/service/clipboard_images.hpp, as
//! dashboard/src/transfer/clipboardImages.ts does: change them together.
//!
//! A picture is a PNG of up to 8 MB, in chunks on a channel of its own, few of
//! them unacknowledged at a time.

use std::time::{Duration, Instant};

use hawk_client::crypto::random;
use hawk_client::session::{Message, Request};
use serde_json::{Value, json};

use crate::api::AppEvent;

const HELLO: u8 = 1;
const ACK: u8 = 2;
const CANCEL: u8 = 3;
const CHUNK: u8 = 4;
const IMAGE: u8 = 17;
const SKIPPED: u8 = 18;
const PROGRESS: u8 = 19;
const DONE: u8 = 20;
const ERROR: u8 = 21;

/// The machine's limits (agent/windows/common/clipboard_pipe.hpp).
const MOST_BYTES: usize = 8 * 1024 * 1024;
const MOST_SIDE: u32 = 16384;
const MOST_PIXELS: u64 = 7680 * 4320;

const CHUNK_SIZE: usize = 64 * 1024;
/// Not acknowledged yet, at most.
const WINDOW: usize = 4 * CHUNK_SIZE;
/// A paste the machine hasn't confirmed by then is given up on.
const PASTE_WITHIN: Duration = Duration::from_secs(60);

const PNG_START: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

/// Sends a message on one of the two channels: an op, its header and data.
type Send = Box<dyn Fn(Request, u8, Value, Vec<u8>) + std::marker::Send>;

/// Why the machine wouldn't take a picture.
pub fn problem(png: &[u8]) -> Option<String> {
    let number = |at: usize| png.get(at..at + 4).and_then(|bytes| bytes.try_into().ok()).map(u32::from_be_bytes);
    let (Some(width), Some(height), true) = (number(16), number(20), png.starts_with(PNG_START)) else {
        return Some("that isn't a PNG picture".into());
    };
    if png.len() > MOST_BYTES {
        #[allow(clippy::cast_precision_loss)]
        let size = png.len() as f64 / 1024.0 / 1024.0;
        return Some(format!("the picture is {size:.1} MB, and a machine takes 8 MB at most"));
    }
    let fits = |side: u32| (1..=MOST_SIDE).contains(&side);
    let fits = fits(width) && fits(height) && u64::from(width) * u64::from(height) <= MOST_PIXELS;
    (!fits).then(|| format!("the picture is {width}×{height}, and a machine takes 8K at most"))
}

struct Incoming {
    id: String,
    size: usize,
    pushed: bool,
    png: Vec<u8>,
}

struct Pasting {
    id: String,
    png: Vec<u8>,
    /// The next offset to send.
    next: usize,
    /// What the machine has.
    acked: usize,
    until: Instant,
}

/// For one view of a machine that shares pictures with us.
pub struct Pictures {
    send: Send,
    incoming: Option<Incoming>,
    pasting: Option<Pasting>,
}

fn pasted(failure: Option<&str>) -> AppEvent {
    AppEvent::PicturePasted { failure: failure.map(str::to_owned) }
}

impl Pictures {
    /// Tells the machine that we take pictures: it sends none before.
    pub fn start(send: Send) -> Self {
        send(Request::ClipboardImage, HELLO, json!({}), Vec::new());
        Self { send, incoming: None, pasting: None }
    }

    /// Puts a PNG the machine takes ([`problem`]) on its clipboard, instead of
    /// one still on its way. Answered with [`AppEvent::PicturePasted`].
    pub fn paste(&mut self, png: Vec<u8>) {
        if let Some(before) = self.pasting.take() {
            self.cancel(&before.id);
        }
        let id = random::<16>().iter().map(|byte| format!("{byte:02x}")).collect();
        self.pasting = Some(Pasting { id, png, next: 0, acked: 0, until: Instant::now() + PASTE_WITHIN });
        self.pump();
    }

    /// To be called now and then.
    pub fn give_up(&mut self, now: Instant) -> Option<AppEvent> {
        let late = self.pasting.take_if(|pasting| pasting.until <= now)?;
        self.cancel(&late.id);
        Some(pasted(Some("the machine didn't take it in time")))
    }

    /// The view is over.
    pub fn end(self) -> Option<AppEvent> {
        self.pasting.map(|_| pasted(Some("the connection dropped before the picture was there")))
    }

    pub fn handle(&mut self, message: Message) -> Option<AppEvent> {
        let header = &message.header;
        let id = header["id"].as_str().unwrap_or_default();
        let ours = self.pasting.as_ref().is_some_and(|pasting| pasting.id == id);
        match message.op {
            IMAGE => return self.receive(&message),
            SKIPPED => return Some(AppEvent::PictureTooLarge { pushed: header["pushed"] == true }),
            PROGRESS if ours => {
                if let (Some(pasting), Some(received)) = (&mut self.pasting, number(&header["received"])) {
                    pasting.acked = pasting.acked.max(received.min(pasting.next));
                }
                self.pump();
            }
            DONE if ours => {
                self.pasting = None;
                return Some(pasted(None));
            }
            ERROR if ours => {
                self.pasting = None;
                return Some(pasted(Some(header["message"].as_str().unwrap_or("the machine refused it"))));
            }
            _ => {}
        }
        None
    }

    fn receive(&mut self, message: &Message) -> Option<AppEvent> {
        let header = &message.header;
        let id = header["id"].as_str().unwrap_or_default();
        let (offset, size) = (number(&header["offset"])?, number(&header["size"])?);
        if size == 0 || size > MOST_BYTES {
            return None;
        }
        if offset == 0 {
            // A newer picture replaces one still coming.
            let pushed = header["pushed"] == true;
            self.incoming = Some(Incoming { id: id.to_owned(), size, pushed, png: Vec::new() });
        }
        // Anything of another picture is a leftover of one replaced since.
        let incoming = self.incoming.as_mut().filter(|incoming| incoming.id == id && incoming.size == size)?;
        // They come in order, so with one missing it can't be put together.
        if offset != incoming.png.len() || offset + message.data.len() > size {
            self.incoming = None;
            self.cancel(id);
            return None;
        }
        incoming.png.extend_from_slice(&message.data);
        let received = incoming.png.len();
        (self.send)(Request::ClipboardImage, ACK, json!({ "id": id, "received": received }), Vec::new());
        if received < size {
            // One pushed says so once it's here.
            return (offset == 0 && !incoming.pushed).then_some(AppEvent::PictureComing);
        }
        let Incoming { png, pushed, .. } = self.incoming.take()?;
        problem(&png).is_none().then_some(AppEvent::Picture { png, pushed })
    }

    /// Sends chunks while the window has room.
    fn pump(&mut self) {
        let Some(pasting) = &mut self.pasting else { return };
        let size = pasting.png.len();
        while pasting.next < size && pasting.next - pasting.acked < WINDOW {
            let end = size.min(pasting.next + CHUNK_SIZE);
            let header = json!({ "id": pasting.id, "offset": pasting.next, "size": size });
            (self.send)(Request::ClipboardImagePut, CHUNK, header, pasting.png[pasting.next..end].to_vec());
            pasting.next = end;
        }
    }

    fn cancel(&self, id: &str) {
        (self.send)(Request::ClipboardImage, CANCEL, json!({ "id": id }), Vec::new());
    }
}

fn number(value: &Value) -> Option<usize> {
    value.as_u64().and_then(|number| usize::try_from(number).ok())
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, channel};

    use super::*;

    type Sent = Receiver<(Request, u8, Value, Vec<u8>)>;

    fn started() -> (Pictures, Sent) {
        let (tell, sent) = channel();
        let pictures = Pictures::start(Box::new(move |request, op, header, data| {
            tell.send((request, op, header, data)).unwrap();
        }));
        assert_eq!(sent.recv().unwrap().1, HELLO);
        (pictures, sent)
    }

    fn png(width: u32, height: u32, length: usize) -> Vec<u8> {
        let mut png = [PNG_START, &width.to_be_bytes(), &height.to_be_bytes()].concat();
        png.extend((png.len()..length).map(|at| u8::try_from(at % 251).unwrap()));
        png
    }

    fn message(op: u8, header: Value, data: &[u8]) -> Message {
        Message { op, header, data: data.to_vec() }
    }

    #[test]
    fn only_takes_what_the_machine_does() {
        assert_eq!(problem(&png(7680, 4320, 100)), None);
        assert!(problem(b"GIF89a").unwrap().contains("PNG"));
        assert!(problem(&png(10, 10, MOST_BYTES + 1)).unwrap().contains("8.0 MB"));
        for (width, height) in [(0, 10), (16385, 1), (7681, 4320)] {
            assert!(problem(&png(width, height, 100)).unwrap().contains("8K"), "{width}×{height}");
        }
    }

    #[test]
    fn a_picture_is_put_together_from_its_chunks() {
        let (mut pictures, sent) = started();
        let whole = png(20, 10, 2 * CHUNK_SIZE + 5);
        let mut told = Vec::new();
        for (at, chunk) in whole.chunks(CHUNK_SIZE).enumerate() {
            let header = json!({ "id": "a", "offset": at * CHUNK_SIZE, "size": whole.len(), "pushed": false });
            told.extend(pictures.handle(message(IMAGE, header, chunk)));
        }
        assert_eq!(told, [AppEvent::PictureComing, AppEvent::Picture { png: whole.clone(), pushed: false }]);
        let acks: Vec<_> = sent.try_iter().map(|(_, op, header, _)| (op, header["received"].as_u64().unwrap())).collect();
        assert_eq!(acks, [(ACK, 65536), (ACK, 131_072), (ACK, 131_077)]);

        // With a chunk missing it's called off, and the rest ignored.
        let part = |offset: usize| message(IMAGE, json!({ "id": "b", "offset": offset, "size": whole.len() }), &[0; 10]);
        assert_eq!(pictures.handle(part(0)), Some(AppEvent::PictureComing));
        assert_eq!(pictures.handle(part(20)), None);
        assert_eq!(pictures.handle(part(10)), None);
        let ops: Vec<_> = sent.try_iter().map(|(_, op, ..)| op).collect();
        assert_eq!(ops, [ACK, CANCEL]);

        // Neither is more than was said, or what isn't a picture.
        assert_eq!(pictures.handle(message(IMAGE, json!({ "id": "c", "offset": 0, "size": 2 }), b"abc")), None);
        assert_eq!(pictures.handle(message(IMAGE, json!({ "id": "d", "offset": 0, "size": 3 }), b"abc")), None);
        let skipped = pictures.handle(message(SKIPPED, json!({ "pushed": true }), &[]));
        assert_eq!(skipped, Some(AppEvent::PictureTooLarge { pushed: true }));
    }

    #[test]
    fn a_paste_keeps_to_its_window() {
        let (mut pictures, sent) = started();
        let whole = png(20, 10, 6 * CHUNK_SIZE + 5);
        pictures.paste(whole.clone());
        let mut got: Vec<_> = sent.try_iter().collect();
        assert_eq!(got.len(), 4);
        let id = got[0].2["id"].clone();
        pictures.handle(message(PROGRESS, json!({ "id": id, "received": CHUNK_SIZE }), &[]));
        got.extend(sent.try_iter());
        assert_eq!(got.len(), 5);
        // One that says more than was sent doesn't count for more.
        pictures.handle(message(PROGRESS, json!({ "id": id, "received": 99 * CHUNK_SIZE }), &[]));
        got.extend(sent.try_iter());
        assert_eq!(got.len(), 7);
        assert!(got.iter().all(|(request, op, ..)| (*request, *op) == (Request::ClipboardImagePut, CHUNK)));
        assert_eq!(got.into_iter().flat_map(|(.., data)| data).collect::<Vec<_>>(), whole);
        assert_eq!(pictures.handle(message(DONE, json!({ "id": "another" }), &[])), None);
        assert_eq!(pictures.handle(message(DONE, json!({ "id": id }), &[])), Some(pasted(None)));
        assert_eq!(pictures.end(), None);
    }

    #[test]
    fn a_paste_that_fails_says_why() {
        let (mut pictures, sent) = started();
        pictures.paste(png(1, 1, 50));
        let id = sent.recv().unwrap().2["id"].clone();
        let refused = pictures.handle(message(ERROR, json!({ "id": id, "message": "view only" }), &[]));
        assert_eq!(refused, Some(pasted(Some("view only"))));

        pictures.paste(png(1, 1, 50));
        assert_eq!(pictures.give_up(Instant::now()), None);
        assert!(pictures.give_up(Instant::now() + PASTE_WITHIN).is_some());
        assert_eq!(pictures.give_up(Instant::now() + PASTE_WITHIN), None);
        assert_eq!(sent.try_iter().last().unwrap().1, CANCEL);

        pictures.paste(png(1, 1, 50));
        assert!(matches!(pictures.end(), Some(AppEvent::PicturePasted { failure: Some(_) })));
    }
}
