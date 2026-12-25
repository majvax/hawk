//! On Linux, the unwinder is linked in.
//!
//! Flutter's library exports parts of its own (LLVM's), which the system's
//! loader would hand to ours in place of libgcc's, for those parts only. The
//! two don't mix: the first error to look at its call stack would crash the
//! app.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo:rustc-link-arg-cdylib=-Wl,--whole-archive,-l:libgcc_eh.a,--no-whole-archive");
    }
}
