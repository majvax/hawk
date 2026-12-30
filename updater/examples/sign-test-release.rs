//! Signs a file with a key made for this run, and prints the public key. For test
//! releases only (scripts/release/test-release.sh): the private key is never kept.

use std::io::Cursor;

fn main() {
    let path = std::env::args().nth(1).expect("which file to sign");
    let keys = minisign::KeyPair::generate_unencrypted_keypair().expect("a new key");
    let body = std::fs::read(&path).expect("the file");
    let signature = minisign::sign(Some(&keys.pk), &keys.sk, Cursor::new(&body), Some("a test release"), None)
        .expect("a signature");
    std::fs::write(format!("{path}.minisig"), signature.to_string()).expect("the signature's file");
    println!("{}", keys.pk.to_base64());
}
