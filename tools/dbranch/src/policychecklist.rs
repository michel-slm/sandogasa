// SPDX-License-Identifier: Apache-2.0 OR MIT

//! The Policy changes to review when `Standards-Version` is behind.
//!
//! Policy 4.1 says the field "must not be updated except after
//! reviewing the changes between the old and the new versions of the
//! standards". Lintian reports an old one, but not what changed since;
//! Policy's upgrading checklist lists that. This reads the checklist
//! from the installed `debian-policy` package, or a clone of Policy, so
//! it is never older than the Policy it comes with, and needs no
//! network.
//!
//! The field itself is never changed: that states that somebody has
//! reviewed the changes.

use std::collections::BTreeSet;
use std::path::Path;

use serde::Serialize;

use crate::check::{Finding, Severity};
use crate::rstdoc::Section;

/// The checklist's source, as `debian-policy` installs it.
pub const INSTALLED: &str =
    "/usr/share/doc/debian-policy/policy.html/_sources/upgrading-checklist.rst.txt";

/// Where the manual is published, for a checklist with no HTML beside it.
const PUBLISHED: &str = "https://www.debian.org/doc/debian-policy";

/// One change in Policy to review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PolicyChange {
    /// The Policy version that made it.
    pub version: String,
    /// The sections it is about, as the checklist writes them (`2.3 &
    /// 4.5`), or another heading such as `virtual`.
    pub section: String,
    /// What the checklist says, one string per paragraph.
    pub text: Vec<String>,
    /// Where to read those sections, or the checklist's own entry when
    /// it names none that can be linked.
    pub urls: Vec<String>,
    /// What dbranch found, for a change it can check itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked: Option<Checked>,
}

/// The outcome of checking a package for one change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case", tag = "result", content = "why")]
pub enum Checked {
    /// The package already follows it.
    Ok(String),
    /// It doesn't.
    NeedsFix(String),
    /// Something the check needs is missing.
    Unknown(String),
}

impl Checked {
    /// The outcome as a report prints it.
    pub fn text(&self) -> String {
        match self {
            Checked::Ok(why) => format!("checked, nothing to do: {why}"),
            Checked::NeedsFix(why) => format!("checked, needs a fix: {why}"),
            Checked::Unknown(why) => format!("not checked: {why}"),
        }
    }
}

/// What the changes dbranch can check are checked against.
pub struct Package<'a> {
    /// `debian/control`.
    pub control: &'a str,
    /// The paths the built packages install, when there are any.
    pub installed: Option<&'a BTreeSet<String>>,
}

/// One version's part of the checklist: its changes as heading and
/// paragraphs.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Release {
    version: String,
    changes: Vec<(String, Vec<String>)>,
}

/// Compare the `Standards-Version` in `package` with the checklist at
/// `path`, and list the changes made since. `None` when the field is
/// missing or up to date.
pub fn finding(path: &Path, package: &Package) -> Result<Option<Finding>, String> {
    let Some(standards) = crate::control::source_field(package.control, "Standards-Version") else {
        return Ok(None);
    };
    let releases = read(path)?;
    let current = releases[0].version.clone();
    let (newer, capped) = newer_than(&standards, releases);
    if newer.is_empty() {
        return Ok(None);
    }
    let dir = path.parent().unwrap_or(Path::new("."));
    // Only for the links, so a manual that can't be read costs those.
    let sections = crate::rstdoc::sections(dir).unwrap_or_default();
    let base = html_base(dir);
    let changes: Vec<PolicyChange> = newer
        .into_iter()
        .flat_map(|r| {
            r.changes
                .into_iter()
                .map(move |(s, t)| (r.version.clone(), s, t))
        })
        .map(|(version, section, text)| PolicyChange {
            urls: urls(&base, &version, &section, &sections),
            checked: checked(&version, &section, &text, package),
            version,
            section,
            text,
        })
        .collect();
    let count = changes.len();
    let done = changes
        .iter()
        .filter(|c| matches!(c.checked, Some(Checked::Ok(_) | Checked::NeedsFix(_))))
        .count();
    let mut message = format!(
        "Standards-Version {standards} is behind Debian Policy {current}: {count} \
         change{} to review before updating it",
        if count == 1 { "" } else { "s" }
    );
    match done {
        0 => message.push('.'),
        _ => message.push_str(&format!(", {done} of them checked here.")),
    }
    if capped {
        let major = current.split('.').next().unwrap_or_default();
        message.push_str(&format!(
            " Only the changes since {major}.0.0 are listed; the full checklist has \
             the earlier ones."
        ));
    }
    Ok(Some(
        Finding::new("standards-version-behind", Severity::Note, message)
            .with_command(format!("less {}", path.display()))
            .with_policy_changes(changes),
    ))
}

/// The checklist at `path`, newest version first; an error when it
/// can't be read, or lists no version.
pub(crate) fn read(path: &Path) -> Result<Vec<Release>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let releases = releases(&text);
    if releases.is_empty() {
        return Err(format!(
            "{} lists no Policy version, so it isn't Policy's upgrading checklist",
            path.display()
        ));
    }
    Ok(releases)
}

/// The checklist's versions, newest first, without one that is still
/// being written (a clone of Policy marks it `Unreleased.`).
fn releases(text: &str) -> Vec<Release> {
    let lines: Vec<&str> = text.lines().collect();
    let line = |at: usize| lines.get(at).copied().unwrap_or_default();
    let indented = |at: usize| line(at).starts_with(' ') && !line(at).trim().is_empty();
    let mut found: Vec<Release> = Vec::new();
    let mut unreleased = false;
    let mut at = 0;
    while at < lines.len() {
        let here = line(at);
        if let Some(version) = here.strip_prefix("Version ")
            && line(at + 1).starts_with("---")
        {
            if unreleased {
                found.pop();
            }
            unreleased = false;
            found.push(Release {
                version: version.trim().to_string(),
                changes: Vec::new(),
            });
            at += 2;
            continue;
        }
        let Some(release) = found.last_mut() else {
            at += 1;
            continue;
        };
        unreleased |= here.starts_with("Unreleased");
        // A change is a definition list entry: its heading, and an
        // indented body right below.
        let heading = !here.trim().is_empty() && !here.starts_with(' ') && indented(at + 1);
        if !heading {
            at += 1;
            continue;
        }
        let mut paragraphs = vec![String::new()];
        at += 1;
        while at < lines.len() && (line(at).trim().is_empty() || indented(at)) {
            match line(at).trim() {
                "" => paragraphs.push(String::new()),
                text => {
                    let paragraph = paragraphs.last_mut().expect("starts with one");
                    if !paragraph.is_empty() {
                        paragraph.push(' ');
                    }
                    paragraph.push_str(text);
                }
            }
            at += 1;
        }
        let paragraphs = paragraphs
            .into_iter()
            .filter(|p| !p.is_empty())
            .map(|p| plain(&p))
            .collect();
        release.changes.push((plain(here.trim()), paragraphs));
    }
    if unreleased {
        found.pop();
    }
    found
}

/// reStructuredText as plain text: a literal, or a role such as
/// `` :command:`ldconfig` ``, is its content.
fn plain(text: &str) -> String {
    let mut out = String::new();
    for (at, part) in text.replace("``", "`").split('`').enumerate() {
        // Even parts are outside the backquotes, and end with the role
        // of the literal that follows.
        let role = (at % 2 == 0)
            .then(|| part.strip_suffix(':')?.rsplit_once(':'))
            .flatten()
            .filter(|(_, role)| {
                !role.is_empty() && role.chars().all(|c| c.is_ascii_lowercase() || c == '-')
            });
        out.push_str(role.map_or(part, |(before, _)| before));
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The numbers of a dotted version, up to the first part that isn't one.
fn numbers(version: &str) -> Vec<u64> {
    version
        .trim()
        .split('.')
        .map_while(|part| part.parse().ok())
        .collect()
}

/// The releases newer than `standards`, and whether some were left out
/// for being before the current major version: after one, the changes
/// are better reviewed as a whole than one by one.
///
/// The fourth part of a version is for changes to Policy's wording, and
/// counts only for the two releases the checklist lists by it.
fn newer_than(standards: &str, releases: Vec<Release>) -> (Vec<Release>, bool) {
    let mut package = numbers(standards);
    package.resize(4, 0);
    let major = releases
        .first()
        .and_then(|r| numbers(&r.version).first().copied());
    let newer: Vec<Release> = releases
        .into_iter()
        .filter(|r| {
            let release = numbers(&r.version);
            release[..] > package[..release.len().min(4)]
        })
        .collect();
    let all = newer.len();
    let kept: Vec<Release> = newer
        .into_iter()
        .filter(|r| numbers(&r.version).first().copied() == major)
        .collect();
    let capped = kept.len() < all;
    (kept, capped)
}

/// Where the manual's pages are: the installed HTML, which is the
/// directory above the sources, or the published manual.
fn html_base(sources: &Path) -> String {
    let html = sources.parent().filter(|html| {
        sources.file_name().is_some_and(|name| name == "_sources")
            && html.join("upgrading-checklist.html").is_file()
    });
    match html.and_then(|html| std::path::absolute(html).ok()) {
        Some(html) => format!("file://{}", html.display()),
        None => PUBLISHED.to_string(),
    }
}

/// The pages for the sections a change's heading names, or the
/// checklist's entry for its version when none is known.
fn urls(base: &str, version: &str, heading: &str, sections: &[Section]) -> Vec<String> {
    let found: Vec<String> = heading
        .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '-')))
        .filter_map(|number| sections.iter().find(|s| s.number == number))
        .map(|section| match section.labels.first() {
            Some(label) => format!("{base}/{}.html#{}", section.doc, anchor(label)),
            None => format!("{base}/{}.html", section.doc),
        })
        .collect();
    if !found.is_empty() {
        return found;
    }
    let entry = anchor(&format!("version-{version}"));
    vec![format!("{base}/upgrading-checklist.html#{entry}")]
}

/// The HTML anchor Sphinx makes of a label: lower case, with a hyphen
/// for each run of anything but letters and digits (`s-f-Priority` is
/// `s-f-priority`, and `s12.1` is `s12-1`).
fn anchor(label: &str) -> String {
    label
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

/// Check the package for the changes whose answer can be read from it.
/// A phrase tells apart changes with the same version and section.
fn checked(version: &str, section: &str, text: &[String], package: &Package) -> Option<Checked> {
    match (version, section) {
        ("4.7.3", "5.6.6") => Some(source_priority(package.control)),
        ("4.7.1", "10.1") if text.iter().any(|p| p.contains("symbolic links")) => {
            Some(aliased_files(package.installed))
        }
        _ => None,
    }
}

/// Policy 4.7.3, 5.6.6: a source `Priority` field that repeats the
/// default is no longer recommended. `extra` counts as the default, as
/// Policy 4.0.1 made it another name for `optional`.
fn source_priority(control: &str) -> Checked {
    match crate::control::source_field(control, "Priority") {
        None => Checked::Ok("the source stanza has no Priority field".to_string()),
        Some(p) if p == "optional" => Checked::NeedsFix(
            "the source stanza of debian/control has Priority: optional, the default; \
             remove it (lintian: redundant-priority-optional-field)"
                .to_string(),
        ),
        Some(p) if p == "extra" => Checked::NeedsFix(
            "the source stanza of debian/control has Priority: extra, which means \
             optional, the default; remove it"
                .to_string(),
        ),
        Some(p) => Checked::Ok(format!("Priority: {p} is not the default")),
    }
}

/// Policy 4.7.1, 10.1: no files under a directory that is now a
/// symbolic link into `/usr`. The links themselves, which `base-files`
/// ships, are where they belong.
fn aliased_files(installed: Option<&BTreeSet<String>>) -> Checked {
    let Some(installed) = installed else {
        return Checked::Unknown("needs the built packages (--deb)".to_string());
    };
    let aliased: Vec<&str> = installed
        .iter()
        .map(|path| path.strip_prefix('.').unwrap_or(path))
        .filter(|path| {
            let top = path.trim_start_matches('/').split_once('/');
            top.is_some_and(|(top, _)| {
                matches!(
                    top,
                    "bin" | "sbin" | "lib" | "lib32" | "lib64" | "libo32" | "libx32"
                )
            })
        })
        .collect();
    match aliased.as_slice() {
        [] => {
            Checked::Ok("the built packages install nothing under /bin, /lib* or /sbin".to_string())
        }
        [first, rest @ ..] => {
            let more = match rest.len() {
                0 => String::new(),
                n => format!(" and {n} more"),
            };
            Checked::NeedsFix(format!(
                "the built packages install {first}{more}; move to the same path \
                 under /usr (lintian: aliased-location)"
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHECKLIST: &str = "\
Upgrading checklist
===================

About the checklist
-------------------

Prose, with ``Standards-Version`` in it.

Version 4.8.0
-------------

Unreleased.

1.1
    Not settled yet.

Version 4.7.3
-------------

Released December, 2025.

5.6.6
    Specifying the ``Priority`` field is
    no longer recommended.

    Second paragraph, on :command:`ldconfig` and :manpage:`strip(1)`.

Version 4.7.1
-------------

Released February, 2025.

10.1
    Two packages must not install the same program.

10.1 & 12.5
    Unrelated.

10.1
    Not to directories which are now symbolic links.

virtual
    New ``logind``.

Version 4.0.0
-------------

Released May, 2017.

2.3
    Old.

Version 3.7.2.2
---------------

Released October, 2006.

6.1
    Older.

Version 3.7.2
-------------

Released April, 2006.

6.2
    Oldest.
";

    fn versions(standards: &str) -> (Vec<String>, bool) {
        let (newer, capped) = newer_than(standards, releases(CHECKLIST));
        (newer.into_iter().map(|r| r.version).collect(), capped)
    }

    #[test]
    fn the_checklist_is_read_by_version_and_section() {
        let found = releases(CHECKLIST);
        let names: Vec<&str> = found.iter().map(|r| r.version.as_str()).collect();
        assert_eq!(names, ["4.7.3", "4.7.1", "4.0.0", "3.7.2.2", "3.7.2"]);
        assert_eq!(
            found[0].changes,
            [(
                "5.6.6".to_string(),
                vec![
                    "Specifying the Priority field is no longer recommended.".to_string(),
                    "Second paragraph, on ldconfig and strip(1).".to_string(),
                ]
            )]
        );
        let sections: Vec<&str> = found[1].changes.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(sections, ["10.1", "10.1 & 12.5", "10.1", "virtual"]);
        // Nothing but an unreleased version is no checklist.
        assert!(releases("Version 5.0.0\n-----\n\nUnreleased.\n").is_empty());
    }

    #[test]
    fn a_colon_that_is_no_role_is_kept() {
        assert_eq!(plain("as follows: `x`"), "as follows: x");
        assert_eq!(plain("a :ref:`b` c"), "a b c");
        assert_eq!(plain("ratio 1:2:  ``x``"), "ratio 1:2: x");
    }

    #[test]
    fn versions_compare_on_three_parts_unless_the_checklist_has_four() {
        assert_eq!(versions("4.7.1"), (vec!["4.7.3".to_string()], false));
        assert_eq!(versions("4.7.1.2"), (vec!["4.7.3".to_string()], false));
        assert_eq!(versions("4.7.3.0"), (vec![], false));
        assert_eq!(versions("4.9.0"), (vec![], false));
        // 3.x is only listed from 4.0.0.
        let (listed, capped) = versions("3.7.2.1");
        assert_eq!(listed, ["4.7.3", "4.7.1", "4.0.0"]);
        assert!(capped);
        let old = releases(CHECKLIST).split_off(3);
        let (listed, _) = newer_than("3.7.2.1", old);
        assert_eq!(listed[0].version, "3.7.2.2");
        assert_eq!(listed.len(), 1);
    }

    #[test]
    fn a_change_links_to_its_sections_or_to_the_checklist() {
        let section = |number: &str, labels: &[&str]| Section {
            number: number.to_string(),
            doc: "ch-x".to_string(),
            labels: labels.iter().map(|l| l.to_string()).collect(),
            title: String::new(),
        };
        let known = [section("2.3", &["s-f-A.1", "s-b"]), section("4.5", &[])];
        assert_eq!(
            urls("B", "4.3.0", "2.3 & 4.5", &known),
            ["B/ch-x.html#s-f-a-1", "B/ch-x.html"]
        );
        assert_eq!(
            urls("B", "4.3.0", "virtual", &known),
            ["B/upgrading-checklist.html#version-4-3-0"]
        );
    }

    #[test]
    fn priority_is_checked_in_the_source_stanza_only() {
        let fix = source_priority("Source: x\nPriority: optional\n\nPackage: x\n");
        assert!(matches!(fix, Checked::NeedsFix(_)), "{fix:?}");
        let ok = source_priority("Source: x\n\nPackage: x\nPriority: optional\n");
        assert!(ok.text().contains("no Priority field"), "{ok:?}");
        let fix = source_priority("Source: x\nPriority: extra\n");
        assert!(matches!(fix, Checked::NeedsFix(_)), "{fix:?}");
        let ok = source_priority("Source: x\npriority: required\n");
        assert!(ok.text().contains("not the default"), "{ok:?}");
    }

    #[test]
    fn files_under_an_aliased_directory_need_a_move() {
        let paths = |p: &[&str]| p.iter().map(|p| p.to_string()).collect::<BTreeSet<_>>();
        assert!(matches!(aliased_files(None), Checked::Unknown(_)));
        let fine = paths(&[
            "./usr/bin/x",
            "./etc/lib",
            "./bin",
            "./lib64",
            "./libexec/y",
        ]);
        assert!(matches!(aliased_files(Some(&fine)), Checked::Ok(_)));
        let bad = paths(&["./lib/systemd/system/x.service", "./sbin/y", "./usr/bin/x"]);
        let text = aliased_files(Some(&bad)).text();
        assert!(
            text.contains("install /lib/systemd/system/x.service and 1 more;"),
            "{text}"
        );
    }

    #[test]
    fn only_the_aliased_directories_change_of_10_1_is_checked() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("upgrading-checklist.rst");
        std::fs::write(&path, CHECKLIST).unwrap();
        let package = Package {
            control: "Source: x\nStandards-Version: 4.7.0\nPriority: optional\n",
            installed: None,
        };
        let found = finding(&path, &package).unwrap().unwrap();
        let checked: Vec<bool> = found
            .policy_changes
            .iter()
            .map(|c| c.checked.is_some())
            .collect();
        assert_eq!(checked, [true, false, false, true, false]);
        assert!(
            found.message.contains(
                "Standards-Version 4.7.0 is behind Debian Policy 4.7.3: 5 changes to \
                 review before updating it, 1 of them checked here."
            ),
            "{}",
            found.message
        );
        // Up to date, or no field at all.
        for control in ["Source: x\nStandards-Version: 4.7.3\n", "Source: x\n"] {
            let package = Package {
                control,
                installed: None,
            };
            assert_eq!(finding(&path, &package).unwrap(), None);
        }
        std::fs::write(&path, "something else\n").unwrap();
        let err = finding(&path, &package).unwrap_err();
        assert!(err.contains("isn't Policy's upgrading checklist"), "{err}");
    }
}
