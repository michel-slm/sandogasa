// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Read bugs from Debian's bug tracker: their severity, age and tags
//! from `bts status`, and who wrote to them, and when, from their logs.
//! Every query is read-only.

use std::collections::BTreeMap;

/// Someone named in a mail header or a `debian/control` field.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Person {
    /// Empty when only the address is given.
    pub name: String,
    pub address: String,
}

/// A message in a bug's log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// The bug it was sent to, which may be one merged with the bug it
    /// is listed for.
    pub bug: u32,
    /// Whether it is that bug's report.
    pub report: bool,
    /// When the tracker received it, in seconds since the epoch.
    pub received: i64,
    pub from: Person,
    pub subject: String,
    /// The file names of its attachments.
    pub attachments: Vec<String>,
}

/// A bug as the tracker has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bug {
    pub number: u32,
    pub severity: String,
    /// When it was reported, in seconds since the epoch.
    pub reported: i64,
    pub tags: Vec<String>,
    pub submitter: Person,
    /// Whether it is closed.
    pub done: bool,
    /// The bugs merged with it: reports of the same problem, which
    /// people reply to as well.
    pub merged: Vec<u32>,
    /// The messages in its log and those of the bugs merged with it,
    /// oldest first, without the tracker's own records; `None` when one
    /// of the logs could not be read.
    pub messages: Option<Vec<Message>>,
    pub title: String,
    /// The source packages it is filed against, usually one.
    pub sources: Vec<String>,
    /// How many other packages it is marked as affecting.
    pub affects: usize,
}

impl Person {
    /// Whether both are the same person: by address, or by name, since
    /// people write to bugs from other addresses than the one their
    /// packages list.
    pub fn is(&self, other: &Person) -> bool {
        let same = |a: &str, b: &str| !a.is_empty() && a.to_lowercase() == b.to_lowercase();
        same(&self.address, &other.address) || same(&self.name, &other.name)
    }
}

/// The name, or the address without one, as [`printable`] text.
impl std::fmt::Display for Person {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // A name left in RFC 2047 encoding reads worse than the address.
        let shown = match self.name.is_empty() || self.name.contains("=?") {
            true => &self.address,
            false => &self.name,
        };
        f.write_str(&printable(shown))
    }
}

impl Bug {
    /// The messages that answer its report: all but the report itself.
    /// `None` when its log could not be read.
    pub fn replies(&self) -> Option<impl DoubleEndedIterator<Item = &Message>> {
        let own_report = |m: &&Message| m.report && m.bug == self.number;
        Some(
            self.messages
                .as_ref()?
                .iter()
                .filter(move |m| !own_report(m)),
        )
    }

    /// Whether its severity keeps the package out of a release.
    pub fn is_release_critical(&self) -> bool {
        matches!(self.severity.as_str(), "serious" | "grave" | "critical")
    }
}

/// `bts status <bugs> fields:...` — everything [`Bug`] holds but the
/// log, for all the bugs in one query.
pub fn status_argv(bugs: &[u32]) -> Vec<String> {
    let mut v = vec!["bts".to_string(), "status".to_string()];
    v.extend(bugs.iter().map(u32::to_string));
    v.push(
        "fields:bug_num,severity,date,tags,originator,done,mergedwith,source,subject,affects"
            .to_string(),
    );
    v
}

/// The bugs in [`status_argv`]'s output, without their logs. Each is a
/// block of `field<TAB>value` lines; one without a severity or a date
/// is left out.
pub fn parse_status(status: &str) -> Vec<Bug> {
    /// A field's values, separated by commas, spaces or both.
    fn list(value: Option<&str>) -> impl Iterator<Item = &str> {
        let value = value.unwrap_or_default();
        value.split([',', ' ']).filter(|v| !v.is_empty())
    }
    status
        .split("\n\n")
        .filter_map(|block| {
            let field = |name: &str| {
                block
                    .lines()
                    .filter_map(|l| l.split_once('\t'))
                    .find(|(k, _)| *k == name)
                    .map(|(_, v)| v.trim())
            };
            Some(Bug {
                number: field("bug_num")?.parse().ok()?,
                severity: field("severity").filter(|s| !s.is_empty())?.to_string(),
                reported: field("date")?.parse().ok()?,
                tags: field("tags")
                    .unwrap_or_default()
                    .split_whitespace()
                    .map(String::from)
                    .collect(),
                submitter: person(field("originator").unwrap_or_default()),
                done: field("done").is_some_and(|d| !d.is_empty()),
                merged: field("mergedwith")
                    .unwrap_or_default()
                    .split_whitespace()
                    .filter_map(|n| n.parse().ok())
                    .collect(),
                messages: None,
                title: field("subject").unwrap_or_default().to_string(),
                // Names only: they go into other tools' arguments.
                sources: list(field("source"))
                    .filter(|s| is_package_name(s))
                    .map(String::from)
                    .collect(),
                affects: list(field("affects")).count(),
            })
        })
        .collect()
}

/// The bugs whose logs [`add_logs`] needs: each one, and those merged
/// with it.
pub fn logs_needed(bugs: &[Bug]) -> Vec<u32> {
    let mut numbers = Vec::new();
    for n in bugs
        .iter()
        .flat_map(|b| std::iter::once(&b.number).chain(&b.merged))
    {
        if !numbers.contains(n) {
            numbers.push(*n);
        }
    }
    numbers
}

/// Fill in the bugs' messages from [`logs_argv`]'s output for
/// `numbers`.
pub fn add_logs(bugs: &mut [Bug], numbers: &[u32], out: &str) {
    let logs = parse_logs(out, numbers);
    for bug in bugs {
        let messages: Option<Vec<Vec<Message>>> = std::iter::once(&bug.number)
            .chain(&bug.merged)
            .map(|n| logs.get(n).cloned())
            .collect();
        bug.messages = messages.map(|logs| {
            let mut all = logs.concat();
            all.sort_by_key(|m| m.received);
            all
        });
    }
}

/// `curl ... <log of each bug>` — the bugs' logs as mailboxes, one after
/// another, so one process and connection fetch them all. After each,
/// curl prints [`LOG_END`] and how its transfer ended: its own exit
/// status only tells of the last.
pub fn logs_argv(bugs: &[u32]) -> Vec<String> {
    let mut v: Vec<String> = ["curl", "-fsS", "--max-time", "30", "-w"]
        .map(String::from)
        .to_vec();
    v.push(format!("\\n{LOG_END}%{{exitcode}}\\n"));
    v.extend(
        bugs.iter()
            .map(|b| format!("https://bugs.debian.org/cgi-bin/bugreport.cgi?mbox=yes;bug={b}")),
    );
    v
}

/// The messages in each of [`logs_argv`]'s logs that came back whole,
/// by bug. One cut short is left out: it lacks the latest messages. A
/// mail can hold a line that looks like [`LOG_END`], which would hide
/// what follows it, so unless there is exactly one for each log, none
/// counts as read.
fn parse_logs(out: &str, numbers: &[u32]) -> BTreeMap<u32, Vec<Message>> {
    let mut logs = BTreeMap::new();
    let ends = out.lines().filter(|l| l.starts_with(LOG_END)).count();
    if ends != numbers.len() {
        return logs;
    }
    let mut numbers = numbers.iter();
    let mut log = Vec::new();
    for line in out.lines() {
        let Some(status) = line.strip_prefix(LOG_END) else {
            log.push(line);
            continue;
        };
        let Some(bug) = numbers.next() else {
            break;
        };
        if status == "0" && log.iter().any(|l| envelope_date(l).is_some()) {
            logs.insert(*bug, parse_log(*bug, &log));
        }
        log.clear();
    }
    logs
}

/// The people in a `Maintainer` or `Uploaders` value, or a mail header:
/// every `Name <address>` in it.
pub fn people(value: &str) -> Vec<Person> {
    value
        .split('>')
        .filter_map(|part| part.rsplit_once('<'))
        .map(|(name, address)| Person {
            name: name
                .trim_matches(|c: char| c == ',' || c == '"' || c.is_whitespace())
                .to_string(),
            address: address.trim().to_string(),
        })
        .collect()
}

/// What the line [`logs_argv`] has curl print after each log starts
/// with.
const LOG_END: &str = "-- end of bug log, curl exit ";

/// The sender of the tracker's own records. The archive's mail about an
/// upload is kept: it tells of someone's fix.
const TRACKER: &str = "owner@bugs.debian.org";

/// The messages in `bug`'s log, from its lines: the report, then what
/// people sent to it.
fn parse_log(bug: u32, lines: &[&str]) -> Vec<Message> {
    let starts: Vec<(usize, i64)> = lines
        .iter()
        .enumerate()
        .filter_map(|(at, line)| Some((at, envelope_date(line)?)))
        .collect();
    starts
        .iter()
        .enumerate()
        .filter_map(|(nth, &(at, received))| {
            let end = starts.get(nth + 1).map_or(lines.len(), |(next, _)| *next);
            let message = &lines[at + 1..end];
            let mut from = person(&header(message, "From"));
            from.name = decode_words(&from.name);
            let people = !from.address.is_empty() && from.address != TRACKER;
            people.then_some(Message {
                bug,
                report: nth == 0,
                received,
                from,
                subject: decode_words(&header(message, "Subject")),
                attachments: attachments(message),
            })
        })
        .collect()
}

/// Decode a header's RFC 2047 encoded words
/// (`=?UTF-8?Q?Andr=C3=A9?=`), as mail carries names that aren't ASCII.
/// Text in a character set other than UTF-8 and Latin-1 stays encoded.
fn decode_words(text: &str) -> String {
    let mut out = String::new();
    let mut after_encoded = false;
    for word in text.split_whitespace() {
        let decoded = decode_word(word);
        // The space between two encoded words is not part of the text.
        if !out.is_empty() && !(after_encoded && decoded.is_some()) {
            out.push(' ');
        }
        after_encoded = decoded.is_some();
        out.push_str(decoded.as_deref().unwrap_or(word));
    }
    out
}

/// One encoded word, `=?<charset>?<B or Q>?<text>?=`, decoded; `None`
/// for a word that isn't one, or isn't readable.
fn decode_word(word: &str) -> Option<String> {
    let mut parts = word.strip_prefix("=?")?.strip_suffix("?=")?.splitn(3, '?');
    let (charset, encoding, text) = (parts.next()?, parts.next()?, parts.next()?);
    let bytes = match encoding.to_ascii_uppercase().as_str() {
        "B" => decode_base64(text)?,
        "Q" => decode_q(text)?,
        _ => return None,
    };
    match charset.to_ascii_lowercase().as_str() {
        "utf-8" | "us-ascii" => String::from_utf8(bytes).ok(),
        "iso-8859-1" => Some(bytes.into_iter().map(char::from).collect()),
        _ => None,
    }
}

/// RFC 2047's Q encoding: `_` for a space, `=XX` for a byte.
fn decode_q(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut rest = text.bytes();
    while let Some(byte) = rest.next() {
        out.push(match byte {
            b'_' => b' ',
            b'=' => {
                let digit = |b: u8| char::from(b).to_digit(16);
                (digit(rest.next()?)? * 16 + digit(rest.next()?)?) as u8
            }
            other => other,
        });
    }
    Some(out)
}

/// Base64, with or without its padding.
fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut bits, mut count) = (0u32, 0);
    for byte in text.trim_end_matches('=').bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = (bits << 6) | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    Some(out)
}

/// The date in the line that starts a message in a mailbox, `From
/// <sender> Tue Aug 25 10:15:28 2026`, in UTC; `None` for any other
/// line, one of prose that starts with "From " included.
fn envelope_date(line: &str) -> Option<i64> {
    let (_, date) = line.strip_prefix("From ")?.split_once(' ')?;
    chrono::NaiveDateTime::parse_from_str(date.trim(), "%a %b %e %H:%M:%S %Y")
        .ok()
        .map(|d| d.and_utc().timestamp())
}

/// The names of the files attached to a message, from the
/// `Content-Disposition:` header of each of its parts.
fn attachments(message: &[&str]) -> Vec<String> {
    let named = |(at, line): (usize, &&str)| {
        let name = "Content-Disposition";
        let start = line.get(..name.len())?;
        if !start.eq_ignore_ascii_case(name) {
            return None;
        }
        file_name(&header(&message[at..], name))
    };
    message.iter().enumerate().filter_map(named).collect()
}

/// The `filename` a `Content-Disposition` value gives, plain, quoted, or
/// percent-encoded after its character set (`filename*=UTF-8''a%2Bb`).
fn file_name(value: &str) -> Option<String> {
    let parameter = |p: &str| {
        let (key, value) = p.split_once('=')?;
        let value = value.trim().trim_matches('"');
        match key.trim().to_ascii_lowercase().as_str() {
            "filename" => Some(value.to_string()),
            "filename*" => {
                let encoded = value.rsplit('\'').next()?.replace('_', "=5F");
                String::from_utf8(decode_q(&encoded.replace('%', "="))?).ok()
            }
            _ => None,
        }
    };
    value.split(';').find_map(parameter)
}

/// The header `wanted` of the message or part whose headers `lines`
/// start with, with its continuation lines.
fn header(lines: &[&str], wanted: &str) -> String {
    let mut value = String::new();
    let mut inside = false;
    for line in lines.iter().take_while(|l| !l.is_empty()) {
        if line.starts_with([' ', '\t']) {
            if inside {
                value.push(' ');
                value.push_str(line.trim());
            }
            continue;
        }
        if inside {
            break;
        }
        if let Some((name, rest)) = line.split_once(':')
            && name.eq_ignore_ascii_case(wanted)
        {
            inside = true;
            value.push_str(rest.trim());
        }
    }
    value
}

/// The person a mail header names: `Name <address>`, or an address
/// alone, with a name in parentheses after it left out.
fn person(value: &str) -> Person {
    people(value).into_iter().next().unwrap_or_else(|| Person {
        name: String::new(),
        address: value
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_string(),
    })
}

/// Whether `name` is a package name as Policy 5.6.1 has it.
fn is_package_name(name: &str) -> bool {
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    name.starts_with(plain) && name.chars().all(|c| plain(c) || "+-.".contains(c))
}

/// Text from a bug, which anyone can write, safe to print: color codes
/// (a title pasted from a build log has them) and characters that would
/// drive the terminal or reorder the line are left out.
pub(crate) fn printable(text: &str) -> String {
    let reorders = |c: char| matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    crate::plan::without_ansi(text)
        .chars()
        .filter(|c| !c.is_control() && !reorders(*c))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_is_one_query_read_per_bug() {
        assert_eq!(
            status_argv(&[1, 2]),
            [
                "bts",
                "status",
                "1",
                "2",
                "fields:bug_num,severity,date,tags,originator,done,mergedwith,source,subject,affects"
            ]
        );
        // As devscripts 2.26.15 prints it.
        let out = "bug_num\t1145454\nseverity\tserious\ndate\t1787653024\n\
                   tags\tforky patch sid ftbfs\noriginator\tA Reporter <reporter@example.org>\n\n\
                   bug_num\t1118477\nseverity\timportant\ndate\t1760997782\ntags\t\n\
                   originator\tx@example.org\n\nbug_num\t3\nseverity\t\ndate\t1\n";
        let bugs = parse_status(out);
        assert_eq!(bugs.len(), 2, "{bugs:?}");
        assert_eq!(bugs[0].number, 1145454);
        assert_eq!(bugs[0].reported, 1787653024);
        assert_eq!(bugs[0].tags, ["forky", "patch", "sid", "ftbfs"]);
        assert_eq!(bugs[0].submitter.name, "A Reporter");
        assert!(bugs[0].is_release_critical());
        assert!(!bugs[1].is_release_critical());
        assert!(bugs[1].tags.is_empty());
        assert_eq!(bugs[1].submitter.address, "x@example.org");
        assert!(parse_status("").is_empty());
    }

    #[test]
    fn logs_are_fetched_together_and_read_apart() {
        assert_eq!(
            logs_argv(&[7])[5..],
            [
                "\\n-- end of bug log, curl exit %{exitcode}\\n",
                "https://bugs.debian.org/cgi-bin/bugreport.cgi?mbox=yes;bug=7"
            ]
        );
        // The shapes in libtool's #1118477, with made-up people: a
        // record of the tracker's own, the archive's mail, and a folded
        // header. Prose starting with "From " is no new message.
        let out = "\
From reporter@example.org Mon Oct 20 22:00:09 2025
Date: Tue, 21 Oct 2025 00:00:05 +0200
From: A Reporter <reporter@example.org>

From here on it fails.
From: Quoted <quoted@example.org>

From unknown Thu Dec 24 14:08:51 2026
From: Debbugs Internal Request <owner@bugs.debian.org>

x
From envelope@ftp-master.debian.org Tue Oct 21 12:49:26 2025
From: Debian FTP Masters <ftpmaster@ftp-master.debian.org>

x
From bounce@example.org Tue Sep  1 09:12:19 2026
from: \"A Maintainer\"
 <maintainer@example.org>
To: x@example.org

x

-- end of bug log, curl exit 0

-- end of bug log, curl exit 22
From x@example.org Tue Sep  1 09:12:19 2026
From: X <x@example.org>

Cut sh
-- end of bug log, curl exit 28
";
        let logs = parse_logs(out, &[7, 8, 9]);
        assert_eq!(logs.keys().collect::<Vec<_>>(), [&7]);
        let messages = &logs[&7];
        assert_eq!(messages.len(), 3, "{messages:?}");
        assert_eq!((messages[0].bug, messages[0].report), (7, true));
        assert_eq!(messages[0].received, 1760997609);
        assert_eq!(messages[1].from.name, "Debian FTP Masters");
        assert!(!messages[1].report);
        assert_eq!(messages[2].from.name, "A Maintainer");
        assert_eq!(messages[2].from.address, "maintainer@example.org");
        assert!(parse_logs("", &[7]).is_empty());
        // A mail with such a line in it makes one too many.
        assert!(parse_logs(out, &[7, 8]).is_empty());
    }

    #[test]
    fn subjects_and_attachments_are_read_per_message() {
        // The shape of an NMU's mail from Evolution, and of a name that
        // needs encoding; a folded subject, and a part with no name.
        let log = "\
From a@example.org Fri Nov 13 22:06:39 2026
Subject: libdeflate: diff for NMU
 version 1.25-1.1
From: A <a@example.org>
Content-Type: multipart/mixed; boundary=\"x\"

--x
Content-Type: text/plain

See Content-Disposition: attachment; filename=\"prose.diff\"
--x
Content-Disposition: attachment; filename=\"libdeflate_1.25-1.1.debdiff\"
Content-Type: text/x-patch; name=\"other\"

--x
content-disposition: attachment;
 filename*=UTF-8''a_1.0%2Bds-1.1.diff

--x
Content-Disposition: inline

From b@example.org Fri Nov 13 22:07:39 2026
From: B <b@example.org>

x
";
        let messages = parse_log(1, &log.lines().collect::<Vec<_>>());
        assert_eq!(messages.len(), 2);
        assert_eq!(
            messages[0].subject,
            "libdeflate: diff for NMU version 1.25-1.1"
        );
        assert_eq!(
            messages[0].attachments,
            ["libdeflate_1.25-1.1.debdiff", "a_1.0+ds-1.1.diff"]
        );
        assert_eq!(messages[1].subject, "");
        assert!(messages[1].attachments.is_empty());
    }

    #[test]
    fn a_merged_bugs_messages_count_for_the_bug() {
        let status = "bug_num\t1\nseverity\tserious\ndate\t1\ndone\t\nmergedwith\t2 3\n\n\
                      bug_num\t2\nseverity\tserious\ndate\t1\ndone\tX <x@y>\nmergedwith\t\n";
        let mut bugs = parse_status(status);
        assert_eq!((bugs[0].done, bugs[1].done), (false, true));
        let numbers = logs_needed(&bugs);
        assert_eq!(numbers, [1, 2, 3]);
        let log = |day: u32, name: &str, exit: u32| {
            format!(
                "From r@y Sun Nov  1 09:12:19 2026\nFrom: R <r@y>\n\nx\n\
                 From x@y Tue Dec  {day} 09:12:19 2026\nFrom: {name} <{name}@y>\n\nx\n\n\
                 {LOG_END}{exit}\n"
            )
        };
        let day = |d| {
            if d == 1 {
                log(1, "a", 0)
            } else {
                log(8, "b", 0)
            }
        };
        add_logs(&mut bugs, &numbers, &[day(8), day(1), day(1)].concat());
        let names = |bug: &Bug| -> Vec<String> {
            let messages = bug.messages.iter().flatten();
            messages.map(|m| m.from.name.clone()).collect()
        };
        assert_eq!(names(&bugs[0]), ["R", "R", "R", "a", "a", "b"]);
        // Its own report is no reply, but those of the merged bugs are.
        let replies: Vec<&Message> = bugs[0].replies().unwrap().collect();
        assert_eq!(replies.len(), 5);
        assert_eq!((replies[0].bug, replies[0].report), (2, true));
        assert_eq!(names(&bugs[1]), ["R", "a"]);
        // One of them not read: the bug's log isn't known in full.
        let cut = [day(8), day(1), log(1, "c", 28)].concat();
        add_logs(&mut bugs, &numbers, &cut);
        assert_eq!(bugs[0].messages, None);
        assert!(bugs[0].replies().is_none());
        assert_eq!(names(&bugs[1]), ["R", "a"]);
        add_logs(&mut bugs, &numbers, "");
        assert_eq!(bugs[1].messages, None);
    }

    #[test]
    fn encoded_names_are_decoded() {
        for (encoded, name) in [
            ("=?UTF-8?Q?Jos=C3=A9_X?=", "José X"),
            ("=?utf-8?b?Sm9zw6kgWA==?=", "José X"),
            ("=?iso-8859-1?q?Jos=E9?= X", "José X"),
            ("=?UTF-8?Q?Jos=C3=A9?= =?UTF-8?Q?_X?=", "José X"),
            ("Plain  Name", "Plain Name"),
            // Not decodable: kept as it is.
            ("=?koi8-r?Q?x?=", "=?koi8-r?Q?x?="),
            ("=?UTF-8?Q?=C3?=", "=?UTF-8?Q?=C3?="),
            ("=?UTF-8?Q?=C?=", "=?UTF-8?Q?=C?="),
            ("=?UTF-8?B?*?=", "=?UTF-8?B?*?="),
            ("=?UTF-8?X?x?=", "=?UTF-8?X?x?="),
        ] {
            assert_eq!(decode_words(encoded), name, "{encoded}");
        }
        let log = "From r@y Sun Nov  1 09:12:19 2026\n\nx\n\
                   From x@y Tue Dec  1 09:12:19 2026\nFrom: =?UTF-8?Q?Jos=C3=A9_X?= <x@y>\n";
        let lines: Vec<&str> = log.lines().collect();
        assert_eq!(parse_log(1, &lines)[0].from.name, "José X");
        assert!(!parse_log(1, &lines)[0].report);
    }

    #[test]
    fn a_name_cannot_drive_the_terminal() {
        let name = decode_words("=?UTF-8?B?G1sySxtbMUFzcG9vZg==?=");
        assert!(name.contains('\u{1b}'));
        let spoof = |name: &str, address: &str| Person {
            name: name.to_string(),
            address: address.to_string(),
        };
        assert_eq!(spoof(&name, "x@y").to_string(), "spoof");
        assert_eq!(spoof("", "x\u{1b}c\n@y").to_string(), "xc@y");
        assert_eq!(spoof("a\u{202e}b", "x@y").to_string(), "ab");
    }

    #[test]
    fn people_are_matched_by_address_or_name() {
        let listed = people("A Maintainer <am@debian.example>,\n B <b@x>");
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[1].name, "B");
        // As libtool's maintainer wrote to #1118477: another address.
        assert!(listed[0].is(&person("A Maintainer <a.maintainer@example.org>")));
        assert!(listed[0].is(&person("AM@debian.example")));
        assert!(!listed[1].is(&person("c@x")));
        // Neither has a name: that makes them no match.
        assert!(!person("a@x").is(&person("c@x")));
        assert_eq!(listed[1].to_string(), "B");
        assert_eq!(person("=?UTF-8?B?VG9t?= <t@x>").to_string(), "t@x");
        assert_eq!(person("t@x (Tom)").to_string(), "t@x");
    }

    #[test]
    fn a_bug_names_its_sources_and_what_it_affects() {
        let status = "bug_num\t1\nseverity\tserious\ndate\t1\nsubject\ta: b\tc\n\
                      source\topenqa, openqa-server,-x,A b;c\naffects\tsrc:a,src:b\n";
        let bug = parse_status(status).remove(0);
        assert_eq!(bug.title, "a: b\tc");
        assert_eq!(bug.sources, ["openqa", "openqa-server"]);
        assert_eq!(bug.affects, 2);
    }
}
