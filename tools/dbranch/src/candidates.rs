// SPDX-License-Identifier: Apache-2.0 OR MIT

//! List the release-critical bugs that may suit a non-maintainer
//! upload, from UDD, the Ultimate Debian Database
//! (<https://udd.debian.org/bugs/>). Every query is read-only.
//!
//! One request returns all of them. UDD ignores a filter it doesn't
//! know without saying so, so whatever its answer shows (tags, a waiting
//! upload) is filtered here, and only the rest in the request.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::bts::printable;
use crate::details::{self, Details};
use crate::nmu::ago;
use crate::ui::Ui;

/// A kind of bug left out unless asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, clap::ValueEnum, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// With an upload waiting in DELAYED.
    Deferred,
    /// Tagged moreinfo: waiting for an answer from the reporter.
    Moreinfo,
    /// Reported in the last 7 days, the maintainer's to look at first.
    New,
    /// In a package outside main.
    NonMain,
    /// Tagged patch: someone has a fix.
    Patch,
    /// Tagged pending: a fix is on its way.
    Pending,
    /// Tagged security: the security team's to coordinate.
    Security,
    /// Tagged wontfix: the maintainer decided against a fix.
    Wontfix,
}

/// What to list.
#[derive(Debug, Clone, Default)]
pub struct FindOptions {
    /// The kinds of bugs to keep that are left out by default.
    pub include: Vec<Kind>,
    /// Only bugs tagged ftbfs.
    pub ftbfs: bool,
    /// Only bugs in source packages with a binary package installed.
    pub installed: bool,
    /// Look these bugs up in detail instead of listing any.
    pub bugs: Vec<u32>,
    /// Look the listed bugs up in detail, up to [`MAX_DETAILS`].
    pub details: bool,
    pub json: bool,
}

/// A bug as UDD's bug search returns it.
#[derive(Debug, Clone, Deserialize)]
struct UddBug {
    id: u32,
    source: String,
    severity: String,
    title: String,
    affects_testing: bool,
    affects_unstable: bool,
    /// `2026-12-17 12:31:02 +0000`.
    last_modified_full: String,
    #[serde(default)]
    tags: Option<Vec<String>>,
    #[serde(default)]
    popcon: Option<u64>,
    /// When the package leaves testing over its bugs; empty when no
    /// removal is planned.
    #[serde(default)]
    autormdate: Option<String>,
    /// Why it is a key package, which is never removed automatically;
    /// empty when it isn't one.
    #[serde(default)]
    whykey: Option<String>,
    #[serde(default)]
    lastupload: Option<String>,
    /// Present only with an upload waiting in DELAYED.
    #[serde(default)]
    deferred: Option<serde_json::Value>,
}

/// A bug that may suit an NMU, with what UDD knows to judge it by.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Candidate {
    pub number: u32,
    pub url: String,
    pub source: String,
    pub severity: String,
    pub title: String,
    pub tags: Vec<String>,
    /// When the bug last changed, a message to it included, in seconds
    /// since the epoch; an RFC 3339 time in JSON.
    #[serde(serialize_with = "as_rfc3339")]
    pub last_activity: i64,
    /// The day of the package's last upload.
    pub last_upload: Option<String>,
    /// How many machines reporting to popcon have the package.
    pub popcon: Option<u64>,
    /// The day it leaves testing over its bugs.
    pub removal: Option<String>,
    /// Why it is a key package.
    pub key_package: Option<String>,
}

/// The candidates, and what was left out.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Found {
    /// The longest without activity first.
    pub bugs: Vec<Candidate>,
    /// How many bugs were left out as each kind; one can count as
    /// several. The kinds the request leaves out have no count.
    pub left_out: BTreeMap<Kind, usize>,
    /// The bugs in detail, when asked for and looked up.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Vec<Details>>,
}

/// `curl ... <UDD bug search>` — the open release-critical bugs that
/// affect both `testing` (its codename) and unstable, one per set of
/// merged bugs. With a codename UDD doesn't know, the answer also has
/// bugs in packages that are only in unstable.
pub fn udd_argv(testing: &str, include: &[Kind]) -> Vec<String> {
    let mut url = format!(
        "https://udd.debian.org/bugs/?format=json&release={testing}_and_sid&rc=1&merged=ign\
         &done=ign&ctags=1&cpopcon=1&cwhykey=1&cautormtime=1&clastupload=1&cdeferred=1"
    );
    if !include.contains(&Kind::New) {
        url.push_str(&format!("&fnewer=ign&fnewerval={NEW_DAYS}"));
    }
    if !include.contains(&Kind::NonMain) {
        url.push_str("&notmain=ign");
    }
    let mut v = ["curl", "-fsS", "--max-time", "60"]
        .map(String::from)
        .to_vec();
    v.push(url);
    v
}

/// The candidates in UDD's answer: bugs that affect both testing and
/// unstable, whatever filter the request got applied, in one of the `installed` source packages when given.
pub fn candidates(
    json: &str,
    opts: &FindOptions,
    installed: Option<&BTreeSet<String>>,
) -> Result<Found, Box<dyn std::error::Error>> {
    let bugs: Vec<UddBug> = serde_json::from_str(json)
        .map_err(|e| format!("UDD's answer is not the list of bugs expected: {e}"))?;
    let mut found = Found::default();
    for bug in bugs {
        let tags = bug.tags.clone().unwrap_or_default();
        // A package split across several sources names them all.
        let here = |sources: &BTreeSet<String>| bug.source.split(',').any(|s| sources.contains(s));
        if !(bug.affects_testing && bug.affects_unstable)
            || (opts.ftbfs && !tags.iter().any(|t| t == "ftbfs"))
            || !installed.is_none_or(here)
        {
            continue;
        }
        let kinds = kinds(&bug, &tags);
        let unwanted: Vec<&Kind> = kinds.iter().filter(|k| !opts.include.contains(k)).collect();
        if unwanted.is_empty() {
            found.bugs.push(candidate(bug, tags)?);
        }
        for kind in unwanted {
            *found.left_out.entry(*kind).or_default() += 1;
        }
    }
    found.bugs.sort_by_key(|b| (b.last_activity, b.number));
    Ok(found)
}

/// A candidate's entry in the list, at `now`.
fn list_entry(bug: &Candidate, now: i64) -> String {
    let prefix = format!("{}: ", bug.source);
    let title = bug.title.strip_prefix(&prefix).unwrap_or(&bug.title);
    let mut facts = vec![
        bug.severity.clone(),
        format!("last activity {}", ago(now - bug.last_activity)),
    ];
    let mut package = package_facts(bug);
    // What says how much the package matters goes on a line of its own.
    let key = package.iter().position(|f| f.starts_with("key package"));
    let mut second: Vec<String> = Vec::new();
    if let Some(day) = &bug.removal {
        second.push(format!("leaves testing on {day}"));
    }
    second.extend(key.map(|i| package.remove(i)));
    if !bug.tags.is_empty() {
        second.push(format!("tags: {}", bug.tags.join(" ")));
    }
    facts.extend(package);
    let mut out = format!(
        "#{} {}: {title}\n    {}\n",
        bug.number,
        bug.source,
        facts.join(", ")
    );
    if !second.is_empty() {
        out.push_str(&format!("    {}\n", second.join("; ")));
    }
    out
}

/// What only UDD's list says of a bug's package.
fn package_facts(bug: &Candidate) -> Vec<String> {
    let mut facts = Vec::new();
    if let Some(day) = &bug.last_upload {
        facts.push(format!("last upload {day}"));
    }
    if let Some(popcon) = bug.popcon {
        facts.push(format!("popcon {popcon}"));
    }
    if let Some(why) = &bug.key_package {
        facts.push(format!("key package ({why})"));
    }
    facts
}

/// Print the candidates at `now` (seconds since the epoch).
pub fn render(found: &Found, include: &[Kind], now: i64) -> String {
    let detailed = found.details.as_deref().unwrap_or_default();
    let mut out = String::new();
    for (i, bug) in found.bugs.iter().enumerate() {
        // Those in detail are long enough to need a line between them.
        if i > 0 && !detailed.is_empty() {
            out.push('\n');
        }
        out.push_str(&match detailed.iter().find(|d| d.number == bug.number) {
            Some(details) => details::render_bug(details),
            None => list_entry(bug, now),
        });
    }
    if !found.bugs.is_empty() {
        out.push('\n');
    }
    out.push_str(&format!(
        "{} release-critical bug{} in testing and unstable, the longest without activity first.\n",
        found.bugs.len(),
        if found.bugs.len() == 1 { "" } else { "s" }
    ));
    let mut left_out: Vec<String> = found
        .left_out
        .iter()
        .map(|(kind, count)| format!("{}: {count}", kind_name(*kind)))
        .collect();
    let uncounted = [Kind::New, Kind::NonMain];
    left_out.extend(
        uncounted
            .iter()
            .filter(|k| !include.contains(k))
            .map(|k| format!("{}: not counted", kind_name(*k))),
    );
    if !left_out.is_empty() {
        left_out.sort();
        out.push_str("Left out (--include <KIND> lists them; a bug can be of several kinds):\n");
        for line in left_out {
            out.push_str(&format!("    {line}\n"));
        }
    }
    out.push_str(&details::reference());
    out
}

/// Fetch and print the candidates.
pub fn run(opts: &FindOptions, ui: &Ui) -> Result<(), Box<dyn std::error::Error>> {
    if !opts.bugs.is_empty() {
        let mut numbers = opts.bugs.clone();
        let mut seen = BTreeSet::new();
        numbers.retain(|n| seen.insert(*n));
        if numbers.len() > MAX_DETAILS {
            return Err(format!("name at most {MAX_DETAILS} bugs at a time").into());
        }
        let bugs = details::look_up(ui, &numbers)?;
        return match ui.dry_run {
            true => Ok(()),
            false => print(&match opts.json {
                true => as_json(&serde_json::json!({ "details": bugs }))?,
                false => details::render(&bugs),
            }),
        };
    }
    let here = Path::new(".");
    let mut tools = vec![
        ("curl", "curl", None),
        ("debian-distro-info", "distro-info", None),
    ];
    if opts.installed {
        tools.push(("dpkg-query", "dpkg", None));
    }
    if opts.details {
        tools.push(("bts", "devscripts", None));
    }
    if !ui.dry_run {
        sandogasa_cli::require_tools(&tools)?;
    }
    let installed = match opts.installed {
        true => {
            ui.step("List the source packages installed here");
            let (code, out) = query(ui, &dpkg_query_argv(), here)?;
            if code != 0 {
                return Err(format!("dpkg-query failed (exit {code})").into());
            }
            Some(installed_sources(&out))
        }
        false => None,
    };
    ui.step("Look up testing's codename");
    ui.show_command(&["debian-distro-info", "--testing"].map(String::from));
    let testing = match ui.dry_run {
        true => "<testing>".to_string(),
        false => {
            ui.pause_if_explain();
            crate::distroinfo::debian_testing()?
        }
    };
    ui.step("Ask UDD for the open release-critical bugs");
    if !ui.explain && !ui.dry_run {
        eprintln!("Asking UDD for the open release-critical bugs ...");
    }
    let (code, json) = query(ui, &udd_argv(&testing, &opts.include), here)?;
    if ui.dry_run {
        if opts.details {
            ui.step("Look up each listed bug, as naming it with --dry-run shows");
        }
        return Ok(());
    }
    if code != 0 {
        return Err(format!("UDD could not be asked: curl failed (exit {code})").into());
    }
    let mut found = candidates(&json, opts, installed.as_ref())?;
    if opts.details {
        found.details = list_details(&found.bugs, ui);
    }
    let now = chrono::Utc::now().timestamp();
    print(&match opts.json {
        true => as_json(&found)?,
        false => render(&found, &opts.include, now),
    })
}

/// The listed bugs in detail; `None`, with a warning, when there are too
/// many or none could be looked up, which leaves the list.
fn list_details(bugs: &[Candidate], ui: &Ui) -> Option<Vec<Details>> {
    if bugs.is_empty() {
        return Some(Vec::new());
    }
    if bugs.len() > MAX_DETAILS {
        eprintln!(
            "warning: {} bugs are too many to look up in detail (at most {MAX_DETAILS}); \
             narrow the list, or name the bugs",
            bugs.len()
        );
        return None;
    }
    let numbers: Vec<u32> = bugs.iter().map(|b| b.number).collect();
    match details::look_up(ui, &numbers) {
        Ok(mut found) => {
            for detail in &mut found {
                let listed = bugs.iter().find(|b| b.number == detail.number);
                detail.listed = listed.map(|b| package_facts(b).join(", "));
                if let Some(day) = listed.and_then(|b| b.removal.as_ref()) {
                    detail.add_removal(day);
                }
            }
            Some(found)
        }
        Err(e) => {
            eprintln!("warning: {e}");
            None
        }
    }
}

/// How many bugs `--details` looks up at most, as each takes several
/// requests to shared services.
pub const MAX_DETAILS: usize = 20;

fn as_json(value: &impl Serialize) -> serde_json::Result<String> {
    Ok(serde_json::to_string_pretty(value)? + "\n")
}

fn print(text: &str) -> Result<(), Box<dyn std::error::Error>> {
    match std::io::stdout().write_all(text.as_bytes()) {
        // The list is long: `| head` closing it early is no failure.
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
        written => Ok(written?),
    }
}

/// A bug reported within this many days is [`Kind::New`].
const NEW_DAYS: u32 = 7;

/// Run a read-only query, shown first when narrating, and return its
/// exit code and stdout. Its stderr goes to ours.
fn query(ui: &Ui, argv: &[String], cwd: &Path) -> std::io::Result<(i32, String)> {
    ui.show_command(argv);
    if ui.dry_run {
        return Ok((0, String::new()));
    }
    ui.pause_if_explain();
    let (code, out, err) = ui.run_query(argv, cwd)?;
    eprint!("{err}");
    Ok((code, out))
}

/// `dpkg-query -W -f ...` — each package's source and status.
fn dpkg_query_argv() -> Vec<String> {
    ["dpkg-query", "-W", "-f"]
        .into_iter()
        .chain(["${db:Status-Status} ${source:Package}\\n"])
        .map(String::from)
        .collect()
}

/// The sources of the installed packages in [`dpkg_query_argv`]'s
/// output, without those removed but not purged.
fn installed_sources(out: &str) -> BTreeSet<String> {
    out.lines()
        .filter_map(|l| l.strip_prefix("installed "))
        .map(String::from)
        .collect()
}

fn as_rfc3339<S: serde::Serializer>(seconds: &i64, to: S) -> Result<S::Ok, S::Error> {
    let time = chrono::DateTime::from_timestamp(*seconds, 0);
    time.map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .serialize(to)
}

/// The kinds a bug is of, of those its record shows.
fn kinds(bug: &UddBug, tags: &[String]) -> Vec<Kind> {
    let by_tag = [
        ("moreinfo", Kind::Moreinfo),
        ("patch", Kind::Patch),
        ("pending", Kind::Pending),
        ("security", Kind::Security),
        ("wontfix", Kind::Wontfix),
    ];
    let mut kinds: Vec<Kind> = by_tag
        .iter()
        .filter(|(tag, _)| tags.iter().any(|t| t == tag))
        .map(|(_, kind)| *kind)
        .collect();
    if bug.deferred.is_some() {
        kinds.push(Kind::Deferred);
    }
    kinds
}

fn candidate(bug: UddBug, tags: Vec<String>) -> Result<Candidate, Box<dyn std::error::Error>> {
    let last = chrono::DateTime::parse_from_str(&bug.last_modified_full, "%Y-%m-%d %H:%M:%S %z")
        .map_err(|e| {
            format!(
                "UDD gives #{} the date '{}': {e}",
                bug.id, bug.last_modified_full
            )
        })?;
    let given = |value: Option<String>| value.filter(|v| !v.is_empty()).map(|v| printable(&v));
    Ok(Candidate {
        number: bug.id,
        url: format!("https://bugs.debian.org/{}", bug.id),
        source: printable(&bug.source),
        severity: printable(&bug.severity),
        title: printable(&undo_extra_utf8(&bug.title)),
        tags: tags.iter().map(|t| printable(t)).collect(),
        last_activity: last.timestamp(),
        last_upload: given(bug.lastupload),
        popcon: bug.popcon,
        removal: given(bug.autormdate),
        key_package: given(bug.whykey),
    })
}

/// UDD encodes titles as UTF-8 two or three times, so `‘` arrives as
/// three Latin-1 characters or more. Undo the extra encodings while
/// that gives valid text; anything else is left as it is.
fn undo_extra_utf8(title: &str) -> String {
    let mut title = title.to_string();
    while !title.is_ascii() {
        let bytes: Option<Vec<u8>> = title.chars().map(|c| u8::try_from(c).ok()).collect();
        match bytes.and_then(|b| String::from_utf8(b).ok()) {
            Some(decoded) => title = decoded,
            None => break,
        }
    }
    title
}

/// A kind's name on the command line.
fn kind_name(kind: Kind) -> String {
    clap::ValueEnum::to_possible_value(&kind).map_or_else(String::new, |v| v.get_name().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Records as UDD returned them on 2026-12-24, shortened.
    const UDD: &str = r#"[
{"id": 1157958, "package": "rrdtool", "source": "rrdtool", "severity": "serious",
 "title": "rrdtool: FTBFS 1.9.0-2.1 on non-32bit arch (e.g. amd64)",
 "affects_testing": true, "affects_unstable": true, "popcon": 8882,
 "autormdate": "2027-01-30", "autormtime": 1801308301, "whykey": "",
 "lastupload": "2026-03-08", "tags": ["ftbfs"],
 "last_modified_full": "2026-12-17 12:31:02 +0000"},
{"id": 913916, "package": "grub-efi-amd64", "source": "grub2", "severity": "critical",
 "title": "grub-efi-amd64: UEFI boot option removed",
 "affects_testing": true, "affects_unstable": true, "popcon": 294301,
 "autormdate": "", "whykey": "manual", "lastupload": null,
 "last_modified_full": "2023-01-18 20:15:05 +0000"},
{"id": 1, "source": "a", "severity": "grave", "title": "a: x",
 "affects_testing": true, "affects_unstable": true, "tags": ["patch", "security"],
 "last_modified_full": "2026-12-17 12:31:02 +0000"},
{"id": 2, "source": "td,tdlib", "severity": "serious", "title": "b",
 "affects_testing": true, "affects_unstable": true, "tags": null,
 "deferred": {"version": "0.4.9-10.5", "days": 5},
 "last_modified_full": "2026-12-15 10:29:01 +0000"},
{"id": 3, "source": "c", "severity": "serious", "title": "c: only in unstable",
 "affects_testing": false, "affects_unstable": true,
 "last_modified_full": "2026-12-15 10:29:01 +0000"}
]"#;

    fn numbers(opts: &FindOptions, installed: Option<&BTreeSet<String>>) -> Vec<u32> {
        let found = candidates(UDD, opts, installed).unwrap();
        found.bugs.iter().map(|b| b.number).collect()
    }

    #[test]
    fn the_quietest_bug_comes_first_and_the_rest_is_counted() {
        let found = candidates(UDD, &FindOptions::default(), None).unwrap();
        let order: Vec<u32> = found.bugs.iter().map(|b| b.number).collect();
        assert_eq!(order, [913916, 1157958]);
        assert_eq!(
            found.left_out,
            BTreeMap::from([(Kind::Deferred, 1), (Kind::Patch, 1), (Kind::Security, 1)])
        );
        let grub = &found.bugs[0];
        assert_eq!((&grub.last_upload, &grub.removal), (&None, &None));
        assert_eq!(grub.key_package.as_deref(), Some("manual"));
        assert_eq!(found.bugs[1].key_package, None);
    }

    #[test]
    fn options_narrow_and_widen_the_list() {
        let ftbfs = FindOptions {
            ftbfs: true,
            ..Default::default()
        };
        assert_eq!(numbers(&ftbfs, None), [1157958]);
        // Of several kinds: all of them have to be asked for.
        let include = |include: &[Kind]| FindOptions {
            include: include.to_vec(),
            ..Default::default()
        };
        assert_eq!(numbers(&include(&[Kind::Patch]), None).len(), 2);
        let both = include(&[Kind::Patch, Kind::Security, Kind::Deferred]);
        assert_eq!(numbers(&both, None), [913916, 2, 1, 1157958]);
        let installed = installed_sources("installed tdlib\nconfig-files grub2\ninstalled a\n");
        assert_eq!(numbers(&both, Some(&installed)), [2, 1]);
    }

    #[test]
    fn the_request_leaves_out_what_the_answer_does_not_show() {
        let url = |include: &[Kind]| udd_argv("forky", include).pop().unwrap();
        assert!(url(&[]).contains("&release=forky_and_sid&"));
        assert!(url(&[]).contains("&fnewer=ign&fnewerval=7"));
        assert!(url(&[]).contains("&notmain=ign"));
        assert!(!url(&[Kind::New]).contains("fnewer"));
        assert!(!url(&[Kind::NonMain]).contains("notmain"));
    }

    #[test]
    fn the_list_reads_as_text() {
        let found = candidates(UDD, &FindOptions::default(), None).unwrap();
        // 2026-12-24 12:31:02 UTC.
        let text = render(&found, &[Kind::New], 1798115462);
        assert_eq!(
            text,
            "\
#913916 grub2: grub-efi-amd64: UEFI boot option removed
    critical, last activity 1435 days ago, popcon 294301
    key package (manual)
#1157958 rrdtool: FTBFS 1.9.0-2.1 on non-32bit arch (e.g. amd64)
    serious, last activity 7 days ago, last upload 2026-03-08, popcon 8882
    leaves testing on 2027-01-30; tags: ftbfs

2 release-critical bugs in testing and unstable, the longest without activity first.
Left out (--include <KIND> lists them; a bug can be of several kinds):
    deferred: 1
    non-main: not counted
    patch: 1
    security: 1
Before an NMU, read Developer's Reference 5.13.1, When and how to do an NMU \
(https://www.debian.org/doc/manuals/developers-reference/pkgs.html#nmu-guidelines).
"
        );
        let none = render(&Found::default(), &[Kind::New, Kind::NonMain], 0);
        assert!(none.starts_with("0 release-critical bugs"), "{none}");
        assert!(!none.contains("Left out"), "{none}");
    }

    #[test]
    fn titles_are_decoded_and_safe_to_print() {
        assert_eq!(
            undo_extra_utf8("error: â\u{80}\u{98}strrchrâ\u{80}\u{99}"),
            "error: ‘strrchr’"
        );
        // Encoded once more than that.
        assert_eq!(undo_extra_utf8("Ã¢Â\u{80}Â\u{98}CIRCULAR"), "‘CIRCULAR");
        // Encoded once, or not decodable: left alone.
        for title in ["plain", "‘fine’", "café"] {
            assert_eq!(undo_extra_utf8(title), title);
        }
        let json = UDD.replace("UEFI boot", "UEFI\\u001b[31m boot");
        let found = candidates(&json, &FindOptions::default(), None).unwrap();
        assert_eq!(
            found.bugs[0].title,
            "grub-efi-amd64: UEFI boot option removed"
        );
    }

    #[test]
    fn an_answer_of_another_shape_is_an_error() {
        let error = |json: &str| {
            let found = candidates(json, &FindOptions::default(), None);
            found.unwrap_err().to_string()
        };
        assert!(error("<html>").contains("not the list of bugs expected"));
        let date = UDD.replace("2023-01-18 20:15:05 +0000", "long ago");
        assert!(error(&date).contains("gives #913916 the date 'long ago'"));
    }
}
