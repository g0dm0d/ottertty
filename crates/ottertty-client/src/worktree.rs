//! Git worktrees with a branch of their own, kept outside the repository so that tools
//! that scan it don't see the work twice. git runs as a program with arguments, never
//! through a shell, and never asks for anything on a terminal.

use anyhow::{Result, bail};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// A worktree with a branch of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worktree {
    pub name: String,
    pub branch: String,
    pub directory: PathBuf,
}

/// Adds the worktree `name` next to the main worktree, on a new branch `name` from the
/// HEAD of `from` when that branch does not exist yet, and on the branch of that name
/// when it does. `from` is any directory in the repository or in one of its worktrees.
/// Fails and changes nothing when the directory is there already.
pub fn add(from: &Path, name: &str) -> Result<Worktree> {
    check_name(from, name)?;
    let directory = place(from, name)?;
    if directory.exists() {
        bail!("{} is there already", directory.display());
    }
    let mut args = vec!["worktree".to_owned(), "add".into()];
    if !branch_exists(from, name)? {
        args.extend(["-b".to_owned(), name.into()]);
    }
    args.push(directory.to_string_lossy().into_owned());
    git(from, &args)?;
    Ok(worktree(name, directory))
}

/// Removes the worktree `name`; the branch stays. git refuses when there are changes or
/// files git doesn't know, and its words go through. The `.worktrees` folder goes too
/// when it is empty then.
pub fn remove(from: &Path, name: &str) -> Result<Worktree> {
    check_name(from, name)?;
    let directory = place(from, name)?;
    git(from, &["worktree".to_owned(), "remove".into(), directory.to_string_lossy().into_owned()])?;
    // Only an empty folder, so the worktrees of others stay.
    if let Some(folder) = directory.parent() {
        let _ = fs::remove_dir(folder);
    }
    Ok(worktree(name, directory))
}

/// The worktree `name` of the repository that holds `from`, for looking at it before
/// removing it. Fails when there is no such worktree.
pub fn find(from: &Path, name: &str) -> Result<Worktree> {
    check_name(from, name)?;
    let directory = place(from, name)?;
    let listing = git(from, &["worktree".into(), "list".into(), "--porcelain".into()])?;
    let line = format!("worktree {}", directory.display());
    if !directory.exists() || !String::from_utf8_lossy(&listing.stdout).lines().any(|l| l == line) {
        bail!("there is no worktree named {name}");
    }
    Ok(worktree(name, directory))
}

/// The lines of `git status --porcelain` in the worktree: its changes and the files git
/// doesn't know. Some means work that is not committed.
pub fn changes(wt: &Worktree) -> Result<Vec<String>> {
    let out = git(&wt.directory, &["status".to_owned(), "--porcelain".into()])?;
    Ok(String::from_utf8_lossy(&out.stdout).lines().map(str::to_owned).collect())
}

/// Where the worktree `name` lies: in `<the main worktree's folder>.worktrees`, outside
/// the repository. The main worktree is the first one `git worktree list` names.
fn place(from: &Path, name: &str) -> Result<PathBuf> {
    let out = git(from, &["worktree".into(), "list".into(), "--porcelain".into()])
        .map_err(|e| not_in_repository(from, &e.to_string()))?;
    let listing = String::from_utf8_lossy(&out.stdout);
    let main = listing
        .lines()
        .find_map(|line| line.strip_prefix("worktree "))
        .ok_or_else(|| anyhow::anyhow!("git named no worktree"))?;
    let main = Path::new(main);
    let Some(parent) = main.parent() else {
        bail!("the main worktree is the root of the disk, which has no room for worktrees");
    };
    let folder =
        main.file_name().ok_or_else(|| anyhow::anyhow!("the main worktree {} has no folder name", main.display()))?;
    Ok(parent.join(format!("{}.worktrees", folder.to_string_lossy())).join(name))
}

/// True when the branch `name` exists.
fn branch_exists(from: &Path, name: &str) -> Result<bool> {
    let args = ["show-ref".into(), "--verify".into(), "--quiet".into(), format!("refs/heads/{name}")];
    let out = run(from, &args)?;
    match out.status.code() {
        Some(0) => Ok(true),
        // A branch that is not there is not a failure.
        Some(1) => Ok(false),
        _ => Err(anyhow::anyhow!("{}", git_words(&out))),
    }
}

/// A name for a worktree and a branch: letters, digits, ".", "_" and "-", not empty, at
/// most 100 characters, not starting with "-" or ".", and one git accepts as a branch.
fn check_name(from: &Path, name: &str) -> Result<()> {
    if name.is_empty() {
        bail!("the name is empty");
    }
    if name.chars().count() > 100 {
        bail!("the name is longer than 100 characters");
    }
    let plain = |c: char| c.is_alphanumeric() || matches!(c, '.' | '_' | '-');
    if !name.chars().all(plain) || name.starts_with('-') || name.starts_with('.') {
        bail!(
            "\"{name}\" is not a valid name: names may only have letters, digits, \".\", \"_\" and \"-\", \
             and may not start with \"-\" or \".\""
        );
    }
    let out = run(from, &["check-ref-format".into(), "--branch".into(), name.into()])
        .map_err(|e| anyhow::anyhow!("can't check the name with git: {e}"))?;
    if !out.status.success() {
        bail!("{}", git_words(&out));
    }
    Ok(())
}

/// Runs git with arguments in `dir`, whatever it answers.
fn run(dir: &Path, args: &[String]) -> Result<Output> {
    Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        // Its messages are looked at.
        .env("LC_ALL", "C")
        .output()
        .map_err(|e| anyhow::anyhow!("can't run git in {}: {e}", dir.display()))
}

/// Runs git with arguments in `dir`, and fails with git's own words when git says no.
fn git(dir: &Path, args: &[String]) -> Result<Output> {
    let out = run(dir, args)?;
    if out.status.success() {
        return Ok(out);
    }
    Err(anyhow::anyhow!("{}", git_words(&out)))
}

/// What git said about its failure, without the progress before it and the "fatal:" prefix.
fn git_words(out: &Output) -> String {
    let all = String::from_utf8_lossy(&out.stderr).trim().to_owned();
    all.rsplit_once("fatal: ").map_or(all.clone(), |(_, why)| why.to_owned())
}

/// The repository check git makes for us, in our words.
fn not_in_repository(from: &Path, why: &str) -> anyhow::Error {
    if why.contains("not a git repository") {
        anyhow::anyhow!("{} isn't in a git repository", from.display())
    } else {
        anyhow::anyhow!("{why}")
    }
}

fn worktree(name: &str, directory: PathBuf) -> Worktree {
    Worktree { name: name.into(), branch: name.into(), directory }
}
