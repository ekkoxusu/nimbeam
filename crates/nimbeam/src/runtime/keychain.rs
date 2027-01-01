pub const KEY_HELPER: &str = "--nimbeam-keychain";
#[cfg(any(not(target_os = "macos"), test))]
pub fn key_helper() -> u8 {
    1
}
#[cfg(all(target_os = "macos", not(test)))]
mod mac {
    use crate::*;
    use nimbeam_core::valid_token;
    use std::io::{self, Read, Write};
    use std::process::{Command, Stdio};
    pub fn key_helper() -> u8 {
        unsafe extern "C" {
            fn nimbeam_key_parent() -> i32;
        }
        // SAFETY: This only checks the process identity and the two standard descriptors.
        if unsafe { nimbeam_key_parent() } != 1 {
            return 1;
        }
        let action = match std::env::args_os()
            .nth(2)
            .as_deref()
            .and_then(|s| s.to_str())
        {
            Some("read") => KeyAction::Read,
            Some("save") => KeyAction::Save,
            Some("delete") => KeyAction::Delete,
            _ => return 1,
        };
        let mut work = KeyWork::new(action);
        if let Some(name) = std::env::args_os().nth(3) {
            let Some(account) = [GO_ACCOUNT]
                .into_iter()
                .chain([nimbeam_core::DEEPSEEK_VARIABLE])
                .find(|&a| name == a)
            else {
                return 1;
            };
            work.account = account;
        }
        work.bytes.reserve_exact(4097);
        if io::stdin()
            .lock()
            .take(4097)
            .read_to_end(&mut work.bytes)
            .is_err()
            || work.bytes.len() > 4096
            || action != KeyAction::Save && !work.bytes.is_empty()
        {
            return 1;
        }
        let account = work.account;
        let result = key_work(work, |op, data| native_access(account, op, data));
        match result.error {
            Some(CredentialError::AccessDenied) => 2,
            Some(CredentialError::InvalidSecret) => 3,
            Some(_) => 1,
            None if action == KeyAction::Read
                && io::stdout().lock().write_all(&result.bytes).is_err() =>
            {
                1
            }
            None => 0,
        }
    }
    pub(crate) fn keychain_pipe(mut work: KeyWork) -> KeyWork {
        let op = match work.action {
            KeyAction::Read => "read",
            KeyAction::Save => "save",
            KeyAction::Delete => "delete",
        };
        let mut reply = KeyWork::new(work.action);
        let mut exchange = || -> io::Result<Option<i32>> {
            let mut child = Command::new(std::env::current_exe()?)
                .args([KEY_HELPER, op, work.account])
                .env_clear()
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()?;
            let mut transfer = || -> io::Result<()> {
                let mut input = child.stdin.take().ok_or(io::ErrorKind::BrokenPipe)?;
                if work.action == KeyAction::Save {
                    input.write_all(&work.bytes)?
                }
                drop(input);
                reply.bytes.reserve_exact(4097);
                child
                    .stdout
                    .take()
                    .ok_or(io::ErrorKind::BrokenPipe)?
                    .take(4097)
                    .read_to_end(&mut reply.bytes)?;
                if reply.bytes.len() > 4096 {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                Ok(())
            };
            if let Err(e) = transfer() {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
            Ok(child.wait()?.code())
        };
        work.error = match exchange().ok().flatten() {
            Some(0) => None,
            Some(2) => Some(CredentialError::AccessDenied),
            Some(3) => Some(CredentialError::InvalidSecret),
            _ => Some(CredentialError::Failed),
        };
        if work.action == KeyAction::Read && work.error.is_none() {
            work.bytes = std::mem::take(&mut reply.bytes);
            if !work.bytes.is_empty() && !valid_token(&work.bytes) {
                work.error = Some(CredentialError::InvalidSecret)
            }
        }
        if work.error.is_some() {
            wipe(&mut work.bytes)
        }
        work
    }
}
#[cfg(all(target_os = "macos", not(test)))]
pub use mac::key_helper;
#[cfg(all(target_os = "macos", not(test)))]
pub(crate) use mac::keychain_pipe;
