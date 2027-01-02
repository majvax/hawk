//! Pictures to and from the clipboard, as PNG. One is far larger than text, so
//! it goes in chunks on a channel of its own, with a few under way at a time:
//! nothing else waits for long behind it.
//!
//! The messages and limits are agent/windows/service/clipboard_images.hpp's:
//! change them together.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};
use tokio::time::Instant;

use crate::hub::{Channel, Message};
use crate::screen::clipboard::{MOST_PICTURE, fits, png_size};
use crate::shells::Reply;

pub mod op {
    /// This viewer can take them.
    pub const HELLO: u8 = 1;
    pub const ACK: u8 = 2;
    pub const CANCEL: u8 = 3;
    pub const CHUNK: u8 = 4;

    pub const IMAGE: u8 = 17;
    /// One too large to send.
    pub const SKIPPED: u8 = 18;
    pub const PROGRESS: u8 = 19;
    /// It's on the clipboard.
    pub const DONE: u8 = 20;
    pub const ERROR: u8 = 21;
}

type Png = Arc<[u8]>;

const CHUNK: usize = 64 * 1024;
const WINDOW: usize = 4 * CHUNK;
const SEND_PATIENCE: Duration = Duration::from_secs(20);
const RECEIVE_PATIENCE: Duration = Duration::from_secs(30);

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Header {
    id: String,
    offset: usize,
    size: usize,
    received: usize,
}

impl Header {
    fn of(message: &Message) -> Option<Self> {
        let header: Self = serde_json::from_slice(&message.header).ok()?;
        let good = (1..=40).contains(&header.id.len()) && header.id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-');
        good.then_some(header)
    }
}

/// On its way to a viewer.
struct Outgoing {
    id: String,
    png: Png,
    pushed: bool,
    sent: usize,
    acked: usize,
    heard: Instant,
}

/// On its way from one.
struct Incoming {
    id: String,
    size: usize,
    png: Vec<u8>,
    heard: Instant,
}

#[derive(Default)]
pub struct Pictures {
    outgoing: HashMap<u64, Outgoing>,
    incoming: HashMap<u64, Incoming>,
    last: u64,
}

fn reply(viewer: u64, op: u8, header: &Value) -> Reply {
    (viewer, Message { op, header: header.to_string().into_bytes(), data: Vec::new() })
}

/// What a message of this kind goes on: the small ones aren't to be dropped.
pub fn channel(message: &Message) -> Channel {
    if message.op == op::IMAGE { Channel::Picture } else { Channel::PictureReply }
}

pub fn skipped(viewer: u64, pushed: bool) -> Reply {
    reply(viewer, op::SKIPPED, &json!({ "pushed": pushed }))
}

pub fn done(viewer: u64, id: &str) -> Reply {
    reply(viewer, op::DONE, &json!({ "id": id }))
}

pub fn refused(viewer: u64, id: &str, why: &str) -> Reply {
    tracing::info!("viewer {viewer}'s picture was refused: {why}");
    reply(viewer, op::ERROR, &json!({ "id": id, "message": why }))
}

impl Pictures {
    /// Its start. A newer one replaces one still on its way.
    pub fn send(&mut self, viewer: u64, png: Png, pushed: bool) -> Vec<Reply> {
        self.last += 1;
        let (id, heard) = (self.last.to_string(), Instant::now());
        self.outgoing.insert(viewer, Outgoing { id, png, pushed, sent: 0, acked: 0, heard });
        self.more(viewer)
    }

    fn more(&mut self, viewer: u64) -> Vec<Reply> {
        let Some(picture) = self.outgoing.get_mut(&viewer) else { return Vec::new() };
        let (size, mut chunks) = (picture.png.len(), Vec::new());
        while picture.sent < size && picture.sent - picture.acked < WINDOW {
            let data = picture.png[picture.sent..size.min(picture.sent + CHUNK)].to_vec();
            let header = json!({ "id": picture.id, "offset": picture.sent, "size": size, "pushed": picture.pushed });
            picture.sent += data.len();
            chunks.push((viewer, Message { op: op::IMAGE, header: header.to_string().into_bytes(), data }));
        }
        chunks
    }

    /// An ack or a cancel, and what follows from it.
    pub fn on_answer(&mut self, viewer: u64, message: &Message) -> Vec<Reply> {
        let Some(header) = Header::of(message) else { return Vec::new() };
        if message.op == op::CANCEL {
            self.outgoing.remove(&viewer).filter(|picture| picture.id != header.id).map(|other| self.outgoing.insert(viewer, other));
            self.forget(viewer, &header.id);
            return Vec::new();
        }
        let Some(picture) = self.outgoing.get_mut(&viewer).filter(|picture| picture.id == header.id) else {
            return Vec::new();
        };
        picture.acked = header.received.clamp(picture.acked, picture.sent);
        picture.heard = Instant::now();
        if picture.acked == picture.png.len() {
            self.outgoing.remove(&viewer);
        }
        self.more(viewer)
    }

    /// Drops the paste of that name, and no other.
    fn forget(&mut self, viewer: u64, id: &str) {
        if self.incoming.get(&viewer).is_some_and(|picture| picture.id == id) {
            self.incoming.remove(&viewer);
        }
    }

    /// More of one that's being pasted: what to answer, and the whole of it,
    /// with its name, once it's here. `refusal` is why this viewer may not.
    pub fn receive(
        &mut self,
        viewer: u64,
        message: Message,
        refusal: Option<&str>,
    ) -> (Option<Reply>, Option<(String, Png)>) {
        let Some(header) = Header::of(&message).filter(|_| message.op == op::CHUNK) else { return (None, None) };
        match self.add(viewer, &header, &message.data, refusal) {
            Ok(None) => (None, None),
            Ok(Some((received, whole))) => {
                let progress = reply(viewer, op::PROGRESS, &json!({ "id": header.id, "received": received }));
                (Some(progress), whole.map(|png| (header.id, png)))
            }
            Err(why) => {
                self.forget(viewer, &header.id);
                (Some(refused(viewer, &header.id, &why)), None)
            }
        }
    }

    /// How much of it is here now, and all of it if that's everything. None for
    /// what's left of one that was replaced.
    fn add(
        &mut self,
        viewer: u64,
        header: &Header,
        data: &[u8],
        refusal: Option<&str>,
    ) -> Result<Option<(usize, Option<Png>)>, String> {
        if let Some(why) = refusal {
            return Err(why.to_owned());
        }
        if header.offset == 0 {
            if !(1..=MOST_PICTURE).contains(&header.size) {
                return Err(format!("that's more than the {} MB of PNG the machine takes", MOST_PICTURE >> 20));
            }
            let new = Incoming { id: header.id.clone(), size: header.size, png: Vec::new(), heard: Instant::now() };
            self.incoming.insert(viewer, new);
        }
        let missing = || "parts of the picture went missing; paste it again".to_owned();
        let picture = self.incoming.get_mut(&viewer).ok_or_else(missing)?;
        if picture.id != header.id {
            return Ok(None);
        }
        if picture.size != header.size || picture.png.len() != header.offset || data.len() > header.size - header.offset {
            return Err(missing());
        }
        picture.png.extend_from_slice(data);
        picture.heard = Instant::now();
        let received = picture.png.len();
        if received < picture.size {
            return Ok(Some((received, None)));
        }
        let png = self.incoming.remove(&viewer).expect("it's there").png;
        match png_size(&png) {
            None => Err("that isn't a PNG".to_owned()),
            Some((width, height)) if !fits((width, height)) => {
                Err(format!("a {width}x{height} picture is larger than the machine takes"))
            }
            Some(_) => Ok(Some((received, Some(png.into())))),
        }
    }

    /// Gives up on those who stopped answering or sending.
    pub fn tick(&mut self) {
        self.outgoing.retain(|_, picture| picture.heard.elapsed() < SEND_PATIENCE);
        self.incoming.retain(|_, picture| picture.heard.elapsed() < RECEIVE_PATIENCE);
    }

    pub fn drop_viewer(&mut self, viewer: u64) {
        self.outgoing.remove(&viewer);
        self.incoming.remove(&viewer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::clipboard::tests::png;

    fn message(op: u8, header: &Value, data: &[u8]) -> Message {
        Message { op, header: header.to_string().into_bytes(), data: data.to_vec() }
    }

    fn header(reply: &Message) -> Value {
        serde_json::from_slice(&reply.header).unwrap()
    }

    #[test]
    fn only_a_few_chunks_are_under_way() {
        let mut pictures = Pictures::default();
        let whole: Png = png(9, 9, 5 * CHUNK + 1).into();
        let first = pictures.send(3, Arc::clone(&whole), true);
        assert_eq!(first.len(), 4);
        assert_eq!(header(&first[3].1), json!({ "id": "1", "offset": 3 * CHUNK, "size": whole.len(), "pushed": true }));
        let ack = |id: &str, received: usize| message(op::ACK, &json!({ "id": id, "received": received }), &[]);
        assert!(pictures.on_answer(3, &ack("9", CHUNK)).is_empty() && pictures.on_answer(4, &ack("1", CHUNK)).is_empty());
        let next = pictures.on_answer(3, &ack("1", CHUNK));
        let last = pictures.on_answer(3, &ack("1", 5 * CHUNK));
        assert_eq!((next.len(), last.len(), last[0].1.data.len()), (1, 1, 1));
        let got: Vec<u8> = [first, next, last].concat().into_iter().flat_map(|(_, chunk)| chunk.data).collect();
        assert_eq!(got, whole[..]);
        assert!(pictures.on_answer(3, &ack("1", whole.len())).is_empty() && pictures.outgoing.is_empty());

        // A newer one goes instead, and can be told to stop.
        pictures.send(3, Arc::clone(&whole), false);
        pictures.send(3, whole, false);
        let cancel = |id: &str| message(op::CANCEL, &json!({ "id": id }), &[]);
        pictures.on_answer(3, &cancel("2"));
        assert_eq!(pictures.outgoing.len(), 1);
        pictures.on_answer(3, &cancel("3"));
        assert!(pictures.outgoing.is_empty());
    }

    #[test]
    fn one_that_is_pasted_arrives_whole_or_is_refused() {
        let mut pictures = Pictures::default();
        let whole = png(640, 480, CHUNK + 5);
        let chunk = |id: &str, offset: usize, size: usize, data: &[u8]| {
            message(op::CHUNK, &json!({ "id": id, "offset": offset, "size": size }), data)
        };
        let (answer, got) = pictures.receive(1, chunk("a", 0, whole.len(), &whole[..CHUNK]), None);
        assert_eq!((header(&answer.unwrap().1), got), (json!({ "id": "a", "received": CHUNK }), None));
        let (_, got) = pictures.receive(1, chunk("a", CHUNK, whole.len(), &whole[CHUNK..]), None);
        assert_eq!(got, Some(("a".to_owned(), whole.clone().into())));

        let mut refused = |message: Message, refusal| {
            let (answer, got) = pictures.receive(1, message, refusal);
            let answer = answer.unwrap().1;
            assert!(got.is_none() && answer.op == op::ERROR, "{answer:?}");
            header(&answer)["message"].as_str().unwrap().to_owned()
        };
        assert!(refused(chunk("b", CHUNK, whole.len(), b"x"), None).contains("went missing"));
        assert!(refused(chunk("b", 0, MOST_PICTURE + 1, b"x"), None).contains("8 MB"));
        assert!(refused(chunk("b", 0, 0, b""), None).contains("8 MB"));
        assert!(refused(chunk("b", 0, 3, b"four"), None).contains("went missing"));
        assert!(refused(chunk("b", 0, 30, &[1; 30]), None).contains("isn't a PNG"));
        assert!(refused(chunk("b", 0, 30, &png(9000, 9000, 30)), None).contains("9000x9000"));
        assert_eq!(refused(chunk("b", 0, 30, &png(9, 9, 30)), Some("no")), "no");

        // One replaced by another leaves that one be.
        pictures.receive(1, chunk("c", 0, 30, &png(9, 9, 25)), None);
        assert_eq!(pictures.receive(1, chunk("b", 25, 30, b"x"), None), (None, None));
        assert!(pictures.receive(1, chunk("c", 25, 30, &[7; 5]), None).1.is_some());
        assert_eq!(pictures.receive(1, chunk("../c", 0, 30, b"x"), None), (None, None));
    }
}
