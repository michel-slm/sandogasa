// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Recognize a non-maintainer upload and what its upload needs.
//!
//! An upload is an NMU when the person who signs its changelog entry
//! is neither the `Maintainer` nor one of the `Uploaders`, which is
//! the test `dch` applies too. The Developer's Reference ("When and
//! how to do an NMU") then asks for an NMU version (`1.25-1.1`, or
//! `+nmu1` for a native package), an entry starting "Non-maintainer
//! upload.", usually a DELAYED upload, and, on each bug it closes, the
//! debdiff and a note that the upload is waiting in DELAYED.

/// How long an upload waits in the DELAYED queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delay {
    /// Straight to the archive, with no DELAYED queue.
    None,
    /// `DELAYED/<days>`, 0 to 15. A delay of 0 still goes through the
    /// queue, which differs from no delay at all.
    Days(u8),
}

/// What the top changelog entry says about an NMU.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nmu {
    /// The address that signs the entry.
    pub signer: String,
    /// Bug numbers the entry closes.
    pub closes: Vec<u32>,
    /// What the entry does differently from an NMU's: the version or
    /// the first line. Empty when it follows the reference.
    pub problems: Vec<String>,
}

/// The mail telling a bug that its fix waits in DELAYED: to
/// `<bug>@bugs.debian.org`, which reaches the maintainer and the bug
/// log, carrying `Control: tag -1 + pending` so one mail does both.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelayedMail {
    pub to: String,
    pub subject: String,
    /// The body, wrapped for mail.
    pub body: String,
}

/// An upload waiting in the archive's DELAYED queue, from
/// ftp-master's deferred status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deferred {
    /// When it leaves the queue (`Delayed-Until`). The status's
    /// `Delay-Remaining` is left out: it stays at what it was when the
    /// upload arrived instead of counting down.
    pub until: String,
    /// The name of its `.changes` file in the queue (`Changes-file`),
    /// which `dcut` takes.
    pub changes: String,
}

/// Which package's `dcut` is installed: they take a queue command's
/// arguments differently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dcut {
    /// `dput`'s, taking the archive's own syntax: `cancel <changes>`.
    Dput,
    /// `dput-ng`'s, taking options: `cancel -f <changes>`.
    DputNg,
}

/// ftp-master's machine-readable list of the uploads in the DELAYED
/// queue, the one the deferred uploads page links to.
pub const DEFERRED_STATUS_URL: &str = "https://ftp-master.debian.org/deferred/status";

/// The dput host whose DELAYED queue `dbranch` follows up. The `dcut`
/// commands name it although it is dput's own default: `--stage notify`
/// may run where the default is another queue, as on Ubuntu.
pub const DELAYED_HOST: &str = "ftp-master";

/// The longest delay the DELAYED queue offers.
pub const MAX_DELAY: u8 = 15;

/// Parse `--delayed`: a number of days from 0 to 15, or `none`.
pub fn parse_delay(value: &str) -> Result<Delay, String> {
    if value.eq_ignore_ascii_case("none") {
        return Ok(Delay::None);
    }
    match value.parse::<u8>() {
        Ok(days) if days <= MAX_DELAY => Ok(Delay::Days(days)),
        _ => Err(format!(
            "expected a number of days from 0 to {MAX_DELAY}, or none; got '{value}'"
        )),
    }
}

/// Read the top changelog entry and `debian/control`, and say whether
/// the upload is an NMU. `None` when it is the maintainer's or an
/// uploader's own, a team upload (an entry starting "Team upload.",
/// made by a member of the maintaining team who isn't listed), or when
/// the entry has no signer to compare.
pub fn detect(changelog: &str, control: &str) -> Option<Nmu> {
    let entry = top_entry(changelog);
    let signer = signer(&entry)?;
    let maintainers = maintainer_emails(control);
    if maintainers.is_empty() || maintainers.iter().any(|m| m.eq_ignore_ascii_case(&signer)) {
        return None;
    }
    let first_line = entry
        .iter()
        .skip(1)
        .map(|l| l.trim().trim_start_matches("* "))
        .find(|l| !l.is_empty())
        .unwrap_or_default();
    if first_line == "Team upload." {
        return None;
    }
    let mut problems = Vec::new();
    let version = entry
        .first()
        .and_then(|header| header.split_once('(')?.1.split_once(')'))
        .map(|(version, _)| version.to_string())
        .unwrap_or_default();
    if let Some(problem) = version_problem(&version) {
        problems.push(problem);
    }
    if first_line != "Non-maintainer upload." {
        problems.push("its entry should start with \"* Non-maintainer upload.\"".to_string());
    }
    Some(Nmu {
        signer,
        closes: closes(&entry.join("\n")),
        problems,
    })
}

/// `curl -fsS --max-time 30 <deferred status>` — fetch the DELAYED
/// queue's contents.
pub fn deferred_status_argv() -> Vec<String> {
    ["curl", "-fsS", "--max-time", "30", DEFERRED_STATUS_URL]
        .map(String::from)
        .to_vec()
}

/// The DELAYED queue's entry for `package` at `version`, from the
/// deferred status: stanzas of `Field: value` lines, one per upload.
pub fn deferred_entry(status: &str, package: &str, version: &str) -> Option<Deferred> {
    for stanza in status.split("\n\n") {
        let field = |name: &str| {
            stanza
                .lines()
                .filter(|l| !l.starts_with([' ', '\t']))
                .filter_map(|l| l.split_once(':'))
                .find(|(k, _)| k.trim() == name)
                .map(|(_, v)| v.trim().to_string())
        };
        // The status's Version comes from the .changes, epoch and all;
        // compare with and without it.
        let no_epoch = |v: &str| v.split_once(':').map_or(v, |(_, rest)| rest).to_string();
        if field("Source").as_deref() == Some(package)
            && field("Version").is_some_and(|v| no_epoch(&v) == no_epoch(version))
        {
            return Some(Deferred {
                until: field("Delayed-Until").unwrap_or_default(),
                changes: field("Changes-file").unwrap_or_default(),
            });
        }
    }
    None
}

/// Which `dcut` a script is, from its text. Running it to ask is not
/// safe: `dput-ng`'s reads `--version` as an upload with no command.
pub fn dcut_flavor(script: &str) -> Dcut {
    match script.contains("import dput.command") {
        true => Dcut::DputNg,
        false => Dcut::Dput,
    }
}

/// `dcut ftp-master cancel <changes>` — remove an upload from the
/// DELAYED queue.
pub fn dcut_cancel(dcut: Dcut, changes: &str) -> String {
    let command = match dcut {
        Dcut::Dput => format!("cancel {changes}"),
        Dcut::DputNg => format!("cancel -f {changes}"),
    };
    format!("dcut {DELAYED_HOST} {command}")
}

/// `dcut ftp-master reschedule <changes> <DAYS>-day` — move an upload
/// to another DELAYED queue, with the days left to fill in.
pub fn dcut_reschedule(dcut: Dcut, changes: &str) -> String {
    let command = match dcut {
        Dcut::Dput => format!("reschedule {changes} <DAYS>-day"),
        Dcut::DputNg => format!("reschedule -f {changes} -d <DAYS>"),
    };
    format!("dcut {DELAYED_HOST} {command}")
}

/// `bts status <bugs> fields:bug_num,tags` — the closed bugs' tags in
/// one query, to tell which are already tagged pending (an nmudiff
/// sent with the upload tags its bug, unless `--no-pending`).
pub fn bts_status_argv(bugs: &[u32]) -> Vec<String> {
    let mut v = vec!["bts".to_string(), "status".to_string()];
    v.extend(bugs.iter().map(u32::to_string));
    v.push("fields:bug_num,tags".to_string());
    v
}

/// The bugs `bts status ... fields:bug_num,tags` reports as tagged
/// pending. Each bug is a block of `field<TAB>value` lines.
pub fn pending_bugs(status: &str) -> Vec<u32> {
    let mut pending = Vec::new();
    let mut bug = None;
    for line in status.lines() {
        match line.split_once('\t') {
            Some(("bug_num", n)) => bug = n.trim().parse::<u32>().ok(),
            Some(("tags", tags)) => {
                if let Some(n) = bug
                    && tags.split_whitespace().any(|t| t == "pending")
                {
                    pending.push(n);
                }
            }
            _ => {}
        }
    }
    pending
}

/// The DELAYED mail for one bug the NMU closes.
pub fn delayed_mail(bug: u32, package: &str, version: &str, days: u8) -> DelayedMail {
    let note = match days {
        // DELAYED/0 is processed at the next queue run, too soon for an
        // answer to change anything.
        0 => format!(
            "I've uploaded an NMU of {package} ({version}), fixing this bug, to \
             DELAYED/0, so it reaches the archive at the next queue run."
        ),
        _ => format!(
            "I've uploaded an NMU of {package} ({version}), fixing this bug, to \
             DELAYED/{days}. It reaches the archive in {days} day{s} unless it is \
             delayed further or cancelled; please tell me if you'd like either.",
            s = if days == 1 { "" } else { "s" }
        ),
    };
    let mut body = String::from("Control: tag -1 + pending\n\n");
    for line in wrap(&note, MAIL_WIDTH) {
        body.push_str(&line);
        body.push('\n');
    }
    DelayedMail {
        to: format!("{bug}@bugs.debian.org"),
        subject: format!("{package} {version} uploaded to DELAYED/{days}"),
        body,
    }
}

/// `xdg-email --subject <s> --body <b> <to>` — open the mail in the
/// desktop's mail client, for the person to read and send.
pub fn xdg_email_argv(mail: &DelayedMail) -> Vec<String> {
    vec![
        "xdg-email".to_string(),
        "--subject".to_string(),
        mail.subject.clone(),
        "--body".to_string(),
        mail.body.clone(),
        mail.to.clone(),
    ]
}

/// How every note [`mr_note`] writes for this upload starts, so a
/// merge request that has one already is not noted again.
pub fn mr_note_prefix(package: &str, version: &str) -> String {
    format!("Uploaded as a non-maintainer upload of {package} {version}")
}

/// The note for the merge request the NMU was prepared in, with its
/// bugs as URLs, since GitLab reads `#N` as one of its own issues.
pub fn mr_note(package: &str, version: &str, delay: Delay, bugs: &[u32]) -> String {
    let queue = match delay {
        Delay::Days(days) => format!(" to DELAYED/{days}"),
        Delay::None => String::new(),
    };
    let mut note = format!("{}{queue}", mr_note_prefix(package, version));
    if !bugs.is_empty() {
        let urls: Vec<String> = bugs
            .iter()
            .map(|b| format!("https://bugs.debian.org/{b}"))
            .collect();
        note.push_str(&format!(", closing {}", urls.join(", ")));
    }
    note.push('.');
    note
}

/// The width a mail body is wrapped at, leaving room for `> ` quoting
/// in replies.
const MAIL_WIDTH: usize = 68;

/// Wrap `text` at word boundaries to lines of at most `width`
/// characters (a longer word gets a line of its own).
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() && line.len() + 1 + word.len() > width {
            lines.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// The header, body and trailer of the top changelog entry, as lines.
fn top_entry(changelog: &str) -> Vec<&str> {
    let mut entry = Vec::new();
    for line in changelog.lines() {
        if entry.is_empty() && line.trim().is_empty() {
            continue;
        }
        entry.push(line);
        if line.starts_with(" -- ") {
            break;
        }
    }
    entry
}

/// The address in the entry's ` -- Name <address>  date` trailer.
fn signer(entry: &[&str]) -> Option<String> {
    let trailer = entry.last()?.strip_prefix(" -- ")?;
    angle_addresses(trailer).into_iter().next()
}

/// The addresses in the source stanza's `Maintainer` and `Uploaders`
/// fields, `Uploaders` continuation lines included.
fn maintainer_emails(control: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_field = false;
    for line in control.lines() {
        if line.trim().is_empty() {
            break; // the end of the source stanza
        }
        if line.starts_with('#') {
            continue; // a comment, which may sit inside a field
        }
        if line.starts_with([' ', '\t']) {
            if in_field {
                out.extend(angle_addresses(line));
            }
            continue;
        }
        let field = line.split_once(':').map(|(f, _)| f.trim());
        in_field = field.is_some_and(|f| {
            f.eq_ignore_ascii_case("Maintainer") || f.eq_ignore_ascii_case("Uploaders")
        });
        if in_field {
            out.extend(angle_addresses(line));
        }
    }
    out
}

/// Every `<address>` in a line.
fn angle_addresses(line: &str) -> Vec<String> {
    line.split('<')
        .skip(1)
        .filter_map(|part| part.split_once('>'))
        .map(|(address, _)| address.trim().to_string())
        .collect()
}

/// Why a version isn't an NMU's, or `None` when it is: a non-native
/// package's Debian revision gains a `.N` (`1.25-1.1`, or `-0.1` for a
/// new upstream version), a native package's version a `+nmuN`.
fn version_problem(version: &str) -> Option<String> {
    let ok = match version.rsplit_once('-') {
        Some((_, revision)) => revision.contains('.'),
        None => version.contains("+nmu"),
    };
    (!ok).then(|| {
        format!(
            "its version {version} is not an NMU version (1.2-3.1, or 1.2+nmu1 for \
             a native package)"
        )
    })
}

/// The bug numbers in an entry's `Closes:` statements, in order and
/// without repeats (`Closes: #1, #2`, also written `closes: bug#3`).
fn closes(text: &str) -> Vec<u32> {
    let mut bugs = Vec::new();
    let lower = text.to_ascii_lowercase();
    let mut rest = lower.as_str();
    while let Some(at) = rest.find("closes:") {
        rest = &rest[at + "closes:".len()..];
        let mut list = rest;
        loop {
            let trimmed = list.trim_start();
            let trimmed = trimmed.strip_prefix("bug").unwrap_or(trimmed);
            let trimmed = trimmed.strip_prefix('#').unwrap_or(trimmed).trim_start();
            let digits: String = trimmed.chars().take_while(char::is_ascii_digit).collect();
            let Ok(bug) = digits.parse::<u32>() else {
                break;
            };
            if !bugs.contains(&bug) {
                bugs.push(bug);
            }
            list = &trimmed[digits.len()..];
            match list.trim_start().strip_prefix(',') {
                Some(after) => list = after,
                None => break,
            }
        }
    }
    bugs
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONTROL: &str = "\
Source: libdeflate
Maintainer: Deflate Team <libdeflate@packages.debian.org>
Uploaders: Nick Black <dankamongmen@gmail.com>,
           Andrea Pappacoda <tachi@debian.org>
Section: libs

Package: libdeflate0
Maintainer: Not The Source <other@example.org>
";

    fn changelog(version: &str, first: &str, signer: &str) -> String {
        format!(
            "libdeflate ({version}) unstable; urgency=medium\n\n  * {first}\n  \
             * Backport upstream's fix\n    for FTBFS with glibc 2.43 (Closes: #1145454).\n\n \
             -- {signer}  Fri, 13 Nov 2026 21:19:42 +0000\n\n\
             libdeflate (1.25-1) unstable; urgency=medium\n\n  * New upstream release.\n\n \
             -- Andrea Pappacoda <tachi@debian.org>  Sun, 01 Jun 2026 10:00:00 +0000\n"
        )
    }

    #[test]
    fn wrap_breaks_at_words() {
        assert_eq!(wrap("aa bb cc", 5), ["aa bb", "cc"]);
        assert_eq!(wrap("toolongword x", 4), ["toolongword", "x"]);
        assert!(wrap("", 10).is_empty());
    }

    #[test]
    fn each_dcut_gets_its_own_syntax() {
        // The scripts' imports, from dput 1.2.7 and dput-ng 1.48.
        let dput = dcut_flavor("import re\nimport sys\nfrom dput.dcut import dcut\n");
        let ng = dcut_flavor("import dput.core\nimport dput.command\n");
        assert_eq!((dput, ng), (Dcut::Dput, Dcut::DputNg));
        let changes = "foo_1.2-1.1_source.changes";
        assert_eq!(
            dcut_cancel(dput, changes),
            "dcut ftp-master cancel foo_1.2-1.1_source.changes"
        );
        assert_eq!(
            dcut_cancel(ng, changes),
            "dcut ftp-master cancel -f foo_1.2-1.1_source.changes"
        );
        assert_eq!(
            dcut_reschedule(dput, changes),
            "dcut ftp-master reschedule foo_1.2-1.1_source.changes <DAYS>-day"
        );
        assert_eq!(
            dcut_reschedule(ng, changes),
            "dcut ftp-master reschedule -f foo_1.2-1.1_source.changes -d <DAYS>"
        );
    }

    #[test]
    fn parse_delay_takes_days_or_none() {
        assert_eq!(parse_delay("2"), Ok(Delay::Days(2)));
        assert_eq!(parse_delay("0"), Ok(Delay::Days(0)));
        assert_eq!(parse_delay("15"), Ok(Delay::Days(15)));
        assert_eq!(parse_delay("None"), Ok(Delay::None));
        assert!(parse_delay("16").unwrap_err().contains("0 to 15"));
        assert!(parse_delay("-1").is_err());
        assert!(parse_delay("soon").is_err());
    }

    #[test]
    fn someone_outside_maintainer_and_uploaders_makes_an_nmu() {
        let text = changelog(
            "1.25-1.1",
            "Non-maintainer upload.",
            "Michel Lind <michel@michel-slm.name>",
        );
        let nmu = detect(&text, CONTROL).unwrap();
        assert_eq!(nmu.signer, "michel@michel-slm.name");
        assert_eq!(nmu.closes, [1145454]);
        assert!(nmu.problems.is_empty(), "{:?}", nmu.problems);
    }

    #[test]
    fn an_uploader_or_the_maintainer_is_not_an_nmu() {
        for signer in [
            "Andrea Pappacoda <TACHI@debian.org>",
            "Deflate Team <libdeflate@packages.debian.org>",
        ] {
            let text = changelog("1.25-2", "New upstream release.", signer);
            assert_eq!(detect(&text, CONTROL), None, "{signer}");
        }
        // A binary stanza's Maintainer is not the source's.
        let text = changelog("1.25-1.1", "Fix.", "Not The Source <other@example.org>");
        assert!(detect(&text, CONTROL).is_some());
    }

    #[test]
    fn a_team_upload_is_not_an_nmu() {
        let text = changelog("1.25-2", "Team upload.", "M <member@x>");
        assert_eq!(detect(&text, CONTROL), None);
    }

    #[test]
    fn a_comment_inside_uploaders_keeps_the_rest() {
        let control = "Source: x\nMaintainer: T <t@x>\nUploaders: A <a@x>,\n\
                       # B retired\n C <c@x>\n";
        let text = changelog("1.25-2", "Fix.", "C <c@x>");
        assert_eq!(detect(&text, control), None);
    }

    #[test]
    fn nothing_to_compare_is_not_an_nmu() {
        let text = changelog("1.25-1.1", "Fix.", "Michel Lind <michel@michel-slm.name>");
        assert_eq!(detect(&text, "Source: libdeflate\n"), None);
        assert_eq!(detect("libdeflate (1.0-1) unstable\n", CONTROL), None);
    }

    #[test]
    fn a_wrong_version_or_first_line_is_reported() {
        let text = changelog("1.25-2", "Fix the build.", "M <m@x>");
        let nmu = detect(&text, CONTROL).unwrap();
        assert_eq!(nmu.problems.len(), 2, "{:?}", nmu.problems);
        assert!(nmu.problems[0].contains("1.25-2 is not an NMU version"));
        assert!(nmu.problems[1].contains("Non-maintainer upload."));
    }

    #[test]
    fn nmu_versions() {
        assert_eq!(version_problem("1.25-1.1"), None);
        assert_eq!(version_problem("1.26-0.1"), None);
        assert_eq!(version_problem("2:1.0-3.2"), None);
        assert_eq!(version_problem("0.4+nmu1"), None);
        assert!(version_problem("0.4").is_some());
        assert!(version_problem("1.0-2").is_some());
    }

    #[test]
    fn closes_reads_every_form_once() {
        assert_eq!(
            closes("(Closes: #1, #2)\n  * x (closes: bug#3, 2)\n  * Closes:#4 and #5"),
            [1, 2, 3, 4]
        );
        assert!(closes("no bugs").is_empty());
    }

    #[test]
    fn deferred_entry_matches_source_and_version() {
        let status = "\
Changes-file: alire_1.2.1-2.2_source.changes
Delayed-Until: 2026-12-01 22:28:36
Delay-Remaining: 0 days 10:33
Source: alire
Version: 1.2.1-2.2

Changes-file: libdeflate_1.25-1.1_source.changes
Location: DEFERRED
Delayed-Until: 2026-12-03 11:53:05
Delay-Remaining: 1 days 23:57
Source: libdeflate
Version: 1.25-1.1
Changes:
 libdeflate (1.25-1.1) unstable; urgency=medium
 Source: not-a-field
";
        assert_eq!(
            deferred_entry(status, "libdeflate", "1.25-1.1"),
            Some(Deferred {
                until: "2026-12-03 11:53:05".to_string(),
                changes: "libdeflate_1.25-1.1_source.changes".to_string(),
            })
        );
        assert_eq!(deferred_entry(status, "libdeflate", "1.25-1.2"), None);
        let epoch = "Source: foo\nVersion: 1:2.3-1.1\nDelayed-Until: x\nDelay-Remaining: y\n";
        assert!(deferred_entry(epoch, "foo", "1:2.3-1.1").is_some());
        assert!(deferred_entry(epoch, "foo", "2.3-1.1").is_some());
        assert_eq!(deferred_entry(status, "not-a-field", "1.25-1.1"), None);
        assert_eq!(deferred_entry("", "libdeflate", "1.25-1.1"), None);
        assert_eq!(
            deferred_status_argv(),
            ["curl", "-fsS", "--max-time", "30", DEFERRED_STATUS_URL]
        );
    }

    #[test]
    fn bts_status_is_one_query_and_pending_is_read_per_bug() {
        assert_eq!(
            bts_status_argv(&[1, 2]),
            ["bts", "status", "1", "2", "fields:bug_num,tags"]
        );
        let out = "bug_num\t1145454\ntags\tforky ftbfs sid patch\n\n\
                   bug_num\t2\ntags\tpatch pending\n\nbug_num\t3\ntags\t\n";
        assert_eq!(pending_bugs(out), [2]);
        assert!(pending_bugs("").is_empty());
    }

    #[test]
    fn delayed_mail_tags_and_says_how_long() {
        let mail = delayed_mail(1145454, "libdeflate", "1.25-1.1", 2);
        assert_eq!(mail.to, "1145454@bugs.debian.org");
        assert_eq!(mail.subject, "libdeflate 1.25-1.1 uploaded to DELAYED/2");
        assert!(mail.body.starts_with("Control: tag -1 + pending\n\n"));
        assert!(mail.body.contains("in 2 days"));
        assert!(
            mail.body.lines().all(|l| l.len() <= MAIL_WIDTH),
            "{}",
            mail.body
        );
        assert!(
            delayed_mail(1, "x", "1-1.1", 1)
                .body
                .contains("in 1 day unless")
        );
        assert_eq!(
            xdg_email_argv(&mail)[..4],
            ["xdg-email", "--subject", &mail.subject, "--body"]
        );
        assert_eq!(xdg_email_argv(&mail)[5], "1145454@bugs.debian.org");
    }

    #[test]
    fn mr_note_names_the_queue_and_bug_urls() {
        assert_eq!(
            mr_note("libdeflate", "1.25-1.1", Delay::Days(2), &[1145454]),
            "Uploaded as a non-maintainer upload of libdeflate 1.25-1.1 to DELAYED/2, \
             closing https://bugs.debian.org/1145454."
        );
        assert_eq!(
            mr_note("x", "1-1.1", Delay::None, &[]),
            "Uploaded as a non-maintainer upload of x 1-1.1."
        );
    }
}
