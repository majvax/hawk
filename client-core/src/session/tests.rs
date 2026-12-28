//! Against tests/vectors.json, which the dashboard's code made.

use std::num::NonZeroU32;

use serde_json::Value;

use super::*;
use crate::account::stretch;
use crate::crypto::fingerprint;
use crate::enrollment::Code;
use crate::results::{Handed, Key, Part};
use crate::waiting::{Mailbox, Order};
use crate::protocol::{InputEvent, Machine, MouseButton, PowerAction};
use crate::trust;

fn vectors() -> Value {
    serde_json::from_str(include_str!("../../tests/vectors.json")).unwrap()
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap()
}

fn list(value: &Value) -> &[Value] {
    value.as_array().unwrap()
}

fn bytes(value: &Value) -> Vec<u8> {
    from_base64(text(value)).unwrap()
}

const REQUESTS: [Request; 16] = [
    Request::Input,
    Request::Clipboard,
    Request::ClipboardImage,
    Request::ClipboardImagePut,
    Request::File,
    Request::Shell,
    Request::Metrics,
    Request::Power,
    Request::AudioDevices,
    Request::AudioSelect,
    Request::ConfigGet,
    Request::ConfigSet,
    Request::Quality,
    Request::Display,
    Request::Sas,
    Request::EndProcess,
];

fn request(kind: &Value) -> Request {
    REQUESTS.into_iter().find(|request| request.kind() == text(kind)).unwrap()
}

fn reply(kind: &Value) -> Reply {
    match text(kind) {
        "clipboard" => Reply::Clipboard,
        "clipboard_image" => Reply::ClipboardImage,
        "clipboard_image_reply" => Reply::ClipboardImageReply,
        "file" => Reply::File,
        "shell" => Reply::Shell,
        "metrics" => Reply::Metrics,
        "audio" => Reply::Audio,
        "config" => Reply::Config,
        "sas" => Reply::Sas,
        "end_process" => Reply::EndProcess,
        other => panic!("no reply called {other}"),
    }
}

/// The vectors' session as it is once accepted. ring won't import an
/// exchange key, so this starts from the secret the exchange came to;
/// tests/relay.rs goes through the exchange itself.
fn keys(view: &Value) -> Keys {
    let join_hash = sha256(text(&view["join"]["statement"]).as_bytes());
    let mut keys = Keys::derive(&bytes(&view["shared"]), &join_hash, Role::Owner);
    keys.add_stream_key(text(&view["answer"]["wrappedKey"])).unwrap();
    keys
}

#[test]
fn the_password_opens_the_dashboards_account() {
    let vectors = vectors();
    let account = &vectors["account"];
    let iterations = NonZeroU32::new(account["iterations"].as_u64().unwrap().try_into().unwrap()).unwrap();
    let stretched = stretch(text(&account["password"]), text(&account["email"]), iterations);
    assert_eq!(stretched.auth_key.as_str(), text(&account["authKey"]));
    let public = bytes(&account["publicKey"]);
    let identity = Identity::unwrap(&stretched, &bytes(&account["wrappedKey"]), &public).unwrap();
    let signed = identity.sign("hello".into());
    assert!(statement::verify(&public, "hello", &signed.signature));
}

#[test]
fn a_script_the_dashboard_saved_opens() {
    let vectors = vectors();
    let (account, saved) = (&vectors["account"], &vectors["saved"]);
    let iterations = NonZeroU32::new(account["iterations"].as_u64().unwrap().try_into().unwrap()).unwrap();
    let stretched = stretch(text(&account["password"]), text(&account["email"]), iterations);
    let identity = Identity::unwrap(&stretched, &bytes(&account["wrappedKey"]), &bytes(&account["publicKey"])).unwrap();
    let (header, script) = crate::saved::open(&identity, text(&saved["id"]), &bytes(&saved["sealed"])).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&header).unwrap(), saved["header"]);
    assert_eq!(script, text(&saved["script"]));
}

#[test]
fn results_open_with_the_key_the_dashboard_handed_out() {
    let vectors = vectors();
    let (saved, account, result) = (&vectors["saved"], &vectors["account"], &vectors["result"]);
    let identity = Identity::from_pkcs8(&bytes(&saved["privateKey"]), &bytes(&account["publicKey"])).unwrap();
    let handed: Handed = serde_json::from_value(result["handed"].clone()).unwrap();
    let run = text(&result["run"]);
    // As the machine has it, and as the account does.
    for key in [handed.key(), Key::unseal(&identity, text(&result["machine"]), &bytes(&handed.sealed.into()))] {
        let key = key.unwrap();
        let about = key.open(run, Part::About, &bytes(&result["sealedAbout"])).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&about).unwrap(), result["about"]);
        let output = key.open(run, Part::Output, &bytes(&result["sealedOutput"])).unwrap();
        assert_eq!(output, text(&result["output"]).as_bytes());
    }
}

#[test]
fn a_script_the_dashboard_left_opens() {
    let vectors = vectors();
    let (machine, waiting) = (&vectors["machine"], &vectors["waiting"]);
    let id = text(&waiting["machine"]);
    let signed = serde_json::from_value(waiting["mailbox"].clone()).unwrap();
    let mailbox = Mailbox::read(id, &bytes(&machine["publicKey"]), &signed).unwrap();
    assert_eq!(mailbox.scripts, ["shell", "powershell"]);

    let signed = serde_json::from_value(waiting.clone()).unwrap();
    let sealed = bytes(&waiting["sealed"]);
    let order = Order::read(id, &signed, &sealed).unwrap();
    assert_eq!((order.viewer.as_str(), order.run.as_str()), (text(&waiting["viewer"]), text(&waiting["run"])));
    assert_eq!(serde_json::json!(order.not_after), waiting["until"]);
    let shared = bytes(&waiting["shared"]);
    let (header, script) = order.open(id, &sealed, &bytes(&waiting["mailboxKey"]), |_| Some(shared)).unwrap();
    let left = &waiting["left"];
    assert_eq!((header.name.as_str(), header.language.as_str()), (text(&left["name"]), text(&left["language"])));
    assert_eq!((header.minutes, header.account.as_deref()), (30, Some("system")));
    assert_eq!(script, text(&left["script"]).as_bytes());

    let (saved, account) = (&vectors["saved"], &vectors["account"]);
    let identity = Identity::from_pkcs8(&bytes(&saved["privateKey"]), &bytes(&account["publicKey"])).unwrap();
    let known = crate::waiting::about(&identity, id, &order.run, text(&waiting["key"]), text(&waiting["about"])).unwrap();
    assert_eq!((&known["name"], &known["until"], &known["state"]), (&left["name"], &waiting["until"], &serde_json::json!("waiting")));
}

#[test]
fn the_dashboards_signatures_hold_up() {
    let vectors = vectors();
    let (machine, view) = (&vectors["machine"], &vectors["view"]);
    assert_eq!(fingerprint(&bytes(&machine["publicKey"])), text(&machine["fingerprint"]));
    let shared: Machine = serde_json::from_value(serde_json::json!({
        "id": machine["id"], "name": "PC", "hostname": "PC", "ownerEmail": "o@example.com", "role": "control",
        "online": true, "publicKey": machine["publicKey"], "ownerPublicKey": machine["ownerPublicKey"],
        "endorsement": machine["endorsement"],
    }))
    .unwrap();
    assert!(trust::check(&Identity::generate(), &shared, None).is_ok());
    let signed = |key: &Value, signed: &Value| {
        statement::verify(&bytes(key), text(&signed["statement"]), text(&signed["signature"]))
    };
    assert!(signed(&machine["ownerPublicKey"], &view["join"]));
    assert!(signed(&machine["publicKey"], &view["answer"]));
}

#[test]
fn frames_open() {
    let vectors = vectors();
    let view = &vectors["view"];
    let keys = keys(view);
    for frame in list(&view["frames"]) {
        let mut raw = bytes(&frame["bytes"]);
        let flags = frame["flags"].as_u64().unwrap();
        assert_eq!(
            keys.open_frame(&raw).unwrap(),
            Frame {
                keyframe: flags & 1 != 0,
                audio: flags & 2 != 0,
                timestamp: frame["timestamp"].as_i64().unwrap(),
                data: text(&frame["text"]).into(),
            }
        );
        // What the relay can read, it still can't change.
        raw[1] ^= 1;
        assert_eq!(keys.open_frame(&raw), None);
        assert_eq!(keys.open_frame(&raw[..FRAME_HEADER_LEN]), None);
    }
}

#[test]
fn pointer_input_names_its_display() {
    let json = |event: &InputEvent, display| serde_json::to_string(&event.aimed_at(display)).unwrap();
    let wheel = InputEvent::Wheel { dx: 0, dy: -120 };
    assert_eq!(json(&wheel, None), serde_json::to_string(&wheel).unwrap());
    assert_eq!(json(&wheel, Some("DISPLAY2")), r#"{"kind":"wheel","dx":0,"dy":-120,"display":"DISPLAY2"}"#);
    let key = InputEvent::Key { code: "KeyA".into(), down: true };
    assert_eq!(json(&key, Some("DISPLAY2")), serde_json::to_string(&key).unwrap());
}

#[test]
fn everything_sent_is_sealed_as_the_dashboard_does() {
    let vectors = vectors();
    let view = &vectors["view"];
    let mut keys = keys(view);
    let events = [
        InputEvent::MouseMove { x: 0.25, y: 0.5 },
        InputEvent::MouseButton { button: MouseButton::Right, down: true },
        InputEvent::Wheel { dx: 0, dy: -120 },
        InputEvent::Key { code: "KeyA".into(), down: false },
        InputEvent::Text { text: "é\"😀".into() },
        InputEvent::Chord { text: "c".into(), modifiers: crate::protocol::MODIFIER_CTRL },
    ];
    assert_eq!(events.len(), list(&view["inputs"]).len());
    for (event, expected) in events.iter().zip(list(&view["inputs"])) {
        let json = serde_json::to_string(event).unwrap();
        assert_eq!(json, text(&expected["json"]));
        assert_eq!(keys.seal(Request::Input, json.as_bytes()), text(&expected["sealed"]));
    }
    for expected in list(&view["requests"]) {
        let sealed = keys.seal(request(&expected["kind"]), text(&expected["text"]).as_bytes());
        assert_eq!(sealed, text(&expected["sealed"]), "{}", expected["kind"]);
    }
    assert_eq!(list(&view["requests"])[2]["text"].as_str().unwrap().as_bytes(), [PowerAction::Restart as u8]);

    let machine = TrustedMachine { id: "machine-1".into(), key: vec![], first_seen_owner: None };
    let mut session = ViewSession::start(&Identity::generate(), machine);
    session.keys = Some(keys);
    for expected in list(&view["messages"]) {
        let op = expected["op"].as_u64().unwrap().try_into().unwrap();
        let sealed = session
            .seal_message(request(&expected["kind"]), op, &expected["header"], text(&expected["text"]).as_bytes())
            .unwrap();
        assert_eq!(sealed, text(&expected["sealed"]), "{}", expected["kind"]);
    }
    let long = "x".repeat(70_000);
    assert_eq!(session.seal_message(Request::File, 1, &long, &[]), Err(SessionError::TooLong));
}

#[test]
fn everything_received_opens_once() {
    let vectors = vectors();
    let view = &vectors["view"];
    let mut keys = keys(view);
    for expected in list(&view["replies"]) {
        let kind = reply(&expected["kind"]);
        assert_eq!(keys.open(kind, text(&expected["sealed"])).unwrap(), text(&expected["text"]).as_bytes());
        assert_eq!(keys.open(kind, text(&expected["sealed"])), None, "a replay of {kind:?}");
    }
    for expected in list(&view["messageReplies"]) {
        let kind = reply(&expected["kind"]);
        // Passed off as something else under the same key, it doesn't open.
        if kind == Reply::ClipboardImageReply {
            assert_eq!(keys.open(Reply::Sas, text(&expected["sealed"])), None);
        }
        let message = Message::parse(&keys.open(kind, text(&expected["sealed"])).unwrap()).unwrap();
        assert_eq!(u64::from(message.op), expected["op"].as_u64().unwrap());
        assert_eq!((message.header, message.data), (expected["header"].clone(), text(&expected["text"]).into()));
    }
}

#[test]
fn only_the_last_stream_keys_are_kept() {
    let mut keys = Keys::derive(&[1; 32], &[2; 32], Role::View);
    for id in 1..=5u32 {
        let wrapped = to_base64(&keys.wrap.seal(&[id.to_be_bytes().as_slice(), &[0; 32]].concat(), b"hawk-stream-key-v1"));
        keys.add_stream_key(&wrapped).unwrap();
    }
    assert_eq!(keys.stream.iter().map(|(id, _)| *id).collect::<Vec<_>>(), [5, 4, 3]);
    let short = to_base64(&keys.wrap.seal(&[0; 35], b"hawk-stream-key-v1"));
    assert_eq!(keys.add_stream_key(&short), Err(SessionError::BadStreamKey));
}

#[test]
fn messages_with_wrong_lengths_are_refused() {
    assert_eq!(Message::parse(&[1, 0]), None);
    assert_eq!(Message::parse(&[1, 0, 9, b'{', b'}']), None);
    assert!(Message::parse(&[1, 0, 2, b'{', b'}']).unwrap().data.is_empty());
}

#[test]
fn a_code_binds_the_same_keys() {
    let vectors = vectors();
    let (enrollment, machine) = (&vectors["enrollment"], &vectors["machine"]);
    let code = Code::parse(text(&enrollment["code"]));
    assert_eq!(code.to_string(), text(&enrollment["code"]));
    assert_eq!(code.hash(), text(&enrollment["hash"]));
    assert_eq!(code.owner_binding(&bytes(&machine["ownerPublicKey"])), text(&enrollment["ownerBinding"]));
    let bound = text(&enrollment["machineBinding"]);
    assert!(code.was_used_by(text(&machine["publicKey"]), bound));
    // Neither another key nor the owner's own proof will do.
    assert!(!code.was_used_by(text(&machine["ownerPublicKey"]), bound));
    assert!(!code.was_used_by(text(&machine["ownerPublicKey"]), text(&enrollment["ownerBinding"])));
}

#[test]
fn sharing_signs_the_same() {
    let vectors = vectors();
    let (share, machine) = (&vectors["share"], text(&vectors["machine"]["id"]));
    let recipient = text(&share["recipient"]);
    let owner = bytes(&vectors["machine"]["ownerPublicKey"]);
    let terms = serde_json::from_value(share["terms"].clone()).unwrap();
    let (grant, revocation) = (text(&share["grant"]["statement"]), text(&share["revocation"]["statement"]));
    assert!(statement::verify(&owner, grant, text(&share["grant"]["signature"])));
    assert!(statement::verify(&owner, revocation, text(&share["revocation"]["signature"])));
    let issued = |text: &str| text.rsplit_once("issued=").unwrap().1.parse().unwrap();
    assert_eq!(statement::grant(machine, recipient, &terms, issued(grant)), grant);
    assert_eq!(statement::revocation(machine, recipient, issued(revocation)), revocation);
    assert_eq!(statement::issued_after(Some(grant), 0), issued(grant) + 1);
}
