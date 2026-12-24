---
title: "Opal v0.6.0"
description: "opal install no longer waits for one step to finish before starting the next. Installs of a Next.js app take from a third to nearly three quarters less time than in 0.5.0, and only the builds for your C library are installed. opal.lock changes format."
date: 2026-12-24T00:10:14Z
release: "https://github.com/saintparish4/opal/releases/tag/v0.6.0"
lede: "This release is about how long `opal install` takes. It changes the `opal.lock` format, so read what that means before you upgrade a project you share."
summary: "A reinstall of a Next.js app went from 1.8 s to 0.5 s, and a first install from 8.4 s to 4.8 s. `opal.lock` is version 4: every lockfile 0.5.0 wrote still works, but 0.5.0 can't read the new ones."
commands:
  - title: "To install Opal"
    id: post-install
    command: "curl -fsSL https://opalx.dev/install.sh | bash"
  - title: "To upgrade Opal"
    id: post-upgrade
    command: "opal upgrade"
---

## Breaking: `opal.lock` is version 4 {#breaking}

The lockfile now records which C library each package is built for, beside its OS and CPU.

- **No lockfile written by 0.5.0 is refused.** `opal install --frozen-lockfile` installs from one as 0.5.0 did, and leaves it alone.
- **The next plain `opal install` rewrites it** and changes nothing else in it. Commit that.
- **Opal 0.5.0 and earlier can't read version 4.** Upgrade everyone who shares a project together, CI included.

## Only the builds for your machine {#libc}

A native package publishes one Linux build for glibc and one for musl, and Opal installed both. On a Next.js app that was six packages and 129 MB more than npm, pnpm and bun install. Opal now installs the one your Node uses.

## How fast it is {#speed}

A Next.js 16.3.2 app, on a cloud server with 8 vCPU and a fast disk, medians of five. This is 0.6.0's release candidate, which differs from it only in the version number.

| | 0.5.0 | 0.6.0 |
|---|---|---|
| First install | 8.41 s | 4.81 s |
| CI install (a lockfile, nothing cached) | 6.46 s | 4.34 s |
| Reinstall, everything cached | 1.80 s | 0.50 s |

The slower the disk, the more it gains: on a server where 0.5.0 took 10.5 s for a first install, 0.6.0 takes 2.3 s.

Against the others, on the same server in a separate run:

| | Opal | npm | pnpm | bun |
|---|---|---|---|---|
| First install | 4.97 s | 21.08 s | 3.63 s | 2.97 s |
| CI install | 3.95 s | 9.41 s | 3.37 s | 2.22 s |
| Reinstall | 0.52 s | 9.69 s | 0.68 s | 0.60 s |

Which tool reinstalls fastest depends on the machine: on another server bun took 0.14 s and Opal 0.19 s.

Two of the six targets for this release were missed: a first install within 1.5 times bun's, which is 1.67 times, and a CI install in 1.8 s. Everything else, with the ranges and raw samples, is in the [benchmark notes](https://github.com/saintparish4/opal/blob/master/benchmarks/BENCHMARKS.md#results-2026-12-23-opal-060-rc1).

## Where the time went {#changed}

- **Dependencies are looked up as they are found.** Opal fetched one level of the tree, waited for its slowest answer, and only then knew what to ask for next. The versions it picks are the same.
- **Packages are stored while others download**, and a large one is unpacked while it arrives. None of its files enter the store before all of it has been checked.
- **One sync for many packages.** Every stored file was synced to disk, read back, and its folder synced after it: 44,000 syncs for a Next.js app.
- **A reinstall no longer reads 190 MB of metadata** to find out which packages are deprecated.
- **64 requests at a time**, up from 16.
- **The download is a third smaller**, where there is `xz` to unpack it.

## Still crash-safe {#crash-safety}

The sync change is the riskiest in this release, so it was tested the hardest. The published candidate was killed 131 times in the middle of installing express and a Next.js app from the real registry, on a server with a slow disk. Running `opal install` again gave the same lockfile and the same `node_modules` in all 100 trials.

What Opal promises about a power cut is now written down, and is slightly smaller: a file in the store is whole, as before, but the last packages stored may be missing, and are downloaded again. That follows from the order files are written in. No power-cut test has been run.

## Fixed {#fixed}

- A damaged entry in the package metadata cache is noticed and fetched again. It used to fail every `opal add` that needed the package until the cache was deleted.
- What a killed install was in the middle of storing is removed by the next install, instead of staying in the cache until `opal cache gc`.

**Full Changelog**: [https://github.com/saintparish4/opal/compare/v0.5.0...v0.6.0](https://github.com/saintparish4/opal/compare/v0.5.0...v0.6.0)
