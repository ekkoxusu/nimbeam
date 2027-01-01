//! What runs in the terminals on a host.

use super::{
    call::{Call, call},
    host_of, known,
};
use crate::{data_dir, random_key, runs_programs};
use std::{
    io,
    path::PathBuf,
    time::{Duration, Instant},
};

/// A name for a new shell on the host of the folder, or `None` if the host cannot tell what runs in it.
pub fn shell_name(folder: &str) -> Option<String> {
    known(&host_of(folder)?).filter(|host| !host.program.is_empty())?;
    random_key().ok()
}

/// Waits a while for the programs of a shell on a host to end. Returns whether one still runs.
pub fn watch_shell(folder: &str, name: &str, within: Duration) -> io::Result<bool> {
    call(folder, &Call::Shell(name.into(), within.as_millis() as u64))
}

/// Names are made of hexadecimal digits, so a file cannot be outside the folder.
fn file(data: &str, name: &str) -> io::Result<PathBuf> {
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok([data, "shells", name].iter().collect())
}

pub(super) fn watch(name: &str, within: Duration) -> io::Result<bool> {
    const LONGEST: Duration = Duration::from_secs(60);
    let text = std::fs::read_to_string(file(&data_dir(), name)?)?;
    let digits = text.trim_matches(|c: char| !c.is_ascii_digit());
    let shell = digits.parse().map_err(io::Error::other)?;
    let (began, mut quiet) = (Instant::now(), 0);
    while began.elapsed() < LONGEST {
        // The commands of one line follow each other with a short gap.
        std::thread::sleep(Duration::from_millis(400));
        if runs_programs(shell, within + began.elapsed()) {
            quiet = 0
        } else if quiet == 1 {
            return Ok(false);
        } else {
            quiet += 1
        }
    }
    Ok(true)
}

/// Notes this process under the name and continues as the login shell.
#[cfg(unix)]
pub(super) fn start(data: &str, name: &str) -> io::Error {
    use std::os::unix::process::CommandExt;
    let noted =
        file(data, name).and_then(|file| std::fs::write(file, std::process::id().to_string()));
    if let Err(e) = noted {
        eprintln!("{e}")
    }
    let shell = std::env::var_os("SHELL").unwrap_or_else(|| "/bin/sh".into());
    std::process::Command::new(shell).arg("-l").exec()
}
