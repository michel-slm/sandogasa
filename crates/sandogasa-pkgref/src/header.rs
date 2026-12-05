// SPDX-License-Identifier: Apache-2.0 OR MIT

//! What a package's own header says, read with `rpm`: the build, its
//! Vendor and the source RPM it was built from. An RPM file's header
//! and an installed package's are the same record, so a file on disk
//! and the local RPM database are read the same way.

use std::path::Path;
use std::process::Command;

use crate::parse::Nevra;

/// One line per package: the tags a [`Header`] is made of, tab-separated.
/// `rpm` prints `(none)` for a tag a package does not carry.
const QUERY_FORMAT: &str =
    "%{NAME}\\t%{EPOCH}\\t%{VERSION}\\t%{RELEASE}\\t%{ARCH}\\t%{VENDOR}\\t%{SOURCERPM}\\n";

/// What a package's header says about where it comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    /// The package itself. A source package's architecture reads `src`
    /// here, whatever its header's own `ARCH` tag says: that one names
    /// the machine it was built on.
    pub build: Nevra,
    /// Its Vendor tag (`CentOS`, `Fedora Project`, `CentOS Hyperscale
    /// SIG`), when it has one.
    pub vendor: Option<String>,
    /// The source package it was built from; `None` for a source
    /// package.
    pub source: Option<Nevra>,
}

impl Header {
    /// The source package's name: the one it was built from, or its own
    /// when it is a source package.
    pub fn source_name(&self) -> &str {
        match &self.source {
            Some(source) => &source.name,
            None => &self.build.name,
        }
    }
}

/// The `rpm` program, as the command line that starts it: `rpm` itself,
/// or what a test puts in its place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rpm {
    argv: Vec<String>,
}

impl Default for Rpm {
    /// The `rpm` on the `PATH`.
    fn default() -> Self {
        Self::new(vec!["rpm".to_string()])
    }
}

impl Rpm {
    /// `rpm` started as `argv`, its own arguments following.
    pub fn new(argv: Vec<String>) -> Self {
        Self { argv }
    }

    /// The header of the RPM file at `path`; `None` when there is no
    /// such file, or `rpm` cannot read it as a package.
    pub fn of_file(&self, path: &str) -> Result<Option<Header>, String> {
        if !Path::new(path).is_file() {
            return Ok(None);
        }
        self.query("-qp", path)
    }

    /// The header of the installed package `build` names; `None` when
    /// it is not installed here.
    pub fn of_installed(&self, build: &Nevra) -> Result<Option<Header>, String> {
        self.query("-q", &build.to_string())
    }

    /// The header of the installed package that owns the file at
    /// `path`; `None` when there is no such file here, or no package
    /// owns it.
    pub fn of_owner(&self, path: &str) -> Result<Option<Header>, String> {
        if !Path::new(path).exists() {
            return Ok(None);
        }
        self.query("-qf", path)
    }

    /// The command line of one query, for a caller that shows it.
    pub fn command_line(&self, mode: &str, what: &str) -> Vec<String> {
        let mut argv = self.argv.clone();
        argv.extend([mode, "--qf", QUERY_FORMAT, "--", what].map(str::to_string));
        argv
    }

    /// Run one query and read its first package. `rpm` exits non-zero
    /// when it has no such package, file or owner, which is an answer;
    /// only failing to start it is an error.
    fn query(&self, mode: &str, what: &str) -> Result<Option<Header>, String> {
        let Some(program) = self.argv.first() else {
            return Err("no rpm program was given".to_string());
        };
        let output = Command::new(program)
            .args(&self.command_line(mode, what)[1..])
            .output()
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => format!("{program} is not installed"),
                _ => format!("cannot run {program}: {e}"),
            })?;
        if !output.status.success() {
            return Ok(None);
        }
        Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .find_map(parse_line))
    }
}

/// One line of [`QUERY_FORMAT`] as a [`Header`]; `None` for anything
/// else `rpm` prints, such as `package zlib is not installed`.
fn parse_line(line: &str) -> Option<Header> {
    let stated = |tag: &str| {
        let tag = tag.trim();
        (!tag.is_empty() && tag != "(none)").then(|| tag.to_string())
    };
    let parts: Vec<&str> = line.split('\t').collect();
    let [name, epoch, version, release, arch, vendor, source] = parts[..] else {
        return None;
    };
    // A binary package names the source RPM it came from; a source
    // package names none, and that is what tells it apart.
    let source = match stated(source) {
        Some(file) => Some(Nevra::parse(&file)?),
        None => None,
    };
    let arch = match source {
        Some(_) => stated(arch),
        None => Some("src".to_string()),
    };
    Some(Header {
        build: Nevra {
            name: stated(name)?,
            epoch: stated(epoch),
            version: stated(version)?,
            release: stated(release)?,
            arch,
        },
        vendor: stated(vendor),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An `rpm` that prints `out`, exits `code` and leaves its
    /// arguments, one per line, in the returned file.
    fn fake(dir: &Path, out: &str, code: i32) -> (Rpm, std::path::PathBuf) {
        let script = dir.join("rpm.sh");
        let seen = dir.join("seen");
        std::fs::write(
            &script,
            format!(
                "printf '%s\\n' \"$@\" > '{}'\nprintf '%s' '{out}'\nexit {code}\n",
                seen.display()
            ),
        )
        .unwrap();
        let rpm = Rpm::new(vec!["sh".to_string(), script.display().to_string()]);
        (rpm, seen)
    }

    const PYTHON3: &str =
        "python3\t(none)\t3.12.9\t2.el10\tx86_64\tCentOS\tpython3.12-3.12.9-2.el10.src.rpm\n";

    #[test]
    fn a_binary_package_s_line_names_its_source() {
        let header = parse_line(PYTHON3.trim_end()).unwrap();
        assert_eq!(header.build.to_string(), "python3-3.12.9-2.el10.x86_64");
        assert_eq!(header.vendor.as_deref(), Some("CentOS"));
        assert_eq!(header.source_name(), "python3.12");
        assert!(header.source.as_ref().unwrap().is_source());
        assert_eq!(header.build.dist_major(), Some(10));
    }

    #[test]
    fn a_source_package_is_told_by_naming_no_source_rpm() {
        // Its ARCH is the machine it was built on, not `src`.
        let header = parse_line("zlib-ng\t(none)\t2.2.3\t3.el10\tx86_64\tCentOS\t(none)").unwrap();
        assert!(header.build.is_source());
        assert_eq!(header.source, None);
        assert_eq!(header.source_name(), "zlib-ng");
    }

    #[test]
    fn an_epoch_and_a_missing_vendor_are_read_as_they_are() {
        let header =
            parse_line("bind\t32\t9.18.33\t3.el10\tx86_64\t(none)\tbind-9.18.33-3.el10.src.rpm")
                .unwrap();
        assert_eq!(header.build.epoch.as_deref(), Some("32"));
        assert_eq!(header.build.to_string(), "bind-32:9.18.33-3.el10.x86_64");
        assert_eq!(header.vendor, None);
    }

    #[test]
    fn what_is_not_a_header_line_is_not_read_as_one() {
        for line in [
            "",
            "package zlib is not installed",
            "file /tmp/x is not owned by any package",
            "a\tb\tc",
            "(none)\t(none)\t1\t1\tx86_64\tCentOS\t(none)",
            // A source RPM whose name does not read as a build's.
            "foo\t(none)\t1\t1.el10\tx86_64\tCentOS\tnodashes.src.rpm",
        ] {
            assert_eq!(parse_line(line), None, "{line}");
        }
    }

    #[test]
    fn a_file_s_owner_is_asked_of_rpm_by_its_path() {
        let dir = tempfile::tempdir().unwrap();
        let (rpm, seen) = fake(dir.path(), PYTHON3, 0);
        let owned = dir.path().join("python3");
        std::fs::write(&owned, "").unwrap();
        let path = owned.display().to_string();
        let header = rpm.of_owner(&path).unwrap().unwrap();
        assert_eq!(header.source_name(), "python3.12");
        let args = std::fs::read_to_string(&seen).unwrap();
        let args: Vec<&str> = args.lines().collect();
        assert_eq!(args[..2], ["-qf", "--qf"]);
        assert_eq!(args[args.len() - 2..], ["--", path.as_str()]);
        // The command line a caller can show is the one that ran.
        assert_eq!(rpm.command_line("-qf", &path)[2..4], ["-qf", "--qf"]);
    }

    #[test]
    fn a_file_that_is_not_here_is_not_asked_about() {
        let dir = tempfile::tempdir().unwrap();
        let (rpm, seen) = fake(dir.path(), PYTHON3, 0);
        let gone = dir.path().join("gone").display().to_string();
        assert_eq!(rpm.of_owner(&gone).unwrap(), None);
        assert_eq!(rpm.of_file(&gone).unwrap(), None);
        // A directory is no RPM file either.
        assert_eq!(
            rpm.of_file(&dir.path().display().to_string()).unwrap(),
            None
        );
        assert!(!seen.exists(), "rpm was run");
    }

    #[test]
    fn an_rpm_file_s_header_is_read_from_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let line = "systemd\t(none)\t258\t1.hs.el10\tx86_64\tCentOS Hyperscale SIG\t\
                    systemd-258-1.hs.el10.src.rpm\n";
        let (rpm, seen) = fake(dir.path(), line, 0);
        let file = dir.path().join("systemd-258-1.hs.el10.x86_64.rpm");
        std::fs::write(&file, "").unwrap();
        let header = rpm.of_file(&file.display().to_string()).unwrap().unwrap();
        assert_eq!(header.vendor.as_deref(), Some("CentOS Hyperscale SIG"));
        assert!(std::fs::read_to_string(&seen).unwrap().starts_with("-qp\n"));
    }

    #[test]
    fn an_installed_build_is_asked_for_as_rpm_names_it() {
        let dir = tempfile::tempdir().unwrap();
        let (rpm, seen) = fake(dir.path(), PYTHON3, 0);
        let build = Nevra::parse("bind-32:9.18.33-3.el10.x86_64").unwrap();
        assert!(rpm.of_installed(&build).unwrap().is_some());
        let args = std::fs::read_to_string(&seen).unwrap();
        assert!(args.starts_with("-q\n"), "{args}");
        assert!(
            args.ends_with("--\nbind-32:9.18.33-3.el10.x86_64\n"),
            "{args}"
        );
    }

    #[test]
    fn a_package_rpm_does_not_have_is_an_answer_not_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let (rpm, _) = fake(dir.path(), "package zlib-1-1.el9 is not installed\n", 1);
        let build = Nevra::parse("zlib-1-1.el9").unwrap();
        assert_eq!(rpm.of_installed(&build).unwrap(), None);
        // Exit 0 with nothing readable is no header either.
        let (rpm, _) = fake(dir.path(), "something else\n", 0);
        assert_eq!(rpm.of_installed(&build).unwrap(), None);
    }

    #[test]
    fn an_rpm_that_is_not_installed_is_said_to_be() {
        let build = Nevra::parse("zlib-1-1.el9").unwrap();
        let missing = Rpm::new(vec!["nonexistent-rpm-xyz-123".to_string()]);
        let e = missing.of_installed(&build).unwrap_err();
        assert_eq!(e, "nonexistent-rpm-xyz-123 is not installed");
        let e = Rpm::new(Vec::new()).of_installed(&build).unwrap_err();
        assert!(e.contains("no rpm program"), "{e}");
        assert_eq!(Rpm::default(), Rpm::new(vec!["rpm".to_string()]));
    }
}
