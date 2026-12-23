// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Minimal reader for git-buildpackage config (`~/.gbp.conf`,
//! `<repo>/debian/gbp.conf`). dbranch uses it to learn which branches
//! are plumbing (`upstream-branch`, the pristine-tar branch) and the
//! user's notion of the Debian branch — rather than hardcoding names.
//!
//! Note: `debian-branch` in a repo's `debian/gbp.conf` is typically
//! *self-referential* (each release branch names itself), so it is
//! **not** a reliable merge source. The merge source is detected from
//! the global `~/.gbp.conf` value plus conventional names — see
//! [`crate::plan::detect_debian_branch`].

use std::path::Path;

/// The gbp settings dbranch cares about. Fields are `None` when the
/// key is absent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GbpConfig {
    pub debian_branch: Option<String>,
    /// The format naming the Debian release tags (`debian/%(version)s`).
    pub debian_tag: Option<String>,
    pub upstream_branch: Option<String>,
    /// The format naming upstream's release tags (`v%(version)s`).
    pub upstream_tag: Option<String>,
    pub pristine_tar: Option<bool>,
    /// Whether gbp signs the tags it makes (`sign-tags`).
    pub sign_tags: Option<bool>,
    /// The format naming the upstream git tag `gbp import-orig` links
    /// each import to (`upstream-vcs-tag`), from `[import-orig]` or
    /// `[DEFAULT]`. Empty when set to nothing, which turns off a value
    /// from a file read earlier; see [`GbpConfig::upstream_vcs_tag_format`].
    pub upstream_vcs_tag: Option<String>,
}

impl GbpConfig {
    /// Combine two configs: `self`'s set fields win, `fallback`
    /// fills any that are `None` (repo config over home config).
    pub fn or(self, fallback: GbpConfig) -> GbpConfig {
        GbpConfig {
            debian_branch: self.debian_branch.or(fallback.debian_branch),
            debian_tag: self.debian_tag.or(fallback.debian_tag),
            upstream_branch: self.upstream_branch.or(fallback.upstream_branch),
            upstream_tag: self.upstream_tag.or(fallback.upstream_tag),
            pristine_tar: self.pristine_tar.or(fallback.pristine_tar),
            sign_tags: self.sign_tags.or(fallback.sign_tags),
            upstream_vcs_tag: self.upstream_vcs_tag.or(fallback.upstream_vcs_tag),
        }
    }

    /// `debian-tag`, or gbp's default.
    pub fn debian_tag_format(&self) -> &str {
        self.debian_tag.as_deref().unwrap_or(DEFAULT_DEBIAN_TAG)
    }

    /// `upstream-tag`, or gbp's default.
    pub fn upstream_tag_format(&self) -> &str {
        self.upstream_tag.as_deref().unwrap_or(DEFAULT_UPSTREAM_TAG)
    }

    /// `upstream-vcs-tag`, unless unset or set to nothing, as gbp reads
    /// it.
    pub fn upstream_vcs_tag_format(&self) -> Option<&str> {
        self.upstream_vcs_tag.as_deref().filter(|f| !f.is_empty())
    }

    /// `upstream-branch`, or gbp's default.
    pub fn upstream_branch_name(&self) -> &str {
        self.upstream_branch
            .as_deref()
            .unwrap_or(DEFAULT_UPSTREAM_BRANCH)
    }
}

/// gbp's defaults for the keys above (`gbp/config.py`, 0.9.43).
pub const DEFAULT_DEBIAN_TAG: &str = "debian/%(version)s";
pub const DEFAULT_UPSTREAM_TAG: &str = "upstream/%(version)s";
pub const DEFAULT_UPSTREAM_BRANCH: &str = "upstream";

/// The tag gbp names for `version` with tag format `format`, as gbp's
/// `DebianGitRepository.version_to_tag` does (0.9.43): `%(version)s`
/// with the version made a valid tag name the DEP-14 way (`~` as `_`,
/// `:` as `%`, a `.` before another `.`, the end or `lock` followed by
/// `#`), `%(hversion)s` the same with `.` as `-`, and
/// `%(version%A%B)s` with `A` replaced by `B` first (`\%` for a `%`).
///
/// Like gbp, a multi-character `B` keeps only its last character: gbp's
/// pattern repeats the group that captures it.
pub fn version_to_tag(format: &str, version: &str) -> String {
    let mut format = format.to_string();
    let mut version = version.to_string();
    if let Some((start, end, from, to)) = find_version_mangle(&format) {
        format.replace_range(start..end, "%(version)s");
        version = version.replace(from, &to);
    }
    let clean = sanitize_version(&version);
    format
        .replace("%(version)s", &clean)
        .replace("%(hversion)s", &clean.replace('.', "-"))
        .replace("%%", "%")
}

/// gbp's `version_mangle_re`, `%(version%M%R)s`: the byte range of the
/// first match, `M`, and the replacement (the last unit of `R`).
fn find_version_mangle(format: &str) -> Option<(usize, usize, char, String)> {
    const OPEN: &str = "%(version%";
    let mut from = 0;
    while let Some(off) = format[from..].find(OPEN) {
        let start = from + off;
        if let Some((end, m, r)) = parse_version_mangle(&format[start + OPEN.len()..]) {
            return Some((start, start + OPEN.len() + end, m, r));
        }
        from = start + 1;
    }
    None
}

/// The rest of a `%(version%` match: `M%R)s`, with `R` one or more of a
/// character other than `%` or an escaped `\%`.
fn parse_version_mangle(rest: &str) -> Option<(usize, char, String)> {
    let mut chars = rest.char_indices().peekable();
    let (_, m) = chars.next().filter(|(_, c)| *c != '%')?;
    chars.next().filter(|(_, c)| *c == '%')?;
    let mut last: Option<String> = None;
    loop {
        let (i, c) = chars.next()?;
        if c == ')' && last.is_some() && rest[i + 1..].starts_with('s') {
            return Some((i + 2, m, last?));
        }
        match c {
            '\\' if rest[i + 1..].starts_with('%') => {
                chars.next();
                last = Some("%".to_string());
            }
            '%' => return None,
            c => last = Some(c.to_string()),
        }
    }
}

/// gbp's `_sanitize_version`: a version made a valid git tag name.
fn sanitize_version(version: &str) -> String {
    let mut out = String::new();
    for (i, c) in version.char_indices() {
        out.push(c);
        let rest = &version[i + 1..];
        if c == '.' && (rest.is_empty() || rest.starts_with('.') || rest == "lock") {
            out.push('#');
        }
    }
    out.replace('~', "_").replace(':', "%")
}

/// Parse a gbp config (Python ConfigParser style). Keys are read from
/// the `[DEFAULT]` section (or before any section header), which is
/// where the branch settings live, except `upstream-vcs-tag`, which
/// `gbp import-orig` also reads from its own section (`[import-orig]`,
/// or the older `[git-import-orig]`), overriding `[DEFAULT]`.
pub fn parse(text: &str) -> GbpConfig {
    let mut cfg = GbpConfig::default();
    // Keys before any `[section]` belong to DEFAULT.
    let mut in_default = true;
    let mut in_import_orig = false;
    let mut import_orig_vcs_tag = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(section) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            in_default = section.eq_ignore_ascii_case("DEFAULT");
            in_import_orig = section == "import-orig" || section == "git-import-orig";
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let val = val.trim().trim_matches(['"', '\'']).to_string();
        if in_import_orig {
            if key.trim() == "upstream-vcs-tag" {
                import_orig_vcs_tag = Some(val);
            }
            continue;
        }
        if !in_default {
            continue;
        }
        match key.trim() {
            "debian-branch" => cfg.debian_branch = Some(val),
            "debian-tag" => cfg.debian_tag = Some(val),
            "upstream-branch" => cfg.upstream_branch = Some(val),
            "upstream-tag" => cfg.upstream_tag = Some(val),
            "pristine-tar" => cfg.pristine_tar = Some(is_truthy(&val)),
            "sign-tags" => cfg.sign_tags = Some(is_truthy(&val)),
            "upstream-vcs-tag" => cfg.upstream_vcs_tag = Some(val),
            _ => {}
        }
    }
    if import_orig_vcs_tag.is_some() {
        cfg.upstream_vcs_tag = import_orig_vcs_tag;
    }
    cfg
}

/// The `key` of a config line (`key = value`), or `None` for blanks,
/// comments, and section headers.
fn key_of(line: &str) -> Option<&str> {
    let t = line.trim_start();
    if t.starts_with('#') || t.starts_with(';') {
        return None;
    }
    t.split_once('=').map(|(k, _)| k.trim())
}

/// Return `text` with `key` set to `value`, preserving all other
/// lines, comments, and formatting. If the key is already present its
/// value is rewritten in place (keeping its indentation). Otherwise it
/// is inserted right after the `after` key's line when given and
/// present (so e.g. `debian-tag` sits under `debian-branch`), else
/// appended at the end. Used to set a new PPA branch's `debian-branch`
/// (point it at itself) and `debian-tag` (the `ubuntu/%(version)s`
/// tag format).
pub fn set_key(text: &str, key: &str, value: &str, after: Option<&str>) -> String {
    let exists = text.lines().any(|l| key_of(l) == Some(key));
    let mut out: Vec<String> = Vec::with_capacity(text.lines().count() + 1);
    let mut done = false;
    for raw in text.lines() {
        let this_key = key_of(raw);
        let indent = &raw[..raw.len() - raw.trim_start().len()];
        if exists {
            // Rewrite the existing line in place.
            if !done && this_key == Some(key) {
                out.push(format!("{indent}{key} = {value}"));
                done = true;
                continue;
            }
        }
        out.push(raw.to_string());
        // Insert a brand-new key right after its anchor line.
        if !exists && !done && after.is_some() && this_key == after {
            out.push(format!("{indent}{key} = {value}"));
            done = true;
        }
    }
    if !done {
        out.push(format!("{key} = {value}"));
    }
    let mut result = out.join("\n");
    if text.ends_with('\n') {
        result.push('\n');
    }
    result
}

/// Build a fresh `debian/gbp.conf` for a rebuild branch that has none.
///
/// A package whose maintainer isn't the person doing the rebuild often
/// has no `debian/gbp.conf` on its Debian branch (kept clean so it can be
/// contributed upstream). The rebuild branch still needs one so `gbp dch`
/// / `gbp tag` operate on *this* branch: `debian-branch` points at the
/// branch itself and `debian-tag` (when given) uses the branch's
/// namespace format (e.g. `ubuntu/%(version)s`) — a `debian/*` branch
/// (backports) omits it, since gbp's default `debian/%(version)s` is
/// already right. Kept minimal on purpose — plumbing branches
/// (`upstream-branch`, `pristine-tar`) are left to gbp's defaults /
/// `~/.gbp.conf` rather than guessed here.
pub fn new_config(debian_branch: &str, debian_tag: Option<&str>) -> String {
    match debian_tag {
        Some(tag) => {
            format!("[DEFAULT]\ndebian-branch = {debian_branch}\ndebian-tag = {tag}\n")
        }
        None => format!("[DEFAULT]\ndebian-branch = {debian_branch}\n"),
    }
}

/// A fresh gbp.conf for a repository packaged from upstream's git tags
/// (`dbranch clone`): the Debian branch, upstream's own mainline as
/// `upstream-branch`, the tag format naming upstream's releases, and
/// pristine-tar with `pristine-tar-commit` so `gbp export-orig`
/// records the tarball it generates from the tag.
///
/// `upstream_branch` is written whenever it is known, because gbp
/// defaults to a branch literally called `upstream` and this layout
/// has no reason to create one — upstream's history is the mainline
/// it was cloned from. Without the key, `gbp push` stops at
/// `revision 'refs/heads/upstream' not found`.
pub fn upstream_git_config(
    debian_branch: &str,
    tag_format: &str,
    upstream_branch: Option<&str>,
) -> String {
    let upstream = upstream_branch
        .map(|b| format!("upstream-branch = {b}\n"))
        .unwrap_or_default();
    format!(
        "[DEFAULT]\ndebian-branch = {debian_branch}\n{upstream}upstream-tag = {tag_format}\n\
         pristine-tar = True\npristine-tar-commit = True\n"
    )
}

/// ConfigParser booleans: `1/yes/true/on` are true.
fn is_truthy(val: &str) -> bool {
    matches!(
        val.to_ascii_lowercase().as_str(),
        "1" | "yes" | "true" | "on"
    )
}

/// Read `~/.gbp.conf` (empty config if absent/unreadable).
pub fn read_home() -> GbpConfig {
    std::env::var_os("HOME")
        .map(|h| Path::new(&h).join(".gbp.conf"))
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|t| parse(&t))
        .unwrap_or_default()
}

/// Read `<repo>/debian/gbp.conf` (empty config if absent/unreadable).
pub fn read_repo(repo: &Path) -> GbpConfig {
    std::fs::read_to_string(repo.join("debian/gbp.conf"))
        .ok()
        .map(|t| parse(&t))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upstream_vcs_tag_is_read_from_import_origs_section_over_default() {
        // distribution-gpg-keys' debian/gbp.conf (2026-12-23).
        let text = "[DEFAULT]\nsign-tags = True\npristine-tar = True\n\
                    debian-branch = debian/latest\nupstream-branch = upstream\n\n\
                    [import-orig]\nupstream-vcs-tag = distribution-gpg-keys-%(version)s-1\n\n\
                    [dch]\ngit-log = --first-parent\n";
        let cfg = parse(text);
        assert_eq!(
            cfg.upstream_vcs_tag.as_deref(),
            Some("distribution-gpg-keys-%(version)s-1")
        );
        // Other sections' keys stay out of the DEFAULT settings.
        assert_eq!(cfg.debian_branch.as_deref(), Some("debian/latest"));
        let both = "[DEFAULT]\nupstream-vcs-tag = v%(version)s\n[git-import-orig]\n\
                    upstream-vcs-tag = release-%(version)s\n";
        assert_eq!(
            parse(both).upstream_vcs_tag.as_deref(),
            Some("release-%(version)s")
        );
        let default_only = "[DEFAULT]\nupstream-vcs-tag = v%(version)s\n[buildpackage]\n\
                            upstream-vcs-tag = ignored\n";
        assert_eq!(
            parse(default_only).upstream_vcs_tag.as_deref(),
            Some("v%(version)s")
        );
        assert_eq!(parse("[DEFAULT]\n").upstream_vcs_tag, None);
        // Set to nothing in [import-orig]: off, even over another file.
        let off = parse(
            "[DEFAULT]\nupstream-vcs-tag = v%(version)s\n[import-orig]\nupstream-vcs-tag =\n",
        );
        assert_eq!(off.upstream_vcs_tag_format(), None);
        let home = parse("[DEFAULT]\nupstream-vcs-tag = v%(version)s\n");
        assert_eq!(home.upstream_vcs_tag_format(), Some("v%(version)s"));
        assert_eq!(off.or(home).upstream_vcs_tag_format(), None);
    }

    #[test]
    fn version_to_tag_matches_gbps_doctests() {
        // gbp/deb/git.py and gbp/pkg/pkgpolicy.py, 0.9.43.
        assert_eq!(
            version_to_tag("debian/%(version)s", "0:0~0"),
            "debian/0%0_0"
        );
        assert_eq!(
            version_to_tag("libfoo-%(hversion)s", "1.8.1"),
            "libfoo-1-8-1"
        );
        assert_eq!(version_to_tag("v%(version%.%_)s", "1.2.3"), "v1_2_3");
        assert_eq!(version_to_tag(r"%(version%-%\%)s", "0-1.2.3"), "0%1.2.3");
        assert_eq!(sanitize_version("0.0.0"), "0.0.0");
        assert_eq!(sanitize_version("0.0~0"), "0.0_0");
        assert_eq!(sanitize_version("0:0.0"), "0%0.0");
        assert_eq!(sanitize_version("0%0~0"), "0%0_0");
        assert_eq!(sanitize_version("0....0"), "0.#.#.#.0");
        assert_eq!(sanitize_version("0.lock"), "0.#lock");
    }

    #[test]
    fn version_to_tag_handles_the_formats_in_use() {
        assert_eq!(
            version_to_tag("debian/%(version)s", "1.25-1.1"),
            "debian/1.25-1.1"
        );
        assert_eq!(version_to_tag("%(version)s", "0.4.0"), "0.4.0");
        assert_eq!(version_to_tag("v%(version)s", "1.0~rc1"), "v1.0_rc1");
        assert_eq!(
            version_to_tag("ubuntu/%(version)s", "1.0-1~ppa1"),
            "ubuntu/1.0-1_ppa1"
        );
        assert_eq!(version_to_tag("100%% %(version)s", "1"), "100% 1");
        // Only the last character of a longer replacement, as in gbp.
        assert_eq!(version_to_tag("v%(version%.%xy)s", "1.2"), "v1y2");
        // Not a mangle: left for the plain substitution.
        assert_eq!(version_to_tag("%(version%.%)s", "1.2"), "%(version%.%)s");
    }

    #[test]
    fn the_tag_and_branch_keys_fall_back_to_gbps_defaults() {
        let cfg = GbpConfig::default();
        assert_eq!(cfg.debian_tag_format(), "debian/%(version)s");
        assert_eq!(cfg.upstream_tag_format(), "upstream/%(version)s");
        assert_eq!(cfg.upstream_branch_name(), "upstream");
        let cfg =
            parse("[DEFAULT]\ndebian-tag = ubuntu/%(version)s\nupstream-tag = v%(version)s\n");
        assert_eq!(cfg.debian_tag_format(), "ubuntu/%(version)s");
        assert_eq!(cfg.upstream_tag_format(), "v%(version)s");
        let home = parse("[DEFAULT]\ndebian-tag = home/%(version)s\n");
        assert_eq!(
            GbpConfig::default().or(home).debian_tag_format(),
            "home/%(version)s"
        );
    }

    #[test]
    fn parse_reads_default_section_keys() {
        // The shape of a real ~/.gbp.conf.
        let cfg = parse(
            "\
[DEFAULT]
# debian-branch = main
debian-branch = debian/unstable
upstream-branch = upstream/latest
pristine-tar = True
[buildpackage]
[import-orig]
",
        );
        assert_eq!(cfg.debian_branch.as_deref(), Some("debian/unstable"));
        assert_eq!(cfg.upstream_branch.as_deref(), Some("upstream/latest"));
        assert_eq!(cfg.pristine_tar, Some(true));
    }

    #[test]
    fn parse_handles_a_repo_gbp_conf() {
        // damo's per-branch debian/gbp.conf (debian-branch is the
        // branch itself — not a usable merge source).
        let cfg = parse(
            "\
pristine-tar = True
debian-branch = noble
upstream-branch = upstream
",
        );
        assert_eq!(cfg.debian_branch.as_deref(), Some("noble"));
        assert_eq!(cfg.upstream_branch.as_deref(), Some("upstream"));
        assert_eq!(cfg.pristine_tar, Some(true));
    }

    #[test]
    fn parse_ignores_non_default_sections() {
        let cfg = parse("[buildpackage]\nupstream-branch = wrong\n");
        assert_eq!(cfg.upstream_branch, None);
    }

    #[test]
    fn set_key_rewrites_in_place() {
        let text = "[DEFAULT]\npristine-tar = True\ndebian-branch = debian/unstable\nupstream-branch = upstream\n";
        let out = set_key(text, "debian-branch", "ubuntu/questing", None);
        assert_eq!(
            out,
            "[DEFAULT]\npristine-tar = True\ndebian-branch = ubuntu/questing\nupstream-branch = upstream\n"
        );
        // Idempotent.
        assert_eq!(set_key(&out, "debian-branch", "ubuntu/questing", None), out);
        // Comments are not mistaken for the key.
        assert_eq!(
            parse(&out).debian_branch.as_deref(),
            Some("ubuntu/questing")
        );
    }

    #[test]
    fn set_key_inserts_after_anchor() {
        // debian-tag lands right under debian-branch, not at the end.
        let text = "[DEFAULT]\npristine-tar = True\ndebian-branch = ubuntu/questing\nupstream-branch = upstream\n";
        let out = set_key(
            text,
            "debian-tag",
            "ubuntu/%(version)s",
            Some("debian-branch"),
        );
        assert_eq!(
            out,
            "[DEFAULT]\npristine-tar = True\ndebian-branch = ubuntu/questing\ndebian-tag = ubuntu/%(version)s\nupstream-branch = upstream\n"
        );
        // Idempotent (already present → rewritten in place, not added).
        assert_eq!(
            set_key(
                &out,
                "debian-tag",
                "ubuntu/%(version)s",
                Some("debian-branch")
            ),
            out
        );
    }

    #[test]
    fn new_config_is_minimal_and_parses_back() {
        let text = new_config("ubuntu/resolute", Some("ubuntu/%(version)s"));
        assert_eq!(
            text,
            "[DEFAULT]\ndebian-branch = ubuntu/resolute\ndebian-tag = ubuntu/%(version)s\n"
        );
        let cfg = parse(&text);
        assert_eq!(cfg.debian_branch.as_deref(), Some("ubuntu/resolute"));
        // Plumbing keys are intentionally left to gbp's defaults.
        assert_eq!(cfg.upstream_branch, None);
        assert_eq!(cfg.pristine_tar, None);
    }

    #[test]
    fn upstream_git_config_names_upstreams_mainline() {
        // gbp's default upstream-branch is a branch called `upstream`,
        // which this layout never creates; without the key `gbp push`
        // dies on refs/heads/upstream.
        let text = upstream_git_config("debian/latest", "%(version)s", Some("main"));
        let cfg = parse(&text);
        assert_eq!(cfg.upstream_branch.as_deref(), Some("main"));
        assert_eq!(cfg.debian_branch.as_deref(), Some("debian/latest"));
        assert_eq!(cfg.upstream_tag.as_deref(), Some("%(version)s"));

        // master is as common as main, so the name is read, not assumed.
        let text = upstream_git_config("debian/latest", "v%(version)s", Some("master"));
        assert_eq!(parse(&text).upstream_branch.as_deref(), Some("master"));
    }

    #[test]
    fn upstream_git_config_omits_an_unknown_mainline() {
        // A remote with no recorded HEAD: say nothing rather than guess,
        // so gbp's own default stands and the gap is visible.
        let text = upstream_git_config("debian/latest", "%(version)s", None);
        assert!(!text.contains("upstream-branch"));
        assert_eq!(parse(&text).upstream_branch, None);
    }

    #[test]
    fn new_config_without_tag_sets_branch_only() {
        // A backports branch keeps gbp's default debian/%(version)s tag.
        let text = new_config("debian/trixie-backports", None);
        assert_eq!(text, "[DEFAULT]\ndebian-branch = debian/trixie-backports\n");
        assert!(!text.contains("debian-tag"));
    }

    #[test]
    fn set_key_appends_when_anchor_absent() {
        // No anchor present → fall back to appending at the end.
        let out = set_key(
            "pristine-tar = True\n",
            "debian-tag",
            "ubuntu/%(version)s",
            Some("debian-branch"),
        );
        assert_eq!(
            out,
            "pristine-tar = True\ndebian-tag = ubuntu/%(version)s\n"
        );
    }
}
