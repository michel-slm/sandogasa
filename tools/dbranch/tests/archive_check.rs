// SPDX-License-Identifier: Apache-2.0 OR MIT

//! `dbranch check --archive`, end to end: git is the real one, with
//! the packaging remote on disk, and `rmadison`, `curl` and
//! `pristine-tar` are stubs answering for the archive and debaudit, on
//! a `PATH` that holds nothing else, so nothing reaches the network.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The SHA-256 of "orig\n", which the stub `pristine-tar` writes.
const ORIG: &str = "dd0aec17a1d2d8ad52db01924d64a79379d73aefe386d41f8e785d073b827649";

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn which(name: &str) -> PathBuf {
    std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|d| d.join(name))
        .find(|p| p.is_file())
        .unwrap_or_else(|| panic!("{name} not found"))
}

/// `pkg/`, a checkout of damo at 1.0-1, whose `origin` is `remote.git`
/// with only the Debian branch; the tags and a `pristine-tar` branch
/// with an entry for `entry` are here only. `bin/` holds the stubs.
fn fixture(entry: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let p = &dir.path().join("pkg");
    std::fs::create_dir_all(p.join("debian/source")).unwrap();
    git(dir.path(), &["init", "-q", "--bare", "remote.git"]);
    git(p, &["init", "-q", "-b", "pristine-tar"]);
    for (key, value) in [
        ("user.name", "T"),
        ("user.email", "t@x"),
        ("commit.gpgsign", "false"),
        ("tag.gpgsign", "false"),
    ] {
        git(p, &["config", key, value]);
    }
    git(p, &["remote", "add", "origin", "../remote.git"]);
    std::fs::write(p.join(format!("{entry}.delta")), "").unwrap();
    git(p, &["add", "-A"]);
    git(p, &["commit", "-qm", "pristine-tar data"]);
    git(p, &["switch", "-q", "--orphan", "main"]);
    std::fs::create_dir_all(p.join("debian/source")).unwrap();
    let write = |path: &str, text: &str| std::fs::write(p.join(path), text).unwrap();
    write(
        "debian/changelog",
        "damo (1.0-1) unstable; urgency=medium\n\n  * x\n\n \
         -- T <t@x>  Fri, 13 Nov 2026 21:19:42 +0000\n",
    );
    write("debian/source/format", "3.0 (quilt)\n");
    write(
        "debian/gbp.conf",
        "[DEFAULT]\ndebian-branch = main\npristine-tar = True\n",
    );
    git(p, &["add", "-A"]);
    git(p, &["commit", "-qm", "packaging"]);
    git(p, &["tag", "upstream/1.0"]);
    git(p, &["tag", "debian/1.0-1"]);
    git(p, &["push", "-q", "-u", "origin", "main"]);

    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    for tool in ["git", "sha256sum"] {
        std::os::unix::fs::symlink(which(tool), bin.join(tool)).unwrap();
    }
    stub(&dir, "rmadison", "echo 'damo | 1.0-1 | unstable | source'");
    stub(&dir, "pristine-tar", "echo orig > \"$2\"");
    archive(&dir, "907 - tarballs identical");
    dir
}

fn stub(dir: &tempfile::TempDir, name: &str, body: &str) {
    sandogasa_config::test_support::install_stand_in(
        &dir.path().join("bin").join(name),
        &format!("#!/bin/sh\n{body}\n"),
    );
}

/// A `curl` answering with the archive's `.dsc` and with debaudit's
/// `diagnostic` for git2orig, and no result for git2dsc.
fn archive(dir: &tempfile::TempDir, diagnostic: &str) {
    stub(
        dir,
        "curl",
        &format!(
            "for url; do :; done\ncase $url in\n\
             */damo_1.0-1.dsc) echo 'Checksums-Sha256:'\n\
             echo ' {ORIG} 5 damo_1.0.orig.tar.xz' ;;\n\
             */git2orig_results*) echo '{{\"data\": [{{\"source\": \"damo\", \
             \"version\": \"1.0-1\", \"dsc_sha256\": \"ab\", \"ts\": \"2026-12-04T1\", \
             \"diagnostic\": \"{diagnostic}\"}}]}}' ;;\n\
             */git2dsc_results*) echo '{{\"data\": []}}' ;;\n\
             *) echo \"unexpected $url\" >&2; exit 22 ;;\nesac"
        ),
    );
}

/// Run `dbranch check --archive --json`: whether it passed, the
/// findings about the archive, and stderr.
fn check(dir: &tempfile::TempDir) -> (bool, Vec<serde_json::Value>, String) {
    check_in(dir, tempfile::tempdir().unwrap().path())
}

/// [`check`], with this home directory.
fn check_in(dir: &tempfile::TempDir, home: &Path) -> (bool, Vec<serde_json::Value>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_dbranch"))
        .args(["--no-defaults", "check", "--archive", "--json"])
        .current_dir(dir.path().join("pkg"))
        .env("PATH", dir.path().join("bin"))
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    let findings: Vec<serde_json::Value> =
        serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {err}"));
    let about_archive = findings
        .into_iter()
        .filter(|f| {
            let check = f["check"].as_str().unwrap();
            check.starts_with("archive-") || check.starts_with("debaudit")
        })
        .collect();
    (out.status.success(), about_archive, err)
}

fn checks(findings: &[serde_json::Value]) -> Vec<&str> {
    findings
        .iter()
        .map(|f| f["check"].as_str().unwrap())
        .collect()
}

#[test]
fn what_was_never_pushed_is_listed_with_the_pushes() {
    let dir = fixture("damo_1.0.orig.tar.xz");
    let (ok, found, err) = check(&dir);
    assert!(ok, "none of it blocks a sponsor: {err}");
    let commands: Vec<&str> = found
        .iter()
        .map(|f| f["command"].as_str().unwrap())
        .collect();
    assert_eq!(
        commands,
        [
            "git push origin tag debian/1.0-1",
            "git push origin tag upstream/1.0",
            "git push origin pristine-tar",
        ],
        "{found:?}"
    );
    assert!(err.contains("git2orig: 907 - tarballs identical"), "{err}");
    assert!(err.contains("no git2dsc result for damo 1.0-1"), "{err}");
}

#[test]
fn a_remote_that_has_it_all_is_checked_from_a_clone_that_does_not() {
    let dir = fixture("damo_1.0.orig.tar.xz");
    let p = &dir.path().join("pkg");
    git(p, &["push", "-q", "origin", "--tags", "pristine-tar"]);
    // Another clone, with only the Debian branch.
    std::fs::rename(p, dir.path().join("first")).unwrap();
    git(
        dir.path(),
        &[
            "clone",
            "-q",
            "--no-local",
            "--single-branch",
            "--no-tags",
            "-b",
            "main",
            "remote.git",
            "pkg",
        ],
    );
    let before = git(p, &["for-each-ref"]);
    let (ok, found, err) = check(&dir);
    assert!(ok, "{err}");
    assert!(found.is_empty(), "{found:?}");
    assert!(err.contains("Recreating damo_1.0.orig.tar.xz"), "{err}");
    assert_eq!(git(p, &["for-each-ref"]), before, "no ref moved");
    assert!(!p.join(".git/FETCH_HEAD").exists());
    assert_eq!(git(p, &["status", "--porcelain"]), "");

    // The entry is there, and gives something else, or nothing.
    stub(&dir, "pristine-tar", "echo other > \"$2\"");
    let (_, found, _) = check(&dir);
    assert_eq!(checks(&found), ["archive-orig-not-recreated"]);
    assert!(
        found[0]["message"]
            .as_str()
            .unwrap()
            .contains("it gives one")
    );
    stub(
        &dir,
        "pristine-tar",
        "echo 'pristine-tar: no tree' >&2; exit 1",
    );
    let (_, found, _) = check(&dir);
    assert!(
        found[0]["message"]
            .as_str()
            .unwrap()
            .contains("pristine-tar: no tree"),
        "{found:?}"
    );

    std::fs::remove_file(dir.path().join("bin/pristine-tar")).unwrap();
    let (ok, found, err) = check(&dir);
    assert!(ok && found.is_empty(), "{found:?}");
    assert!(err.contains("note: pristine-tar not found"), "{err}");
}

#[test]
fn an_entry_in_another_compression_does_not_count() {
    let dir = fixture("damo_1.0.orig.tar.gz");
    archive(&dir, "310 - no commit found");
    let p = &dir.path().join("pkg");
    git(p, &["push", "-q", "origin", "--tags", "pristine-tar"]);
    let (_, found, _) = check(&dir);
    assert_eq!(
        checks(&found),
        ["archive-orig-not-in-pristine-tar", "debaudit-failed"]
    );
    assert!(
        found[1]["items"][0]
            .as_str()
            .unwrap()
            .contains("310 - no commit")
    );
    let pool = "https://deb.debian.org/debian/pool/main/d/damo";
    let commit = format!(
        "curl -fLo /tmp/damo_1.0.orig.tar.xz {pool}/damo_1.0.orig.tar.xz && \
         pristine-tar commit /tmp/damo_1.0.orig.tar.xz refs/tags/upstream/1.0 && \
         git push origin pristine-tar"
    );
    assert_eq!(found[0]["command"], *commit);

    // The tag it is committed against may only be on the remote, or
    // nowhere.
    git(p, &["tag", "-d", "upstream/1.0"]);
    let (_, found, _) = check(&dir);
    assert_eq!(
        found[0]["command"],
        format!("git fetch origin tag upstream/1.0 && {commit}")
    );
    git(p, &["push", "-q", "origin", ":refs/tags/upstream/1.0"]);
    let (_, found, _) = check(&dir);
    assert_eq!(found[0]["check"], "archive-upstream-tag-missing");
    assert!(found[1]["command"].is_null());
    assert!(
        found[1]["message"]
            .as_str()
            .unwrap()
            .ends_with("takes the tag upstream/1.0 first.")
    );
}

#[test]
fn an_entry_fixed_here_only_needs_the_push() {
    let dir = fixture("damo_1.0.orig.tar.xz");
    let p = &dir.path().join("pkg");
    git(p, &["push", "-q", "origin", "--tags", "pristine-tar"]);
    git(p, &["switch", "-q", "pristine-tar"]);
    std::fs::write(p.join("damo_1.0.orig.tar.xz.delta"), "fixed").unwrap();
    git(p, &["commit", "-qam", "fix the entry"]);
    git(p, &["switch", "-q", "main"]);
    // Gives the archive's tarball from the fixed entry only.
    stub(
        &dir,
        "pristine-tar",
        "[ \"$(git -C \"${2%/*}\" show pristine-tar:damo_1.0.orig.tar.xz.delta)\" = fixed ] \\\n\
         && echo orig > \"$2\" || echo other > \"$2\"",
    );
    let (_, found, _) = check(&dir);
    assert_eq!(checks(&found), ["archive-orig-not-recreated"]);
    assert_eq!(found[0]["command"], "git push origin pristine-tar");

    // Untried, it may be no better.
    std::fs::remove_file(dir.path().join("bin/pristine-tar")).unwrap();
    git(p, &["push", "-q", "origin", ":pristine-tar"]);
    let (_, found, _) = check(&dir);
    assert_eq!(checks(&found), ["archive-orig-not-in-pristine-tar"]);
    assert!(found[0]["command"].is_null());
    assert!(
        found[0]["message"]
            .as_str()
            .unwrap()
            .contains("could not be tried")
    );
}

/// A push of a branch that doesn't include the remote's is refused.
#[test]
fn a_branch_behind_the_remotes_is_brought_up_to_date_first() {
    let dir = fixture("damo_1.0.orig.tar.gz");
    let p = &dir.path().join("pkg");
    git(p, &["push", "-q", "origin", "--tags", "pristine-tar"]);
    let old = git(p, &["rev-parse", "pristine-tar"]);
    git(p, &["switch", "-q", "pristine-tar"]);
    git(p, &["commit", "-q", "--allow-empty", "-m", "another entry"]);
    git(p, &["push", "-q", "origin", "pristine-tar"]);
    git(p, &["reset", "-q", "--hard", &old]);
    git(p, &["switch", "-q", "main"]);
    let (_, found, _) = check(&dir);
    let command = found[0]["command"].as_str().unwrap();
    assert!(
        command.starts_with("git fetch origin pristine-tar:pristine-tar && curl "),
        "{command}"
    );

    // Diverged, with an entry here that gives the tarball.
    git(p, &["switch", "-q", "pristine-tar"]);
    std::fs::write(p.join("damo_1.0.orig.tar.xz.delta"), "").unwrap();
    git(p, &["add", "-A"]);
    git(p, &["commit", "-qm", "the entry"]);
    git(p, &["switch", "-q", "main"]);
    let (_, found, _) = check(&dir);
    assert!(found[0]["command"].is_null(), "{found:?}");
    assert!(
        found[0]["message"]
            .as_str()
            .unwrap()
            .contains("does not include origin's")
    );
}

/// What only this clone has doesn't count, and what only the remote's
/// history has does.
#[test]
fn a_tree_is_looked_for_where_a_fresh_clone_has_it() {
    let dir = fixture("damo_1.0.orig.tar.xz");
    let p = &dir.path().join("pkg");
    git(p, &["switch", "-q", "--orphan", "upstream"]);
    std::fs::write(p.join("damo.py"), "first import\n").unwrap();
    git(p, &["add", "-A"]);
    git(p, &["commit", "-qm", "first import"]);
    let tree = git(p, &["rev-parse", "HEAD^{tree}"]);
    git(p, &["switch", "-q", "pristine-tar"]);
    std::fs::write(p.join("damo_1.0.orig.tar.xz.id"), format!("{tree}\n")).unwrap();
    git(p, &["add", "-A"]);
    git(p, &["commit", "-qm", "its id"]);
    git(p, &["switch", "-q", "main"]);
    git(p, &["push", "-q", "origin", "--tags", "pristine-tar"]);
    stub(
        &dir,
        "pristine-tar",
        &format!("git -C \"${{2%/*}}\" cat-file -e {tree} && echo orig > \"$2\""),
    );
    let (_, found, _) = check(&dir);
    assert_eq!(checks(&found), ["archive-orig-not-recreated"]);

    // A later commit on top, so that it is not the tip's.
    git(p, &["switch", "-q", "upstream"]);
    std::fs::write(p.join("damo.py"), "second\n").unwrap();
    git(p, &["commit", "-qam", "second"]);
    git(p, &["push", "-q", "origin", "upstream"]);
    git(p, &["switch", "-q", "main"]);
    let (_, found, err) = check(&dir);
    assert!(found.is_empty(), "{found:?}");
    assert!(err.contains("Getting all of"), "{err}");
}

/// gbp commits the main tarball against upstream's tree without the
/// components' directories, which no commit has.
#[test]
fn component_tarballs_get_the_main_ones_tree() {
    let dir = fixture("damo_1.0.orig.tar.xz");
    let p = &dir.path().join("pkg");
    git(p, &["switch", "-q", "--orphan", "upstream"]);
    std::fs::create_dir(p.join("docs")).unwrap();
    std::fs::write(p.join("docs/index"), "docs\n").unwrap();
    std::fs::write(p.join("damo.py"), "damo\n").unwrap();
    git(p, &["add", "-A"]);
    git(p, &["commit", "-qm", "New upstream version 1.0"]);
    git(p, &["tag", "-f", "upstream/1.0"]);
    git(p, &["rm", "-qr", "docs"]);
    let main_tree = git(p, &["write-tree"]);
    git(p, &["reset", "-q", "--hard"]);
    git(p, &["switch", "-q", "pristine-tar"]);
    std::fs::write(p.join("damo_1.0.orig-docs.tar.xz.delta"), "").unwrap();
    git(p, &["add", "-A"]);
    git(p, &["commit", "-qm", "docs"]);
    git(p, &["switch", "-q", "main"]);
    git(p, &["push", "-q", "origin", "--tags", "pristine-tar"]);
    std::fs::remove_dir_all(p).unwrap();
    git(
        dir.path(),
        &[
            "clone",
            "-q",
            "--no-local",
            "remote.git",
            "pkg",
            "-b",
            "main",
        ],
    );
    let curl = dir.path().join("bin/curl");
    let text = std::fs::read_to_string(&curl).unwrap().replace(
        " 5 damo_1.0.orig.tar.xz'",
        &format!(" 5 damo_1.0.orig.tar.xz'; echo ' {ORIG} 5 damo_1.0.orig-docs.tar.xz'"),
    );
    sandogasa_config::test_support::install_stand_in(&curl, &text);
    stub(
        &dir,
        "pristine-tar",
        &format!("git -C \"${{2%/*}}\" cat-file -e {main_tree} && echo orig > \"$2\""),
    );
    let (ok, found, err) = check(&dir);
    assert!(ok && found.is_empty(), "{found:?} {err}");

    // The missing tag is the finding, not the entry: the tree is made
    // from the tag here or, without one, not tried.
    git(p, &["push", "-q", "origin", ":refs/tags/upstream/1.0"]);
    let (_, found, err) = check(&dir);
    assert_eq!(checks(&found), ["archive-upstream-tag-missing"], "{err}");
    git(p, &["tag", "-d", "upstream/1.0"]);
    git(p, &["update-ref", "refs/keep", "origin/main"]);
    git(
        p,
        &["push", "-q", "origin", "refs/keep:refs/tags/upstream/1.0"],
    );

    // Their entries take more than a command to replace.
    stub(&dir, "pristine-tar", "exit 1");
    let (_, found, _) = check(&dir);
    assert_eq!(found.len(), 2);
    assert!(found[0]["command"].is_null());
    assert!(
        found[0]["message"]
            .as_str()
            .unwrap()
            .contains("gbp-pristine-tar(1)")
    );
}

#[test]
fn a_setting_for_every_package_says_nothing_about_this_one() {
    let dir = fixture("damo_1.0.orig.tar.xz");
    let p = &dir.path().join("pkg");
    git(p, &["push", "-q", "origin", "--tags"]);
    std::fs::write(
        p.join("debian/gbp.conf"),
        "[DEFAULT]\ndebian-branch = main\n",
    )
    .unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    std::fs::write(home.join(".gbp.conf"), "[DEFAULT]\npristine-tar = True\n").unwrap();
    let (ok, found, err) = check_in(&dir, &home);
    assert!(ok && found.is_empty(), "{found:?} {err}");
}

#[test]
fn a_failed_audit_is_kept_when_the_next_look_up_fails() {
    let dir = fixture("damo_1.0.orig.tar.xz");
    archive(&dir, "310 - no commit found");
    let curl = dir.path().join("bin/curl");
    let text = std::fs::read_to_string(&curl)
        .unwrap()
        .replace("*/git2dsc_results*)", "*/none*)");
    sandogasa_config::test_support::install_stand_in(&curl, &text);
    let (ok, found, err) = check(&dir);
    assert!(!ok, "{err}");
    assert_eq!(checks(&found).last(), Some(&"debaudit-failed"));
}

#[test]
fn a_failed_look_up_fails_the_run_after_the_findings() {
    let dir = fixture("damo_1.0.orig.tar.xz");
    stub(&dir, "curl", "echo 'curl: (6) no host' >&2; exit 6");
    let (ok, found, err) = check(&dir);
    assert!(!ok);
    assert_eq!(checks(&found), ["archive-debian-tag-missing"]);
    assert!(err.contains("not fully compared with the archive"), "{err}");
    assert!(err.contains("curl: (6) no host"), "{err}");

    // An answer without an orig is not one to compare with.
    stub(&dir, "curl", "echo 'Format: 3.0 (quilt)'");
    let (ok, _, err) = check(&dir);
    assert!(!ok);
    assert!(err.contains("could not read the orig tarball"), "{err}");
}

#[test]
fn a_package_that_is_not_in_unstable_has_nothing_to_compare_with() {
    let dir = fixture("damo_1.0.orig.tar.xz");
    stub(&dir, "rmadison", "exit 0");
    let (ok, found, err) = check(&dir);
    assert!(ok && found.is_empty(), "{found:?}");
    assert!(err.contains("note: damo is not in unstable"), "{err}");
}

#[test]
fn without_a_packaging_remote_the_run_says_how_to_name_one() {
    let dir = fixture("damo_1.0.orig.tar.xz");
    git(&dir.path().join("pkg"), &["remote", "remove", "origin"]);
    let (ok, _, err) = check(&dir);
    assert!(!ok);
    assert!(err.contains("git branch -u <remote>/main"), "{err}");
}

/// The fetch into the temporary repository is by the remote's name,
/// with the settings the package's repository has for it.
#[test]
fn a_token_in_the_remotes_url_is_not_printed() {
    let dir = fixture("damo_1.0.orig.tar.xz");
    let p = &dir.path().join("pkg");
    git(p, &["push", "-q", "origin", "--tags", "pristine-tar"]);
    git(p, &["branch", "-D", "pristine-tar"]);
    git(p, &["update-ref", "-d", "refs/remotes/origin/pristine-tar"]);
    let token = "https://oauth2:secret-token@salsa.invalid/x/damo.git";
    git(p, &["remote", "set-url", "origin", "salsa:damo"]);
    let real = dir.path().join("remote.git");
    let instead = format!("url.{}.insteadOf", real.display());
    git(p, &["config", &instead, "salsa:damo"]);
    let (ok, found, err) = check(&dir);
    assert!(ok && found.is_empty(), "{found:?} {err}");

    // Only the listing works: the fetch fails, and says where.
    git(p, &["config", "--unset", &instead]);
    git(p, &["remote", "set-url", "origin", token]);
    let refs = git(&real, &["show-ref"]).replace(' ', "\t");
    stub(
        &dir,
        "git-real",
        &format!("exec {} \"$@\"", which("git").display()),
    );
    std::fs::remove_file(dir.path().join("bin/git")).unwrap();
    stub(
        &dir,
        "git",
        &format!(
            "case \"$*\" in *ls-remote*) echo '{refs}' ;;\n\
             *--depth=1*) echo 'fatal: refused' >&2; exit 128 ;;\n\
             *) exec git-real \"$@\" ;; esac"
        ),
    );
    let (ok, _, err) = check(&dir);
    assert!(!ok);
    assert!(err.contains("fatal: refused"), "{err}");
    assert!(!err.contains("secret-token"), "{err}");
}

#[test]
fn an_entry_is_not_offered_for_a_tag_that_is_not_the_remotes() {
    let dir = fixture("damo_1.0.orig.tar.gz");
    let p = &dir.path().join("pkg");
    git(p, &["push", "-q", "origin", "--tags", "pristine-tar"]);
    git(
        p,
        &["commit", "-q", "--allow-empty", "-m", "imported again"],
    );
    git(p, &["tag", "-f", "upstream/1.0"]);
    let (_, found, _) = check(&dir);
    assert_eq!(checks(&found), ["archive-orig-not-in-pristine-tar"]);
    assert!(found[0]["command"].is_null());
    assert!(
        found[0]["message"]
            .as_str()
            .unwrap()
            .contains("here is not origin's")
    );
}

/// The setting is for the release being packaged, not unstable's.
#[test]
fn compression_is_compared_for_the_same_release_only() {
    let dir = fixture("damo_1.0.orig.tar.xz");
    let p = &dir.path().join("pkg");
    git(p, &["push", "-q", "origin", "--tags", "pristine-tar"]);
    let edit = |file: &str, from: &str, to: &str| {
        let text = std::fs::read_to_string(p.join(file)).unwrap();
        std::fs::write(p.join(file), text.replace(from, to)).unwrap();
    };
    edit(
        "debian/gbp.conf",
        "[DEFAULT]",
        "[DEFAULT]\ncompression = gzip",
    );
    let (_, found, _) = check(&dir);
    assert_eq!(checks(&found), ["archive-compression-differs"]);
    edit("debian/changelog", "1.0-1", "1.1-1");
    let (_, found, _) = check(&dir);
    assert!(found.is_empty(), "{found:?}");
}
