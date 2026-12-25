// SPDX-License-Identifier: Apache-2.0 OR MIT

//! `dbranch find-nmu` as a whole, with stubs for `curl`,
//! `debian-distro-info`, `dpkg-query` and the tools a detailed look
//! uses: each run gets a `PATH`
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
    // What a detailed look uses. `timeout` runs what it is given.
    stub("timeout", "shift\nexec \"$@\"");
    stub(
        "bts",
        "printf 'bug_num\\t11\\nseverity\\tserious\\ndate\\t1700000000\\n\
         subject\\thello: FTBFS\\nsource\\thello\\n\\n'",
    );
    stub(
        "rmadison",
        "echo 'hello | 1.0-1 | testing | source'\necho 'hello | 1.0-2 | unstable | source'",
    );
    stub(
        "reverse-depends",
        "case \"$*\" in *-b*) echo Reverse-Build-Depends; echo '* needs-hello (for hello)' ;; \
         *) echo needs-hello ;; esac",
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

#[test]
fn a_named_bug_is_looked_up_with_its_package() {
    // curl's answer is none of what is asked for here, so what comes
    // from it is not known.
    let bin = stubs(BUGS, 0);
    let (ok, out, err) = find_nmu(bin.path(), &["#11", "12", "11"]);
    assert!(ok, "{out}{err}");
    assert_eq!(out.matches("#11 hello: FTBFS").count(), 1, "{out}");
    assert!(
        out.contains("versions: 1.0-1 in testing, 1.0-2 in unstable"),
        "{out}"
    );
    assert!(out.contains("needed by 1 source package"), "{out}");
    assert!(err.contains("did not report #12"), "{err}");
    let log = std::fs::read_to_string(bin.path().join("curl.log")).unwrap();
    assert!(!log.contains("udd.debian.org/bugs/"), "{log}");
    assert!(log.contains("hello_1.0-2.dsc"), "{log}");

    let (ok, out, _) = find_nmu(bin.path(), &["13"]);
    assert!(!ok, "{out}");
}

#[test]
fn the_list_can_be_looked_up_in_detail() {
    let bin = stubs(BUGS, 0);
    let (ok, out, err) = find_nmu(bin.path(), &["--details", "--ftbfs", "--json"]);
    assert!(ok, "{out}{err}");
    let found: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(found["details"][0]["number"], 11);
    assert_eq!(found["details"][0]["packages"][0]["build_dependents"], 1);
    // The list is there as well, with what it leaves out.
    assert_eq!(found["bugs"][0]["number"], 11);
    assert_eq!(found["left_out"], serde_json::json!({}));
    let (_, out, _) = find_nmu(bin.path(), &["--details", "--ftbfs"]);
    assert!(out.contains("source package hello:"), "{out}");
    assert!(out.contains("1 release-critical bug in testing"), "{out}");
}

#[test]
fn a_failed_look_up_leaves_the_list() {
    let bin = stubs(BUGS, 0);
    // It reports #11 only, so the list says what there is of #12.
    let (ok, out, err) = find_nmu(bin.path(), &["--details"]);
    assert!(ok, "{out}{err}");
    assert!(out.contains("source package hello:"), "{out}");
    assert!(out.contains("#12 other: loses data"), "{out}");
    assert!(out.contains("pkgs.html#nmu-guidelines"), "{out}");
    // The tracker reports no bug.
    let bts = bin.path().join("bts");
    std::fs::remove_file(&bts).unwrap();
    sandogasa_config::test_support::install_stand_in(&bts, "#!/bin/sh\n");
    let (ok, out, err) = find_nmu(bin.path(), &["--details"]);
    assert!(ok, "{out}{err}");
    assert!(out.contains("#12 other: loses data"), "{out}");
    assert!(err.contains("none of the bugs could be looked up"), "{err}");
    // Without bts, it stops before asking UDD.
    std::fs::remove_file(&bts).unwrap();
    std::fs::remove_file(bin.path().join("curl.log")).unwrap();
    let (ok, _, err) = find_nmu(bin.path(), &["--details"]);
    assert!(!ok && err.contains("install: devscripts"), "{err}");
    assert!(!bin.path().join("curl.log").exists());
}

#[test]
fn a_long_list_is_not_looked_up_in_detail() {
    let bug = |n: u32| {
        format!(
            r#"{{"id": {n}, "source": "p{n}", "severity": "serious", "title": "x",
"affects_testing": true, "affects_unstable": true,
"last_modified_full": "2026-10-01 12:00:00 +0000"}}"#
        )
    };
    let bugs: Vec<String> = (1..=21).map(bug).collect();
    let bin = stubs(&format!("[{}]", bugs.join(",")), 0);
    let (ok, out, err) = find_nmu(bin.path(), &["--details"]);
    assert!(ok, "{out}{err}");
    assert!(err.contains("21 bugs are too many"), "{err}");
    assert!(out.contains("21 release-critical bugs"), "{out}");
    let named: Vec<String> = (1..=21).map(|n: u32| n.to_string()).collect();
    let named: Vec<&str> = named.iter().map(String::as_str).collect();
    let (ok, _, err) = find_nmu(bin.path(), &named);
    assert!(!ok && err.contains("at most 20 bugs"), "{err}");
}

#[test]
fn a_dry_run_of_a_detailed_look_shows_its_queries() {
    let empty = tempfile::tempdir().unwrap();
    let (ok, out, err) = find_nmu(empty.path(), &["11", "--dry-run"]);
    assert!(ok, "{out}{err}");
    for command in [
        "bts status 11",
        "rmadison",
        "reverse-depends -r sid -b",
        "curl",
    ] {
        assert!(out.contains(command), "{command}: {out}");
    }
    let (ok, out, _) = find_nmu(empty.path(), &["--details", "--dry-run"]);
    assert!(ok && out.contains("Look up each listed bug"), "{out}");
}
