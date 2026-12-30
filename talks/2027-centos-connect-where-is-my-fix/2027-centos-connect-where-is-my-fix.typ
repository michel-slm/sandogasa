// SPDX-License-Identifier: Apache-2.0 OR MIT
//
// CentOS Connect, 2027-01-29, 15:45 (20 min + 5 min questions). Build with:
//   typst compile 2027-centos-connect-where-is-my-fix.typ
// Sources, per-slide notes, likely questions and what to recheck before
// the talk: NOTES.md. Slides marked TODO still need input.

#import "@preview/diatypst:0.9.1": *

#show: slides.with(
  title: "Where's my fix?",
  subtitle: "Making in-flight CentOS Stream fixes visible",
  date: "2027.01.29",
  authors: ("Michel Lind"),
  ratio: 16 / 9,
  layout: "medium",
  title-color: rgb("#a14f8c"),
  toc: false,
  count: "number",
  footer-title: "Where's my fix?",
  footer-subtitle: "CentOS Connect 2027",
)
#set text(size: 1.15em)
#show table: set text(size: 0.9em)
#show raw.where(block: true): set text(size: 0.74em)

#let yes = text(fill: rgb("#4a4ab8"))[yes]
#let no = text(fill: rgb("#c98500"))[no]
#let note(body) = text(size: 0.75em, fill: luma(90), body)
#let todo(body) = block(
  fill: rgb("#fff4d6"), inset: 6pt, radius: 3pt, width: 100%,
  text(size: 0.8em)[*TODO:* #body],
)

== Who I am, and why I ask

- I work at *Meta*, where we run CentOS Stream in production
- When a security fix is public but not yet in Stream, we need to know
  *when it will land*, and we need a way to get it sooner
- One way: the *CentOS Proposed Updates SIG*
  - ships fixes to Stream users while they wait for the Stream build
  - retires its build once Stream has the fix
- Both halves need the same answer: *where is Stream's fix right now?*

== Why it matters
// el-security-comparison 84d3264, FINDINGS.md "Stream releases from
// published images and Meta's composes". Refresh with the FRCL numbers.

#v(1em)
#align(center, text(size: 1.6em)[
  *70%* of 2026's Important and Critical fixes reached \
  Stream's mirrors *a day or more after RHEL*
])
#v(1em)

- Median: a week after RHEL
- The numbers, and how we got them: *FRCL talk*, January 2027
  #todo[link to the FRCL slides once published]

#note[741 fixes we could find in Stream. Release dates are worked out from
published images and old composes, not announced.]

== Following one fix: rsync, CVE-2026-119741
// el-security-comparison BACKGROUND.md Case 1 and "Update 2026-12-26"

#text(size: 0.82em, table(
  columns: (auto, 1fr, auto),
  inset: (x: 5pt, y: 3.2pt),
  align: (left, left, left),
  [*2026*], [*Step*], [*Could a user tell?*],
  [10-20], [Fixed upstream], yes,
  [11-03], [CVE public], yes,
  [11-03], [RHEL issue filed (estimated)], [#no, restricted],
  [11-09], [SIG opens Stream MRs, builds the fix], yes,
  [11-12], [Red Hat opens its own MRs], [only by finding them],
  [11-13], [SIG's MRs closed; SIG builds released], [#no link to Red Hat's fix],
  [11-18], [Red Hat's fix merged, rebuilt], [only in dist-git and Koji],
  [11-19], [SIG asks on its MR], [#yes, the reply links the fix],
  [11-23], [RHEL 10 advisory], yes,
  [11-25], [Stream build signed], [only in Koji],
  [11-30], [In a released compose; on mirrors 12-01], [#yes, nothing announces it],
))

#note[Stream 10. Stream 9 differs by a day or two.]

== Where to look

#table(
  columns: (auto, 1fr, 1fr),
  inset: 5pt,
  align: left,
  [*Source*], [*Shows*], [*Doesn't show*],
  [GitLab, Stream dist-git], [MRs, commits, the RHEL issue key], [which MR replaces which],
  [Stream Koji], [builds, tags, signing], [which CVE a build fixes],
  [RHEL Jira], [issue keys], [security issues: restricted],
  [Red Hat security data], [RHEL advisories], [anything about Stream],
  [Composes], [package lists, daily], [which composes were released],
)

Each has a piece; *none links to the next*.

#note[Old composes: kept about 15 days on CentOS's server, and since 2021 on
#link("https://mirror.facebook.net/centos-composes/")[Meta's mirror].]

== cpu-sig-tracker: `status` and `ping`

Part of #link("https://github.com/slopfest/sandogasa")[sandogasa]; one
tracking issue per Proposed Update, in the SIG's GitLab group

- *`status`*: is the change in Stream yet, judged by the patches in
  Stream's package, and what the SIG should do next (keep, untag, retire)
- *`ping`*: which open Stream MRs have gone quiet, and the last reply on
  those that haven't; posts a nudge only when asked
- Both read only public sources: GitLab, Koji, CBS, RHEL Jira

#todo[sample output of `status` and `ping --dry-run` for rsync or git,
from a machine with the SIG inventory]

== cpu-sig-tracker: `timeline`
// cpu-sig-tracker 0.29.2, run 2026-12-29; URL, "filed:" line and the
// stock fix's provenance note left out

```
rsync c10s [security] CVE-2026-119741
    SIG: rsync-3.5.0-2~proposed.el10 built 2026-11-09, in -release 2026-11-13
    stock fix: rsync-3.5.0-4.el10 built 2026-11-18, compose-bound 2026-11-25
    the stock commit names:
      RHEL-300046 (restricted, filed between 2026-11-03 17:21 and 18:58 UTC)
    RHEL: RHSA-2026:102293 2026-11-23
    → covered 12 days; Stream behind RHEL by 2 days
```

- *"Compose-bound"* means signed. Users got the fix in the 2026-11-30
  compose, on the mirrors 12-01: *7 to 8 days* behind RHEL, not 2
- RHEL's issue is restricted; its filing date is estimated from the
  public issues filed just before and after it: 2026-11-03, six days
  before the SIG's fix was filed
- The tool can't see releases: nothing records which composes were released

== Where the tools fall short: git
// cpu-sig-tracker 0.29.1 (before) and 0.29.2 (after), run 2026-12-28
// and 2026-12-29; URL, "filed:" and SIG lines left out, and the four
// restricted RHEL issues (RHEL-302130, -302299, -302321, -313534)
// summarized in one line

*Before* (0.29.1):

```
git c10s [security]
    stock fix: - built -, compose-bound -
    note: no stock fix found: MR not merged, no stock commit names the change
```

- The SIG's MR (git!32) was closed with a link to *git!54*, "update to
  2.56.1"; that commit names no CVE

*After* (0.29.2, which follows the link):

```
git c10s [security]
    stock fix: git-2.56.1-1.el10 built 2026-12-14, compose-bound 2026-12-16
      (built from git!54, linked when git!32 was closed)
    the stock commit names: 4 restricted RHEL issues, filed 2026-11-05 to 11-23
    RHEL: - -
    → covered 33 days
```

== What is missing

- *Which build fixes which CVE*: Stream has no advisories, no updateinfo
  - Matching by CVE number misses fixes whose commit names none
- *Which composes were released, and when*: composes are built daily, and
  released and unreleased ones carry the same metadata
- *What is being worked on*: security issues stay restricted after the
  fix is public
- *Signed builds before release*: downloadable from Koji, if you know the
  build name and key; nothing announces them

#note[As of 2026-12-28, the shadow-utils fix for CVE-2026-150246 was signed
for Stream 10 on 12-21 and Stream 9 on 12-23, and not yet on the mirrors.]

== Four asks

+ *Link the fix* when closing a community merge request it replaces
+ *Open the RHEL issue* once the fix is public in dist-git
+ *Publish an opt-in repository* of Stream builds waiting for a compose
+ *Publish which composes were released*, and when

The first and fourth are small: one comment, and one line per release.

#todo[where each stands after the FRCL discussion]

== Thanks

- *Slides, tools, sources*:
  #link("https://github.com/slopfest/sandogasa")[github.com/slopfest/sandogasa]
  (`talks/`, `tools/cpu-sig-tracker/`)
- *Proposed Updates SIG*:
  #link("https://sigs.centos.org/proposed_updates/")[sigs.centos.org/proposed_updates]
- *Neal Gompa*, for the pointer to old Stream composes
- *Meta's mirror*, for keeping them. Meta is my employer
- Slides made with #link("https://typst.app/universe/package/diatypst")[diatypst]

#note[Slides and tools drafted with Claude Code, reviewed by me.]
