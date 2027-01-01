//! New versions of Nimbeam: how they are found, downloaded and put in the place of this one.

use super::{Notify, Worker, computer, download};
use crate::{Release, State, UpdateStep, restart};
use nimbeam_core::own_program;
use nimbeam_link::from_hex;
use nimbeam_locale::t;
use ring::signature::{ED25519, UnparsedPublicKey};
use serde_json::Value;
use std::{
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU64, Ordering},
        mpsc::TryRecvError,
    },
};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES: &str = "https://api.github.com/repos/Niox1337/nimbeam/releases?per_page=10";
const FILES: &str = "https://github.com/Niox1337/nimbeam/releases/download";
/// The public key of the releases in hexadecimal digits. Nimbeam installs nothing without one.
const KEY: &str = include_str!("../../assets/release.pub");
/// The checksums of a release below its version, and the signature of that file.
const SUMS: &str = "SHA256SUMS";
const SIGNATURE: &str = "SHA256SUMS.sig";
const HOUR_MS: u64 = 3_600_000;
/// The first look waits until the window has opened.
const START_MS: u64 = 10_000;
/// How long nothing has to run before Nimbeam opens a new version by itself.
const REST_MS: u64 = 5_000;
const ARCH: &str = if cfg!(target_arch = "aarch64") {
    "arm64"
} else {
    "x64"
};
/// The folder beside the program in which a new version is made ready.
const STAGE: &str = ".nimbeam-update";

/// Where this program is, and the package that replaces it.
#[derive(Clone, Debug, PartialEq)]
pub struct Install {
    folder: PathBuf,
    /// What the user has called the program.
    name: OsString,
    package: String,
}

/// A new version that only has to take the place of this one.
#[derive(Debug)]
pub struct Staged {
    folder: PathBuf,
}

type Found = Result<Option<Release>, String>;
type Loaded = Result<Staged, String>;

#[derive(Default)]
pub struct ReleaseJob {
    look: Option<(Worker<Found>, bool)>,
    /// The download, how many of its bytes have arrived and how many it has.
    load: Option<(Worker<Loaded>, Arc<AtomicU64>, u64)>,
}

static IMAGE: OnceLock<PathBuf> = OnceLock::new();

/// Keeps the path of the AppImage this program runs from, and hides it from other programs.
///
/// # Safety
/// No other thread may use the environment.
pub unsafe fn take_app_image() {
    const NAME: &str = "NIMBEAM_APPIMAGE";
    if let Some(path) = std::env::var_os(NAME) {
        // SAFETY: The caller guarantees it.
        unsafe { std::env::remove_var(NAME) }
        if !path.is_empty() {
            let _ = IMAGE.set(path.into());
        }
    }
}

/// The file or the bundle that opens this program.
pub fn opener() -> Option<PathBuf> {
    if let Some(image) = IMAGE.get() {
        return Some(image.clone());
    }
    let exe = own_program().ok()?;
    let app = exe
        .ancestors()
        .find(|p| p.extension() == Some("app".as_ref()));
    let app = app
        .filter(|_| cfg!(target_os = "macos"))
        .map(Path::to_owned);
    Some(app.unwrap_or(exe))
}

fn install_place() -> Option<Install> {
    let opener = opener()?;
    let folder = opener.parent()?.to_owned();
    let package = if cfg!(target_os = "macos") {
        opener.extension().filter(|e| *e == "app")?;
        format!("Nimbeam-macos-{ARCH}.dmg")
    } else if IMAGE.get().is_some() {
        format!("Nimbeam-linux-{ARCH}.AppImage")
    } else if !folder.join("servers").is_dir() {
        return None;
    } else if cfg!(windows) {
        format!("Nimbeam-windows-{ARCH}.zip")
    } else {
        format!("nimbeam-linux-{ARCH}.tar.gz")
    };
    Some(Install {
        name: opener.file_name()?.to_owned(),
        folder,
        package,
    })
}

/// Removes what is left of an update.
pub fn clear_update() {
    if let Some(place) = install_place() {
        let _ = fs::remove_dir_all(place.folder.join(STAGE));
    }
}

fn numbers(version: &str) -> Option<[u64; 3]> {
    let parts: Option<Vec<_>> = version.split('.').map(|n| n.parse().ok()).collect();
    parts?.try_into().ok()
}

/// The newest release after the version `own`. It has a place when its package can replace `place`.
fn newest(answer: &[u8], own: &str, place: Option<Install>) -> Option<Release> {
    let answer: Value = serde_json::from_slice(answer).ok()?;
    let released = answer.as_array()?.iter().filter(|r| r["draft"] == false);
    let versions = released.filter_map(|r| {
        let version = r["tag_name"].as_str()?.strip_prefix('v')?;
        Some((numbers(version)?, version, r))
    });
    let (number, version, release) = versions.max_by_key(|(number, ..)| *number)?;
    if number <= numbers(own)? {
        return None;
    }
    let size = |name: &str| {
        let files = release["assets"].as_array()?;
        files.iter().find(|f| f["name"] == name)?["size"].as_u64()
    };
    let signed = size(SUMS).and(size(SIGNATURE));
    let place = place.and_then(|place| {
        Some((
            size(&place.package).and_then(|n| signed.and(Some(n)))?,
            place,
        ))
    });
    Some(Release {
        version: version.into(),
        place,
    })
}

fn look() -> Found {
    let mut answer = Vec::new();
    download(RELEASES, &mut answer, 4 << 20, |_| {})?;
    let place = install_place().filter(|place| {
        let stage = place.folder.join(STAGE);
        !KEY.trim().is_empty() && fs::create_dir_all(stage).is_ok()
    });
    let found = newest(&answer, VERSION, place);
    clear_update();
    Ok(found)
}

/// The checksum of a package in a list that the key has signed for this version.
fn checksum(
    sums: &[u8],
    signature: &[u8],
    key: &str,
    version: &str,
    package: &str,
) -> Option<String> {
    let key = from_hex(key.trim())?;
    let key = UnparsedPublicKey::new(&ED25519, key);
    key.verify(sums, signature).ok()?;
    let mut lines = std::str::from_utf8(sums).ok()?.lines();
    if lines.next()?.strip_prefix('v')? != version {
        return None;
    }
    lines
        .filter_map(|line| line.split_once("  "))
        .find_map(|(sum, name)| (name == package).then(|| sum.into()))
}

fn load(version: &str, size: u64, place: &Install, count: &AtomicU64, notify: &Notify) -> Loaded {
    let damaged = || t!("The download is damaged and was removed.").to_owned();
    let failed = |_: io::Error| t!("The update could not be unpacked.").to_owned();
    let stage = place.folder.join(STAGE);
    let _ = fs::remove_dir_all(&stage);
    fs::create_dir_all(stage.join("new")).map_err(failed)?;
    let from = |name: &str| format!("{FILES}/v{version}/{name}");
    let (mut sums, mut signature) = (Vec::new(), Vec::new());
    download(&from(SUMS), &mut sums, 1 << 16, |_| {})?;
    download(&from(SIGNATURE), &mut signature, 1 << 10, |_| {})?;
    let wanted = checksum(&sums, &signature, KEY, version, &place.package).ok_or_else(damaged)?;
    let archive = stage.join("archive");
    let mut file = fs::File::create(&archive).map_err(failed)?;
    let found = download(&from(&place.package), &mut file, size, |sum| {
        count.store(sum, Ordering::Relaxed);
        notify()
    })?;
    drop(file);
    if found != wanted {
        return Err(damaged());
    }
    unpack(&archive, &stage, place).map_err(failed)?;
    fs::remove_file(&archive).or_else(|error| match error.kind() {
        io::ErrorKind::NotFound => Ok(()),
        _ => Err(failed(error)),
    })?;
    Ok(Staged {
        folder: place.folder.clone(),
    })
}

fn run(cmd: &mut Command) -> io::Result<()> {
    computer::hide(cmd);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if cmd.status()?.success() {
        Ok(())
    } else {
        Err(io::ErrorKind::Other.into())
    }
}

/// Puts what the package holds into the folder `new` of the stage, with the program under the name
/// it has now.
fn unpack(archive: &Path, stage: &Path, place: &Install) -> io::Result<()> {
    let new = stage.join("new");
    let program = new.join(&place.name);
    if place.package.ends_with(".dmg") {
        let disk = stage.join("disk");
        fs::create_dir(&disk)?;
        let mut mount = Command::new("/usr/bin/hdiutil");
        mount.args([
            "attach",
            "-nobrowse",
            "-readonly",
            "-noautoopen",
            "-mountpoint",
        ]);
        run(mount.arg(&disk).arg(archive))?;
        let mut copy = Command::new("/usr/bin/ditto");
        let copied = run(copy.arg(disk.join("Nimbeam.app")).arg(&program));
        let mut unmount = Command::new("/usr/bin/hdiutil");
        let _ = run(unmount.args(["detach", "-force"]).arg(&disk));
        copied?
    } else if place.package.ends_with(".AppImage") {
        fs::rename(archive, &program)?;
        #[cfg(unix)]
        fs::set_permissions(
            &program,
            std::os::unix::fs::PermissionsExt::from_mode(0o755),
        )?
    } else {
        let mut tar = computer::tar();
        tar.arg("-xf").arg(archive).arg("-C").arg(&new);
        run(tar.args(["--strip-components", "1"]))?;
        let packed = if cfg!(windows) {
            "Nimbeam.exe"
        } else {
            "nimbeam"
        };
        fs::rename(new.join(packed), &program)?
    }
    if program.exists() {
        Ok(())
    } else {
        Err(io::ErrorKind::NotFound.into())
    }
}

/// Puts everything in `new` into `folder` and what it replaces into `old`, or changes nothing.
fn swap(new: &Path, old: &Path, folder: &Path) -> io::Result<()> {
    fs::create_dir_all(old)?;
    let mut done: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut replace = || {
        for entry in fs::read_dir(new)? {
            let entry = entry?;
            let (name, now) = (entry.file_name(), folder.join(entry.file_name()));
            if now.exists() {
                fs::rename(&now, old.join(&name))?;
                done.push((old.join(&name), now.clone()))
            }
            fs::rename(entry.path(), &now)?;
            done.push((now, entry.path()))
        }
        Ok(())
    };
    let replaced = replace();
    if replaced.is_err() {
        for (from, to) in done.iter().rev() {
            let _ = fs::rename(from, to);
        }
    }
    replaced
}

impl Staged {
    pub fn install(&self) -> io::Result<()> {
        let stage = self.folder.join(STAGE);
        swap(&stage.join("new"), &stage.join("old"), &self.folder)
    }
}

/// Looks for a new version once an hour or when the user asks, and downloads it when they want it.
/// Returns in how many milliseconds to look again.
pub fn update_work(s: &mut State, job: &mut ReleaseJob, notify: &Notify) -> Option<u64> {
    let updates = &mut s.updates;
    if let Some((worker, asked)) = &job.look {
        match worker.result() {
            Err(TryRecvError::Empty) => {}
            result => {
                updates.step = UpdateStep::Idle;
                match result.ok().and_then(Result::ok) {
                    Some(found) => {
                        updates.looked = true;
                        updates.found = found
                    }
                    None if *asked => updates.problem = t!("Could not check for updates.").into(),
                    None => {}
                }
                job.look = None
            }
        }
    }
    if let Some((worker, count, size)) = &job.load {
        match worker.result() {
            Err(TryRecvError::Empty) => {
                let share = count.load(Ordering::Relaxed) as f32 / *size as f32;
                updates.step = UpdateStep::Loading(share.min(1.))
            }
            result => {
                job.load = None;
                match result.unwrap_or_else(|_| Err(t!("The download failed.").into())) {
                    Ok(staged) => {
                        updates.step = UpdateStep::Ready(staged);
                        if s.is_idle() && s.shells.is_empty() {
                            restart(s)
                        }
                    }
                    Err(why) => {
                        updates.step = UpdateStep::Idle;
                        s.notice.clone_from(&why);
                        updates.problem = why
                    }
                }
            }
        }
    }
    let (updates, now) = (&mut s.updates, s.now_ms);
    if updates.next_ms == 0 {
        updates.next_ms = now + START_MS
    }
    // The clock of the computer may have been set back.
    updates.next_ms = updates.next_ms.min(now + HOUR_MS);
    if !matches!(updates.step, UpdateStep::Idle) {
        updates.wanted = false;
        if !updates.later || s.quit {
            return None;
        }
        if !s.is_idle() {
            s.updates.idle_ms = None
        } else if now.saturating_sub(*s.updates.idle_ms.get_or_insert(now)) >= REST_MS {
            s.updates.later = false;
            restart(s)
        }
        return Some(REST_MS);
    }
    if std::mem::take(&mut updates.load)
        && let Some(release) = &updates.found
        && let Some((size, place)) = release.place.clone()
    {
        let version = release.version.clone();
        let count = Arc::new(AtomicU64::new(0));
        let (seen, wake) = (count.clone(), notify.clone());
        let run =
            move || load(&version, size, &place, &seen, &wake).inspect_err(|_| clear_update());
        if let Ok(worker) = Worker::start(notify, run) {
            updates.problem.clear();
            updates.step = UpdateStep::Loading(0.);
            job.load = Some((worker, count, size));
            return None;
        }
    }
    let asked = std::mem::take(&mut updates.wanted);
    let hourly = s.settings.prefs.updates;
    if asked || hourly && now >= updates.next_ms {
        updates.next_ms = now + HOUR_MS;
        if let Ok(worker) = Worker::start(notify, look) {
            updates.step = UpdateStep::Looking;
            job.look = Some((worker, asked));
            return None;
        }
    }
    hourly.then(|| updates.next_ms.saturating_sub(now))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    #[test]
    fn only_a_newer_release_is_offered() {
        let answer = br#"[
            {"tag_name":"v0.1.0","draft":true,"assets":[]},
            {"tag_name":"v0.0.10","draft":false,"assets":[
                {"name":"package","size":7},{"name":"SHA256SUMS","size":1},{"name":"SHA256SUMS.sig","size":1}]},
            {"tag_name":"v0.0.9","draft":false,"assets":[{"name":"package","size":5}]}]"#;
        let target = Install {
            folder: "/apps".into(),
            name: "Nimbeam".into(),
            package: "package".into(),
        };
        let found = newest(answer, "0.0.9", Some(target.clone()));
        let (version, place) = ("0.0.10".into(), Some((7, target.clone())));
        assert_eq!(found, Some(Release { version, place }));
        assert_eq!(newest(answer, "0.0.10", Some(target.clone())), None);
        let other = Install {
            package: "other".into(),
            ..target
        };
        let found = newest(answer, "0.0.9", Some(other));
        assert!(found.is_some_and(|new| new.place.is_none()));
    }

    #[test]
    fn a_checksum_counts_only_when_it_is_signed_for_its_version() {
        let pair = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).expect("a key");
        let key = nimbeam_link::to_hex(pair.public_key().as_ref());
        let sums = b"v0.0.6\nabc  package\n";
        let signature = pair.sign(sums);
        let sum =
            |sums: &[u8], version| checksum(sums, signature.as_ref(), &key, version, "package");
        assert_eq!(sum(sums, "0.0.6").as_deref(), Some("abc"));
        assert_eq!(sum(sums, "0.0.7"), None);
        assert_eq!(sum(b"v0.0.6\nabd  package\n", "0.0.6"), None);
        assert_eq!(
            checksum(sums, signature.as_ref(), "", "0.0.6", "package"),
            None
        );
    }

    #[test]
    fn a_failed_swap_leaves_the_old_program() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("nimbeam-swap-{}", std::process::id()));
        let [new, old, folder] = ["new", "old", "apps"].map(|name| root.join(name));
        for dir in [&new, &folder] {
            fs::create_dir_all(dir)?;
            for name in ["nimbeam", "servers"] {
                fs::write(
                    dir.join(name),
                    dir.file_name().unwrap_or_default().as_encoded_bytes(),
                )?
            }
        }
        // A full folder in the way keeps the second file from moving.
        fs::create_dir_all(old.join("servers/full"))?;
        assert!(swap(&new, &old, &folder).is_err());
        assert_eq!(fs::read(folder.join("nimbeam"))?, b"apps");
        assert_eq!(fs::read(folder.join("servers"))?, b"apps");
        fs::remove_dir_all(&old)?;
        swap(&new, &old, &folder)?;
        assert_eq!(fs::read(folder.join("nimbeam"))?, b"new");
        assert_eq!(fs::read(old.join("servers"))?, b"apps");
        fs::remove_dir_all(root)
    }

    #[test]
    fn a_program_in_a_terminal_holds_the_restart_back() {
        let (mut s, mut job) = (State::default(), ReleaseJob::default());
        let notify: Notify = Arc::new(|| {});
        let folder = "/apps".into();
        s.updates.step = UpdateStep::Ready(Staged { folder });
        s.updates.later = true;
        for (now, busy) in [(0, true), (REST_MS, true), (REST_MS + 1, false)] {
            (s.now_ms, s.shells) = (now, vec![(1, busy)]);
            update_work(&mut s, &mut job, &notify);
            assert!(!s.quit && !s.restart)
        }
        s.now_ms += REST_MS;
        update_work(&mut s, &mut job, &notify);
        assert!(s.quit && s.restart)
    }
}
