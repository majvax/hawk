//! What Linux and Windows do each in their own way: Ctrl+C, a window that
//! changes size, keys as they're typed, and files for this user alone.

#[cfg(unix)]
#[path = "system/unix.rs"]
mod here;
#[cfg(windows)]
#[path = "system/windows.rs"]
mod here;

pub use here::*;
