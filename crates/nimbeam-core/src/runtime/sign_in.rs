use crate::*;

/// What a short program of an agent is for. `SignIn` only opens the terminal for it.
#[derive(Clone, Debug, PartialEq, Eq, Copy, Hash)]
pub enum Purpose {
    Ask,
    SignIn,
    SignOut,
}

pub struct Errand {
    pub member: Member,
    pub purpose: Purpose,
    child: super::process::Process,
    pub until_ns: u64,
}

pub(crate) const ERRAND_NS: u64 = 10000000000;

use super::{
    locate::{account_dir, home_dir},
    process::{Output, Process},
};
use std::{fs, io, path::Path, process::Command};

pub fn ask_signed(m: Member, now_ns: u64, wake: &Wake) -> Option<Errand> {
    let args = m.agent.profile().signed_in;
    if args.is_empty() {
        return None;
    }
    let cmd = member_command(
        m,
        args.iter().copied().map(String::from).collect(),
        home_dir().as_deref().unwrap_or("/"),
    )
    .ok()?;
    run_errand(m, Purpose::Ask, cmd, now_ns, wake)
}

pub fn sign_out(m: Member, now_ns: u64, wake: &Wake) -> Option<Errand> {
    if m.account == 0 {
        return None;
    }
    let args = m.agent.profile().sign_out;
    let cmd = member_command(
        m,
        args.iter().copied().map(String::from).collect(),
        home_dir().as_deref().unwrap_or("/"),
    )
    .ok()?;
    run_errand(m, Purpose::SignOut, cmd, now_ns, wake)
}

pub fn prepare_codex_account(id: u64) -> io::Result<()> {
    prepare_codex_account_in(&data_dir(), id)
}

pub(super) fn prepare_codex_account_in(data: &str, id: u64) -> io::Result<()> {
    if id == 0 {
        return Ok(());
    }
    let dir = format!("{data}/accounts/{id}");
    if Path::new(&dir).try_exists()? {
        return Ok(());
    }
    fs::create_dir_all(format!("{data}/accounts"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(&dir)?;
    }
    #[cfg(windows)]
    fs::create_dir(&dir)?;
    let path = format!("{dir}/config.toml");
    let auth = format!("{dir}/auth.json");
    if !Path::new(&path).try_exists()? && !Path::new(&auth).try_exists()? {
        atomic_write(
            &path,
            b"cli_auth_credentials_store = \"keyring\"\n",
            || Ok(!Path::new(&auth).try_exists()?),
            true,
        )?;
    }
    Ok(())
}

pub fn open_sign_in(m: Member, dir: &str, now_ns: u64, wake: &Wake) -> Option<Errand> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let program = locate(m.agent.program())?;
    if let Some(own) = account_dir(m) {
        fs::create_dir_all(own).ok()?
    }
    let dirs = locate::dirs();
    let dirs: Vec<_> = dirs.iter().filter_map(|p| p.to_str()).collect();
    let script = sign_in_script(
        &program,
        m.agent.profile().sign_in,
        &dirs,
        &(account_lines(m) + &proxy_lines()),
    );
    let mut cmd = Command::new("/bin/sh");
    cmd.env_remove(DEEPSEEK_VARIABLE)
        .env_remove(GO_VARIABLE)
        .args(["-c", r#"mkdir -p "$1" && cd "$1/.." && printf '%s' "$2" > sign-in.command && chmod 700 sign-in.command && exec /usr/bin/open sign-in.command"#, "sh", dir, &script]);
    run_errand(m, Purpose::SignIn, cmd, now_ns, wake)
}

fn account_lines(m: Member) -> String {
    let Some(dir) = account_dir(m) else {
        return String::new();
    };
    let profile = m.agent.profile();
    format!(
        "unset {}\nexport {}={}\n",
        profile.token_vars.join(" "),
        profile.account_var,
        quoted(&dir)
    )
}

/// The terminal starts with the variables of the shell, so those are not written to the script.
fn proxy_lines() -> String {
    let mut out = String::new();
    for (name, value) in super::proxy::added_variables() {
        out += &match value {
            Some(value) => format!("export {name}={}\n", quoted(&value)),
            None => format!("unset {name}\n"),
        };
    }
    out
}

pub(super) fn sign_in_script(program: &str, args: &[&str], dirs: &[&str], account: &str) -> String {
    let mut out = format!(
        "#!/bin/sh\nexport PATH={}\n{account}cd\nexec {}",
        quoted(&dirs.join(":")),
        quoted(program)
    );
    for arg in args {
        out.push(' ');
        out.push_str(&quoted(arg));
    }
    out.push('\n');
    out
}

fn quoted(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

impl Member {
    pub fn sign_in_line(self) -> String {
        let profile = self.agent.profile();
        let mut words = Vec::new();
        if let Some(dir) = account_dir(self) {
            let name = profile.account_var;
            words.push(if cfg!(windows) {
                format!("$env:{name}={};", quoted(&dir))
            } else {
                format!("{name}={}", quoted(&dir))
            });
        }
        words.push(profile.program.into());
        words.extend(profile.sign_in.iter().copied().map(String::from));
        words.join(" ")
    }
}

fn run_errand(
    member: Member,
    purpose: Purpose,
    cmd: Command,
    now_ns: u64,
    wake: &Wake,
) -> Option<Errand> {
    let child = Process::spawn(cmd, false, Output::Null, false, &[], wake).ok()?;
    Some(Errand {
        member,
        purpose,
        child,
        until_ns: now_ns.saturating_add(ERRAND_NS),
    })
}

impl Errand {
    pub fn over(&mut self, now_ns: u64) -> bool {
        while self.child.receive().is_some() {}
        now_ns >= self.until_ns || self.child.exited
    }

    pub fn finish(mut self) -> Option<bool> {
        while self.child.receive().is_some() {}
        match self.child.code {
            Some(0) => Some(true),
            Some(1) => Some(false),
            _ => None,
        }
    }
}
