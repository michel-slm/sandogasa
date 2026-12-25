// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Read-only queries that a command can do without: each runs under
//! `timeout`, is shown first when narrating, and warns rather than fails
//! the run.

use std::path::Path;
use std::sync::Mutex;

use crate::bts::Bug;
use crate::ui::Ui;

/// One query of [`all`]'s.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Lookup {
    /// What it looks up, for the warning when it fails.
    pub what: String,
    /// How long it may take.
    pub seconds: u32,
    pub argv: Vec<String>,
    /// Whether what there is of the answer counts when it fails: one of
    /// several transfers, say.
    pub partial: bool,
}

/// Say what a slow query is doing, in a run that doesn't narrate its
/// steps (the narration already does).
pub(crate) fn status_line(ui: &Ui, line: &str) {
    if !ui.explain && !ui.dry_run {
        eprintln!("{line}");
    }
}

/// Run one query and return its output: what there is of it when it
/// fails, with a warning, and nothing when it runs out of time, partway
/// through. `None` when it can't be run.
pub(crate) fn query(ui: &Ui, cwd: &Path, seconds: u32, query: Vec<String>) -> Option<String> {
    let tool = query[0].clone();
    let argv = timed(seconds, &query);
    ui.show_command(&argv);
    if ui.dry_run {
        return Some(String::new());
    }
    ui.pause_if_explain();
    match ui.run_query(&argv, cwd) {
        Ok((0, out, _)) => Some(out),
        Ok((code, out, _)) => {
            eprintln!("warning: {tool} {}", failure(code, seconds));
            Some(if code == 124 { String::new() } else { out })
        }
        Err(e) => {
            eprintln!("warning: {tool} could not be run ({e})");
            None
        }
    }
}

/// Run queries that don't depend on each other, at most [`AT_ONCE`] at a
/// time, and return each one's output in their order: `None` for one
/// that failed, with a warning. Narrated as a group, with one pause.
pub(crate) fn all(ui: &Ui, cwd: &Path, lookups: &[Lookup]) -> Vec<Option<String>> {
    for lookup in lookups {
        ui.show_command(&timed(lookup.seconds, &lookup.argv));
    }
    if ui.dry_run || lookups.is_empty() {
        return vec![None; lookups.len()];
    }
    ui.pause_if_explain();
    let next = Mutex::new(lookups.iter().enumerate());
    let results = Mutex::new(vec![None; lookups.len()]);
    std::thread::scope(|scope| {
        for _ in 0..AT_ONCE.min(lookups.len()) {
            scope.spawn(|| {
                loop {
                    let taken = next.lock().unwrap().next();
                    let Some((i, lookup)) = taken else { break };
                    let argv = timed(lookup.seconds, &lookup.argv);
                    let why = match ui.run_query(&argv, cwd) {
                        Ok((0, out, _)) => {
                            results.lock().unwrap()[i] = Some(out);
                            continue;
                        }
                        Ok((code, out, _)) => {
                            // Out of time, it was cut off partway through.
                            if lookup.partial && code != 124 {
                                results.lock().unwrap()[i] = Some(out);
                            }
                            failure(code, lookup.seconds)
                        }
                        Err(e) => format!("could not be run ({e})"),
                    };
                    let tool = &lookup.argv[0];
                    eprintln!("warning: {tool} {why}, looking up {}", lookup.what);
                }
            });
        }
    });
    results.into_inner().unwrap()
}

/// The bugs numbered `numbers`, with their logs: `None` when `bts` can't
/// be run. A bug the tracker didn't report is left out, and one whose
/// log could not be read has no messages.
pub(crate) fn bugs(ui: &Ui, cwd: &Path, numbers: &[u32]) -> Option<Vec<Bug>> {
    let status = query(ui, cwd, 30, crate::bts::status_argv(numbers))?;
    let mut bugs = crate::bts::parse_status(&status);
    // A dry run has no answer to name the merged bugs from.
    let numbers = match ui.dry_run {
        true => numbers.to_vec(),
        false => crate::bts::logs_needed(&bugs),
    };
    // A few per process, so a slow log only costs those beside it.
    let batches: Vec<Lookup> = numbers
        .chunks(LOGS_EACH)
        .map(|some| Lookup {
            what: "the bugs' logs".into(),
            seconds: 60,
            argv: crate::bts::logs_argv(some),
            partial: true,
        })
        .collect();
    let mut read = Vec::new();
    let mut logs = String::new();
    for (some, out) in numbers.chunks(LOGS_EACH).zip(all(ui, cwd, &batches)) {
        if let Some(out) = out {
            read.extend_from_slice(some);
            logs.push_str(&out);
        }
    }
    crate::bts::add_logs(&mut bugs, &read, &logs);
    Some(bugs)
}

/// How many queries [`all`] runs at once: they go to shared community
/// services.
const AT_ONCE: usize = 4;

/// How many logs one process fetches, one after another.
const LOGS_EACH: usize = 5;

/// `timeout <seconds> <argv>`, so a slow service holds nothing up for
/// longer.
fn timed(seconds: u32, argv: &[String]) -> Vec<String> {
    let mut v = vec!["timeout".to_string(), seconds.to_string()];
    v.extend_from_slice(argv);
    v
}

/// What an exit status under `timeout` says: it has its own for out of
/// time and for no such command.
fn failure(code: i32, seconds: u32) -> String {
    match code {
        124 => format!("gave no answer in {seconds} seconds"),
        127 => "was not found".to_string(),
        _ => format!("failed (exit {code})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_come_in_order_and_a_failure_is_only_a_missing_one() {
        let ui = Ui {
            explain: false,
            dry_run: false,
            quiet: true,
        };
        let lookup = |script: &str| Lookup {
            what: "a test".into(),
            seconds: 10,
            argv: ["sh", "-c", script].map(String::from).to_vec(),
            partial: false,
        };
        let mut lookups: Vec<Lookup> = (0..9).map(|i| lookup(&format!("echo {i}"))).collect();
        lookups[0] = lookup("sleep 0.2; echo 0");
        lookups[4] = lookup("echo partial; exit 3");
        let answers = all(&ui, Path::new("."), &lookups);
        for (i, answer) in answers.iter().enumerate() {
            let expected = (i != 4).then(|| format!("{i}\n"));
            assert_eq!(*answer, expected, "{i}");
        }
        assert_eq!(all(&ui, Path::new("."), &[]), Vec::<Option<String>>::new());
        // What there is of it counts, unless it ran out of time.
        lookups.truncate(5);
        lookups[3] = lookup("echo cut; exit 124");
        lookups.iter_mut().for_each(|l| l.partial = true);
        let answers = all(&ui, Path::new("."), &lookups);
        assert_eq!(answers[3], None);
        assert_eq!(answers[4].as_deref(), Some("partial\n"));
    }

    #[test]
    fn a_failure_says_what_happened() {
        assert_eq!(failure(124, 30), "gave no answer in 30 seconds");
        assert_eq!(failure(127, 30), "was not found");
        assert_eq!(failure(22, 30), "failed (exit 22)");
    }
}
