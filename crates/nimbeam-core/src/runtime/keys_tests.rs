use super::sign_in::prepare_codex_account_in;
use crate::test_dir::TempDir;
use std::{fs, io, path::Path};

#[test]
fn only_a_newly_created_codex_account_gets_keyring_storage() -> io::Result<()> {
    let temp = TempDir::new()?;
    let root = Path::new(&temp.0).join("accounts");
    fs::create_dir_all(root.join("2"))?;
    for id in [0, 2, 3] {
        prepare_codex_account_in(&temp.0, id)?
    }
    assert!(!root.join("0").exists() && !root.join("2/config.toml").exists());
    let path = root.join("3/config.toml");
    assert_eq!(
        fs::read_to_string(&path)?,
        "cli_auth_credentials_store = \"keyring\"\n"
    );
    fs::write(&path, "existing")?;
    prepare_codex_account_in(&temp.0, 3)?;
    assert_eq!(fs::read_to_string(path)?, "existing");
    Ok(())
}

#[test]
fn usage_keys_are_independent_and_survive_wiping_only_as_presence() {
    use crate::{Agent, Usage, Wake};
    let mut u = Usage::default();
    let wake = Wake::new(std::sync::Arc::new(|| {}), 0);
    assert!(!u.show_usage(Agent::OpenCode) && !u.show_usage(Agent::DeepSeek));
    assert!(!u.key_ready(Agent::OpenCode, &wake));
    assert!(u.go_key.wanted && !u.deepseek.wanted);
    u.go_key.received(&mut b"fixture".to_vec());
    assert!(u.key_ready(Agent::OpenCode, &wake));
    u.go_key.finish();
    assert!(u.go_key.value().is_empty());
    assert!(u.show_usage(Agent::OpenCode) && !u.show_usage(Agent::DeepSeek));
    assert!(!u.key_ready(Agent::OpenCode, &wake) && u.go_key.wanted);
    u.go_key.received(&mut vec![]);
    assert!(u.key_ready(Agent::OpenCode, &wake) && !u.go_key.wanted);
    u.deepseek.environment = b"other-fixture".to_vec();
    assert!(!u.show_usage(Agent::OpenCode) && u.show_usage(Agent::DeepSeek));
    assert!(!u.key_ready(Agent::DeepSeek, &wake) && u.deepseek.wanted);
    u.deepseek.received(&mut vec![]);
    assert!(u.key_ready(Agent::DeepSeek, &wake) && !u.deepseek.wanted);
    assert!(u.show_usage(Agent::Claude));
}

#[test]
fn a_probed_key_is_known_without_being_read() {
    use crate::{Agent, Usage, Wake};
    let mut u = Usage::default();
    let wake = Wake::new(std::sync::Arc::new(|| {}), 0);
    u.go_key.probe(false);
    assert!(u.go_key.checked && !u.show_usage(Agent::OpenCode));
    assert!(u.key_ready(Agent::OpenCode, &wake) && !u.go_key.wanted);
    u.deepseek.probe(true);
    assert!(u.show_usage(Agent::DeepSeek));
    assert!(!u.key_ready(Agent::DeepSeek, &wake) && u.deepseek.wanted);
}

#[cfg(unix)]
#[test]
fn opencode_local_acp_receives_only_the_go_key_and_redacts_it() -> io::Result<()> {
    use super::process::Message;
    use crate::{Agent, Job, Usage, Wake, with_path};
    use std::{
        os::unix::fs::PermissionsExt,
        time::{Duration, Instant},
    };
    let dir = TempDir::new()?;
    let path = Path::new(&dir.0).join("opencode");
    fs::write(
        &path,
        r#"#!/bin/sh
[ "$#" = 1 ] && [ "$1" = acp ] || exit 2
[ "$OPENCODE_API_KEY" = fixture-go ] && [ -z "$DEEPSEEK_API_KEY" ] || exit 3
read -r request || exit 4
printf '%s\n' "$OPENCODE_API_KEY"
"#,
    )?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    let mut u = Usage::default();
    u.deepseek.received(&mut b"fixture-ds".to_vec());
    u.go_key.received(&mut b"fixture-go".to_vec());
    let wake = Wake::new(std::sync::Arc::new(|| {}), 0);
    let mut job = Job {
        folder: dir.0.clone(),
        ..Job::default()
    };
    job.seat.agent = Agent::OpenCode;
    let mut p = with_path(Some(&dir.0), || {
        super::player::start(job, &u, &mut vec![], &wake)
    })?;
    u.go_key.finish();
    let start = Instant::now();
    let mut masked = false;
    while start.elapsed() < Duration::from_secs(5) {
        while let Some(msg) = p.child.receive() {
            if let Message::Out(line) = msg {
                masked = line.0.trim_ascii() == b"**********";
            }
        }
        if p.child.exited && p.child.eof {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(p.child.code, Some(0));
    assert!(masked);
    Ok(())
}
