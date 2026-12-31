//! Hearing about alerts with the app closed, for `Listening.kt`: Android runs
//! no Dart then, only a service of the app's, which calls this directly.

use std::sync::{Arc, PoisonError};

use anyhow::{Context, Result, anyhow};
use hawk_client::alerts::{Alerts, Heard};
use hawk_client::api::RelayAddress;
use hawk_client::tls::Pin;
use serde::Deserialize;
use tokio::runtime::Runtime;
use tokio::sync::{Notify, watch};

/// What the app gives the service to keep.
#[derive(Deserialize)]
struct Config {
    relay: String,
    pin: Option<String>,
    token: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ending {
    /// To be told again later, by this phone's service starting anew.
    Pause,
    /// The relay is to forget this phone.
    Leave,
}

pub struct Listener {
    runtime: Runtime,
    alerts: std::sync::Mutex<Alerts>,
    again: Arc<Notify>,
    ending: watch::Sender<Option<Ending>>,
}

impl Listener {
    pub fn new(config: &[u8]) -> Result<Self> {
        let config: Config = serde_json::from_slice(config).context("what was kept to listen with is broken")?;
        let pin = config.pin.as_deref().map(|pin| Pin::parse(pin).ok_or_else(|| anyhow!("that pin isn't valid")));
        let alerts = Alerts::new(RelayAddress::parse(&config.relay)?, pin.transpose()?, config.token);
        let again = alerts.again();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        Ok(Self { runtime, alerts: alerts.into(), again, ending: watch::Sender::new(None) })
    }

    /// Waits for what's next, as JSON; None once it's been ended. Asking says
    /// that the last alert has been shown. For one thread.
    pub fn next(&self) -> Option<String> {
        let mut alerts = self.alerts.lock().unwrap_or_else(PoisonError::into_inner);
        let mut ending = self.ending.subscribe();
        self.runtime.block_on(async {
            let heard = tokio::select! {
                biased;
                Ok(ending) = ending.wait_for(Option::is_some) => Err(*ending),
                heard = alerts.next() => Ok(heard),
            };
            let json = match heard {
                Ok(Heard::Connected(connected)) => serde_json::json!({ "connected": connected }),
                Ok(Heard::Alert(alert)) => serde_json::json!({ "alert": alert }),
                Ok(Heard::Removed) => serde_json::json!({ "removed": true }),
                Err(ending) => {
                    if ending == Some(Ending::Leave) {
                        alerts.leave().await;
                    }
                    return None;
                }
            };
            Some(json.to_string())
        })
    }

    /// The network changed.
    pub fn again(&self) {
        self.again.notify_one();
    }

    pub fn end(&self, leave: bool) {
        self.ending.send_replace(Some(if leave { Ending::Leave } else { Ending::Pause }));
    }
}

/// `Listening`'s native methods. What it holds is a pointer to a [`Listener`],
/// which it frees once, after everything else.
#[cfg(target_os = "android")]
pub(crate) mod java {
    use jni_sys::{JNIEnv, jboolean, jbyteArray, jlong, jobject, jsize};

    use super::Listener;

    /// # Safety
    /// `env` and `array` are valid, for this thread.
    pub(crate) unsafe fn read(env: *mut JNIEnv, array: jbyteArray) -> Vec<u8> {
        // SAFETY: as above, and the array is as long as it says.
        unsafe {
            let length = (**env).GetArrayLength.unwrap()(env, array);
            let mut bytes = vec![0u8; usize::try_from(length).unwrap_or(0)];
            (**env).GetByteArrayRegion.unwrap()(env, array, 0, length, bytes.as_mut_ptr().cast());
            bytes
        }
    }

    /// Null if there's no memory for it.
    ///
    /// # Safety
    /// `env` is valid, for this thread.
    unsafe fn write(env: *mut JNIEnv, bytes: &[u8]) -> jbyteArray {
        let Ok(length) = jsize::try_from(bytes.len()) else { return std::ptr::null_mut() };
        // SAFETY: as above, and the array was made this long.
        unsafe {
            let array = (**env).NewByteArray.unwrap()(env, length);
            if !array.is_null() {
                (**env).SetByteArrayRegion.unwrap()(env, array, 0, length, bytes.as_ptr().cast());
            }
            array
        }
    }

    /// # Safety
    /// `listener` came from `open` and hasn't been freed.
    unsafe fn get<'a>(listener: jlong) -> &'a Listener {
        // SAFETY: as above.
        unsafe { &*(listener as *const Listener) }
    }

    /// Zero if it can't be.
    #[unsafe(no_mangle)]
    unsafe extern "system" fn Java_io_github_majvax_hawk_Listening_open(
        env: *mut JNIEnv,
        _this: jobject,
        config: jbyteArray,
    ) -> jlong {
        // SAFETY: called by the Java runtime, with an array.
        match Listener::new(&unsafe { read(env, config) }) {
            Ok(listener) => Box::into_raw(Box::new(listener)) as jlong,
            Err(error) => {
                log::error!("can't listen for alerts: {error:#}");
                0
            }
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "system" fn Java_io_github_majvax_hawk_Listening_next(
        env: *mut JNIEnv,
        _this: jobject,
        listener: jlong,
    ) -> jbyteArray {
        // SAFETY: called by the Java runtime, before `free`.
        unsafe { get(listener).next().map_or(std::ptr::null_mut(), |json| write(env, json.as_bytes())) }
    }

    #[unsafe(no_mangle)]
    unsafe extern "system" fn Java_io_github_majvax_hawk_Listening_again(
        _env: *mut JNIEnv,
        _this: jobject,
        listener: jlong,
    ) {
        // SAFETY: as in `next`.
        unsafe { get(listener) }.again();
    }

    #[unsafe(no_mangle)]
    unsafe extern "system" fn Java_io_github_majvax_hawk_Listening_end(
        _env: *mut JNIEnv,
        _this: jobject,
        listener: jlong,
        leave: jboolean,
    ) {
        // SAFETY: as in `next`.
        unsafe { get(listener) }.end(leave != 0);
    }

    #[unsafe(no_mangle)]
    unsafe extern "system" fn Java_io_github_majvax_hawk_Listening_free(
        _env: *mut JNIEnv,
        _this: jobject,
        listener: jlong,
    ) {
        // SAFETY: from `open`, and this is the last call with it.
        drop(unsafe { Box::from_raw(listener as *mut Listener) });
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn it_ends_while_the_relay_is_away() {
        let config = br#"{"relay":"https://127.0.0.1:1","pin":null,"token":"abc"}"#;
        let listener = Arc::new(Listener::new(config).unwrap());
        assert_eq!(listener.next().as_deref(), Some(r#"{"connected":false}"#));
        let waiting = Arc::clone(&listener);
        let thread = std::thread::spawn(move || waiting.next());
        std::thread::sleep(Duration::from_millis(100));
        assert!(!thread.is_finished());
        // Trying again is nothing new to say.
        listener.again();
        std::thread::sleep(Duration::from_millis(100));
        assert!(!thread.is_finished());
        listener.end(false);
        assert_eq!(thread.join().unwrap(), None);
        assert_eq!(listener.next(), None);
        assert!(Listener::new(b"{}").is_err());
    }
}
