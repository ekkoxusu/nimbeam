use super::computer::hide;
use nimbeam_core::{curl, use_proxy};
use nimbeam_locale::t;
use sha2::{Digest, Sha256};
use std::{
    io::{self, Read, Write},
    process::Stdio,
};

/// Reads at most `most` bytes from an address into `to` and tells `step` how many have arrived.
/// Returns their SHA-256 checksum.
pub fn download(
    url: &str,
    to: &mut impl Write,
    most: u64,
    step: impl Fn(u64),
) -> Result<String, String> {
    let failed = |_: io::Error| t!("The download could not be saved.").to_owned();
    let mut cmd = curl().map_err(failed)?;
    cmd.args(["--disable", "--silent", "--fail", "--location"])
        .args(["--proto", "=https", "--proto-redir", "=https"])
        .args(["--connect-timeout", "20", "--speed-time", "30"])
        .args(["--speed-limit", "1000", "--url", url])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    use_proxy(&mut cmd);
    hide(&mut cmd);
    let mut child = cmd.spawn().map_err(failed)?;
    let (mut copied, mut hash) = (Ok(()), Sha256::new());
    if let Some(out) = child.stdout.take() {
        let (mut out, mut part) = (out.take(most + 1), vec![0; 1 << 16]);
        let (mut sum, mut told) = (0, 0);
        loop {
            let read = match out.read(&mut part) {
                Ok(0) => break,
                Ok(read) => read,
                Err(error) => {
                    copied = Err(error);
                    break;
                }
            };
            if let Err(error) = to.write_all(&part[..read]) {
                copied = Err(error);
                break;
            }
            hash.update(&part[..read]);
            sum += read as u64;
            if sum - told > most / 100 {
                told = sum;
                step(sum)
            }
        }
    }
    let ended = child.wait().is_ok_and(|status| status.success());
    copied.map_err(failed)?;
    if !ended {
        return Err(t!("The download failed.").into());
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}
