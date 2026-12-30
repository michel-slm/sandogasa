# Where's my fix? Notes

These are the notes for the CentOS Connect 2027 talk, on 2027-01-29 at
15:45: 20 minutes of talk and 5 of questions. The approved title is
"Where's my fix? Making in-flight CentOS Stream fixes visible". The
deck is `2027-centos-connect-where-is-my-fix.typ`. The FRCL presentation
(January 2027) covers the timing data, and this talk points to it.

Ground rules, as decided on 2026-12-26:

- Michel speaks as someone running CentOS Stream in production at Meta.
  The Proposed Updates SIG is one of the ways to get fixes sooner.
- Slides cite components and merge requests, and name no people except
  in the credits.
- Four asks, the same four as the FRCL talk's first, second, third and
  fourth.
- The focus is tooling: what an outsider can see, and what is missing.

The sources are in `michel-slm/el-security-comparison` (private) unless
noted. Cite a commit there, not copied numbers.

## Per slide

1. Title.
2. **Who I am, and why I ask** (1.5 min). Meta runs Stream. The Proposed
   Updates SIG ships fixes ahead of Stream and retires its builds when
   Stream has the fix.
3. **Why it matters** (1 min). The figure comes from 84d3264,
   FINDINGS.md "Stream releases from published images and Meta's
   composes". Replace it with whatever the FRCL deck shows after its
   January refresh, so the two talks agree.
4. **rsync** (4 min). Sources: BACKGROUND.md Case 1 and "Update
   2026-12-26" (50f1da3 and later).
   - The SIG's builds were made on 2026-11-09 and entered -release on
     2026-11-13.
   - Red Hat's MRs were !92 (c10s) and !93 (c9s), and the SIG's were
     !90 and !91.
   - The RHEL issue's filing date is the estimate made by hand on
     2026-11-23; see slide 7.
5. **Where to look** (2 min). Old composes are on
   https://mirror.facebook.net/centos-composes/: Stream 9 since 2021-12
   and Stream 10 since 2024-04. Neal Gompa pointed them out. Nothing in
   them marks which composes were released: released and unreleased
   composes both say `final: true`.
6. **`status` and `ping`** (2 min). Sample output is still TODO. This
   machine has no SIG inventory or cpu-sig-tracker config. Run
   `status` without `--refresh`, which rewrites issues, and run
   `ping --dry-run`.
7. **`timeline`** (2.5 min). The output is from cpu-sig-tracker 0.29.2,
   run on 2026-12-29, with the issue URL, the `filed:` line and the
   stock fix's provenance note left out.
   - "Compose-bound" is the signing date. The 2026-11-30 composes
     carry rsync-3.5.0-4.el10 (from the Meta mirror's package lists),
     and the mirrors had it on 2026-12-01.
   - The filing date of RHEL-300046 is an estimate (sandogasa #184): a
     bracket from the neighboring public Jira keys, not a date. The
     SIG's RHEL issue (RHEL-303721) and MR are from 2026-11-09.
8. **git** (2 min). "Before" is from 0.29.1, run on 2026-12-28;
   "after" from 0.29.2 (sandogasa #423), run on 2026-12-29.
   - git!32 (c10s) was opened on 2026-11-13 and closed on 2026-12-10
     with a link to !54. !54 rebased to 2.56.1 and was merged on
     2026-12-16. The c10s build was signed on 2026-12-16 and was not
     on the mirrors as of 2026-12-26.
   - The slide sums up four restricted RHEL issues in one line:
     RHEL-302130, RHEL-302299 and RHEL-302321 (all estimated
     2026-11-05) and RHEL-313534 (estimated 2026-11-23).
   - "covered 33 days" counts from the SIG build (2026-11-13) to the
     stock build's signing (2026-12-16). 0.29.1 said 12 days, counted
     to the shadowing date.
   - Still open in 0.29.2: `RHEL: - -` for git, although
     RHSA-2026:104819 (RHEL 10, 2026-11-30) fixes CVE-2026-105437.
     Likely cause: the tracking issue names no CVE. Either file it as
     a sandogasa issue or mention it as a second gap.
   - Fixes whose commit names no CVE: nginx-1.26.3-11.el10,
     kernel-5.14.0-716.el9 and kernel-6.12.0-264.el10, found by
     changelog or commit title (ac3e875).
9. **What is missing** (2 min).
   - shadow-utils CVE-2026-150246 is a live example, from BACKGROUND.md
     Case 5 (ac3e875).
   - Signed builds can be fetched before release with
     `koji -p stream download-build --key=8483c65d --arch=x86_64 <nvr>`.
     Their signatures verify.
10. **Four asks** (2 min). Update where each stands after FRCL.
11. **Thanks** (0.5 min).

## Recheck before the talk

- [ ] Slide 3: the figure, after the FRCL refresh
- [ ] Slide 4: rsync dates for Stream 9
- [ ] Slide 6: real `status` and `ping --dry-run` output
- [ ] Slide 7: the #184 line
- [ ] Slide 8: the #423 "after" output, and git's Stream and mirror
      state
- [ ] Slide 9: whether shadow-utils has reached the mirrors, and when
- [ ] Slide 10: where the asks stand after FRCL
- [ ] Slide 3: the link to the FRCL slides
- [ ] Co-presenters (still open)

## Likely questions

- *Why not just use AlmaLinux?* AlmaLinux targets RHEL minor releases.
  Meta builds on Stream because it is where changes land first and
  where Meta can contribute. Taking AlmaLinux's fixes into Proposed
  Updates (sandogasa #233) is one way the two meet.
- *Isn't the restricted Jira a security requirement?* Only until the
  fix is public. Ask 2 is about issues whose fix is already in public
  dist-git.
- *Can't you install from Koji?* Yes, if you know the build name. Ask 3
  would make it a repository you can enable and test.
- *Does the timeline tool need credentials?* `timeline` worked with
  public data on 2026-12-28. Check what `status` and `ping` need before
  answering.
