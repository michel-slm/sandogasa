// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Finding the source package a name or a file belongs to, release by
//! release: the same name is built from different source packages in
//! different releases (`zlib-devel` from `zlib` in CentOS Stream 9 and
//! from `zlib-ng` in 10), so the answer is one per release.

use std::fmt;

use sandogasa_fedrq::{Fedrq, merged_paths};

pub use sandogasa_fedrq::Provider;

/// Which of a release's repositories to ask.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repos {
    /// The release's own.
    Stock,
    /// EPEL's for the release.
    Epel,
}

/// What a release's repositories say about a name or a file's path:
/// the seam between this module's reading of the answer and `fedrq`,
/// which a test replaces.
pub trait Lookup: Send + Sync + fmt::Debug {
    /// The packages of `release` that answer to `what`: a source
    /// package of that name, and each binary package that is named so,
    /// provides it or ships it.
    fn providers(&self, release: &str, repos: Repos, what: &str) -> Result<Vec<Provider>, String>;
}

/// [`Lookup`] through `fedrq`, with a release named as its branch
/// (`c10s`, `f43`). The caller checks that `fedrq` is installed.
#[derive(Debug, Clone, Copy, Default)]
pub struct FedrqLookup;

impl Lookup for FedrqLookup {
    fn providers(&self, release: &str, repos: Repos, what: &str) -> Result<Vec<Provider>, String> {
        fedrq_for(release, repos)
            .providers(&operands(what))
            .map_err(|e| format!("could not look {what} up in {release}: {}", brief(&e)))
    }
}

/// What a release's packages make of a name or a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    /// It is a source package there.
    Source(String),
    /// It is no source package there, and these are the source packages
    /// of the binary packages named so, providing it or shipping it:
    /// one as a rule, several for a Provide packages share
    /// (`webserver`).
    BuiltFrom(Vec<String>),
    /// Nothing there answers to it.
    Nothing,
}

impl Found {
    /// The source packages it comes to: one for a source package, none
    /// for nothing.
    pub fn sources(&self) -> Vec<String> {
        match self {
            Found::Source(name) => vec![name.clone()],
            Found::BuiltFrom(sources) => sources.clone(),
            Found::Nothing => Vec::new(),
        }
    }
}

/// What several releases make of the same name or path, taken together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// No release has it.
    Nowhere,
    /// One source package, in each of `releases`: the ones that have
    /// it, in the order given.
    Same {
        source: String,
        releases: Vec<String>,
    },
    /// More than one answer: each release that has it, with its source
    /// packages. One release alone is here when it has several.
    Differ(Vec<(String, Vec<String>)>),
}

/// What `providers`, a release's answer for `what`, comes to. A source
/// package named `what` settles it: the name is tried as a source
/// package's before it is tried as anything else.
pub fn found(providers: &[Provider], what: &str) -> Found {
    if providers.iter().any(|p| p.is_source() && p.name == what) {
        return Found::Source(what.to_string());
    }
    let mut sources: Vec<String> = Vec::new();
    for source in providers
        .iter()
        .filter(|p| !p.is_source())
        .filter_map(|p| p.source.as_ref())
    {
        if !sources.contains(source) {
            sources.push(source.clone());
        }
    }
    match sources.is_empty() {
        true => Found::Nothing,
        false => Found::BuiltFrom(sources),
    }
}

/// What the releases' answers come to together.
pub fn verdict(per_release: &[(String, Found)]) -> Verdict {
    let have: Vec<(String, Vec<String>)> = per_release
        .iter()
        .map(|(release, found)| (release.clone(), found.sources()))
        .filter(|(_, sources)| !sources.is_empty())
        .collect();
    let Some((_, first)) = have.first() else {
        return Verdict::Nowhere;
    };
    match first.len() == 1 && have.iter().all(|(_, sources)| sources == first) {
        true => Verdict::Same {
            source: first[0].clone(),
            releases: have.into_iter().map(|(release, _)| release).collect(),
        },
        false => Verdict::Differ(have),
    }
}

/// Ask each of `releases` about `what`, at most `jobs` at a time, and
/// give the answers in the order of `releases`. A lookup starts a
/// process and may download a release's package lists, so they run
/// side by side.
pub fn across(
    lookup: &dyn Lookup,
    releases: &[String],
    repos: Repos,
    what: &str,
    jobs: usize,
) -> Vec<(String, Result<Vec<Provider>, String>)> {
    let mut answers = Vec::with_capacity(releases.len());
    for batch in releases.chunks(jobs.max(1)) {
        std::thread::scope(|scope| {
            let running: Vec<_> = batch
                .iter()
                .map(|release| scope.spawn(move || lookup.providers(release, repos, what)))
                .collect();
            for (release, handle) in batch.iter().zip(running) {
                let answer = handle
                    .join()
                    .unwrap_or_else(|_| Err(format!("the lookup of {what} in {release} panicked")));
                answers.push((release.clone(), answer));
            }
        });
    }
    answers
}

/// The query of `release` in `repos`.
fn fedrq_for(release: &str, repos: Repos) -> Fedrq {
    let fedrq = Fedrq::for_branch(release);
    match repos {
        Repos::Stock => fedrq,
        Repos::Epel => fedrq.with_repo(Some("@epel".to_string())),
    }
}

/// What to ask about for `what`: a name as it is, a path under every
/// directory the `/usr` merges may have put it in.
fn operands(what: &str) -> Vec<String> {
    match what.starts_with('/') {
        true => merged_paths(what),
        false => vec![what.to_string()],
    }
}

/// A `fedrq` failure in a line: the last thing it printed, which is
/// its error, after any warnings about the repositories it read.
fn brief(error: &sandogasa_fedrq::Error) -> String {
    match error {
        sandogasa_fedrq::Error::Exit { stderr, .. } => stderr
            .lines()
            .rev()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| error.to_string()),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    fn binary(name: &str, source: &str, release: &str, vendor: &str) -> Provider {
        Provider::new(name, "x86_64", Some(source), release, Some(vendor))
    }

    fn source(name: &str, release: &str) -> Provider {
        Provider::new(name, "src", None, release, Some("CentOS"))
    }

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_source_package_of_that_name_settles_it() {
        // c9s: `zlib` is a source package, and a binary one built from
        // it.
        let c9s = [
            source("zlib", "40.el9"),
            binary("zlib", "zlib", "40.el9", "CentOS"),
        ];
        assert_eq!(found(&c9s, "zlib"), Found::Source("zlib".to_string()));
        // A source package with no binary package of its name.
        let requests = [
            binary("python3-requests", "python-requests", "1.el10", "CentOS"),
            source("python-requests", "1.el10"),
        ];
        assert_eq!(
            found(&requests, "python-requests"),
            Found::Source("python-requests".to_string())
        );
    }

    #[test]
    fn a_name_that_is_no_source_package_comes_to_what_builds_it() {
        // c10s: nothing is called `zlib`, and `zlib-ng-compat` provides
        // it.
        let c10s = [
            binary("zlib-ng-compat", "zlib-ng", "3.el10", "CentOS"),
            Provider::new(
                "zlib-ng-compat",
                "i686",
                Some("zlib-ng"),
                "3.el10",
                Some("CentOS"),
            ),
        ];
        assert_eq!(
            found(&c10s, "zlib"),
            Found::BuiltFrom(strings(&["zlib-ng"]))
        );
        // A file's path is no package's name: a source package is not
        // looked for among its providers.
        let python = [binary("python3", "python3.12", "2.el10", "CentOS")];
        assert_eq!(
            found(&python, "/usr/bin/python3"),
            Found::BuiltFrom(strings(&["python3.12"]))
        );
        // A Provide two packages share.
        let webserver = [
            binary("httpd", "httpd", "1.el10", "CentOS"),
            binary("nginx", "nginx", "1.el10", "CentOS"),
        ];
        assert_eq!(
            found(&webserver, "webserver"),
            Found::BuiltFrom(strings(&["httpd", "nginx"]))
        );
    }

    #[test]
    fn nothing_answering_is_nothing() {
        assert_eq!(found(&[], "htop"), Found::Nothing);
        // A source package of another name is not an answer, and a
        // binary package that names no source cannot give one.
        let odd = [
            source("other", "1.el10"),
            Provider::new("htop", "x86_64", None, "1.el10", None),
        ];
        assert_eq!(found(&odd, "htop"), Found::Nothing);
        assert!(Found::Nothing.sources().is_empty());
    }

    #[test]
    fn releases_that_agree_are_one_answer() {
        let per_release = [
            ("c10s".to_string(), Found::Source("bash".to_string())),
            ("c9s".to_string(), Found::BuiltFrom(strings(&["bash"]))),
        ];
        assert_eq!(
            verdict(&per_release),
            Verdict::Same {
                source: "bash".to_string(),
                releases: strings(&["c10s", "c9s"]),
            }
        );
        // A release without it is left out, not a disagreement.
        let only_ten = [
            ("c10s".to_string(), Found::Source("zlib-ng".to_string())),
            ("c9s".to_string(), Found::Nothing),
        ];
        assert_eq!(
            verdict(&only_ten),
            Verdict::Same {
                source: "zlib-ng".to_string(),
                releases: strings(&["c10s"]),
            }
        );
    }

    #[test]
    fn releases_that_disagree_are_each_given() {
        let zlib_devel = [
            ("c10s".to_string(), Found::BuiltFrom(strings(&["zlib-ng"]))),
            ("c9s".to_string(), Found::BuiltFrom(strings(&["zlib"]))),
        ];
        assert_eq!(
            verdict(&zlib_devel),
            Verdict::Differ(vec![
                ("c10s".to_string(), strings(&["zlib-ng"])),
                ("c9s".to_string(), strings(&["zlib"])),
            ])
        );
        // One release with two answers is not one answer.
        let webserver = [(
            "c10s".to_string(),
            Found::BuiltFrom(strings(&["httpd", "nginx"])),
        )];
        assert_eq!(
            verdict(&webserver),
            Verdict::Differ(vec![("c10s".to_string(), strings(&["httpd", "nginx"]))])
        );
    }

    #[test]
    fn no_release_having_it_is_nowhere() {
        assert_eq!(verdict(&[]), Verdict::Nowhere);
        let none = [
            ("c10s".to_string(), Found::Nothing),
            ("c9s".to_string(), Found::Nothing),
        ];
        assert_eq!(verdict(&none), Verdict::Nowhere);
    }

    /// A lookup that answers from a table and notes what it was asked.
    #[derive(Debug, Default)]
    struct Table {
        asked: Mutex<Vec<(String, Repos, String)>>,
    }

    impl Lookup for Table {
        fn providers(
            &self,
            release: &str,
            repos: Repos,
            what: &str,
        ) -> Result<Vec<Provider>, String> {
            self.asked
                .lock()
                .unwrap()
                .push((release.to_string(), repos, what.to_string()));
            match release {
                "c9s" => Ok(vec![binary("zlib-devel", "zlib", "40.el9", "CentOS")]),
                "c10s" => Ok(vec![binary(
                    "zlib-ng-compat-devel",
                    "zlib-ng",
                    "3.el10",
                    "CentOS",
                )]),
                "boom" => panic!("as a lookup must not"),
                other => Err(format!("no release {other}")),
            }
        }
    }

    #[test]
    fn every_release_is_asked_and_answers_in_the_order_given() {
        let table = Table::default();
        let releases = strings(&["c10s", "c9s", "c11s"]);
        for jobs in [0, 1, 2, 8] {
            let answers = across(&table, &releases, Repos::Stock, "zlib-devel", jobs);
            let names: Vec<&str> = answers.iter().map(|(r, _)| r.as_str()).collect();
            assert_eq!(names, ["c10s", "c9s", "c11s"], "jobs {jobs}");
            assert_eq!(
                found(answers[0].1.as_ref().unwrap(), "zlib-devel"),
                Found::BuiltFrom(strings(&["zlib-ng"]))
            );
            assert_eq!(
                found(answers[1].1.as_ref().unwrap(), "zlib-devel"),
                Found::BuiltFrom(strings(&["zlib"]))
            );
            assert_eq!(answers[2].1.as_ref().unwrap_err(), "no release c11s");
        }
        let asked = table.asked.lock().unwrap();
        assert_eq!(asked.len(), 12);
        assert!(
            asked
                .iter()
                .all(|(_, repos, what)| *repos == Repos::Stock && what == "zlib-devel")
        );
    }

    #[test]
    fn a_lookup_that_panics_fails_its_release_alone() {
        let table = Table::default();
        let answers = across(&table, &strings(&["boom", "c9s"]), Repos::Epel, "x", 2);
        assert!(answers[0].1.as_ref().unwrap_err().contains("panicked"));
        assert!(answers[1].1.is_ok());
    }

    #[test]
    fn epel_is_asked_as_the_release_s_epel_repositories() {
        let stock = fedrq_for("c10s", Repos::Stock);
        assert_eq!(stock.branch.as_deref(), Some("c10s"));
        assert_eq!(stock.repo, None);
        let epel = fedrq_for("c9s", Repos::Epel);
        assert_eq!(epel.branch.as_deref(), Some("c9s"));
        assert_eq!(epel.repo.as_deref(), Some("@epel"));
    }

    #[test]
    fn a_path_is_asked_about_wherever_the_merges_put_it() {
        assert_eq!(operands("zlib-devel"), ["zlib-devel"]);
        assert_eq!(operands("/bin/sh"), ["/bin/sh", "/usr/bin/sh"]);
        assert_eq!(operands("/usr/bin/python3"), ["/usr/bin/python3"]);
    }

    #[test]
    fn a_fedrq_failure_is_told_by_its_last_line() {
        use std::os::unix::process::ExitStatusExt;
        let failed = sandogasa_fedrq::Error::Exit {
            status: std::process::ExitStatus::from_raw(256),
            stderr: "WARNING: a repository is listed twice\n\
                     FATAL ERROR: Failed to download metadata for repo 'x'\n\n"
                .to_string(),
        };
        assert_eq!(
            brief(&failed),
            "FATAL ERROR: Failed to download metadata for repo 'x'"
        );
        let silent = sandogasa_fedrq::Error::Exit {
            status: std::process::ExitStatus::from_raw(256),
            stderr: String::new(),
        };
        assert!(brief(&silent).starts_with("fedrq exited with"));
        let parse = sandogasa_fedrq::Error::Parse("not what was asked".to_string());
        assert_eq!(brief(&parse), "unexpected fedrq output: not what was asked");
    }
}
