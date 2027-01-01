//! The few Windows calls the installer needs beyond the service manager.

use std::os::windows::process::CommandExt;
use std::process::Command;

use windows_sys::Win32::System::TpmBaseServices::{TBS_SUCCESS, TPM_DEVICE_INFO, Tbsi_GetDeviceInfo};
use windows_sys::Win32::UI::Shell::IsUserAnAdmin;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const DETACHED_PROCESS: u32 = 0x0000_0008;

pub fn is_admin() -> bool {
    // SAFETY: takes no arguments and only reads the process token.
    unsafe { IsUserAnAdmin() != 0 }
}

/// Windows' build number, e.g. 19045.
pub fn build_number() -> Option<u32> {
    use winreg::RegKey;
    use winreg::enums::HKEY_LOCAL_MACHINE;
    let key = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion").ok()?;
    let build: String = key.get_value("CurrentBuildNumber").ok()?;
    build.parse().ok()
}

/// "2.0" when there's a TPM Windows can use, None otherwise.
pub fn tpm_version() -> Option<&'static str> {
    let mut info = TPM_DEVICE_INFO { structVersion: 0, tpmVersion: 0, tpmInterfaceType: 0, tpmImpRevision: 0 };
    // SAFETY: `info` is a valid, writable TPM_DEVICE_INFO of the size passed.
    let result = unsafe { Tbsi_GetDeviceInfo(size_of::<TPM_DEVICE_INFO>() as u32, (&raw mut info).cast()) };
    if result != TBS_SUCCESS {
        return None;
    }
    match info.tpmVersion {
        1 => Some("1.2"),
        2 => Some("2.0"),
        _ => None,
    }
}

/// Opens `path` itself, never what a link or junction there points to, for
/// reading who owns it, and its contents too when `contents`. Folders open
/// as well.
pub fn open_unfollowed(path: &std::path::Path, contents: bool) -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Foundation::GENERIC_READ;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE,
        FILE_SHARE_READ, FILE_SHARE_WRITE, READ_CONTROL,
    };

    std::fs::OpenOptions::new()
        .access_mode(READ_CONTROL | FILE_READ_ATTRIBUTES | if contents { GENERIC_READ } else { 0 })
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

/// Whether SYSTEM or the administrators own the open file or folder. Any
/// other owner can change who may write to it, whatever its permissions
/// say now; that includes the account running this, since what it makes
/// unelevated is its own and any program it runs can change it.
pub fn owned_by_admins(file: &std::fs::File) -> std::io::Result<bool> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_FILE_OBJECT};
    use windows_sys::Win32::Security::{
        IsWellKnownSid, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, WinBuiltinAdministratorsSid,
        WinLocalSystemSid,
    };

    let mut owner: PSID = std::ptr::null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: the handle is open for the call's length, and the two
    // out-pointers are valid; the parts not asked for may be null.
    let result = unsafe {
        GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &raw mut owner,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &raw mut descriptor,
        )
    };
    if result != 0 {
        return Err(std::io::Error::from_raw_os_error(result as i32));
    }
    // SAFETY: `owner` points into `descriptor`, which lives until the
    // LocalFree below.
    let trusted =
        unsafe { IsWellKnownSid(owner, WinLocalSystemSid) != 0 || IsWellKnownSid(owner, WinBuiltinAdministratorsSid) != 0 };
    // SAFETY: `descriptor` was allocated by GetSecurityInfo for us.
    unsafe { LocalFree(descriptor) };
    Ok(trusted)
}

/// Everyone the open folder's or file's own access list names besides
/// SYSTEM and the administrators, as SIDs ("S-1-5-21-…"). icacls' /grant:r
/// replaces what those two may do but leaves anyone else's entry there.
pub fn other_trustees(file: &std::fs::File) -> std::io::Result<Vec<String>> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{ConvertSidToStringSidW, GetSecurityInfo, SE_FILE_OBJECT};
    use windows_sys::Win32::Security::{
        ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, DACL_SECURITY_INFORMATION, GetAce, IsWellKnownSid, PSECURITY_DESCRIPTOR,
        PSID, WinBuiltinAdministratorsSid, WinLocalSystemSid,
    };
    const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
    const ACCESS_DENIED_ACE_TYPE: u8 = 1;

    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: the handle is open for the call's length, and the two
    // out-pointers are valid; the parts not asked for may be null.
    let result = unsafe {
        GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &raw mut dacl,
            std::ptr::null_mut(),
            &raw mut descriptor,
        )
    };
    if result != 0 {
        return Err(std::io::Error::from_raw_os_error(result as i32));
    }
    let mut others = Vec::new();
    // A null DACL lets everyone in, and has no entries to take away; the
    // /grant:r before this replaced it.
    // SAFETY: `dacl` points into `descriptor`, which lives until the
    // LocalFree below; every ACE GetAce returns lies within it, and allowed
    // and denied ACEs share ACCESS_ALLOWED_ACE's layout.
    unsafe {
        let count = if dacl.is_null() { 0 } else { u32::from((*dacl).AceCount) };
        for index in 0..count {
            let mut ace: *mut core::ffi::c_void = std::ptr::null_mut();
            if GetAce(dacl, index, &raw mut ace) == 0 {
                continue;
            }
            let kind = (*ace.cast::<ACE_HEADER>()).AceType;
            if kind != ACCESS_ALLOWED_ACE_TYPE && kind != ACCESS_DENIED_ACE_TYPE {
                continue;
            }
            let sid: PSID = (&raw mut (*ace.cast::<ACCESS_ALLOWED_ACE>()).SidStart).cast();
            if IsWellKnownSid(sid, WinLocalSystemSid) != 0 || IsWellKnownSid(sid, WinBuiltinAdministratorsSid) != 0 {
                continue;
            }
            let mut text: windows_sys::core::PWSTR = std::ptr::null_mut();
            if ConvertSidToStringSidW(sid, &raw mut text) != 0 {
                let length = (0..).take_while(|&i| *text.add(i) != 0).count();
                let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
                if !others.contains(&sid) {
                    others.push(sid);
                }
                LocalFree(text.cast());
            }
        }
        LocalFree(descriptor);
    }
    Ok(others)
}

/// Whether the open entry is a link, a junction or another reparse point.
pub fn is_reparse_point(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

/// Runs a cmd.exe script that outlives this process, with no window. The
/// script goes on cmd's command line as written: quoted as one argument,
/// its quotes would become \", which cmd doesn't understand, and every
/// command in it would fail.
pub fn run_script_detached(script: &str) {
    let _ = Command::new("cmd.exe")
        .args(["/d", "/c"])
        .raw_arg(script)
        .creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS)
        .spawn();
}

/// Starts this program again elevated (a UAC prompt), with the same
/// arguments. Returns false if the person said no.
#[cfg_attr(not(feature = "gui"), allow(dead_code))]
pub fn relaunch_elevated() -> bool {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let Ok(exe) = std::env::current_exe() else { return false };
    let args: Vec<String> = std::env::args().skip(1).map(|arg| format!("\"{}\"", arg.replace('"', "\\\""))).collect();
    let wide = |text: &str| text.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let verb = wide("runas");
    let file = wide(&exe.display().to_string());
    let parameters = wide(&args.join(" "));
    // SAFETY: every string is NUL-terminated UTF-16 that outlives the call.
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            parameters.as_ptr(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    result as isize > 32
}

/// Whoever is signed in at the desktop this runs on, with the rights their
/// own programs have.
pub struct DesktopUser {
    token: std::os::windows::io::OwnedHandle,
    /// Like S-1-5-21-…: their registry is under it in HKEY_USERS.
    pub sid: String,
}

impl DesktopUser {
    /// As whom the taskbar runs. None without a desktop, as over SSH.
    pub fn find() -> Option<Self> {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use windows_sys::Win32::Foundation::{HANDLE, LocalFree};
        use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
        use windows_sys::Win32::Security::{
            DuplicateTokenEx, GetTokenInformation, SecurityImpersonation, TOKEN_ADJUST_DEFAULT, TOKEN_ADJUST_SESSIONID,
            TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_IMPERSONATE, TOKEN_QUERY, TOKEN_USER, TokenPrimary, TokenUser,
        };
        use windows_sys::Win32::System::Threading::{OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION};
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};

        // SAFETY: every handle is checked, then owned, before it's used, and
        // the buffer is as large as said and aligned for a TOKEN_USER.
        unsafe {
            let shell = GetShellWindow();
            let mut process_id = 0;
            if shell.is_null() || GetWindowThreadProcessId(shell, &raw mut process_id) == 0 {
                return None;
            }
            let owned = |handle: HANDLE| (!handle.is_null()).then(|| OwnedHandle::from_raw_handle(handle));
            let process = owned(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process_id))?;
            let mut theirs: HANDLE = std::ptr::null_mut();
            if OpenProcessToken(process.as_raw_handle(), TOKEN_DUPLICATE | TOKEN_QUERY, &raw mut theirs) == 0 {
                return None;
            }
            let theirs = owned(theirs)?;
            let rights = TOKEN_QUERY
                | TOKEN_DUPLICATE
                | TOKEN_IMPERSONATE
                | TOKEN_ASSIGN_PRIMARY
                | TOKEN_ADJUST_DEFAULT
                | TOKEN_ADJUST_SESSIONID;
            let mut token: HANDLE = std::ptr::null_mut();
            let made = DuplicateTokenEx(
                theirs.as_raw_handle(),
                rights,
                std::ptr::null(),
                SecurityImpersonation,
                TokenPrimary,
                &raw mut token,
            );
            if made == 0 {
                return None;
            }
            let token = owned(token)?;

            let mut buffer = [0u64; 32];
            let mut length = 0;
            let size = size_of_val(&buffer) as u32;
            if GetTokenInformation(token.as_raw_handle(), TokenUser, buffer.as_mut_ptr().cast(), size, &raw mut length) == 0 {
                return None;
            }
            let mut text: windows_sys::core::PWSTR = std::ptr::null_mut();
            if ConvertSidToStringSidW((*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid, &raw mut text) == 0 {
                return None;
            }
            let count = (0..).take_while(|&i| *text.add(i) != 0).count();
            let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, count));
            LocalFree(text.cast());
            Some(Self { token, sid })
        }
    }

    /// Their AppData\Local.
    #[cfg_attr(not(feature = "gui"), allow(dead_code))]
    pub fn local_data(&self) -> Option<std::path::PathBuf> {
        use std::os::windows::ffi::OsStringExt;
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Com::CoTaskMemFree;
        use windows_sys::Win32::UI::Shell::{FOLDERID_LocalAppData, SHGetKnownFolderPath};

        let mut path: windows_sys::core::PWSTR = std::ptr::null_mut();
        // SAFETY: the path ends with a NUL when the call succeeds, and is
        // freed either way, as it asks for.
        unsafe {
            let result = SHGetKnownFolderPath(&FOLDERID_LocalAppData, 0, self.token.as_raw_handle(), &raw mut path);
            let found = (result >= 0 && !path.is_null()).then(|| {
                let count = (0..).take_while(|&i| *path.add(i) != 0).count();
                std::ffi::OsString::from_wide(std::slice::from_raw_parts(path, count)).into()
            });
            CoTaskMemFree(path.cast());
            found
        }
    }

    /// Runs a program as them, waits for it, and gives its exit code.
    pub fn run(&self, program: &std::path::Path, argument: &str) -> Result<i32, String> {
        use std::os::windows::ffi::OsStrExt;
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use windows_sys::Win32::System::Threading::{
            CreateProcessWithTokenW, GetExitCodeProcess, INFINITE, LOGON_WITH_PROFILE, PROCESS_INFORMATION, STARTUPINFOW,
            WaitForSingleObject,
        };

        let path: Vec<u16> = program.as_os_str().encode_wide().chain([0]).collect();
        let mut line: Vec<u16> =
            [0x22].into_iter().chain(program.as_os_str().encode_wide()).chain(format!("\" {argument}\0").encode_utf16()).collect();
        let failed = || std::io::Error::last_os_error().to_string();
        // SAFETY: the strings end with a NUL and outlive the call, the structs
        // are what it asks for, and both handles it gives are owned at once.
        unsafe {
            let mut startup: STARTUPINFOW = std::mem::zeroed();
            startup.cb = size_of::<STARTUPINFOW>() as u32;
            let mut started: PROCESS_INFORMATION = std::mem::zeroed();
            let ok = CreateProcessWithTokenW(
                self.token.as_raw_handle(),
                LOGON_WITH_PROFILE,
                path.as_ptr(),
                line.as_mut_ptr(),
                0,
                std::ptr::null(),
                std::ptr::null(),
                &raw const startup,
                &raw mut started,
            );
            if ok == 0 {
                return Err(failed());
            }
            let _thread = OwnedHandle::from_raw_handle(started.hThread);
            let process = OwnedHandle::from_raw_handle(started.hProcess);
            WaitForSingleObject(process.as_raw_handle(), INFINITE);
            let mut code = 0;
            if GetExitCodeProcess(process.as_raw_handle(), &raw mut code) == 0 {
                return Err(failed());
            }
            Ok(code as i32)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs a desktop, and an administrator: `cargo test -p hawk-setup -- --ignored`.
    #[test]
    #[ignore = "needs a desktop and an administrator"]
    fn runs_as_whoever_is_at_the_desktop() {
        let user = DesktopUser::find().expect("nobody is at a desktop here");
        assert!(user.sid.starts_with("S-1-5-21-"), "{}", user.sid);
        let system = std::env::var_os("SystemRoot").map(std::path::PathBuf::from).unwrap().join("System32");
        assert_eq!(user.run(&system.join("cmd.exe"), "/d /c exit 7"), Ok(7));
        assert!(user.run(&system.join("hawk-missing.exe"), "").is_err());
        assert!(user.local_data().unwrap().ends_with(r"AppData\Local"));
    }

    #[test]
    fn tells_who_owns_a_folder() {
        let owned = |path: std::path::PathBuf| owned_by_admins(&open_unfollowed(&path, false).unwrap()).unwrap();
        let folder = |name: &str, default: &str| std::env::var_os(name).map_or_else(|| default.into(), std::path::PathBuf::from);
        // SYSTEM's.
        assert!(owned(folder("ProgramData", r"C:\ProgramData")));
        // TrustedInstaller's: not one of the two.
        assert!(!owned(folder("SystemRoot", r"C:\Windows")));
        let missing = std::env::temp_dir().join(format!("hawk-setup-missing-{}", std::process::id()));
        assert_eq!(open_unfollowed(&missing, false).unwrap_err().kind(), std::io::ErrorKind::NotFound);
    }
}
