//! What the app and `hawk` keep between runs, in the system's own store for
//! secrets: the keyring on Linux (GNOME's, KWallet...), and on Windows files
//! only this user's account can decrypt. On Android it's the Keystore, from
//! Kotlin (app/android/.../Vault.kt). Behind the feature `vault`.

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VaultError {
    #[error("{0}")]
    Unavailable(&'static str),
    #[error("the keyring is locked")]
    Locked,
    #[error("{0}")]
    Failed(String),
}

type Result<T> = std::result::Result<T, VaultError>;

pub async fn load(name: &str) -> Result<Option<String>> {
    system::load(name).await
}

/// `None` forgets it.
pub async fn store(name: &str, value: Option<&str>) -> Result<()> {
    system::store(name, value).await
}

#[cfg(target_os = "linux")]
mod system {
    use std::collections::HashMap;

    use secret_service::{Collection, EncryptionType, Error, SecretService};

    use super::{Result, VaultError};

    const APP: &str = "io.github.majvax.hawk";

    /// `application` is what other programs go by too, in keyring apps.
    fn attributes(name: &str) -> HashMap<&str, &str> {
        HashMap::from([("application", APP), ("name", name)])
    }

    fn explain(error: Error) -> VaultError {
        match error {
            Error::Unavailable => VaultError::Unavailable("this computer has no keyring, such as GNOME Keyring or KWallet"),
            Error::Locked | Error::Prompt | Error::PromptDisconnected => VaultError::Locked,
            error => VaultError::Failed(format!("the keyring: {error}")),
        }
    }

    async fn connect() -> std::result::Result<SecretService<'static>, Error> {
        // With no session bus, or nothing on it that keeps secrets.
        SecretService::connect(EncryptionType::Dh).await.map_err(|_| Error::Unavailable)
    }

    /// The one that opens as the user signs in, asking them if it hasn't.
    async fn keyring<'a>(service: &'a SecretService<'_>) -> std::result::Result<Collection<'a>, Error> {
        let keyring = match service.get_default_collection().await {
            // A new user's: the keyring asks them for a password for it.
            Err(Error::NoResult) => service.create_collection("Default", "default").await?,
            found => found?,
        };
        if keyring.is_locked().await? {
            keyring.unlock().await?;
        }
        Ok(keyring)
    }

    pub async fn load(name: &str) -> Result<Option<String>> {
        let found = async {
            let service = connect().await?;
            // Without one there's nothing to find, and no reason to ask yet.
            match service.get_default_collection().await {
                Err(Error::NoResult) => return Ok(None),
                other => other?,
            };
            match keyring(&service).await?.search_items(attributes(name)).await?.first() {
                Some(item) => item.get_secret().await.map(Some),
                None => Ok(None),
            }
        };
        let broken = |_| VaultError::Failed("what the keyring has for Hawk isn't text".into());
        found.await.map_err(explain)?.map(|secret| String::from_utf8(secret).map_err(broken)).transpose()
    }

    pub async fn store(name: &str, value: Option<&str>) -> Result<()> {
        let stored = async {
            let service = connect().await?;
            if let Some(value) = value {
                let label = format!("Hawk: {name}");
                let secret = value.as_bytes();
                keyring(&service).await?.create_item(&label, attributes(name), secret, true, "text/plain").await?;
                return Ok(());
            }
            let found = service.search_items(attributes(name)).await?;
            for item in found.unlocked.iter().chain(&found.locked) {
                item.unlock().await?;
                item.delete().await?;
            }
            Ok(())
        };
        stored.await.map_err(explain)
    }
}

#[cfg(windows)]
mod system {
    use std::path::PathBuf;
    use std::{fs, io, ptr, slice};

    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };
    use windows::core::PCWSTR;

    use super::{Result, VaultError};

    fn failed(what: &str, error: impl std::fmt::Display) -> VaultError {
        VaultError::Failed(format!("{what}: {error}"))
    }

    fn path(name: &str) -> Result<PathBuf> {
        let folder = std::env::var_os("LOCALAPPDATA").ok_or(VaultError::Unavailable("Windows doesn't say where to keep it"))?;
        Ok(PathBuf::from(folder).join("Hawk").join(format!("{name}.secret")))
    }

    fn blob(data: &[u8]) -> Result<CRYPT_INTEGER_BLOB> {
        // Windows only reads from it.
        let length = data.len().try_into().map_err(|_| VaultError::Failed("that's too much to keep".into()))?;
        Ok(CRYPT_INTEGER_BLOB { cbData: length, pbData: data.as_ptr().cast_mut() })
    }

    /// Copies what Windows answered with, and frees it.
    fn take(answer: CRYPT_INTEGER_BLOB) -> Vec<u8> {
        if answer.pbData.is_null() {
            return Vec::new();
        }
        // SAFETY: Windows allocated it with this length, and it's freed once.
        unsafe {
            let data = slice::from_raw_parts(answer.pbData, answer.cbData as usize).to_vec();
            ptr::write_bytes(answer.pbData, 0, answer.cbData as usize);
            LocalFree(Some(HLOCAL(answer.pbData.cast())));
            data
        }
    }

    pub async fn load(name: &str) -> Result<Option<String>> {
        let sealed = match fs::read(path(name)?) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            read => read.map_err(|error| failed("what Hawk kept can't be read", error))?,
        };
        let mut answer = CRYPT_INTEGER_BLOB::default();
        // SAFETY: both blobs outlive the call.
        unsafe {
            CryptUnprotectData(&blob(&sealed)?, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut answer)
        }
        .map(|()| String::from_utf8(take(answer)).ok())
        // It's from another account or machine, and will stay unreadable.
        .or(Ok(None))
    }

    pub async fn store(name: &str, value: Option<&str>) -> Result<()> {
        let path = path(name)?;
        let Some(value) = value else {
            return match fs::remove_file(path) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(failed("what Hawk kept can't be removed", error)),
                _ => Ok(()),
            };
        };
        let mut answer = CRYPT_INTEGER_BLOB::default();
        // SAFETY: both blobs outlive the call.
        unsafe {
            CryptProtectData(
                &blob(value.as_bytes())?,
                PCWSTR::null(),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut answer,
            )
        }
        .map_err(|error| failed("Windows can't encrypt what Hawk keeps", error))?;
        let unwritten = |error| failed("what Hawk keeps can't be written", error);
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder).map_err(unwritten)?;
        }
        // In two steps, so a crash leaves the old one or the new one.
        let new = path.with_extension("new");
        fs::write(&new, take(answer)).map_err(unwritten)?;
        fs::rename(new, path).map_err(unwritten)
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod system {
    use super::{Result, VaultError};

    const NOTHING: VaultError = VaultError::Unavailable("nothing to keep it in on this system");

    pub async fn load(_name: &str) -> Result<Option<String>> {
        Err(NOTHING)
    }

    pub async fn store(_name: &str, _value: Option<&str>) -> Result<()> {
        Err(NOTHING)
    }
}

#[cfg(all(test, any(target_os = "linux", windows)))]
mod tests {
    use super::*;

    /// It writes to the keyring of whoever runs it, so CI does, on one made
    /// for it.
    #[tokio::test]
    #[ignore = "writes to the user's keyring"]
    async fn what_is_kept_comes_back_until_forgotten() {
        let name = "test";
        store(name, None).await.unwrap();
        assert_eq!(load(name).await.unwrap(), None);
        store(name, Some("first")).await.unwrap();
        let long = "é".repeat(5000);
        store(name, Some(&long)).await.unwrap();
        assert_eq!(load(name).await.unwrap(), Some(long));
        assert_eq!(load("another").await.unwrap(), None);
        store(name, None).await.unwrap();
        store(name, None).await.unwrap();
        assert_eq!(load(name).await.unwrap(), None);
    }
}
