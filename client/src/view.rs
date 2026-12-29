//! A view of one machine, from the socket's events: feed it what arrives,
//! send what it gives back, and take the decrypted frames.

use std::collections::VecDeque;

use bytes::Bytes;
use serde::Deserialize;

use crate::account::Identity;
use crate::fleet::Permissions;
use crate::protocol::{Answer, Command, Display, Event, InputEvent, PowerAction};
use crate::session::{Frame, Message, Reply, Request, SessionError, ViewSession};
use crate::trust::TrustedMachine;

/// Frames held while the machine's answer is on its way: the first is
/// usually the keyframe decoding has to start from.
const MAX_WAITING_FRAMES: usize = 240;

/// The first byte of a clipboard message.
const CLIPBOARD_SET: u8 = 1;
const CLIPBOARD_GET: u8 = 2;
const CLIPBOARD_TEXT: u8 = 3;
const CLIPBOARD_PUSH: u8 = 4;

/// The first byte of the answers to Ctrl+Alt+Del and to ending a process.
const DONE: u8 = 1;
const FAILED: u8 = 2;

/// What an event meant for this view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Update {
    /// The machine accepted, and its answer holds up.
    Accepted { permissions: Permissions, answer: Answer },
    /// The machine or its config said no.
    Rejected(String),
    /// Whether input, files and shells get through. When they don't, step
    /// up ([`crate::api::Api::step_up`]) and send [`Command::elevate`].
    Elevated(bool),
    /// The machine dropped off. Start a new view when it's back.
    Ended,
    /// `pushed` for a copy made on the machine, otherwise the text asked for.
    Clipboard { text: String, pushed: bool },
    /// Something on a channel with headers.
    Message(Reply, Message),
    /// Ctrl+Alt+Del was pressed, or why not.
    Sas(Result<(), String>),
    ProcessEnded(ProcessEnded),
    Quality { preset: String, bitrate: u32, fps: u32 },
    /// The machine's displays, and the one the stream shows.
    Displays { displays: Vec<Display>, current: String },
    Pong(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct ProcessEnded {
    #[serde(skip)]
    pub ended: bool,
    pub pid: u32,
    pub started: i64,
    pub name: String,
    /// Why not, when it wasn't.
    pub error: String,
}

pub struct View {
    session: ViewSession,
    waiting: VecDeque<Bytes>,
    /// The display the stream shows, once the machine has said.
    display: Option<String>,
}

impl View {
    /// Also gives the command that asks the machine for it.
    pub fn start(identity: &Identity, machine: TrustedMachine) -> (Self, Command) {
        let session = ViewSession::start(identity, machine);
        let command = Command::start_view(session.machine_id(), session.join().clone());
        (Self { session, waiting: VecDeque::new(), display: None }, command)
    }

    /// Only for how the machine is doing ([`Request::Metrics`]).
    pub fn start_numbers(identity: &Identity, machine: TrustedMachine) -> (Self, Command) {
        let (view, _) = Self::start(identity, machine);
        let command = Command::start_numbers(view.machine_id(), view.session.join().clone());
        (view, command)
    }

    pub fn machine_id(&self) -> &str {
        self.session.machine_id()
    }

    /// None until the machine accepts.
    pub fn permissions(&self) -> Option<&Permissions> {
        self.session.permissions()
    }

    /// None for events about other machines, and for anything that doesn't
    /// open. An error means the machine's answer doesn't hold up: stop.
    pub fn on_event(&mut self, event: &Event) -> Result<Option<Update>, SessionError> {
        let session = &mut self.session;
        let ours = |machine: &str| machine == session.machine_id();
        Ok(match event {
            // One to a view of the same machine that this one took over from.
            Event::ViewAccepted { device_id, answer } if ours(device_id) && !session.is_answered_by(answer) => None,
            Event::ViewAccepted { device_id, answer } if ours(device_id) => {
                let permissions = session.accept(answer)?;
                Some(Update::Accepted { permissions, answer: answer.clone() })
            }
            Event::StreamKey { device_id, wrapped_key } if ours(device_id) => {
                session.add_stream_key(wrapped_key)?;
                None
            }
            Event::ViewRejected { device_id, reason } if ours(device_id) => Some(Update::Rejected(reason.clone())),
            Event::CaptureEnded { device_id } if ours(device_id) => Some(Update::Ended),
            Event::Elevation { device_id, elevated } if ours(device_id) => Some(Update::Elevated(*elevated)),
            Event::Pong { device_id, nonce } if ours(device_id) => Some(Update::Pong(nonce.clone())),
            Event::Quality { device_id, preset, bitrate, fps } if ours(device_id) => {
                Some(Update::Quality { preset: preset.clone(), bitrate: *bitrate, fps: *fps })
            }
            Event::Displays { device_id, displays, current } if ours(device_id) => {
                self.display = Some(current.clone());
                Some(Update::Displays { displays: displays.clone(), current: current.clone() })
            }
            Event::Clipboard { device_id, sealed } if ours(device_id) => clipboard(session, sealed),
            Event::Sas { device_id, sealed } if ours(device_id) => sas(session, sealed),
            Event::EndProcess { device_id, sealed } if ours(device_id) => process_ended(session, sealed),
            Event::ClipboardImage { device_id, sealed } if ours(device_id) => message(session, Reply::ClipboardImage, sealed),
            Event::ClipboardImageReply { device_id, sealed } if ours(device_id) => {
                message(session, Reply::ClipboardImageReply, sealed)
            }
            Event::File { device_id, sealed } if ours(device_id) => message(session, Reply::File, sealed),
            Event::Shell { device_id, sealed } if ours(device_id) => message(session, Reply::Shell, sealed),
            Event::Metrics { device_id, sealed } if ours(device_id) => message(session, Reply::Metrics, sealed),
            Event::Audio { device_id, sealed } if ours(device_id) => message(session, Reply::Audio, sealed),
            Event::Config { device_id, sealed } if ours(device_id) => message(session, Reply::Config, sealed),
            _ => None,
        })
    }

    /// Takes a frame off the socket. Then call [`View::next_frame`] until
    /// there's none, here and after [`Update::Accepted`].
    pub fn on_frame(&mut self, frame: Bytes) {
        if self.waiting.len() < MAX_WAITING_FRAMES {
            self.waiting.push_back(frame);
        }
    }

    pub fn next_frame(&mut self) -> Option<Frame> {
        self.permissions()?;
        while let Some(frame) = self.waiting.pop_front() {
            if let Some(frame) = self.session.open_frame(&frame) {
                return Some(frame);
            }
        }
        None
    }

    /// Everything the machine is asked for goes through here. Send the
    /// commands in the order they were made.
    pub fn request(&mut self, request: Request, plain: &[u8]) -> Result<Command, SessionError> {
        let sealed = self.session.seal(request, plain)?;
        Ok(Command::sealed(request.kind(), self.machine_id(), sealed))
    }

    /// The same on a channel with headers.
    pub fn message(
        &mut self,
        request: Request,
        op: u8,
        header: &impl serde::Serialize,
        data: &[u8],
    ) -> Result<Command, SessionError> {
        let sealed = self.session.seal_message(request, op, header, data)?;
        Ok(Command::sealed(request.kind(), self.machine_id(), sealed))
    }

    pub fn input(&mut self, event: &InputEvent) -> Result<Command, SessionError> {
        let json = serde_json::to_vec(&event.aimed_at(self.display.as_deref())).expect("input events are plain data");
        self.request(Request::Input, &json)
    }

    pub fn power(&mut self, action: PowerAction) -> Result<Command, SessionError> {
        self.request(Request::Power, &[action as u8])
    }

    /// The display the stream shows, which positions are on; empty until the
    /// machine has said.
    pub fn display(&self) -> &str {
        self.display.as_deref().unwrap_or_default()
    }

    /// Shows another of the machine's displays, or with `all` every one in one
    /// picture, to everyone watching.
    /// Answered with [`Update::Displays`]. Takes control.
    pub fn select_display(&mut self, id: &str) -> Result<Command, SessionError> {
        self.request(Request::Display, id.as_bytes())
    }

    /// Presses Ctrl+Alt+Del. Answered with [`Update::Sas`].
    pub fn send_sas(&mut self) -> Result<Command, SessionError> {
        self.request(Request::Sas, &[])
    }

    pub fn paste(&mut self, text: &str) -> Result<Command, SessionError> {
        self.request(Request::Clipboard, &[&[CLIPBOARD_SET], text.as_bytes()].concat())
    }

    /// Answered with [`Update::Clipboard`].
    pub fn read_clipboard(&mut self) -> Result<Command, SessionError> {
        self.request(Request::Clipboard, &[CLIPBOARD_GET])
    }

    pub fn stop(self) -> Command {
        Command::stop_view(self.machine_id())
    }
}

fn message(session: &mut ViewSession, reply: Reply, sealed: &str) -> Option<Update> {
    session.open_message(reply, sealed).map(|message| Update::Message(reply, message))
}

fn clipboard(session: &mut ViewSession, sealed: &str) -> Option<Update> {
    let plain = session.open(Reply::Clipboard, sealed)?;
    let (&op, text) = plain.split_first()?;
    matches!(op, CLIPBOARD_TEXT | CLIPBOARD_PUSH)
        .then(|| Update::Clipboard { text: String::from_utf8_lossy(text).into_owned(), pushed: op == CLIPBOARD_PUSH })
}

fn sas(session: &mut ViewSession, sealed: &str) -> Option<Update> {
    let plain = session.open(Reply::Sas, sealed)?;
    match plain.split_first()? {
        (&DONE, _) => Some(Update::Sas(Ok(()))),
        (&FAILED, error) => Some(Update::Sas(Err(String::from_utf8_lossy(error).into_owned()))),
        _ => None,
    }
}

fn process_ended(session: &mut ViewSession, sealed: &str) -> Option<Update> {
    let plain = session.open(Reply::EndProcess, sealed)?;
    let (&op, body) = plain.split_first()?;
    let answer: ProcessEnded = serde_json::from_slice(body).ok()?;
    matches!(op, DONE | FAILED).then(|| Update::ProcessEnded(ProcessEnded { ended: op == DONE, ..answer }))
}
