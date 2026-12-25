// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Look up what is needed to judge whether a bug suits a non-maintainer
//! upload: its log, the delay the Developer's Reference recommends, and
//! the state of its source package. Every query is read-only.

use std::collections::BTreeSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::archiveorig::{ArchiveSource, curl_argv, dsc_binaries, dsc_url};
use crate::bts::{Bug, Message, Person, printable};
use crate::cite::{Citation, DEVREF_NMU};
use crate::lookup::{self, Lookup};
use crate::nmu::{self, Nmu, ago};
use crate::ui::Ui;

/// A bug, and what there is to judge it by.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Details {
    pub number: u32,
    pub url: String,
    pub title: String,
    pub severity: String,
    pub tags: Vec<String>,
    pub done: bool,
    /// How many other packages the bug is marked as affecting.
    pub affects: usize,
    /// How many messages answer the report, and how many of them the
    /// package's maintainers wrote; `None` when its log or who they are
    /// could not be read.
    pub replies: Option<usize>,
    pub maintainer_replies: Option<usize>,
    /// Its age and last reply, in words.
    pub activity: String,
    /// The maintainers' last reply, in words.
    pub last_maintainer_reply: Option<String>,
    /// `None` for a closed bug, and when the maintainers of one of its
    /// packages are not known.
    pub delay: Option<RecommendedDelay>,
    /// What the list says about its package.
    #[serde(skip)]
    pub listed: Option<String>,
    /// Whether the person running this maintains every package it is
    /// filed against, so that a fix is no NMU.
    pub yours: bool,
    /// The source packages it is filed against.
    pub packages: Vec<Package>,
}

/// The delay the Developer's Reference recommends for an NMU fixing
/// only this bug.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RecommendedDelay {
    pub days: u8,
    pub reason: String,
    /// The section it comes from.
    pub source: Citation,
}

/// A source package's state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Package {
    pub source: String,
    pub maintainers: Vec<String>,
    pub testing: Option<String>,
    pub unstable: Option<String>,
    pub experimental: Option<String>,
    pub repository: Option<Repository>,
    /// An upstream release newer than unstable's.
    pub newer_upstream: Option<String>,
    /// When it leaves testing, and over which bug, in UDD's words.
    pub removal: Option<String>,
    /// How many source packages build-depend on it.
    pub build_dependents: Option<usize>,
    /// How many binary packages of other sources depend on it.
    pub dependents: Option<usize>,
    /// What could not be looked up, so that its absence above says
    /// nothing.
    pub unknown: Vec<&'static str>,
}

/// The packaging repository, as Debian's vcswatch last saw it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Repository {
    pub url: String,
    pub branch: Option<String>,
    /// How it compares with the archive, in words.
    pub state: String,
    /// Whether it has changes the archive doesn't.
    pub ahead: bool,
    pub merge_requests: u32,
    /// The state of its last CI pipeline.
    pub ci: Option<String>,
    /// The day vcswatch looked.
    pub checked: Option<String>,
}

impl Details {
    /// Fill in the day its package leaves testing where the look-up
    /// failed. With several packages, the list doesn't say which.
    pub fn add_removal(&mut self, day: &str) {
        let [package] = &mut self.packages[..] else {
            return;
        };
        if package.removal.is_none() {
            package.removal = Some(format!("on {day}"));
            package.unknown.retain(|what| *what != REMOVAL);
        }
    }
}

/// Look up `numbers`, in their order. A bug the tracker doesn't report
/// is named in a warning; none at all is an error.
pub fn look_up(ui: &Ui, numbers: &[u32]) -> Result<Vec<Details>, Box<dyn std::error::Error>> {
    let here = Path::new(".");
    if !ui.dry_run {
        sandogasa_cli::require_tools(&[("bts", "devscripts", None)])?;
    }
    ui.step("Read the bugs and their logs");
    lookup::status_line(ui, "Reading the bugs and their logs ...");
    let bugs = lookup::bugs(ui, here, numbers).unwrap_or_default();
    let sources: Vec<String> = match ui.dry_run {
        true => vec!["<source>".to_string()],
        false => {
            let named: BTreeSet<&String> = bugs.iter().flat_map(|b| &b.sources).collect();
            named.into_iter().cloned().collect()
        }
    };
    let looked_up = packages(ui, here, &sources);
    if ui.dry_run {
        return Ok(Vec::new());
    }
    let you = crate::control::maintainer_from_env()
        .and_then(|m| crate::bts::people(&m).into_iter().next());
    let now = chrono::Utc::now().timestamp();
    let mut found = Vec::new();
    for number in numbers {
        match bugs.iter().find(|b| b.number == *number) {
            Some(bug) => found.push(details(bug, &looked_up, you.as_ref(), now)),
            None => eprintln!("warning: the bug tracker did not report #{number}"),
        }
    }
    match found.is_empty() {
        true => Err("none of the bugs could be looked up".into()),
        false => Ok(found),
    }
}

/// Print the bugs' details, and where the rules for an NMU are.
pub fn render(bugs: &[Details]) -> String {
    let bugs: Vec<String> = bugs.iter().map(render_bug).collect();
    format!("{}\n{}", bugs.join("\n"), reference())
}

/// The line that says where to read when an NMU is right.
pub fn reference() -> String {
    format!("Before an NMU, read {}.\n", nmu::reference())
}

/// Print one bug's details.
pub fn render_bug(bug: &Details) -> String {
    let mut out = String::new();
    let mut line = |indent: usize, text: String| {
        out.push_str(&format!("{:indent$}{text}\n", ""));
    };
    line(0, format!("#{} {}", bug.number, bug.title));
    line(4, bug.url.clone());
    line(4, bug.activity.clone());
    if let Some(listed) = &bug.listed {
        line(4, listed.clone());
    }
    if let Some(replies) = bug.replies {
        let from = match (replies, bug.maintainer_replies) {
            (0, _) | (_, None) => String::new(),
            (_, Some(n)) => format!(", {n} from the maintainers"),
        };
        let last = bug.last_maintainer_reply.as_ref();
        let last = last.map_or_else(String::new, |l| format!(" (last {l})"));
        line(
            4,
            format!("{}{from}{last}", count(replies, "reply", "replies")),
        );
    }
    if !bug.tags.is_empty() {
        line(4, format!("tags: {}", bug.tags.join(" ")));
    }
    if bug.affects > 0 {
        let others = count(bug.affects, "other package", "other packages");
        line(4, format!("marked as affecting {others}"));
    }
    if bug.done {
        line(4, "closed already".to_string());
    }
    if bug.yours {
        line(
            4,
            "you maintain this package, so a fix is no NMU".to_string(),
        );
    } else if let Some(delay) = &bug.delay {
        let days = count(delay.days.into(), "day", "days");
        line(
            4,
            format!("recommended NMU delay: {days}, for {}", delay.reason),
        );
        line(8, fix_in_progress(bug));
    } else if !bug.done {
        line(
            4,
            "recommended NMU delay: not known without the maintainers".to_string(),
        );
    }
    for package in &bug.packages {
        line(4, format!("source package {}:", package.source));
        for text in package_lines(package) {
            line(8, text);
        }
    }
    out
}

/// What to look at before relying on the recommended delay, which only
/// goes by the bug's log.
fn fix_in_progress(bug: &Details) -> String {
    let mut signs = Vec::new();
    for package in &bug.packages {
        let source = &package.source;
        if package.experimental.is_some() {
            signs.push(format!("{source} in experimental"));
        }
        if let Some(repository) = &package.repository {
            if repository.merge_requests > 0 {
                signs.push(format!("{source}'s open merge requests"));
            }
            if repository.ahead {
                signs.push(format!("changes in {source}'s repository"));
            }
        }
    }
    match signs.is_empty() {
        true => "check the log and the repository for a fix in progress first".to_string(),
        false => format!("check for a fix in progress first: {}", signs.join(", ")),
    }
}

/// What is known of a source package, a line each.
fn package_lines(package: &Package) -> Vec<String> {
    let mut lines = Vec::new();
    if !package.maintainers.is_empty() {
        lines.push(format!("maintainers: {}", package.maintainers.join(", ")));
    }
    let versions: Vec<String> = [
        ("testing", &package.testing),
        ("unstable", &package.unstable),
        ("experimental", &package.experimental),
    ]
    .iter()
    .filter_map(|(suite, version)| Some(format!("{} in {suite}", version.as_ref()?)))
    .collect();
    if !versions.is_empty() {
        lines.push(format!("versions: {}", versions.join(", ")));
    }
    if let Some(repository) = &package.repository {
        let branch = repository.branch.as_ref();
        let branch = branch.map_or_else(String::new, |b| format!(" ({b})"));
        lines.push(format!("repository: {}{branch}", repository.url));
        let mut state = vec![repository.state.clone()];
        if repository.merge_requests > 0 {
            let n = repository.merge_requests as usize;
            state.push(count(n, "open merge request", "open merge requests"));
        }
        if let Some(ci) = &repository.ci {
            state.push(format!("CI: {ci}"));
        }
        if let Some(day) = &repository.checked {
            state.push(format!("checked {day}"));
        }
        lines.push(format!("    {}", state.join("; ")));
    }
    if let Some(version) = &package.newer_upstream {
        lines.push(format!("newer upstream release: {version}"));
    }
    if let Some(removal) = &package.removal {
        lines.push(format!("leaves testing {removal}"));
    }
    let mut dependents = Vec::new();
    if let Some(n) = package.build_dependents {
        let sources = count(n, "source package", "source packages");
        dependents.push(format!("{sources} to build"));
    }
    if let Some(n) = package.dependents {
        let binaries = count(n, "binary package", "binary packages");
        dependents.push(format!("{binaries} to run"));
    }
    if !dependents.is_empty() {
        lines.push(format!("needed by {}", dependents.join(", ")));
    }
    if !package.unknown.is_empty() {
        lines.push(format!("not known: {}", package.unknown.join(", ")));
    }
    lines
}

/// Look up the source packages, in two rounds of queries: the `.dsc`,
/// which names the maintainers, is found through the version.
fn packages(ui: &Ui, cwd: &Path, sources: &[String]) -> Vec<LookedUp> {
    if sources.is_empty() {
        return Vec::new();
    }
    ui.step("Look up the source packages");
    lookup::status_line(ui, "Looking up their source packages ...");
    let mut lookups = vec![
        Lookup {
            what: "the versions in the archive".into(),
            seconds: 30,
            argv: rmadison_argv(sources),
            partial: false,
        },
        Lookup {
            what: "newer upstream releases and removals from testing".into(),
            seconds: 30,
            argv: curl_argv(&dashboard_url(sources)),
            partial: false,
        },
    ];
    lookups.extend(sources.iter().flat_map(|s| package_lookups(s)));
    let answers = lookup::all(ui, cwd, &lookups);
    let (shared, each) = answers.split_at(2);
    let mut found: Vec<LookedUp> = sources
        .iter()
        .zip(each.chunks(3))
        .map(|(source, own)| looked_up(source, shared, own))
        .collect();

    ui.step("Read who maintains them");
    // One with no version in the archive has no .dsc to read.
    let wanted: Vec<Lookup> = found
        .iter()
        .filter_map(|p| {
            let url = match (&p.archive, ui.dry_run) {
                (Some(archive), _) => dsc_url(archive, &p.package.source),
                (None, true) => "<URL of the source package's .dsc>".to_string(),
                (None, false) => return None,
            };
            Some(Lookup {
                what: format!("who maintains {}", p.package.source),
                seconds: 30,
                argv: curl_argv(&url),
                partial: false,
            })
        })
        .collect();
    let mut dscs = lookup::all(ui, cwd, &wanted).into_iter();
    for package in &mut found {
        let dsc = package.archive.as_ref().and_then(|_| dscs.next().flatten());
        add_dsc(package, dsc.as_deref());
    }
    found
}

/// The planned removal, as [`Package::unknown`] names it.
const REMOVAL: &str = "removal from testing";

/// A source package as looked up so far.
#[derive(Debug, Clone, Default)]
struct LookedUp {
    package: Package,
    /// Its source package in unstable, or else in testing.
    archive: Option<ArchiveSource>,
    /// The binary packages that depend on it, its own included.
    dependents: Option<BTreeSet<String>>,
    /// Its maintainers and uploaders; empty when not known.
    maintainers: Vec<Person>,
}

/// `rmadison ... <sources>` — their versions in the suites an NMU goes
/// through, and in experimental, where a fix may be already.
fn rmadison_argv(sources: &[String]) -> Vec<String> {
    let suites = "testing,unstable,experimental";
    ["rmadison", "-u", "debian", "-a", "source", "-s", suites]
        .into_iter()
        .map(String::from)
        .chain(sources.iter().cloned())
        .collect()
}

/// UDD's maintainer dashboard for the sources: what there is to do about
/// each, newer upstream releases and removals from testing included.
fn dashboard_url(sources: &[String]) -> String {
    let names: Vec<String> = sources.iter().map(|s| in_url(s)).collect();
    format!(
        "https://udd.debian.org/dmd/?format=json&packages={}",
        names.join("+")
    )
}

/// The queries about one source package in Debian, whatever the host: its packaging repository, and
/// what needs it to build and to run.
fn package_lookups(source: &str) -> [Lookup; 3] {
    let reverse = |what: &str, options: &[&str]| Lookup {
        what: format!("what needs {source} to {what}"),
        seconds: 30,
        argv: std::iter::once(&"reverse-depends")
            .chain(options)
            .map(|a| a.to_string())
            .chain([format!("src:{source}")])
            .collect(),
        partial: false,
    };
    let mut vcswatch = curl_argv(&format!(
        "https://qa.debian.org/cgi-bin/vcswatch?json=1&package={}",
        in_url(source)
    ));
    // A package it doesn't have is a 404 with a page, not a failure, so
    // the status is read from a last line.
    vcswatch.splice(1..2, ["-sS", "-w", "\\n%{http_code}"].map(String::from));
    [
        Lookup {
            what: format!("the packaging repository of {source}"),
            seconds: 30,
            argv: vcswatch,
            partial: false,
        },
        reverse("build", &["-r", "sid", "-b"]),
        reverse("run", &["-r", "sid", "-R", "-l"]),
    ]
}

/// A source package from the answers to the `shared` queries and its
/// `own` ([`package_lookups`]).
fn looked_up(source: &str, shared: &[Option<String>], own: &[Option<String>]) -> LookedUp {
    let mut found = LookedUp {
        package: Package {
            source: source.to_string(),
            ..Default::default()
        },
        ..Default::default()
    };
    let package = &mut found.package;
    match &shared[0] {
        Some(madison) => {
            let version = |suite| archive_source(madison, source, suite);
            let (testing, unstable) = (version("testing"), version("unstable"));
            package.testing = testing.as_ref().map(|a| a.version.clone());
            package.unstable = unstable.as_ref().map(|a| a.version.clone());
            package.experimental = version("experimental").map(|a| a.version);
            found.archive = unstable.or(testing);
        }
        None => package.unknown.push("versions"),
    }
    let dashboard = shared[1].as_ref();
    match dashboard.and_then(|d| serde_json::from_str::<Vec<Todo>>(d).ok()) {
        Some(todos) => {
            let todo = |kind: &str| {
                let of_kind = |t: &&Todo| t.source == source && t.kind == kind;
                todos.iter().find(of_kind).map(|t| printable(&t.details))
            };
            // `1.11.0 (currently in unstable: 1.9.0-2.1)`. It can lag behind
            // the archive, so it only counts for the version there now.
            if let Some(newer) = todo("new upstream") {
                let current = package.unstable.as_ref();
                match current.is_some_and(|v| newer.ends_with(&format!(": {v})"))) {
                    true => {
                        let version = newer.split_whitespace().next();
                        package.newer_upstream = version.map(String::from);
                    }
                    false => package.unknown.push("newer upstream release"),
                }
            }
            package.removal = todo("testing auto-removal");
        }
        None => {
            let missing = ["newer upstream release", REMOVAL];
            package.unknown.extend(missing);
        }
    }
    // Its record and the HTTP status; it has no record of some packages.
    let (record, status) = own[0]
        .as_ref()
        .and_then(|answer| answer.rsplit_once('\n'))
        .unwrap_or_default();
    if status == "200" {
        package.repository = repository(record, package.unstable.as_deref());
    }
    if package.repository.is_none() && status != "404" {
        package.unknown.push("repository");
    }
    package.build_dependents = own[1].as_ref().map(|out| builders(out).len());
    found.dependents = own[2].as_ref().map(|out| names(out));
    if own[1].is_none() {
        package.unknown.push("what needs it to build");
    }
    found
}

/// The newest version of `source` in a suite, from [`rmadison_argv`]'s
/// output (`name | version | suite[/area] | source`, oldest first).
fn archive_source(madison: &str, source: &str, suite: &str) -> Option<ArchiveSource> {
    madison.lines().rev().find_map(|line| {
        let fields: Vec<&str> = line.split('|').map(str::trim).collect();
        let [name, version, place, _] = fields[..] else {
            return None;
        };
        let (place, area) = place.split_once('/').unwrap_or((place, "main"));
        (name == source && place == suite).then(|| ArchiveSource {
            version: version.to_string(),
            component: area.to_string(),
        })
    })
}

/// An entry of UDD's maintainer dashboard.
#[derive(Debug, Deserialize)]
struct Todo {
    #[serde(rename = ":type")]
    kind: String,
    #[serde(rename = ":source")]
    source: String,
    #[serde(rename = ":details", default)]
    details: String,
}

/// A package's record in vcswatch.
#[derive(Debug, Deserialize)]
struct Watched {
    url: String,
    status: String,
    branch: Option<String>,
    /// How many commits the branch has since the last version's.
    commits: Option<u32>,
    changelog_version: Option<String>,
    changelog_distribution: Option<String>,
    package_version: Option<String>,
    merge_requests: Option<u32>,
    ci_status: Option<String>,
    error: Option<String>,
    /// `2026-12-22 11:45:01+00`.
    last_scan: Option<String>,
}

/// The packaging repository in vcswatch's record; `None` when it can't be
/// read. vcswatch compares it with the archive's newest
/// version, which can be experimental's, so one that matches `unstable`
/// is said to.
fn repository(answer: &str, unstable: Option<&str>) -> Option<Repository> {
    let watched: Watched = serde_json::from_str(answer).ok()?;
    let ours = watched.changelog_version.unwrap_or_default();
    let archive = watched.package_version.unwrap_or_default();
    let commits = watched.commits.unwrap_or_default() as usize;
    let commits = count(commits, "commit", "commits");
    let unreleased = watched.changelog_distribution.as_deref() == Some("UNRELEASED");
    let released = if unreleased { ", not released yet" } else { "" };
    let ahead = match watched.status.as_str() {
        "COMMITS" | "UNREL" | "NEW" => true,
        // Behind experimental, say, but with changes for unstable.
        "OLD" => unreleased,
        _ => false,
    };
    // The states vcswatch sets, from its source.
    let state = match watched.status.as_str() {
        "OK" => format!("matches the archive's {archive}"),
        "COMMITS" => format!("{commits} since the archive's {archive}"),
        // The archive's own version, with its entry reopened.
        "UNREL" => format!("{commits} since the archive's {archive}, not released yet"),
        "NEW" => {
            format!("has {ours}{released}, newer than the archive's {archive}")
        }
        "OLD" if !unreleased && unstable == Some(ours.as_str()) => {
            format!("matches unstable's {ours}")
        }
        "OLD" => format!("has {ours}{released}, behind the archive's {archive}"),
        "ERROR" => {
            let error = watched.error.unwrap_or_default();
            let first = error.lines().next().unwrap_or_default();
            format!("could not be read: {first}")
        }
        other => format!("state {other}"),
    };
    let given = |v: Option<String>| v.filter(|v| !v.is_empty()).map(|v| printable(&v));
    // As in Vcs-Git, which can name the branch after the URL.
    let url = watched.url.split_whitespace().next().unwrap_or_default();
    Some(Repository {
        url: printable(url),
        branch: given(watched.branch),
        state: printable(&state),
        ahead,
        merge_requests: watched.merge_requests.unwrap_or_default(),
        ci: given(watched.ci_status),
        checked: given(watched.last_scan)
            .and_then(|t| t.split_whitespace().next().map(String::from)),
    })
}

/// Add what the source package's `.dsc` says: who maintains it, and
/// which binary packages are its own, which don't count as dependents.
fn add_dsc(found: &mut LookedUp, dsc: Option<&str>) {
    // A signed one has the signature's header before the fields.
    let fields = dsc.map(|d| match d.starts_with("-----BEGIN PGP") {
        true => d.split_once("\n\n").map_or("", |(_, fields)| fields),
        false => d,
    });
    found.maintainers = fields.map(nmu::maintainers).unwrap_or_default();
    if found.maintainers.is_empty() {
        found.package.unknown.push("maintainers");
    }
    found.package.maintainers = found.maintainers.iter().map(Person::to_string).collect();
    let own: BTreeSet<String> = fields
        .map(dsc_binaries)
        .unwrap_or_default()
        .into_iter()
        .collect();
    match &found.dependents {
        // Without its own packages, the count would be too high.
        Some(dependents) if !own.is_empty() => {
            found.package.dependents = Some(dependents.difference(&own).count());
        }
        _ => found.package.unknown.push("what needs it to run"),
    }
}

/// A bug with its packages, at `now` (seconds since the epoch), for
/// `you`, who would do the NMU.
fn details(bug: &Bug, packages: &[LookedUp], you: Option<&Person>, now: i64) -> Details {
    let packages: Vec<&LookedUp> = packages
        .iter()
        .filter(|p| bug.sources.contains(&p.package.source))
        .collect();
    let maintainers: Vec<Person> = packages
        .iter()
        .flat_map(|p| p.maintainers.clone())
        .collect();
    let maintains = |p: &Person| maintainers.iter().any(|m| m.is(p));
    // The entry of an NMU that fixes this bug alone.
    let nmu = Nmu {
        signer: you.cloned().unwrap_or_default(),
        signed: None,
        maintainers: maintainers.clone(),
        closes: vec![bug.number],
        problems: Vec::new(),
    };
    let suggestion = nmu::suggest_delay(&nmu, std::slice::from_ref(bug), now);
    let (activity, delay) = match suggestion {
        Some(s) => {
            let prefix = format!("#{}: ", bug.number);
            let evidence = s.evidence.first().cloned().unwrap_or_default();
            let activity = evidence.strip_prefix(&prefix).unwrap_or(&evidence);
            let delay = RecommendedDelay {
                days: s.days,
                reason: s.reason,
                source: DEVREF_NMU,
            };
            (activity.to_string(), Some(delay))
        }
        None => (bug.severity.clone(), None),
    };
    let replies = replies(bug);
    let by_maintainers: Option<Vec<&Message>> = replies
        .as_ref()
        .map(|r| r.iter().copied().filter(|m| maintains(&m.from)).collect());
    let last = by_maintainers.as_ref().and_then(|m| m.last());
    // Without them, a reply of theirs could pass for the reporter's.
    let known = !packages.is_empty() && packages.iter().all(|p| !p.maintainers.is_empty());
    Details {
        number: bug.number,
        url: format!("https://bugs.debian.org/{}", bug.number),
        title: printable(&bug.title),
        severity: bug.severity.clone(),
        tags: bug.tags.iter().map(|t| printable(t)).collect(),
        done: bug.done,
        affects: bug.affects,
        replies: replies.as_ref().map(Vec::len),
        maintainer_replies: by_maintainers.as_ref().filter(|_| known).map(Vec::len),
        activity,
        last_maintainer_reply: last
            .filter(|_| known)
            .map(|m| format!("{} from {}", ago(now - m.received), m.from)),
        // A closed bug has no fix to wait for.
        delay: delay.filter(|_| known && !bug.done),
        listed: None,
        yours: known
            && you.is_some_and(|you| {
                let lists_you = |p: &&LookedUp| p.maintainers.iter().any(|m| m.is(you));
                packages.iter().all(lists_you)
            }),
        packages: packages.iter().map(|p| p.package.clone()).collect(),
    }
}

/// The replies to a bug: not the reports of the bugs merged with it, and
/// a mail to several of them once.
fn replies(bug: &Bug) -> Option<Vec<&Message>> {
    let mut found: Vec<&Message> = Vec::new();
    for message in bug.replies()?.filter(|m| !m.report) {
        // The logs don't share an id, but their copies arrive together.
        let copy = |m: &&Message| {
            m.bug != message.bug
                && m.from == message.from
                && m.subject == message.subject
                && message.received - m.received < 60 * 60
        };
        if !found.iter().any(copy) {
            found.push(message);
        }
    }
    Some(found)
}

/// The source packages `reverse-depends -b` lists as build-depending on
/// a package. It lists those that use it only in their autopkgtests
/// too, under a heading of their own.
fn builders(out: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut heading = "";
    for line in out.lines() {
        match line.strip_prefix("* ") {
            Some(entry) if heading.starts_with("Reverse-Build-Depends") => {
                found.extend(entry.split_whitespace().next().map(String::from));
            }
            None if line.starts_with("Reverse-") => heading = line,
            _ => {}
        }
    }
    found
}

/// The names `reverse-depends -l` lists, one per line.
fn names(out: &str) -> BTreeSet<String> {
    let lines = out.lines().map(str::trim).filter(|l| !l.is_empty());
    lines.map(String::from).collect()
}

/// A package name in a URL's query, where `+` stands for a space.
fn in_url(name: &str) -> String {
    name.replace('+', "%2B")
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-24 12:00:00 UTC.
    const NOW: i64 = 1_798_113_600;
    const DAY: i64 = 86_400;

    const MADISON: &str = "\
hello | 1.0-1 | testing | source
hello | 1.0-2 | unstable | source
hello | 1.0-3 | unstable | source
hello | 1:2.0-1 | experimental | source
extra | 1.0-1 | unstable/contrib | source
";

    /// As UDD's dashboard returned on 2026-12-24, renamed.
    const DASHBOARD: &str = r##"[
{":type": "RC bug", ":source": "hello", ":link": "x", ":details": "#1: x", ":reason": null},
{":type": "new upstream", ":source": "hello", ":link": null,
 ":details": "1.11.0 (currently in unstable: 1.0-3)"},
{":type": "new upstream", ":source": "extra", ":details": "1.0 (currently in unstable: 0.9-1)"},
{":type": "testing auto-removal", ":source": "hello", ":details": "on 2027-01-30 (bug: #1)"}
]"##;

    fn watched(status: &str, ours: &str) -> String {
        let suite = if status == "OLD" {
            "unstable"
        } else {
            "UNRELEASED"
        };
        format!(
            r#"{{"url": "https://salsa.debian.org/x/hello.git -b debian/latest", "status": "{status}",
"branch": "debian/latest", "commits": 4, "changelog_distribution": "{suite}", "changelog_version": "{ours}",
"package_version": "1:2.0-1", "merge_requests": 1, "ci_status": "failed",
"error": "fatal: gone\nmore", "last_scan": "2026-12-22 11:45:01+00", "vcslog": null}}
200"#
        )
    }

    const BUILDERS: &str = "\
Reverse-Build-Depends
=====================
* a                             (for libhello-dev)
* b                             (for hello)

Reverse-Build-Depends-Arch
==========================
* b                             (for libhello-dev)

Reverse-Testsuite-Triggers
==========================
* only-tests                    (for hello)

Packages without architectures listed are reverse-dependencies in: a
";

    fn some(text: &str) -> Option<String> {
        Some(text.to_string())
    }

    const DSC: &str = "\
-----BEGIN PGP SIGNED MESSAGE-----
Hash: SHA512

Format: 3.0 (quilt)
Source: hello
Binary: hello, libhello1,
 libhello-dev
Maintainer: A Maintainer <am@example.org>
Uploaders: An Uploader <au@example.org>
";

    fn hello() -> LookedUp {
        let shared = [some(MADISON), some(DASHBOARD)];
        let own = [
            some(&watched("OLD", "1.0-3")),
            some(BUILDERS),
            some("libhello-dev\nc\n\nd\nc\n"),
        ];
        let mut found = looked_up("hello", &shared, &own);
        add_dsc(&mut found, Some(DSC));
        found
    }

    fn bug(replies: &[(i64, &str)]) -> Bug {
        let status = format!(
            "bug_num\t7\nseverity\tserious\ndate\t{}\ntags\tftbfs\n\
             originator\tR <r@example.org>\nsource\thello, extra\n\
             subject\thello: FTBFS\naffects\tsrc:a,src:b\n",
            NOW - 30 * DAY
        );
        let mut bug = crate::bts::parse_status(&status).remove(0);
        let message = |(days, from): &(i64, &str)| crate::bts::Message {
            bug: 7,
            report: false,
            received: NOW - days * DAY,
            from: crate::bts::people(from).remove(0),
            subject: String::new(),
            attachments: Vec::new(),
        };
        bug.messages = Some(replies.iter().map(message).collect());
        bug
    }

    #[test]
    fn a_package_is_put_together_from_the_answers() {
        let found = hello();
        let package = &found.package;
        assert_eq!(package.testing.as_deref(), Some("1.0-1"));
        assert_eq!(package.unstable.as_deref(), Some("1.0-3"), "the newest");
        assert_eq!(package.experimental.as_deref(), Some("1:2.0-1"));
        assert_eq!(package.newer_upstream.as_deref(), Some("1.11.0"));
        assert_eq!(package.removal.as_deref(), Some("on 2027-01-30 (bug: #1)"));
        assert_eq!(package.maintainers, ["A Maintainer", "An Uploader"]);
        assert_eq!(package.build_dependents, Some(2));
        assert_eq!(package.dependents, Some(2), "not its own libhello-dev");
        assert_eq!(package.unknown, Vec::<&str>::new());
    }

    #[test]
    fn a_release_newer_than_an_old_version_is_not_known_to_be_newer() {
        let shared = [some(MADISON), some(DASHBOARD)];
        let own = [some("<html>not found\n404"), some(""), some("")];
        let found = looked_up("extra", &shared, &own);
        assert_eq!(found.package.newer_upstream, None);
        // vcswatch doesn't have it, which is an answer.
        assert_eq!(found.package.repository, None);
        assert_eq!(found.package.unknown, ["newer upstream release"]);
        for failed in ["<html>busy\n503", "<html>\n200", ""] {
            let own = [some(failed), some(""), some("")];
            let found = looked_up("extra", &shared, &own);
            let unknown = found.package.unknown;
            assert!(unknown.contains(&"repository"), "{failed}: {unknown:?}");
        }
        let archive = found.archive.unwrap();
        assert_eq!(archive.component, "contrib");
    }

    #[test]
    fn a_failed_query_is_not_taken_for_an_answer() {
        let mut found = looked_up(
            "hello",
            &[None, some("<html>")],
            &[
                None,
                some("Reverse-Build-Depends\n* a  (for hello)\n"),
                None,
            ],
        );
        add_dsc(&mut found, None);
        assert_eq!(
            package_lines(&found.package),
            [
                "needed by 1 source package to build",
                "not known: versions, newer upstream release, removal from testing, \
                 repository, maintainers, what needs it to run"
            ]
        );
    }

    #[test]
    fn the_repository_is_compared_in_words() {
        let state = |status: &str, ours: &str| {
            let answer = watched(status, ours);
            let record = answer.strip_suffix("\n200").unwrap();
            let found = repository(record, Some("1.0-3")).unwrap();
            assert_eq!(found.url, "https://salsa.debian.org/x/hello.git");
            assert_eq!(found.checked.as_deref(), Some("2026-12-22"));
            found.state
        };
        assert_eq!(state("OK", "1:2.0-1"), "matches the archive's 1:2.0-1");
        assert_eq!(state("OLD", "1.0-3"), "matches unstable's 1.0-3");
        assert_eq!(
            state("OLD", "1.0-2"),
            "has 1.0-2, behind the archive's 1:2.0-1"
        );
        assert_eq!(
            state("COMMITS", "x"),
            "4 commits since the archive's 1:2.0-1"
        );
        assert_eq!(
            state("UNREL", "1:2.0-1"),
            "4 commits since the archive's 1:2.0-1, not released yet"
        );
        assert_eq!(
            state("NEW", "1:2.0-2"),
            "has 1:2.0-2, not released yet, newer than the archive's 1:2.0-1"
        );
        // A fix waiting for unstable, with a newer version in experimental.
        let waiting = watched("OLD", "1.0-4").replace("\"unstable\"", "\"UNRELEASED\"");
        let found = repository(waiting.strip_suffix("\n200").unwrap(), Some("1.0-3")).unwrap();
        assert!(found.ahead);
        assert_eq!(
            found.state,
            "has 1.0-4, not released yet, behind the archive's 1:2.0-1"
        );
        assert_eq!(state("ERROR", ""), "could not be read: fatal: gone");
        assert_eq!(state("TODO", ""), "state TODO");
    }

    #[test]
    fn a_bug_is_described_with_its_package() {
        let bug = bug(&[(20, "AM <am@example.org>"), (3, "Someone <s@example.org>")]);
        let text = render_bug(&details(&bug, &[hello()], None, NOW));
        assert_eq!(
            text,
            "\
#7 hello: FTBFS
    https://bugs.debian.org/7
    serious, reported 30 days ago, last reply 3 days ago from Someone
    2 replies, 1 from the maintainers (last 20 days ago from AM)
    tags: ftbfs
    marked as affecting 2 other packages
    recommended NMU delay: 2 days, for only release-critical bugs older than 7 days \
(Someone wrote to #7 3 days ago)
        check for a fix in progress first: hello in experimental, hello's open merge requests
    source package hello:
        maintainers: A Maintainer, An Uploader
        versions: 1.0-1 in testing, 1.0-3 in unstable, 1:2.0-1 in experimental
        repository: https://salsa.debian.org/x/hello.git (debian/latest)
            matches unstable's 1.0-3; 1 open merge request; CI: failed; checked 2026-12-22
        newer upstream release: 1.11.0
        leaves testing on 2027-01-30 (bug: #1)
        needed by 2 source packages to build, 2 binary packages to run
"
        );
    }

    #[test]
    fn a_closed_bug_or_one_of_yours_gets_no_delay() {
        let mut bug = bug(&[]);
        let you = &hello().maintainers[1];
        let yours = render(&[details(&bug, &[hello()], Some(you), NOW)]);
        assert!(yours.contains("so a fix is no NMU"), "{yours}");
        assert!(!yours.contains("recommended"), "{yours}");
        assert!(yours.contains("    0 replies\n"), "{yours}");
        bug.done = true;
        let closed = details(&bug, &[], None, NOW);
        assert_eq!(
            (closed.delay.is_none(), closed.maintainer_replies),
            (true, None)
        );
        assert!(render(&[closed]).contains("closed already"));
    }

    #[test]
    fn no_delay_is_recommended_without_knowing_the_maintainers() {
        // The dependents are known, but not which are its own.
        let mut unread = hello();
        unread.package.unknown.clear();
        unread.package.dependents = None;
        add_dsc(&mut unread, None);
        assert_eq!(unread.package.dependents, None);
        assert_eq!(
            unread.package.unknown,
            ["maintainers", "what needs it to run"]
        );
        let found = details(&bug(&[]), &[unread], None, NOW);
        assert_eq!((&found.delay, found.maintainer_replies), (&None, None));
        let text = render(&[found]);
        assert!(text.contains("not known without the maintainers"), "{text}");
    }

    #[test]
    fn merged_reports_and_copies_are_not_more_replies() {
        let mut bug = bug(&[
            (20, "Other <o@example.org>"),
            (5, "AM <am@example.org>"),
            (5, "AM <am@example.org>"),
            (4, "AM <am@example.org>"),
        ]);
        let messages = bug.messages.as_mut().unwrap();
        // Another bug's report, and a mail that went to both bugs.
        (messages[0].bug, messages[0].report) = (8, true);
        messages[2].bug = 8;
        let found = details(&bug, &[hello()], None, NOW);
        assert_eq!(
            (found.replies, found.maintainer_replies),
            (Some(2), Some(2))
        );
    }

    #[test]
    fn a_bug_of_two_packages_needs_both_known() {
        let bug = bug(&[(20, "AM <am@example.org>"), (3, "S <s@example.org>")]);
        let mut extra = hello();
        extra.package.source = "extra".into();
        extra.maintainers = crate::bts::people("Else <else@example.org>");
        // You maintain one, so a fix in the other is an NMU.
        let you = &hello().maintainers[0];
        let found = details(&bug, &[hello(), extra.clone()], Some(you), NOW);
        assert!(!found.yours && found.delay.is_some(), "{found:?}");
        assert!(found.last_maintainer_reply.is_some());
        extra.maintainers.clear();
        let found = details(&bug, &[hello(), extra], Some(you), NOW);
        assert_eq!((&found.last_maintainer_reply, &found.delay), (&None, &None));
        assert!(!found.yours);
    }

    #[test]
    fn a_fix_in_the_repository_is_pointed_out() {
        let mut package = hello();
        package.package.experimental = None;
        let mut bug = details(&bug(&[]), &[package], None, NOW);
        assert_eq!(bug.delay.as_ref().unwrap().days, 0);
        let repository = bug.packages[0].repository.as_mut().unwrap();
        (repository.ahead, repository.merge_requests) = (true, 0);
        assert_eq!(
            fix_in_progress(&bug),
            "check for a fix in progress first: changes in hello's repository"
        );
        bug.packages[0].repository = None;
        assert!(fix_in_progress(&bug).starts_with("check the log and the repository"));
    }

    #[test]
    fn the_list_fills_in_a_removal_that_was_not_looked_up() {
        let mut package = hello();
        package.package.removal = None;
        package.package.unknown = vec![REMOVAL];
        let mut bug = details(&bug(&[]), &[package], None, NOW);
        bug.add_removal("2027-01-30");
        let package = &bug.packages[0];
        assert_eq!(package.removal.as_deref(), Some("on 2027-01-30"));
        assert_eq!(package.unknown, Vec::<&str>::new());
        bug.packages.clear();
        bug.add_removal("2027-01-30");
    }

    #[test]
    fn a_plus_in_a_name_is_escaped_in_urls() {
        let url = dashboard_url(&["libsigc++-2.0".into(), "a".into()]);
        assert!(url.ends_with("&packages=libsigc%2B%2B-2.0+a"), "{url}");
        let [vcswatch, build, _] = package_lookups("g++");
        assert!(vcswatch.argv.last().unwrap().ends_with("package=g%2B%2B"));
        assert_eq!(
            build.argv,
            ["reverse-depends", "-r", "sid", "-b", "src:g++"]
        );
    }
}
