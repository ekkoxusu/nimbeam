use super::*;
use nimbeam_git::{git::Git, shell::Shell};
use std::{
    env, fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

pub(super) type Result = std::result::Result<(), Box<dyn std::error::Error>>;
pub(super) struct TempDir(pub PathBuf);
impl TempDir {
    pub fn new() -> std::io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let dir = env::temp_dir().join(format!(
                "nimbeam-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&dir) {
                Ok(()) => return Ok(Self(dir)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) fn test_git(dir: &str) -> Repository {
    let vars = env::vars_os()
        .filter(|(name, _)| {
            let name = name.to_string_lossy();
            !name.starts_with("GIT_")
                && !matches!(name.as_ref(), "DEEPSEEK_API_KEY" | "OPENCODE_API_KEY")
        })
        .collect();
    let git = Git::find(&Shell::with_vars(vars))
        .expect("git must be installed for tests")
        .with_shared_trust(std::sync::Arc::clone(&super::git::SHARED_TRUST));
    Repository {
        git,
        cwd: dir.to_owned(),
        asked: false,
        staging: None,
        space: String::new(),
    }
}

pub(super) fn git(dir: &str, args: &[&str]) -> std::result::Result<String, GitError> {
    let result = test_git(dir).output(args, "", false, None)?;
    String::from_utf8(result.stdout).map_err(|_| GitError::access(dir))
}

/// Compares the files of `load_marks` with those of `load_change`.
fn check_marks(repo: &Repository, report: &Report) -> Result {
    let mut single = Vec::new();
    for file in &report.changes {
        let mut change = repo.load_change(&report.comparison, file)?;
        change.fold();
        change.hunks.clear();
        single.push(change)
    }
    let marks = repo.load_marks(&report.comparison, &report.changes)?;
    assert_eq!(marks, single);
    Ok(())
}

#[test]
fn a_diff_is_read_per_file_with_content_that_looks_like_a_header() {
    let text = b"diff --git a/a.sql b/a.sql\n--- a/a.sql\n+++ b/a.sql\n@@ -1,2 +1,2 @@\n--- old note\n+++ new note\n same\n\\ No newline at end of file\ndiff --git a/x b/y\nrename from x\nrename to y\ndiff --git a/p.png b/p.png\nBinary files a/p.png and b/p.png differ\n";
    let changes = read_diff(text, false);
    assert_eq!(changes.len(), 3);
    assert_eq!(changes[0].path, "a.sql");
    assert_eq!(
        (changes[0].added, changes[0].removed, changes[0].runs.len()),
        (1, 1, 4)
    );
    assert_eq!(changes[1].path, "y");
    assert!(changes[1].runs.is_empty());
    assert_eq!(changes[2].path, "p.png");
    assert_eq!(changes[2].runs.len(), 1);
}

#[test]
fn reject_and_undo_one_hunk_leave_the_index_other_hunks_and_other_files_alone() -> Result {
    let temp = TempDir::new()?;
    let dir = temp.0.to_str().ok_or("Invalid temporary path")?;
    let folder = format!("{dir}/sub [1]");
    fs::create_dir_all(&folder)?;
    let name = if cfg!(windows) {
        "-two 木"
    } else {
        "-two \"木\"\\x"
    };
    let path = format!("{folder}/{name}");
    let gap = "\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7\r\n8\r\n9\r\n";
    git(dir, &["init", "-q"])?;
    git(dir, &["config", "core.autocrlf", "false"])?;
    fs::write(&path, format!("first{gap}last"))?;
    git(dir, &["add", "."])?;
    let tree = git(dir, &["write-tree"])?;
    git(dir, &["update-ref", "refs/tags/base", tree.trim()])?;
    git(dir, &["symbolic-ref", "HEAD", "refs/tags/base"])?;
    fs::write(&path, format!("staged{gap}last"))?;
    git(dir, &["add", "."])?;
    let index = fs::read(format!("{dir}/.git/index"))?;
    let edited = format!("changed{gap}end");
    fs::write(&path, &edited)?;
    fs::write(format!("{dir}/other"), "keep")?;
    let repo = test_git(&folder);
    let report = repo.list_changes(&Sources {
        thread: 1,
        ..Default::default()
    })?;
    assert_eq!(report.changes.len(), 1);
    assert!(report.staged && report.changes[0].runs.is_empty());
    check_marks(&repo, &report)?;
    let file_change = repo.load_change(&report.comparison, &report.changes[0])?;
    let args = report.changes[0].arguments(&report.comparison, false);
    let diff = git(dir, &args.iter().map(String::as_str).collect::<Vec<_>>())?;
    let files = read_diff(diff.as_bytes(), false);
    assert_eq!(files.len(), 1);
    let file = &files[0];
    assert_eq!(file, &file_change);
    assert_eq!(file.path, format!("sub [1]/{name}"));
    assert_eq!(file.hunks.len(), 2);
    assert!(file.hunks.iter().all(|h| !h.id.is_empty()));
    let cut = read_diff(diff.as_bytes(), true);
    assert_eq!(cut[0].hunks[0].id, file.hunks[0].id);
    assert!(cut[0].hunks[1].id.is_empty());
    let mut invalid = diff.into_bytes();
    let i = invalid.len() - 2;
    invalid[i] = 255;
    let bad = read_diff(&invalid, false);
    assert_eq!(bad[0].hunks[0].id, file.hunks[0].id);
    assert!(bad[0].hunks[1].id.is_empty());
    let patch = file.patch(&file.hunks[1]);
    repo.apply(&patch, true)?;
    assert_eq!(fs::read_to_string(&path)?, format!("changed{gap}last"));
    let first = file.patch(&file.hunks[0]);
    repo.apply(&first, true)?;
    let hidden = repo.list_changes(&Sources::default())?;
    assert!(hidden.changes.is_empty() && hidden.staged_only == 1);
    repo.apply(&first, false)?;
    assert_eq!(fs::read(format!("{dir}/.git/index"))?, index);
    assert_eq!(fs::read_to_string(format!("{dir}/other"))?, "keep");
    repo.apply(&patch, false)?;
    assert_eq!(fs::read_to_string(&path)?, edited);
    fs::write(&path, format!("changed{gap}newer"))?;
    assert!(repo.apply(&patch, true).is_err());
    assert_eq!(fs::read_to_string(&path)?, format!("changed{gap}newer"));
    assert_eq!(fs::read(format!("{dir}/.git/index"))?, index);
    assert_eq!(fs::read_to_string(format!("{dir}/other"))?, "keep");
    Ok(())
}

#[test]
fn large_untracked_changes_do_not_hide_later_files_or_enter_staged_changes() -> Result {
    let temp = TempDir::new()?;
    let dir = temp.0.to_str().ok_or("Invalid temporary path")?;
    git(dir, &["init", "-q"])?;
    let repo = test_git(dir);
    fs::write(format!("{dir}/first"), "staged\n")?;
    git(dir, &["add", "first"])?;
    fs::write(
        format!("{dir}/big"),
        "long line\n".repeat(499999) + "needle\n",
    )?;
    fs::write(format!("{dir}/last"), "new\n")?;
    let staged = repo.list_changes(&Sources {
        thread: 7,
        scope: Scope::Staged,
        ..Default::default()
    })?;
    assert_eq!(staged.scope, Scope::Staged);
    assert_eq!(staged.changes.len(), 1);
    assert_eq!(staged.changes[0].path, "first");
    let report = repo.list_changes(&Sources {
        thread: 7,
        ..Default::default()
    })?;
    assert_eq!(report.changes.len(), 3);
    assert_eq!(report.changes[1].added, 500000);
    assert_eq!(report.changes[2].path, "last");
    let big = repo.load_change(&report.comparison, &report.changes[1])?;
    assert!(report.changes[1].runs.is_empty() && big.large);
    let mut hits = Vec::new();
    repo.search_change(&report.comparison, &big, 1, "needle", &mut hits)?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].file, 1);
    check_marks(&repo, &report)?;
    fs::remove_file(format!("{dir}/last"))?;
    let left = repo.load_marks(&report.comparison, &report.changes)?;
    assert_eq!(left.len(), 2);
    Ok(())
}

#[test]
fn comparison_handles_special_files_empty_repo_submodules_worktree_conflict_and_hooks() -> Result {
    // Empty repository: staged and untracked files, binary, spaces/quotes/Chinese, CRLF, no final newline.
    let temp = TempDir::new()?;
    let dir = temp.0.to_str().ok_or("Invalid temporary path")?;
    git(dir, &["init", "-q", "-b", "main"])?;
    git(dir, &["config", "user.name", "t"])?;
    git(dir, &["config", "user.email", "t@t"])?;
    git(dir, &["config", "commit.gpgsign", "false"])?;
    git(dir, &["config", "core.autocrlf", "false"])?;

    let special = if cfg!(windows) {
        "dir name/中文 file.txt"
    } else {
        "dir name/file \"中文\" name.txt"
    };
    fs::create_dir_all(format!("{dir}/dir name"))?;
    fs::write(format!("{dir}/{special}"), "one\r\ntwo\r\nthree")?;
    fs::write(format!("{dir}/bin.dat"), b"\x00\x01\x02\x89PNG\r\n")?;
    fs::write(format!("{dir}/old.txt"), "alpha\nbeta\n")?;
    git(dir, &["add", special, "old.txt"])?;
    let repo = test_git(dir);
    let empty_report = repo.list_changes(&Sources::default())?;
    assert!(empty_report.head.is_empty());
    assert!(empty_report.staged);
    assert_eq!(empty_report.changes.len(), 3);
    let bin_entry = empty_report
        .changes
        .iter()
        .find(|c| c.path == "bin.dat")
        .ok_or("missing binary file")?;
    assert_eq!((bin_entry.added, bin_entry.removed), (0, 0));
    let loaded_bin = repo.load_change(&empty_report.comparison, bin_entry)?;
    assert_eq!(loaded_bin.runs.len(), 1);
    assert_eq!(loaded_bin.runs[0].kind, LineKind::Place);
    let special_entry = empty_report
        .changes
        .iter()
        .find(|c| c.path == special)
        .ok_or("missing special path")?;
    let loaded_special = repo.load_change(&empty_report.comparison, special_entry)?;
    assert_eq!(loaded_special.added, 3);
    assert!(
        loaded_special
            .runs
            .iter()
            .any(|r| r.text.contains("\\ No newline at end of file"))
    );

    check_marks(&repo, &empty_report)?;

    // Commit initial state, then test rename, binary edit, CRLF + no-newline edit.
    git(dir, &["add", "."])?;
    git(dir, &["commit", "-q", "-m", "init"])?;
    git(dir, &["mv", "old.txt", "renamed.txt"])?;
    fs::write(format!("{dir}/renamed.txt"), "alpha\ngamma\n")?;
    fs::write(format!("{dir}/bin.dat"), b"\x00\xff\x02\x89PNG\r\n")?;
    fs::write(format!("{dir}/{special}"), "one\r\nTWO\r\nthree")?;
    let report = repo.list_changes(&Sources::default())?;
    assert!(report.changes.iter().any(|c| c.path == "old.txt"));
    assert!(report.changes.iter().any(|c| c.path == "renamed.txt"));
    assert!(report.changes.iter().any(|c| c.path == "bin.dat"));
    assert!(report.changes.iter().any(|c| c.path == special));
    for item in &report.changes {
        let loaded = repo.load_change(&report.comparison, item)?;
        assert_eq!(loaded.path, item.path);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{PermissionsExt, symlink};
        symlink("missing", format!("{dir}/link"))?;
        fs::write(format!("{dir}/run"), "")?;
        fs::set_permissions(format!("{dir}/run"), fs::Permissions::from_mode(0o755))?;
    }
    fs::write(format!("{dir}/empty b"), "")?;
    for mode in ["false", "true"] {
        git(dir, &["config", "core.fileMode", mode])?;
        check_marks(&repo, &repo.list_changes(&Sources::default())?)?
    }
    git(dir, &["clean", "-fdq"])?;

    // Submodule: pointer change is reported while dirty worktree inside submodule is ignored.
    let sub_origin = TempDir::new()?;
    let sub_dir = sub_origin.0.to_str().ok_or("Invalid temporary path")?;
    git(sub_dir, &["init", "-q", "-b", "main"])?;
    git(sub_dir, &["config", "user.name", "t"])?;
    git(sub_dir, &["config", "user.email", "t@t"])?;
    git(sub_dir, &["config", "commit.gpgsign", "false"])?;
    fs::write(format!("{sub_dir}/s.txt"), "v1\n")?;
    git(sub_dir, &["add", "."])?;
    git(sub_dir, &["commit", "-q", "-m", "s1"])?;
    let s1 = git(sub_dir, &["rev-parse", "HEAD"])?.trim().to_owned();
    fs::write(format!("{sub_dir}/s.txt"), "v2\n")?;
    git(sub_dir, &["add", "."])?;
    git(sub_dir, &["commit", "-q", "-m", "s2"])?;
    git(dir, &["reset", "--hard", "-q", "HEAD"])?;
    let sub_url = if cfg!(windows) {
        format!("file:///{}", sub_dir.replace('\\', "/"))
    } else {
        format!("file://{sub_dir}")
    };
    git(
        dir,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            &sub_url,
            "sub",
        ],
    )?;
    git(dir, &["commit", "-q", "-m", "add sub"])?;
    fs::write(format!("{dir}/sub/untracked.txt"), "dirty\n")?;
    let dirty_sub_report = repo.list_changes(&Sources::default())?;
    assert!(dirty_sub_report.changes.is_empty());
    fs::remove_file(format!("{dir}/sub/untracked.txt"))?;
    git(&format!("{dir}/sub"), &["checkout", "-q", &s1])?;
    let moved_sub_report = repo.list_changes(&Sources::default())?;
    assert_eq!(moved_sub_report.changes.len(), 1);
    assert_eq!(moved_sub_report.changes[0].path, "sub");
    let loaded_sub =
        repo.load_change(&moved_sub_report.comparison, &moved_sub_report.changes[0])?;
    check_marks(&repo, &moved_sub_report)?;
    assert!(loaded_sub.runs.iter().any(|r| r.text.contains(&s1)));
    git(&format!("{dir}/sub"), &["checkout", "-q", "main"])?;

    // Worktree: scan, load, and commit inside a linked worktree.
    let wt_parent = TempDir::new()?;
    let wt_path = wt_parent.0.join("wt");
    let wt_str = wt_path.to_str().ok_or("Invalid temporary path")?;
    git(dir, &["worktree", "add", "-q", "-b", "wt-branch", wt_str])?;
    fs::write(wt_path.join("wt.txt"), "worktree line\n")?;
    let wt_repo = test_git(wt_str);
    let wt_report = wt_repo.list_changes(&Sources::default())?;
    assert_eq!(wt_report.branch, "wt-branch");
    assert_eq!(wt_report.changes.len(), 1);
    assert_eq!(wt_report.changes[0].path, "wt.txt");
    let wt_loaded = wt_repo.load_change(&wt_report.comparison, &wt_report.changes[0])?;
    wt_repo.commit(
        &wt_report.head,
        &wt_report.branch,
        &[wt_loaded.selection()],
        "worktree commit",
    )?;
    assert!(
        wt_repo
            .list_changes(&Sources::default())?
            .changes
            .is_empty()
    );

    // Hooks: untrusted repository allows read-only comparison without running hooks, blocks commit until trusted.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let marker = temp.0.join("hook-ran");
        let hook = temp.0.join(".git/hooks/pre-commit");
        // The hook formats the selected file and adds another one.
        let format =
            "echo formatted > hooked.txt; echo made > made.txt; git add hooked.txt made.txt";
        let text = format!("#!/bin/sh\ntouch '{}'\n{format}\n", marker.display());
        fs::write(&hook, text)?;
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755))?;
        fs::write(format!("{dir}/hooked.txt"), "hello\n")?;
        let hooked_report = repo.list_changes(&Sources::default())?;
        let hooked = hooked_report
            .changes
            .iter()
            .find(|c| c.path == "hooked.txt")
            .ok_or("missing hooked file")?;
        let loaded = repo.load_change(&hooked_report.comparison, hooked)?;
        assert!(!marker.exists());
        let risks = repo
            .git()
            .untrusted(&repo.trust_root())
            .ok_or("expected untrusted risks")?;
        assert!(risks.items.iter().any(|i| i == "hooks/pre-commit"));
        let err = repo
            .commit(
                &hooked_report.head,
                &hooked_report.branch,
                &[loaded.selection()],
                "blocked",
            )
            .unwrap_err();
        assert!(err.to_string().contains("Trust the repository first"));
        assert!(!marker.exists());
        super::git::SHARED_TRUST
            .lock()
            .map_err(|_| "trust lock")?
            .record(&repo.trust_root(), risks.fingerprint);
        repo.commit(
            &hooked_report.head,
            &hooked_report.branch,
            &[loaded.selection()],
            "trusted commit",
        )?;
        assert!(marker.exists());
        assert_eq!(git(dir, &["show", "HEAD:hooked.txt"])?, "formatted\n");
        assert_eq!(git(dir, &["diff", "--cached", "--name-only"])?, "");
        fs::remove_file(&hook)?;
    }

    // Merge conflict: comparison reports conflicted file and check_operation blocks commit.
    git(dir, &["checkout", "-q", "-b", "side"])?;
    fs::write(format!("{dir}/conflict.txt"), "side\n")?;
    git(dir, &["add", "conflict.txt"])?;
    git(dir, &["commit", "-q", "-m", "side"])?;
    git(dir, &["checkout", "-q", "main"])?;
    fs::write(format!("{dir}/conflict.txt"), "main\n")?;
    git(dir, &["add", "conflict.txt"])?;
    git(dir, &["commit", "-q", "-m", "main"])?;
    let _ = git(dir, &["merge", "side"]);
    fs::write(format!("{dir}/bin.dat"), "before the conflict\n")?;
    assert!(repo.check_operation().is_err());
    let conflict_report = repo.list_changes(&Sources::default())?;
    assert!(
        conflict_report
            .changes
            .iter()
            .any(|c| c.path == "conflict.txt")
    );
    check_marks(&repo, &conflict_report)?;
    let staged_conflict = repo.list_changes(&Sources {
        scope: Scope::Staged,
        ..Default::default()
    })?;
    assert!(staged_conflict.changes.iter().all(|c| !c.path.is_empty()));
    let conflict_item = conflict_report
        .changes
        .iter()
        .find(|c| c.path == "conflict.txt")
        .ok_or("missing conflict file")?;
    let loaded_conflict = repo.load_change(&conflict_report.comparison, conflict_item)?;
    assert!(
        loaded_conflict
            .runs
            .iter()
            .any(|r| r.text.contains("<<<<<<<"))
    );

    Ok(())
}
