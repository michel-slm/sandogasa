// SPDX-License-Identifier: Apache-2.0 OR MIT

//! `dbranch find-nmu` as a whole, with stubs for `curl`,
//! `debian-distro-info` and `dpkg-query`: each run gets a `PATH`
//! holding only those, and the binary runs as a child.

use std::path::Path;
use std::process::{Command, Stdio};

const BUGS: &str = r#"[
{"id": 11, "source": "hello", "severity": "serious", "title": "hello: FTBFS",
 "affects_testing": true, "affects_unstable": true, "tags": ["ftbfs"],
 "last_modified_full": "2026-10-01 12:00:00 +0000"},
{"id": 12, "source": "other", "severity": "grave", "title": "other: loses data",
 "affects_testing": true, "affects_unstable": true,
 "last_modified_full": "2026-09-01 12:00:00 +0000"},
{"id": 13, "source": "hello", "severity": "grave", "title": "hello: has a fix",
 "affects_testing": true, "affects_unstable": true, "tags": ["patch"],
 "last_modified_full": "2026-08-01 12:00:00 +0000"}
]"#;

/// Stubs, `curl` answering with `answer` and exiting `curl_exit`. It
/// logs its arguments to `curl.log`.
fn stubs(answer: &str, curl_exit: i32) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let stub = |name: &str, body: &str| {
        sandogasa_config::test_support::install_stand_in(
            &dir.path().join(name),
            &format!("#!/bin/sh\n{body}\n"),
        );
    };
    let log = dir.path().join("curl.log");
    stub(
        "curl",
        &format!(
            "echo \"$@\" >> '{}'\nprintf '%s' '{answer}'\n[ {curl_exit} = 0 ] || echo 'curl: refused' >&2\nexit {curl_exit}",
            log.display()
        ),
    );
    stub("debian-distro-info", "echo forky");
    stub(
        "dpkg-query",
        "printf 'installed hello\\nconfig-files other\\n'",
    );
    dir
}

/// Run `dbranch find-nmu` with `args`; whether it passed, and its
/// stdout and stderr.
fn find_nmu(bin: &Path, args: &[&str]) -> (bool, String, String) {
    let home = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_dbranch"))
        .args(["--no-defaults", "find-nmu"])
        .args(args)
        .current_dir(home.path())
        .env("PATH", bin)
        .env("HOME", home.path())
        .env("XDG_CONFIG_HOME", home.path())
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn the_bugs_are_listed_from_one_request() {
    let bin = stubs(BUGS, 0);
    let (ok, out, err) = find_nmu(bin.path(), &[]);
    assert!(ok, "{out}{err}");
    let at = |text: &str| out.find(text).unwrap_or_else(|| panic!("{text}: {out}"));
    assert!(at("#12 other: loses data") < at("#11 hello: FTBFS"));
    assert!(!out.contains("#13"), "{out}");
    assert!(out.contains("    patch: 1\n"), "{out}");
    let log = std::fs::read_to_string(bin.path().join("curl.log")).unwrap();
    assert_eq!(log.lines().count(), 1, "{log}");
    assert!(log.contains("release=forky_and_sid"), "{log}");
}

#[test]
fn installed_packages_and_json() {
    let bin = stubs(BUGS, 0);
    let args = ["--installed", "--include", "patch,new", "--json"];
    let (ok, out, err) = find_nmu(bin.path(), &args);
    assert!(ok, "{out}{err}");
    let found: serde_json::Value = serde_json::from_str(&out).unwrap();
    let numbers: Vec<_> = found["bugs"].as_array().unwrap().iter().collect();
    assert_eq!(numbers.len(), 2, "{out}");
    assert_eq!(numbers[0]["number"], 13);
    assert_eq!(numbers[0]["last_activity"], "2026-08-01T12:00:00Z");
    assert_eq!(numbers[1]["url"], "https://bugs.debian.org/11");
    assert_eq!(found["left_out"], serde_json::json!({}));
}

#[test]
fn a_dry_run_shows_the_queries_and_runs_none() {
    let bin = stubs(BUGS, 0);
    let (ok, out, err) = find_nmu(bin.path(), &["--dry-run", "--installed"]);
    assert!(ok, "{out}{err}");
    assert!(out.contains("$ dpkg-query -W"), "{out}");
    assert!(out.contains("$ debian-distro-info --testing"), "{out}");
    assert!(out.contains("$ curl "), "{out}");
    assert!(out.contains("release=<testing>_and_sid"), "{out}");
    assert!(!bin.path().join("curl.log").exists());
}

#[test]
fn a_dry_run_needs_none_of_the_tools() {
    let empty = tempfile::tempdir().unwrap();
    let (ok, out, err) = find_nmu(empty.path(), &["--dry-run"]);
    assert!(ok, "{out}{err}");
    let (ok, _, err) = find_nmu(empty.path(), &["--installed"]);
    assert!(!ok);
    for tool in ["curl", "distro-info", "dpkg"] {
        assert!(err.contains(&format!("(install: {tool})")), "{err}");
    }
}

#[test]
fn a_failed_request_is_an_error() {
    let bin = stubs("", 22);
    let (ok, out, err) = find_nmu(bin.path(), &[]);
    assert!(!ok, "{out}{err}");
    assert!(err.contains("curl: refused"), "{err}");
    assert!(err.contains("UDD could not be asked"), "{err}");
}
