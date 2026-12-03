// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Reading what a person typed to name a package: a name, a build named
//! in full, an RPM file or a file some package ships. Nothing here
//! looks anything up.

use std::fmt;

/// The architectures an RPM's name can end with: the ones Fedora,
/// CentOS and RHEL build for or have built for, and the three that are
/// not a machine's (`noarch`, `src`, `nosrc`).
const ARCHES: &[&str] = &[
    "aarch64",
    "armv7hl",
    "i386",
    "i486",
    "i586",
    "i686",
    "noarch",
    "nosrc",
    "ppc64",
    "ppc64le",
    "riscv64",
    "s390",
    "s390x",
    "src",
    "x86_64",
    "x86_64_v2",
    "x86_64_v3",
];

/// A build named in full: `zlib-1.2.11-40.el9`, with the epoch and the
/// architecture when they were given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nevra {
    pub name: String,
    /// The epoch, when one was written: `1` of `zlib-1:1.2.11-40.el9`.
    pub epoch: Option<String>,
    pub version: String,
    /// The release, dist tag included: `40.el9`.
    pub release: String,
    /// The architecture, when one was written: `x86_64`, `noarch`,
    /// `src`.
    pub arch: Option<String>,
}

impl Nevra {
    /// `text` split as a build's name, without judging whether it is
    /// one: the last two dashes separate the version and the release,
    /// whatever they hold. For text known to name a build, such as a
    /// Koji NVR or an RPM file's name; [`Reference::parse`] is the one
    /// that decides whether free text is a build or a name with dashes
    /// in it.
    ///
    /// Takes `name-version-release`, a trailing `.arch` and `.rpm`, and
    /// an epoch written either way: `name-1:version-release`, as `rpm`
    /// prints it, or `1:name-version-release`. `None` for anything
    /// with fewer than two dashes, an empty part, a slash or a space.
    pub fn parse(text: &str) -> Option<Nevra> {
        let text = text.trim();
        let text = text.strip_suffix(".rpm").unwrap_or(text);
        if text.contains('/') || text.contains(char::is_whitespace) {
            return None;
        }
        let (text, arch) = match text.rsplit_once('.') {
            Some((rest, arch)) if is_arch(arch) => (rest, Some(arch.to_string())),
            _ => (text, None),
        };
        // An epoch in front of the name: all digits, before any dash.
        let (leading, text) = match text.split_once(':') {
            Some((epoch, rest)) if numeric(epoch) => (Some(epoch), rest),
            _ => (None, text),
        };
        let mut parts = text.rsplitn(3, '-');
        let (release, version, name) = (parts.next()?, parts.next()?, parts.next()?);
        let (inline, version) = match version.split_once(':') {
            Some((epoch, rest)) if numeric(epoch) => (Some(epoch), rest),
            Some(_) => return None,
            None => (None, version),
        };
        let epoch = match (leading, inline) {
            (Some(_), Some(_)) => return None,
            (leading, inline) => leading.or(inline),
        };
        let whole = !name.is_empty()
            && !version.is_empty()
            && !release.is_empty()
            && !name.contains(':')
            && !release.contains(':');
        whole.then(|| Nevra {
            name: name.to_string(),
            epoch: epoch.map(str::to_string),
            version: version.to_string(),
            release: release.to_string(),
            arch,
        })
    }

    /// `name-version-release`, as Koji names a build: no epoch, no
    /// architecture.
    pub fn nvr(&self) -> String {
        format!("{}-{}-{}", self.name, self.version, self.release)
    }

    /// Whether it names a source package: its architecture is `src` or
    /// `nosrc`.
    pub fn is_source(&self) -> bool {
        matches!(self.arch.as_deref(), Some("src" | "nosrc"))
    }

    /// The EL major its release was built for: 9 of `40.el9`, 10 of
    /// `1.hs.el10_1` and of `1.el10s`. `None` for a Fedora build or one
    /// with no dist tag.
    pub fn dist_major(&self) -> Option<u32> {
        self.release.rmatch_indices(".el").find_map(|(at, tag)| {
            let rest = &self.release[at + tag.len()..];
            let digits = rest.chars().take_while(char::is_ascii_digit).count();
            rest[..digits].parse().ok()
        })
    }

    /// Whether the version and the release both start with a digit, as
    /// a build's do: what tells `zlib-1.2.11-40.el9` from the package
    /// names `java-21-openjdk` and `gcc-toolset-13-gcc`.
    fn looks_built(&self) -> bool {
        let digit_first = |s: &str| s.starts_with(|c: char| c.is_ascii_digit());
        digit_first(&self.version) && digit_first(&self.release)
    }
}

/// As `rpm` prints a build: `name-[epoch:]version-release[.arch]`.
impl fmt::Display for Nevra {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}-", self.name)?;
        if let Some(epoch) = &self.epoch {
            write!(f, "{epoch}:")?;
        }
        write!(f, "{}-{}", self.version, self.release)?;
        match &self.arch {
            Some(arch) => write!(f, ".{arch}"),
            None => Ok(()),
        }
    }
}

/// What a person typed to name a package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reference {
    /// A name: a source package's, a binary package's, or something a
    /// package provides (`zlib`, `zlib-devel`, `pkgconfig(zlib)`).
    Name(String),
    /// A build named in full: `zlib-1.2.11-40.el9.x86_64`.
    Build(Nevra),
    /// An RPM file: its path as typed, and the build its name spells.
    Rpm { path: String, build: Nevra },
    /// A file some package ships, by its absolute path.
    File(String),
}

impl Reference {
    /// Read `text` as one of the four.
    ///
    /// - Text ending `.rpm` is an RPM file, with or without a
    ///   directory, and its name must spell a build with an
    ///   architecture.
    /// - Other text with a slash is a file, and must be an absolute
    ///   path.
    /// - Text that splits as a build whose version and release both
    ///   start with a digit is a build.
    /// - Anything else is a name, less a trailing `.arch`, the way
    ///   `dnf` lists a package (`zlib-devel.x86_64`).
    pub fn parse(text: &str) -> Result<Reference, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err(format!("no package was given: {EXPECTED}"));
        }
        if text.contains(|c: char| c.is_whitespace() || c.is_control()) {
            return Err(format!("'{text}' has a space in it: {EXPECTED}"));
        }
        if text.ends_with(".rpm") {
            let file = text.rsplit('/').next().unwrap_or(text);
            return match Nevra::parse(file) {
                Some(build) if build.arch.is_some() => Ok(Reference::Rpm {
                    path: text.to_string(),
                    build,
                }),
                _ => Err(format!(
                    "'{file}' does not read as an RPM file's name, \
                     name-version-release.arch.rpm"
                )),
            };
        }
        if text.contains('/') {
            return match text.starts_with('/') {
                true => Ok(Reference::File(text.to_string())),
                false => Err(format!(
                    "'{text}' is not an absolute path: give a file a package ships by its \
                     full path, such as /usr/bin/python3"
                )),
            };
        }
        if text.starts_with(['-', '.']) || !text.chars().all(named) {
            return Err(format!("'{text}' is not a package's name: {EXPECTED}"));
        }
        if let Some(build) = Nevra::parse(text).filter(Nevra::looks_built) {
            return Ok(Reference::Build(build));
        }
        let name = match text.rsplit_once('.') {
            Some((name, arch)) if is_arch(arch) && !name.is_empty() => name,
            _ => text,
        };
        Ok(Reference::Name(name.to_string()))
    }

    /// The package name it gives: the name itself, or a build's. `None`
    /// for a file, which names no package.
    pub fn name(&self) -> Option<&str> {
        match self {
            Reference::Name(name) => Some(name),
            Reference::Build(build) | Reference::Rpm { build, .. } => Some(&build.name),
            Reference::File(_) => None,
        }
    }

    /// The build it names, when it names one.
    pub fn build(&self) -> Option<&Nevra> {
        match self {
            Reference::Build(build) | Reference::Rpm { build, .. } => Some(build),
            Reference::Name(_) | Reference::File(_) => None,
        }
    }

    /// What to look up to find its package: the name, or the file's
    /// path.
    pub fn sought(&self) -> &str {
        match self {
            Reference::File(path) => path,
            Reference::Name(name) => name,
            Reference::Build(build) | Reference::Rpm { build, .. } => &build.name,
        }
    }
}

/// Whether `arch` is an architecture an RPM's name can end with.
pub fn is_arch(arch: &str) -> bool {
    ARCHES.contains(&arch)
}

/// What [`Reference::parse`] takes, for its refusals to end with.
const EXPECTED: &str = "give a package's name (zlib, zlib-devel), a build \
     (zlib-1.2.11-40.el9.x86_64), an RPM file, or the full path of a file it ships";

/// Whether `c` can be part of a name, a build or a Provide: what a
/// package name takes, a version's `~` and `^`, an epoch's `:`, and the
/// brackets of `pkgconfig(zlib)` and `libz.so.1()(64bit)`.
fn named(c: char) -> bool {
    c.is_ascii_alphanumeric() || "._+-:~^()".contains(c)
}

fn numeric(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nevra(
        name: &str,
        epoch: Option<&str>,
        version: &str,
        release: &str,
        arch: Option<&str>,
    ) -> Nevra {
        Nevra {
            name: name.to_string(),
            epoch: epoch.map(str::to_string),
            version: version.to_string(),
            release: release.to_string(),
            arch: arch.map(str::to_string),
        }
    }

    #[test]
    fn a_build_splits_at_its_last_two_dashes() {
        assert_eq!(
            Nevra::parse("gcc-14.2.1-1.fc42.x86_64").unwrap(),
            nevra("gcc", None, "14.2.1", "1.fc42", Some("x86_64"))
        );
        assert_eq!(
            Nevra::parse("python3-setuptools-75.0-1.fc42.noarch").unwrap(),
            nevra("python3-setuptools", None, "75.0", "1.fc42", Some("noarch"))
        );
        assert_eq!(
            Nevra::parse("xorg-x11-server-Xwayland-24.1.1-1.fc42.x86_64").unwrap(),
            nevra(
                "xorg-x11-server-Xwayland",
                None,
                "24.1.1",
                "1.fc42",
                Some("x86_64")
            )
        );
        // Koji's name for a build: no architecture.
        assert_eq!(
            Nevra::parse("ethtool-6.18-1.hs.el10").unwrap(),
            nevra("ethtool", None, "6.18", "1.hs.el10", None)
        );
        assert_eq!(
            Nevra::parse("systemd-261~devel-20260519010708.hs+fb.el9_z").unwrap(),
            nevra(
                "systemd",
                None,
                "261~devel",
                "20260519010708.hs+fb.el9_z",
                None
            )
        );
        // An architecture this crate does not know stays in the
        // release: nothing says it is one.
        assert_eq!(
            Nevra::parse("foo-1.0-1.fc42.badarch").unwrap(),
            nevra("foo", None, "1.0", "1.fc42.badarch", None)
        );
    }

    #[test]
    fn an_epoch_is_read_where_rpm_and_yum_each_write_it() {
        let want = nevra("glibc", Some("2"), "2.40", "1.fc42", Some("x86_64"));
        assert_eq!(Nevra::parse("glibc-2:2.40-1.fc42.x86_64").unwrap(), want);
        assert_eq!(Nevra::parse("2:glibc-2.40-1.fc42.x86_64").unwrap(), want);
        assert_eq!(want.to_string(), "glibc-2:2.40-1.fc42.x86_64");
        assert_eq!(want.nvr(), "glibc-2.40-1.fc42");
        // Written twice, or not a number, it is not an epoch.
        for odd in [
            "2:glibc-2:2.40-1.fc42",
            "glibc-x:2.40-1.fc42",
            "glibc-2.40-1:1.fc42",
            ":glibc-2.40-1.fc42",
        ] {
            assert_eq!(Nevra::parse(odd), None, "{odd}");
        }
    }

    #[test]
    fn an_rpm_file_s_name_is_a_build() {
        let binary = Nevra::parse("zlib-devel-1.2.11-40.el9.x86_64.rpm").unwrap();
        assert_eq!(
            binary,
            nevra("zlib-devel", None, "1.2.11", "40.el9", Some("x86_64"))
        );
        assert!(!binary.is_source());
        let source = Nevra::parse("zlib-1.2.11-40.el9.src.rpm").unwrap();
        assert!(source.is_source());
        assert_eq!(source.to_string(), "zlib-1.2.11-40.el9.src");
        assert!(Nevra::parse("foo-1-1.el9.nosrc.rpm").unwrap().is_source());
    }

    #[test]
    fn text_that_is_no_build_is_refused() {
        for odd in [
            "",
            "nodashes",
            "one-dash",
            "123k",
            "-1-2",
            "a--2",
            "a-1-",
            "dir/zlib-1.2.11-40.el9",
            "zlib 1.2.11-40.el9",
        ] {
            assert_eq!(Nevra::parse(odd), None, "{odd}");
        }
    }

    #[test]
    fn the_el_major_is_read_from_the_release() {
        for (release, major) in [
            ("40.el9", Some(9)),
            ("1.hs.el10", Some(10)),
            ("1.hs.el10_1", Some(10)),
            ("20260519010708.hs+fb.el9_z", Some(9)),
            ("1.el10s", Some(10)),
            ("290.81.el10iv", Some(10)),
            ("1~proposed.el10", Some(10)),
            ("1.fc45", None),
            ("1", None),
            ("1.elx", None),
        ] {
            let build = nevra("foo", None, "1", release, None);
            assert_eq!(build.dist_major(), major, "{release}");
        }
    }

    #[test]
    fn a_reference_is_a_name_a_build_an_rpm_file_or_a_file() {
        for name in [
            "zlib",
            "zlib-devel",
            "ethtool",
            "intel-gpu-tools",
            "python3.12",
            "gcc-c++",
            "webserver",
            "pkgconfig(zlib)",
            "libz.so.1()(64bit)",
            // A version in the name, and words after it.
            "java-21-openjdk",
            "java-1.8.0-openjdk-devel",
            "gcc-toolset-13-gcc",
            // A name and a version, with no release to make it a build.
            "zlib-1.2.11",
        ] {
            assert_eq!(
                Reference::parse(name).unwrap(),
                Reference::Name(name.to_string()),
                "{name}"
            );
        }
        for build in [
            "zlib-1.2.11-40.el9",
            "zlib-1.2.11-40.el9.x86_64",
            "zlib-1:1.2.11-40.el9.x86_64",
            "ethtool-6.18-1.hs.el10",
            "systemd-261~devel-20260519010708.hs+fb.el9_z",
        ] {
            let got = Reference::parse(build).unwrap();
            assert!(
                matches!(&got, Reference::Build(b) if b.to_string() == build),
                "{build}: {got:?}"
            );
        }
        assert_eq!(
            Reference::parse("./RPMS/zlib-devel-1.2.11-40.el9.x86_64.rpm").unwrap(),
            Reference::Rpm {
                path: "./RPMS/zlib-devel-1.2.11-40.el9.x86_64.rpm".to_string(),
                build: nevra("zlib-devel", None, "1.2.11", "40.el9", Some("x86_64")),
            }
        );
        assert!(matches!(
            Reference::parse("zlib-1.2.11-40.el9.src.rpm").unwrap(),
            Reference::Rpm { build, .. } if build.is_source()
        ));
        assert_eq!(
            Reference::parse(" /usr/lib64/libz.so.1 ").unwrap(),
            Reference::File("/usr/lib64/libz.so.1".to_string())
        );
    }

    #[test]
    fn a_name_as_dnf_lists_it_loses_its_architecture() {
        assert_eq!(
            Reference::parse("zlib-devel.x86_64").unwrap(),
            Reference::Name("zlib-devel".to_string())
        );
        assert_eq!(
            Reference::parse("java-21-openjdk.x86_64").unwrap(),
            Reference::Name("java-21-openjdk".to_string())
        );
        // A dot that ends no architecture is the name's own.
        assert_eq!(
            Reference::parse("python3.12").unwrap(),
            Reference::Name("python3.12".to_string())
        );
    }

    #[test]
    fn what_is_none_of_them_is_refused_with_what_is_expected() {
        for (text, why) in [
            ("", "no package was given"),
            ("   ", "no package was given"),
            ("zlib devel", "has a space in it"),
            ("usr/bin/python3", "is not an absolute path"),
            ("./zlib", "is not an absolute path"),
            ("foo.rpm", "does not read as an RPM file's name"),
            (
                "/tmp/zlib-1.2.11-40.el9.rpm",
                "does not read as an RPM file's name",
            ),
            ("-zlib", "is not a package's name"),
            (".zlib", "is not a package's name"),
            ("zlib;rm", "is not a package's name"),
            ("zlib*", "is not a package's name"),
        ] {
            let e = Reference::parse(text).unwrap_err();
            assert!(e.contains(why), "{text}: {e}");
        }
    }

    #[test]
    fn a_reference_gives_its_name_its_build_and_what_to_look_up() {
        let name = Reference::parse("zlib-devel").unwrap();
        assert_eq!(name.name(), Some("zlib-devel"));
        assert_eq!(name.build(), None);
        assert_eq!(name.sought(), "zlib-devel");
        let build = Reference::parse("zlib-devel-1.2.11-40.el9.x86_64").unwrap();
        assert_eq!(build.name(), Some("zlib-devel"));
        assert_eq!(build.build().unwrap().release, "40.el9");
        assert_eq!(build.sought(), "zlib-devel");
        let rpm = Reference::parse("/tmp/zlib-1.2.11-40.el9.src.rpm").unwrap();
        assert_eq!(rpm.name(), Some("zlib"));
        assert!(rpm.build().unwrap().is_source());
        assert_eq!(rpm.sought(), "zlib");
        let file = Reference::parse("/usr/bin/python3").unwrap();
        assert_eq!(file.name(), None);
        assert_eq!(file.build(), None);
        assert_eq!(file.sought(), "/usr/bin/python3");
    }

    #[test]
    fn the_architectures_include_the_three_that_are_no_machine_s() {
        for arch in [
            "x86_64", "aarch64", "s390x", "ppc64le", "noarch", "src", "nosrc",
        ] {
            assert!(is_arch(arch), "{arch}");
        }
        for not in ["", "el9", "fc42", "badarch", "X86_64"] {
            assert!(!is_arch(not), "{not}");
        }
    }
}
