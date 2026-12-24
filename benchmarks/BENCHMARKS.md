# Benchmarks

Opal against npm, pnpm, yarn, and bun, each installing the same `package.json`. The [README](../README.md#benchmarks) has the headline numbers. This file has the full method, min–max ranges, both machines, and how to reproduce every table. [`opal test`](#opal-test) against Jest, Vitest, bun test and node --test is at the end.

- [Method](#method)
- [Results: 2026-12-23, opal 0.6.0-rc.1](#results-2026-12-23-opal-060-rc1)
- [Results: 2026-12-23, opal 0.5.0](#results-2026-12-23-opal-050)
- [Results: 2026-12-13, opal 0.4.3 on two Linux servers](#results-2026-12-13-opal-043-on-two-linux-servers)
- [Results: 2026-10-06, opal 0.4.0](#results-2026-10-06-opal-040)
- [Pre-release: 2026-10-05, the same source before the tag](#pre-release-2026-10-05-the-same-source-before-the-tag)
- [Preliminary: 2026-10-04, all six scenarios and disk usage](#preliminary-2026-10-04-all-six-scenarios-and-disk-usage)
- [Preliminary: 2026-10-03, unreleased master build](#preliminary-2026-10-03-unreleased-master-build)
- [Results: 2026-09-26, opal 0.3.0](#results-2026-09-26-opal-030)
- [Reproducing](#reproducing)
- [The kill test](#the-kill-test)
- [Syncing the store: before and after](#syncing-the-store-before-and-after)
- [Installing with 0.6.0](#installing-with-060)
- [What the sync costs](#what-the-sync-costs)
- [Concurrent installs on one store](#concurrent-installs-on-one-store)
- [The internal install benchmark](#the-internal-install-benchmark)
  - [Scaling: package count and peak memory](#scaling-package-count-and-peak-memory)
- [Bundling: esbuild's three.js benchmark](#bundling-esbuilds-threejs-benchmark)
- [opal test](#opal-test)
  - [Results: 2026-10-25, `32da493`](#results-2026-10-25-32da493)
- [Budgets](#budgets)
  - [Baseline: 2026-12-21, opal 0.5.0](#baseline-2026-12-21-opal-050)

## Method

The harness is [`compare-pms.py`](./compare-pms.py). It runs six scenarios, each asking a different question:

- **cold**: no lockfile, cache, or `node_modules` (a first install)
- **ci**: a lockfile, but no cache or `node_modules` (a fresh CI runner)
- **warm**: a lockfile and a cache, but no `node_modules` (a reinstall on your machine)
- **ci-cached**: the same state as warm, run with each tool's frozen-lockfile command: `opal install --frozen-lockfile`, `npm ci`, and `--frozen-lockfile` for pnpm, yarn, and bun (a CI runner that restored its cache)
- **noop**: everything already installed
- **add**: one new dependency added to an installed project with each tool's own command: `opal add`, `npm install <pkg>`, `pnpm add`, `yarn add`, and `bun add`. Each round adds a different small package with no dependencies of its own, pinned to one version, so every round pays for metadata and a download it hasn't seen. Before 2026-10-05 the harness wrote the dependency into `package.json` and ran each tool's plain install, because Opal had no `add` command; the 2026-10-04 tables were measured that way.

After the scenarios it measures **disk usage**: the project's `node_modules`, the tool's cache, the two together, and what a second copy of the same project adds on top when it is installed from the same cache. Sizes are blocks on disk with every file counted once however many names it has, which is what hardlinking from a shared store saves.

ci-cached, add, and disk usage were added on 2026-10-04. The tables from that date on have them; the earlier ones have the first four scenarios.

The harness keeps the comparison fair in these ways:

- **Isolation.** Each tool gets its own copy of the project and its own empty cache next to it. Everything sits on one filesystem, so every tool that hardlinks can.
- **Interleaving.** Runs take turns round by round, starting from a different tool each round. A swing in network speed or page-cache state then hits every tool, not just whichever happened to be running.
- **Same work.** Install scripts are off for all five tools, because Opal doesn't run them. npm's and yarn's update checks are off too, since they're a network request that isn't part of installing.
- **Measurement.** Wall time and peak memory (RSS) come from `wait4` on the tool's process. Each number is the median of 3 rounds (cold, ci, add) or 5 (warm, ci-cached, noop).
- **Correctness.** After every run, the installed tree has to pass a `require` check, or the run fails.
- **Launchers.** pnpm is launched as `node <pnpm.mjs>`. pnpm 11 is a single bundle of about 13 MB that Node compiles on every start (about 1.2s here), and the standalone `@pnpm/exe` started even slower. yarn is 1.22.22 (classic) through corepack.

Absolute times move by 2–3× between sessions on the same machine, mostly with the network. Compare tools within one table, not across tables.

The two projects:

- **express**: `{"dependencies": {"express": "^5"}}`, 68 packages.
- **Next.js 16.3.2**: the `package.json` that `create-next-app@16.3.2` writes, inlined in the harness verbatim. Its caret ranges still float, so a later run can resolve newer versions.

## Results: 2026-12-23, opal 0.6.0-rc.1

The `opal-linux-x64` asset of the [v0.6.0-rc.1 pre-release](https://github.com/saintparish4/opal/releases/tag/v0.6.0-rc.1); the SHA-256 of the `opal` inside it is `be4bbec9181b46312b10f0546222fe1d8031690ed3b32b191238d83a80763ad6`. Against npm 12.2.3, pnpm 12.30.1, yarn 1.22.22, bun 1.5.0, with Node 24.19.0. Five rounds of every scenario, and every run passed. These are the numbers the README and the site's charts show.

### Fast disk: Runpod cpu3g, US-MD-1

8 vCPU of an AMD EPYC 7702P, 32 GB RAM, shared host. fsync median 0.12 ms, TCP connect to the registry 2 to 3 ms, no connection of 384 slower than 10 ms.

**Next.js 16.3.2**

| Tool | cold | ci | warm | ci-cached | noop | add | Packages |
|---|---|---|---|---|---|---|---|
| opal 0.6.0-rc.1 | 4.97s (4.45s–5.03s) | 3.95s (3.85s–4.17s) | 518ms (476ms–566ms) | 535ms (493ms–662ms) | 212ms (191ms–230ms) | 493ms (410ms–832ms) | 373 |
| npm 12.2.3 | 21.08s (19.01s–22.38s) | 9.41s (9.27s–10.29s) | 9.69s (8.63s–10.41s) | 9.64s (8.52s–10.23s) | 852ms (758ms–874ms) | 923ms (854ms–1.16s) | 368 |
| pnpm 12.30.1 | 3.63s (3.40s–3.91s) | 3.37s (3.33s–3.49s) | 682ms (617ms–917ms) | 695ms (640ms–810ms) | 42ms (31ms–47ms) | 454ms (389ms–1.25s) | 362 |
| yarn 1.22.22 | 28.62s (24.39s–31.13s) | 19.81s (18.27s–21.90s) | 4.68s (4.35s–5.10s) | 4.42s (4.37s–4.97s) | 422ms (406ms–436ms) | 2.00s (1.93s–2.91s) | 379 |
| bun 1.5.0 | 2.97s (2.89s–3.09s) | 2.22s (2.19s–2.25s) | 598ms (569ms–672ms) | 622ms (554ms–692ms) | 36ms (26ms–36ms) | 108ms (73ms–215ms) | 365 |

| Tool | node_modules | Cache | One project, with its cache | A second copy adds |
|---|---|---|---|---|
| opal 0.6.0-rc.1 | 453.7 MB | 457.6 MB | 462.9 MB | 5.4 MB |
| npm 12.2.3 | 464.9 MB | 108.0 MB | 572.8 MB | 464.9 MB |
| pnpm 12.30.1 | 451.2 MB | 599.7 MB | 603.8 MB | 4.1 MB |
| yarn 1.22.22 | 592.6 MB | 1949.3 MB | 2541.9 MB | 592.6 MB |
| bun 1.5.0 | 463.4 MB | 463.4 MB | 466.4 MB | 3.0 MB |

**express**

| Tool | cold | ci | warm | ci-cached | noop | add | Packages |
|---|---|---|---|---|---|---|---|
| opal 0.6.0-rc.1 | 308ms (259ms–385ms) | 272ms (235ms–275ms) | 36ms (32ms–41ms) | 38ms (33ms–50ms) | 27ms (22ms–33ms) | 89ms (78ms–278ms) | 65 |
| npm 12.2.3 | 1.70s (1.59s–1.90s) | 1.10s (1.05s–1.34s) | 729ms (655ms–850ms) | 731ms (679ms–764ms) | 497ms (446ms–603ms) | 611ms (570ms–749ms) | 65 |
| pnpm 12.30.1 | 403ms (363ms–436ms) | 403ms (350ms–443ms) | 121ms (101ms–152ms) | 118ms (89ms–150ms) | 36ms (26ms–43ms) | 192ms (173ms–222ms) | 65 |
| yarn 1.22.22 | 1.31s (1.28s–1.34s) | 1.09s (1.02s–1.50s) | 542ms (519ms–633ms) | 566ms (533ms–715ms) | 323ms (276ms–395ms) | 633ms (543ms–1.49s) | 65 |
| bun 1.5.0 | 211ms (191ms–281ms) | 153ms (138ms–236ms) | 24ms (23ms–29ms) | 27ms (23ms–28ms) | 11ms (11ms–17ms) | 67ms (52ms–144ms) | 65 |

| Tool | node_modules | Cache | One project, with its cache | A second copy adds |
|---|---|---|---|---|
| opal 0.6.0-rc.1 | 4.0 MB | 4.7 MB | 5.0 MB | 0.3 MB |
| npm 12.2.3 | 3.9 MB | 1.2 MB | 5.2 MB | 3.9 MB |
| pnpm 12.30.1 | 3.8 MB | 6.4 MB | 6.6 MB | 0.1 MB |
| yarn 1.22.22 | 3.9 MB | 5.5 MB | 9.4 MB | 3.9 MB |
| bun 1.5.0 | 3.9 MB | 3.9 MB | 4.0 MB | 0.1 MB |

**The same, with the project and the cache in memory** (`/dev/shm`), where waiting for the disk costs nothing. No yarn, whose cache needs more room than there is.

Next.js 16.3.2:

| Tool | cold | ci | warm | ci-cached | noop | add | Packages |
|---|---|---|---|---|---|---|---|
| opal 0.6.0-rc.1 | 2.39s (2.31s–2.48s) | 1.82s (1.70s–1.96s) | 299ms (286ms–322ms) | 308ms (288ms–368ms) | 182ms (173ms–206ms) | 484ms (335ms–854ms) | 373 |
| npm 12.2.3 | 21.80s (19.54s–22.48s) | 10.65s (9.37s–11.16s) | 8.75s (8.69s–9.07s) | 8.89s (7.77s–9.15s) | 750ms (724ms–778ms) | 917ms (861ms–1.37s) | 368 |
| pnpm 12.30.1 | 2.97s (2.70s–3.10s) | 2.90s (2.84s–3.26s) | 331ms (313ms–410ms) | 381ms (314ms–395ms) | 32ms (31ms–37ms) | 416ms (333ms–1.32s) | 362 |
| bun 1.5.0 | 1.79s (1.63s–1.84s) | 1.37s (1.28s–1.47s) | 290ms (276ms–326ms) | 305ms (283ms–326ms) | 31ms (21ms–32ms) | 67ms (62ms–144ms) | 365 |

express:

| Tool | cold | ci | warm | ci-cached | noop | add | Packages |
|---|---|---|---|---|---|---|---|
| opal 0.6.0-rc.1 | 210ms (192ms–263ms) | 187ms (141ms–277ms) | 27ms (26ms–32ms) | 26ms (21ms–32ms) | 26ms (21ms–27ms) | 77ms (67ms–258ms) | 65 |
| npm 12.2.3 | 1.50s (1.44s–1.79s) | 1.05s (953ms–1.06s) | 682ms (660ms–744ms) | 660ms (639ms–790ms) | 462ms (453ms–502ms) | 592ms (568ms–757ms) | 65 |
| pnpm 12.30.1 | 366ms (329ms–427ms) | 377ms (316ms–414ms) | 94ms (73ms–109ms) | 88ms (77ms–99ms) | 31ms (26ms–42ms) | 191ms (158ms–240ms) | 65 |
| bun 1.5.0 | 238ms (209ms–318ms) | 178ms (163ms–240ms) | 13ms (12ms–16ms) | 16ms (14ms–22ms) | 11ms (11ms–11ms) | 67ms (62ms–128ms) | 65 |

**Next.js 16.3.2 against 0.5.0**, taking turns on the disk, five rounds, timed with GNU time:

| Scenario | 0.5.0 | 0.6.0-rc.1 |
|---|---|---|
| cold | 8.41s (8.00–8.67) | 4.81s (4.79–4.98) |
| ci | 6.46s (6.31–6.63) | 4.34s (4.13–4.37) |
| warm | 1.80s (1.66–1.91) | 0.50s (0.47–0.53) |

**Vite's React starter** (`create-vite`'s `react` template), seven rounds, timed with GNU time:

| Where | Scenario | opal 0.6.0-rc.1 | bun 1.5.0 |
|---|---|---|---|
| disk | cold | 0.53s (0.48–0.62) | 0.43s (0.38–0.58) |
| | ci | 0.26s (0.25–0.34) | 0.18s (0.15–0.33) |
| memory | cold | 0.50s (0.46–0.66) | 0.41s (0.39–0.52) |
| | ci | 0.26s (0.23–0.46) | 0.19s (0.16–0.36) |

**Peak memory of a cold install**, three rounds, by GNU time:

| Tool | express | Next.js |
|---|---|---|
| opal 0.6.0-rc.1 | 39 MB (39–43) | 630 MB (623–630) |
| npm 12.2.3 | 134 MB (131–135) | 487 MB (464–504) |
| pnpm 12.30.1 | 213 MB (193–213) | 984 MB (972–997) |
| yarn 1.22.22 | 121 MB (117–121) | 655 MB (633–658) |
| bun 1.5.0 | 22 MB (21–23) | 282 MB (251–288) |

Raw samples: [`results/next-20261223-215948.json`](./results/next-20261223-215948.json), [`results/express-20261223-214341.json`](./results/express-20261223-214341.json); in memory, [`results/next-20261223-220749.json`](./results/next-20261223-220749.json), [`results/express-20261223-220046.json`](./results/express-20261223-220046.json).

### Slow disk: Runpod cpu5c, EUR-IS-1

8 vCPU of an AMD EPYC 4564P, 16 GB RAM. fsync median 1.44 ms, TCP connect to the registry 22 ms. The 32-thread host had a load of about 30 throughout. The network was dropping packets: checked after the run, 35 connections of 576 took a second or more. Both show in the ranges, and express, which is mostly round trips, says more about the network than about any tool: bun's five ci installs took between 172ms and 1.13s.

**Next.js 16.3.2**

| Tool | cold | ci | warm | ci-cached | noop | add | Packages |
|---|---|---|---|---|---|---|---|
| opal 0.6.0-rc.1 | 2.79s (2.59s–4.18s) | 2.57s (2.05s–3.08s) | 227ms (211ms–261ms) | 266ms (257ms–279ms) | 105ms (102ms–109ms) | 316ms (292ms–1.73s) | 373 |
| npm 12.2.3 | 15.64s (13.67s–16.84s) | 5.15s (5.00s–6.03s) | 4.17s (3.50s–4.22s) | 4.17s (4.11s–4.27s) | 380ms (375ms–405ms) | 526ms (501ms–749ms) | 368 |
| pnpm 12.30.1 | 2.37s (2.21s–15.11s) | 2.35s (1.78s–6.33s) | 413ms (318ms–497ms) | 435ms (382ms–519ms) | 15ms (15ms–16ms) | 403ms (317ms–2.01s) | 362 |
| yarn 1.22.22 | 16.69s (15.44s–20.31s) | 11.00s (10.40s–11.19s) | 2.08s (1.82s–2.36s) | 2.38s (2.30s–2.42s) | 208ms (203ms–208ms) | 1.01s (992ms–1.80s) | 379 |
| bun 1.5.0 | 2.69s (1.90s–4.03s) | 1.61s (1.48s–3.99s) | 312ms (268ms–349ms) | 334ms (312ms–350ms) | 15ms (15ms–15ms) | 127ms (127ms–223ms) | 365 |

**express**

| Tool | cold | ci | warm | ci-cached | noop | add | Packages |
|---|---|---|---|---|---|---|---|
| opal 0.6.0-rc.1 | 940ms (703ms–2.59s) | 1.17s (441ms–2.43s) | 16ms (15ms–21ms) | 21ms (16ms–21ms) | 10ms (10ms–15ms) | 218ms (142ms–1.40s) | 65 |
| npm 12.2.3 | 1.89s (1.51s–2.57s) | 766ms (527ms–998ms) | 319ms (319ms–345ms) | 355ms (345ms–360ms) | 238ms (238ms–243ms) | 521ms (390ms–648ms) | 65 |
| pnpm 12.30.1 | 587ms (498ms–956ms) | 672ms (552ms–878ms) | 54ms (46ms–82ms) | 57ms (53ms–62ms) | 16ms (15ms–16ms) | 234ms (229ms–329ms) | 65 |
| yarn 1.22.22 | 1.47s (1.15s–1.93s) | 805ms (745ms–974ms) | 234ms (233ms–258ms) | 260ms (251ms–264ms) | 142ms (142ms–147ms) | 380ms (362ms–912ms) | 65 |
| bun 1.5.0 | 602ms (373ms–805ms) | 602ms (172ms–1.13s) | 10ms (10ms–11ms) | 11ms (10ms–15ms) | 5ms (5ms–5ms) | 117ms (116ms–208ms) | 65 |

Raw samples: [`results/next-20261223-212243.json`](./results/next-20261223-212243.json), [`results/express-20261223-211307.json`](./results/express-20261223-211307.json).

A third machine, in the same data centre, was given up on. Its network was worse: an express install took from 4 to 24 seconds with bun and from 6 to 14 with opal, and a check of its connections didn't finish. The run was stopped during the Next.js cold installs and nothing from it is published. Opal's median was the slowest of the five for an express ci install there, 9.62s against bun's 3.88s and pnpm's 1.10s. Why it does worse than they do on a network that loses packets hasn't been looked into.

### Against the targets for 0.6.0

The targets were set against bun on the Xeon machine [below](#results-2026-12-13-opal-043-on-two-linux-servers), which is no longer available. These are the same comparisons on the Maryland machine, whose processor is slower: bun's Next.js ci install takes 2.22s here and took 762ms there.

| Target | On the disk | In memory |
|---|---|---|
| Next.js cold within 1.5× of bun | **1.67×: missed** | 1.34×: met |
| Next.js warm within 1.5× of bun | 0.87×: met | 1.03×: met |
| React cold within 1.5× of bun, about 0.5s | 1.23×, 0.53s: met | 1.22×, 0.50s: met |
| Next.js ci at or under 1.8s | **3.95s: missed** | **1.82s: missed** |
| Next.js cold on a pod disk at or under 5s | 4.97s, and 2.79s on the slow disk: met | |
| Kill test passes as before | [100 of 100](#the-kill-test): met | |

### What these show

- **Faster than npm in every scenario but one**, by 1.7× or more on the Next.js app. The one is express ci on the slow disk, 1.17s against 766ms, on the network that was losing packets. The ranges of `add` overlap there too.
- **A Next.js reinstall is faster than bun's on both disks**, 518ms against 598ms and 227ms against 312ms, and level with it in memory. On the machine under [Installing with 0.6.0](#installing-with-060) bun was ahead, 139ms against 191ms.
- **bun is ahead in everything else** on the disks, and pnpm 12 on the Next.js app in all but the reinstalls, and `add` on the slow disk. bun's lead on a first install and in ci is 1.7× and 1.8× on the disk and 1.3× in memory.
- **A no-op is 5.9× slower than bun's** on the Next.js app, on the disk and in memory alike, so the disk isn't why.

## Results: 2026-12-23, opal 0.5.0

Tool versions: opal 0.5.0, npm 12.2.3, pnpm 12.30.1, yarn 1.22.22, bun 1.5.0, Node 24.19.0: the newest of each that day. Opal is the `opal-linux-x64` asset from the [v0.5.0 release](https://github.com/saintparish4/opal/releases/tag/v0.5.0); the SHA-256 of the `opal` inside it is `876d77144072d2ce9e719ffe277994a8e8100a1c08bf8c9341d5ef4e9e7ac056`. pnpm 12 is a native binary and was run as one, where the tables below ran pnpm 11 through Node.

Laptop: AMD Ryzen 5 5625U (WSL limited to 8 of 12 threads), 16 GB RAM, Linux under WSL2, on mains power. Every scenario ran five times, and all 300 runs passed. Raw samples: [`results/express-20261223-124749.json`](./results/express-20261223-124749.json), [`results/next-20261223-131608.json`](./results/next-20261223-131608.json).

**express** (65 packages)

| Tool | cold | ci | warm | ci-cached | noop | add |
|---|---|---|---|---|---|---|
| opal 0.5.0 | 940ms (847ms–1.15s) | 474ms (429ms–526ms) | 77ms (77ms–82ms) | 82ms (77ms–93ms) | 16ms (16ms–16ms) | 174ms (153ms–587ms) |
| npm 12.2.3 | 1.59s (1.50s–2.17s) | 904ms (883ms–1.12s) | 576ms (551ms–718ms) | 566ms (551ms–761ms) | 338ms (332ms–419ms) | 495ms (474ms–852ms) |
| pnpm 12.30.1 | 656ms (561ms–1.02s) | 596ms (522ms–743ms) | 91ms (82ms–117ms) | 93ms (88ms–107ms) | 21ms (16ms–21ms) | 205ms (200ms–286ms) |
| yarn 1.22.22 | 1.40s (1.36s–2.05s) | 1.12s (1.06s–1.16s) | 467ms (449ms–482ms) | 465ms (439ms–545ms) | 215ms (215ms–230ms) | 556ms (521ms–1.03s) |
| bun 1.5.0 | 359ms (330ms–710ms) | 159ms (154ms–175ms) | 36ms (35ms–36ms) | 36ms (32ms–43ms) | 6ms (6ms–6ms) | 92ms (87ms–221ms) |

| Tool | node_modules | Cache | One project, with its cache | A second copy adds |
|---|---|---|---|---|
| opal 0.5.0 | 4.4 MB | 7.7 MB | 8.4 MB | 0.7 MB |
| npm 12.2.3 | 4.4 MB | 2.2 MB | 6.5 MB | 4.4 MB |
| pnpm 12.30.1 | 4.8 MB | 6.8 MB | 7.9 MB | 1.1 MB |
| yarn 1.22.22 | 4.3 MB | 6.4 MB | 10.7 MB | 4.3 MB |
| bun 1.5.0 | 4.3 MB | 4.8 MB | 5.3 MB | 0.5 MB |

**Next.js 16.3.2** (362–379 packages, depending on the tool)

| Tool | cold | ci | warm | ci-cached | noop | add |
|---|---|---|---|---|---|---|
| opal 0.5.0 | 26.32s (24.30s–29.47s) | 19.49s (18.85s–20.97s) | 1.32s (1.19s–2.61s) | 1.19s (1.07s–1.39s) | 98ms (92ms–118ms) | 561ms (515ms–10.07s) |
| npm 12.2.3 | 28.84s (27.12s–32.92s) | 14.58s (13.78s–15.72s) | 12.04s (11.12s–12.19s) | 10.89s (10.31s–12.12s) | 556ms (529ms–586ms) | 682ms (662ms–964ms) |
| pnpm 12.30.1 | 15.29s (14.63s–17.06s) | 14.14s (12.37s–15.75s) | 770ms (705ms–841ms) | 669ms (625ms–817ms) | 21ms (21ms–26ms) | 456ms (322ms–3.43s) |
| yarn 1.22.22 | 50.78s (47.54s–54.84s) | 43.12s (41.07s–45.57s) | 6.43s (6.03s–6.61s) | 6.48s (5.64s–7.15s) | 296ms (280ms–316ms) | 2.56s (2.35s–3.26s) |
| bun 1.5.0 | 14.23s (12.96s–16.02s) | 10.26s (10.02s–12.32s) | 410ms (382ms–447ms) | 441ms (375ms–459ms) | 11ms (11ms–87ms) | 97ms (87ms–199ms) |

| Tool | node_modules | Cache | One project, with its cache | A second copy adds |
|---|---|---|---|---|
| opal 0.5.0 | 581.8 MB | 642.6 MB | 653.3 MB | 10.8 MB |
| npm 12.2.3 | 470.2 MB | 112.2 MB | 582.4 MB | 470.2 MB |
| pnpm 12.30.1 | 461.4 MB | 613.3 MB | 627.6 MB | 14.3 MB |
| yarn 1.22.22 | 598.3 MB | 1958.8 MB | 2557.1 MB | 598.3 MB |
| bun 1.5.0 | 468.8 MB | 471.3 MB | 479.7 MB | 8.4 MB |

**Peak memory of a cold install**, three rounds each, measured separately with GNU time after the timings. The harness's own figures aren't used here: they can't read below the harness's own size, for the reason given under [Concurrent installs](#concurrent-installs-on-one-store), and in this run that was about 93 MB.

| Tool | express | Next.js |
|---|---|---|
| opal 0.5.0 | 37 MB (36–37) | 526 MB (458–528) |
| npm 12.2.3 | 162 MB (162–163) | 427 MB (412–478) |
| pnpm 12.30.1 | 218 MB (203–223) | 494 MB (493–523) |
| yarn 1.22.22 | 160 MB (160–160) | 712 MB (672–722) |
| bun 1.5.0 | 24 MB (24–26) | 183 MB (180–203) |

### What these show

- **bun is faster than Opal in every scenario on both projects**, by 1.8× on a cold Next.js install and 3.2× on a reinstall.
- **pnpm 12 is a different tool from pnpm 11.** Its median is ahead of Opal's in every Next.js scenario, a reinstall included (770ms against 1.32s), where pnpm 11 was 2.5× behind in October. On express Opal is ahead of it in every scenario but a cold install.
- **Against npm:** Opal is 9× faster on a Next.js reinstall and 5.7× on a no-op. A cold Next.js install is level (26.32s against 28.84s, ranges overlapping). A ci install is 1.3× slower, 19.49s against 14.58s, and nearly all of it is the download.
- **Adding a package:** Opal's first Next.js round took 10.07s and the rest about half a second. The first finds no registry metadata cached and fetches it for the whole tree; the median hides that round.
- **Disk:** a second copy of the Next.js app costs 10.8 MB with Opal, 8.4 MB with bun and 14.3 MB with pnpm, against 470 MB with npm.
- **Memory:** bun uses the least on both. Opal is second on express, and on Next.js it is fourth of the five: it keeps every package's metadata in memory while it resolves.

## Results: 2026-12-13, opal 0.4.3 on two Linux servers

These were the README's tables until 0.6.0-rc.1.

Opal 0.4.3 (the `opal-linux-x64.tar.gz` release binary) against npm, pnpm, and bun, each installing the same `package.json`. Measured on 2026-12-13 with [`benchmarks/compare-pms.py`](./compare-pms.py) on two native Linux machines: a virtual machine on ext4, and a Runpod pod in Iceland on a shared host. Both are close to the npm registry. They differ most in how long their disks take to sync a file to storage (fsync). Each cell is the median of 5 runs, with the fastest in bold.

### Machine A: Xeon virtual machine

8 vCPU Intel Xeon virtual machine, 16 GB RAM, Debian 13, ext4 (fsync median 0.10 ms), about 29 ms to the registry's first byte. Tools: opal 0.4.3 (release binary), npm 12.2.3, pnpm 12.29.0, bun 1.4.5, Node 24.22.3. Every run passed.

**express** (`{"dependencies": {"express": "^5"}}`, 65–70 packages)

| | cold | ci | warm | noop |
|---|---|---|---|---|
| opal 0.4.3 | 315 ms | 148 ms | 26 ms | 10 ms |
| npm 12.2.3 | 1.13 s | 680 ms | 459 ms | 320 ms |
| pnpm 12.29.0 | 289 ms | 234 ms | 46 ms | 16 ms |
| bun 1.4.5 | **173 ms** | **92 ms** | **10 ms** | **5 ms** |

**Next.js 16.3.2**, the `create-next-app` defaults (362–383 packages, depending on the tool)

| | cold | ci | warm | noop |
|---|---|---|---|---|
| opal 0.4.3 | 4.41 s | 3.10 s | 509 ms | 76 ms |
| npm 12.2.3 | 13.04 s | 5.87 s | 4.79 s | 462 ms |
| pnpm 12.29.0 | 2.35 s | 1.99 s | 208 ms | 16 ms |
| bun 1.4.5 | **1.10 s** | **762 ms** | **92 ms** | **15 ms** |

### Machine B: Runpod, Iceland

Runpod cpu5c, AMD EPYC 9575F, 8 vCPU, 16 GB RAM, EUR-IS-1 (Iceland), shared host, Ubuntu 24.04. The container disk's fsync takes 1.55 ms one call at a time and 6.9 ms per call with 16 at once; the registry is about 24 ms away (TCP connect). Both were measured afterwards on a fresh pod of the same type. Harness at commit `5b71e39`. Tools: opal 0.4.3 (release binary), npm 12.2.3, pnpm 12.29.0 (run as the native `@pnpm/exe` binary), bun 1.4.5, Node 24.22.3. 240 of 240 runs passed. Every run, with the machine's details, is in [benchmarks/results/compare-pms-runpod-20261213.md](./results/compare-pms-runpod-20261213.md).

**express**

| | cold | ci | warm | noop |
|---|---|---|---|---|
| opal 0.4.3 | 1.65 s | 868 ms | 118 ms | 17 ms |
| npm 12.2.3 | 2.41 s | 741 ms | 327 ms | 207 ms |
| pnpm 12.29.0 | 919 ms | 586 ms | 49 ms | 16 ms |
| bun 1.4.5 | **715 ms** | **325 ms** | **11 ms** | **5 ms** |

**Next.js 16.3.2**

| | cold | ci | warm | noop | add |
|---|---|---|---|---|---|
| opal 0.4.3 | 20.46 s | 16.80 s | 1.26 s | 103 ms | 587 ms |
| npm 12.2.3 | 16.88 s | 4.96 s | 3.63 s | 345 ms | 660 ms |
| pnpm 12.29.0 | 2.81 s | 2.61 s | 417 ms | 17 ms | 549 ms |
| bun 1.4.5 | **2.17 s** | **1.50 s** | **188 ms** | **16 ms** | **279 ms** |

### What these show

- **Reinstalls and no-op installs: faster than npm on both machines.** On warm reinstalls, opal was about 18× (express) and 9× (Next.js) faster than npm on machine A, and about 2.8× and 2.9× faster on machine B. On no-op installs, about 32× and 6× on machine A, and about 12× and 3.3× on machine B.
- **Cold and CI installs depend on the machine.** On machine A, opal beat npm on cold and CI installs of both projects. On machine B, opal was still faster than npm on an express cold install, but slower than npm on express CI (868 ms against 741 ms) and on Next.js cold (20.46 s against 16.88 s) and CI (16.80 s against 4.96 s). The difference is the disk: 0.4.3 and 0.5.0 synced every file they stored, twice, and that pod's disk took 1.55 ms a time. 0.6.0 syncs once for many packages, and no longer waits for one step to finish before the next begins. On another pod of that type, a Next.js CI install takes 7.2 s with 0.5.0 and 1.5 s with 0.6.0, and a first install 10.5 s and 2.3 s ([details](#installing-with-060)).
- **pnpm and bun are faster than opal in nearly every scenario.** Bun was faster than opal in every scenario on both machines. pnpm was faster than opal everywhere except express CI, warm and no-op on machine A; on machine B's express no-op, pnpm (16 ms) and opal (17 ms) were about level.
- **The tools don't install exactly the same tree on Next.js.** On machine A, the harness counted 378–383 package directories for opal, against 362–372 for npm, pnpm and bun. Up to 0.5.0, opal didn't check `libc`, so on glibc Linux it also installed the musl builds of native packages that npm and pnpm skip. 0.6.0 skips them too. On machine A, opal's `node_modules` was the largest of the four: 581 MiB, against 461 MiB for pnpm, 468 MiB for bun and 470 MiB for npm. A second copy of the project added 11 MiB for opal, 8 MiB for bun, 14 MiB for pnpm, and 470 MiB for npm.
- **Occasional stalls on machine A.** In the Next.js cold runs, 2 of opal's 5 runs and 1 of pnpm's 5 took 10–14 s instead of about 4 s and 2 s. Other Next.js CI runs of opal on the same machine that day stalled the same way, in a few runs out of several dozen. The cause wasn't found. The medians aren't affected, but the slowest run in a cell can be.

## Results: 2026-10-06, opal 0.4.0

Tool versions: opal 0.4.0, npm 12.0.2, pnpm 11.21.0, yarn 1.22.22, bun 1.4.2, Node 24.19.0. Opal is the `opal-linux-x64` asset from the [v0.4.0 release](https://github.com/saintparish4/opal/releases/tag/v0.4.0), checked against its `SHA256SUMS`; the SHA-256 of the `opal` inside it is `61595255213c9aeb7ef54a29a33604dc37540bf19a60f0fe8c8ab84c7af94540`, and both machines ran that file. The npm, pnpm, and bun versions are the ones bun.com's own install chart names.

Each cell is the median, with min–max in parentheses. Each machine made 240 runs (5 tools, 24 rounds, 2 projects), and all 480 passed. The machines ran one after the other, not at the same time, so neither took bandwidth from the other.

### Laptop: AMD Ryzen 5 5625U (WSL limited to 8 of 12 threads), 16 GB RAM, Linux under WSL2

Raw samples: [`results/express-20261006-000421.json`](./results/express-20261006-000421.json), [`results/next-20261006-002335.json`](./results/next-20261006-002335.json).

**express** (68 packages)

| Tool | cold | ci | warm | ci-cached | noop | add | Peak RSS (cold) |
|---|---|---|---|---|---|---|---|
| opal 0.4.0 | 913ms (908ms–926ms) | 491ms (477ms–508ms) | 92ms (87ms–97ms) | 92ms (87ms–98ms) | 16ms (16ms–21ms) | 499ms (158ms–566ms) | 33 MB |
| npm 12.0.2 | 1.75s (1.73s–1.91s) | 1.04s (990ms–1.05s) | 643ms (642ms–673ms) | 639ms (623ms–664ms) | 389ms (363ms–430ms) | 531ms (515ms–719ms) | 160 MB |
| pnpm 11.21.0 | 1.36s (1.33s–1.39s) | 1.23s (1.22s–1.26s) | 765ms (758ms–788ms) | 778ms (734ms–810ms) | 470ms (465ms–485ms) | 901ms (883ms–977ms) | 329 MB |
| yarn 1.22.22 | 1.55s (1.48s–1.58s) | 1.22s (1.21s–1.23s) | 552ms (541ms–571ms) | 556ms (541ms–577ms) | 266ms (260ms–276ms) | 587ms (582ms–1.12s) | 161 MB |
| bun 1.4.2 | 1.35s (450ms–1.49s) | 175ms (174ms–1.10s) | 67ms (66ms–67ms) | 67ms (67ms–72ms) | 6ms (6ms–11ms) | 117ms (108ms–189ms) | 26 MB |

| Tool | node_modules | Cache | One project, with its cache | A second copy adds |
|---|---|---|---|---|
| opal 0.4.0 | 4.3 MB | 7.6 MB | 8.4 MB | 0.8 MB |
| npm 12.0.2 | 4.3 MB | 2.1 MB | 6.5 MB | 4.3 MB |
| pnpm 11.21.0 | 4.7 MB | 6.6 MB | 7.7 MB | 1.1 MB |
| yarn 1.22.22 | 4.2 MB | 6.2 MB | 10.4 MB | 4.2 MB |
| bun 1.4.2 | 4.2 MB | 4.5 MB | 5.0 MB | 0.5 MB |

**Next.js 16.3.2** (364 packages)

| Tool | cold | ci | warm | ci-cached | noop | add | Peak RSS (cold) |
|---|---|---|---|---|---|---|---|
| opal 0.4.0 | 24.06s (23.25s–24.64s) | 18.84s (18.68s–19.18s) | 907ms (863ms–949ms) | 915ms (877ms–937ms) | 72ms (66ms–77ms) | 939ms (585ms–5.98s) | 491 MB |
| npm 12.0.2 | 27.58s (26.39s–27.69s) | 13.43s (12.94s–13.78s) | 10.85s (10.68s–11.07s) | 10.80s (10.76s–11.09s) | 633ms (617ms–654ms) | 839ms (792ms–1.03s) | 464 MB |
| pnpm 11.21.0 | 19.29s (18.88s–19.53s) | 16.07s (15.26s–16.30s) | 2.25s (2.20s–2.29s) | 2.25s (2.21s–2.25s) | 490ms (490ms–518ms) | 3.87s (3.67s–9.06s) | 1794 MB |
| yarn 1.22.22 | 53.40s (52.81s–54.44s) | 47.05s (46.52s–47.78s) | 5.41s (5.20s–5.47s) | 5.45s (5.33s–5.61s) | 352ms (347ms–368ms) | 2.44s (2.34s–2.89s) | 659 MB |
| bun 1.4.2 | 17.27s (16.70s–17.48s) | 11.99s (11.76s–12.83s) | 1.09s (1.06s–1.12s) | 1.09s (1.08s–1.20s) | 16ms (16ms–16ms) | 205ms (134ms–1.17s) | 216 MB |

| Tool | node_modules | Cache | One project, with its cache | A second copy adds |
|---|---|---|---|---|
| opal 0.4.0 | 573.5 MB | 633.8 MB | 644.3 MB | 10.5 MB |
| npm 12.0.2 | 463.3 MB | 110.8 MB | 574.1 MB | 463.3 MB |
| pnpm 11.21.0 | 453.8 MB | 650.3 MB | 664.0 MB | 13.7 MB |
| yarn 1.22.22 | 587.1 MB | 1972.4 MB | 2559.5 MB | 587.1 MB |
| bun 1.4.2 | 586.0 MB | 587.7 MB | 596.0 MB | 8.3 MB |

### Desktop: Intel Core i9-9900K (16 threads), 16 GB RAM, Linux under WSL2

Measured in the half hour before the laptop's run. **Its raw samples are not in this repository yet.** They are on that machine, as `express-20261005-233955.json` (SHA-256 `0f0f7447cfee934dea88d9124427d3dce198667b9d5d974370bc644d207e2044`) and `next-20261005-235934.json` (SHA-256 `26d1a2da2e3d4a8c9d923c09bea2974e9f65052fa5f125c57db2004f78357045`). Until they are added, the two tables below are the harness's printed summary and can't be recomputed from here.

**express** (68 packages)

| Tool | cold | ci | warm | ci-cached | noop | add | Peak RSS (cold) |
|---|---|---|---|---|---|---|---|
| opal 0.4.0 | 887ms (826ms–895ms) | 507ms (460ms–508ms) | 87ms (87ms–92ms) | 87ms (82ms–102ms) | 16ms (16ms–21ms) | 505ms (154ms–526ms) | 37 MB |
| npm 12.0.2 | 1.61s (1.49s–1.76s) | 908ms (903ms–908ms) | 607ms (587ms–633ms) | 628ms (582ms–639ms) | 326ms (316ms–332ms) | 474ms (459ms–689ms) | 164 MB |
| pnpm 11.21.0 | 1.20s (1.18s–1.25s) | 1.06s (1.02s–1.08s) | 749ms (709ms–771ms) | 769ms (708ms–799ms) | 413ms (402ms–419ms) | 860ms (852ms–966ms) | 470 MB |
| yarn 1.22.22 | 1.48s (1.45s–1.51s) | 1.18s (1.18s–1.19s) | 536ms (510ms–553ms) | 557ms (530ms–568ms) | 230ms (224ms–240ms) | 658ms (526ms–1.17s) | 159 MB |
| bun 1.4.2 | 1.21s (496ms–1.32s) | 583ms (547ms–672ms) | 36ms (36ms–41ms) | 41ms (36ms–46ms) | 6ms (6ms–6ms) | 118ms (77ms–133ms) | 26 MB |

| Tool | node_modules | Cache | One project, with its cache | A second copy adds |
|---|---|---|---|---|
| opal 0.4.0 | 4.3 MB | 7.6 MB | 8.4 MB | 0.8 MB |
| npm 12.0.2 | 4.3 MB | 2.1 MB | 6.5 MB | 4.3 MB |
| pnpm 11.21.0 | 4.7 MB | 6.6 MB | 7.7 MB | 1.1 MB |
| yarn 1.22.22 | 4.2 MB | 6.2 MB | 10.4 MB | 4.2 MB |
| bun 1.4.2 | 4.2 MB | 4.5 MB | 5.0 MB | 0.5 MB |

**Next.js 16.3.2** (364 packages)

| Tool | cold | ci | warm | ci-cached | noop | add | Peak RSS (cold) |
|---|---|---|---|---|---|---|---|
| opal 0.4.0 | 23.96s (22.68s–24.56s) | 18.81s (18.69s–20.20s) | 658ms (607ms–698ms) | 618ms (587ms–1.17s) | 67ms (62ms–72ms) | 915ms (506ms–5.58s) | 506 MB |
| npm 12.0.2 | 28.02s (27.62s–29.64s) | 14.96s (14.79s–15.21s) | 12.78s (12.55s–12.95s) | 12.64s (12.56s–12.72s) | 618ms (607ms–627ms) | 751ms (745ms–980ms) | 515 MB |
| pnpm 11.21.0 | 18.29s (18.17s–19.21s) | 14.31s (14.24s–14.60s) | 1.70s (1.68s–1.75s) | 1.71s (1.69s–1.72s) | 439ms (429ms–444ms) | 3.68s (3.55s–7.98s) | 1948 MB |
| yarn 1.22.22 | 54.08s (52.20s–54.26s) | 47.12s (46.80s–47.28s) | 6.42s (6.38s–6.67s) | 6.36s (6.16s–6.46s) | 316ms (311ms–317ms) | 2.94s (2.86s–3.56s) | 665 MB |
| bun 1.4.2 | 16.31s (15.63s–16.53s) | 11.55s (11.48s–14.29s) | 617ms (607ms–632ms) | 617ms (612ms–622ms) | 16ms (11ms–16ms) | 109ms (98ms–148ms) | 224 MB |

| Tool | node_modules | Cache | One project, with its cache | A second copy adds |
|---|---|---|---|---|
| opal 0.4.0 | 573.5 MB | 633.8 MB | 644.3 MB | 10.5 MB |
| npm 12.0.2 | 463.3 MB | 110.8 MB | 574.1 MB | 463.3 MB |
| pnpm 11.21.0 | 453.8 MB | 650.2 MB | 664.0 MB | 13.7 MB |
| yarn 1.22.22 | 587.1 MB | 1972.4 MB | 2559.5 MB | 587.1 MB |
| bun 1.4.2 | 586.0 MB | 587.7 MB | 596.0 MB | 8.3 MB |

### What these show

- **express:** on both machines Opal is ahead of npm, pnpm, and yarn on cold, ci, warm, ci-cached, and noop, with no overlap in their ranges, and level with npm on add. bun is ahead on warm, ci-cached, and noop. On a cold install Opal's median is lower on both machines (913ms against 1.35s, 887ms against 1.21s), but bun's fastest round is under 500ms on both, so three rounds don't settle it. On ci bun is ahead on the laptop (175ms against 491ms) and Opal is ahead on the desktop (507ms against 583ms, ranges not overlapping).
- **Next.js cold:** ahead of npm on both machines, and the ranges don't overlap: 24.06s against 27.58s on the laptop, 23.96s against 28.02s on the desktop, which is 1.1–1.2× faster. Behind pnpm by 1.2–1.3× and bun by 1.4–1.5×.
- **Next.js ci:** behind npm, pnpm, and bun on both machines: 1.3–1.4× slower than npm, 1.2–1.3× slower than pnpm, 1.6× slower than bun. Nearly all of a ci install is the download (17.8s of 18.8s in the laptop's median round).
- **Next.js warm:** 12× faster than npm on the laptop and 19× on the desktop, and 2.5–2.6× faster than pnpm. Against bun it is ahead on the laptop (907ms against 1.09s, ranges not overlapping) and level on the desktop (658ms against 617ms, ranges overlapping).
- **Nothing to do:** a no-op install is 20–24× faster than npm on express and 9× on Next.js. bun is faster still: 6ms and 16ms.
- **Adding a package:** bun is well ahead on both projects and both machines. On Next.js Opal's median is a little behind npm's (939ms against 839ms on the laptop, 915ms against 751ms on the desktop), and their ranges overlap. **Opal's first Next.js round is slow on both machines**, 5.98s on the laptop (5.7s of it resolving) and 5.58s on the desktop; the other rounds take under a second. The median hides that round, so read the range. The slow round is the first because of the state the earlier scenarios leave: ci empties each tool's cache, and an install from a lockfile fetches no registry metadata, so Opal's first add finds none cached and downloads it for all 418 package names in the tree before it resolves. Measured by hand on 2026-10-05 with a build of the same source: an add after a lockfile-only install into an empty cache took 5.4s (5.3s resolving), the next one 0.8s. An add whose cached metadata was more than five minutes old took 2.1s (1.7s resolving), and 0.7s with `--prefer-offline`.
- **Memory:** bun uses the least on both projects and both machines (26 MB on express; 216 MB and 224 MB on Next.js). Opal is second on express (33 MB and 37 MB). On Next.js it is close to npm: 491 MB against 464 MB on the laptop, 506 MB against 515 MB on the desktop.
- **Disk:** the same on both machines to within 0.1 MB. A second copy of the Next.js app costs 10.5 MB with Opal, 8.3 MB with bun, and 13.7 MB with pnpm, against 463 MB with npm and 587 MB with yarn. Sharing files from one store is what the three have in common; it is not an advantage Opal has over bun or pnpm. Opal's `node_modules` is the largest of the hardlinking tools' because it installs both the glibc and musl builds of native packages.
- **Against 0.3.0:** the laptop's Next.js cold install was 124.59s on 2026-09-26 and is 24.06s here; ci was 100.81s and is 18.84s. Those are different sessions and different versions of the other tools, so read them as the size of the change.

## Pre-release: 2026-10-05, the same source before the tag

The evening before the release, the laptop ran a local build of the tree v0.4.0 was cut from, with the same tool versions. It agreed with the results above on everything but one row: on a Next.js cold install Opal was level with npm (29.34s against 26.37s, ranges overlapping), where the release run has it ahead. Absolute times move between sessions, which is why tools are only compared within one run.

Its raw samples are [`results/express-20261005-204133.json`](./results/express-20261005-204133.json) and [`results/next-20261005-210232.json`](./results/next-20261005-210232.json), and its tables are in this file's history at [`d036770`](https://github.com/saintparish4/opal/blob/d036770/benchmarks/BENCHMARKS.md). This is also the first run in which **add** used each tool's own add command, and the first with these tool versions.

## Preliminary: 2026-10-04, all six scenarios and disk usage

Laptop only (AMD Ryzen 5 5625U, WSL limited to 8 of 12 threads, 16 GB RAM, Linux under WSL2), one session, with an unreleased build: `10d96c0` plus the install-output changes that were not yet committed. The SHA-256 of the binary is `8fd770fea77a5124d3d250138a13b1a6cec105ad5e5645eaaff8bf205b928a95`. Raw samples: [`results/express-20261004-174510.json`](./results/express-20261004-174510.json), [`results/next-20261004-180345.json`](./results/next-20261004-180345.json). The tool versions were npm 11.17.0, pnpm 11.17.0, and bun 1.3.14, and every tool was given a hand-edited `package.json` for **add**, so don't compare these with the results above.

**express** (68 packages)

| Tool | cold | ci | warm | ci-cached | noop | add | Peak RSS (cold) |
|---|---|---|---|---|---|---|---|
| opal master | 865ms (830ms–879ms) | 451ms (445ms–458ms) | 87ms (82ms–92ms) | 87ms (82ms–122ms) | 16ms (16ms–21ms) | 458ms (168ms–540ms) | 32 MB |
| npm 11.17.0 | 1.57s (1.53s–1.77s) | 862ms (846ms–867ms) | 571ms (561ms–576ms) | 555ms (519ms–575ms) | 316ms (312ms–321ms) | 495ms (474ms–658ms) | 153 MB |
| pnpm 11.17.0 | 1.31s (1.26s–1.48s) | 1.09s (1.06s–1.15s) | 680ms (669ms–726ms) | 680ms (646ms–690ms) | 444ms (439ms–454ms) | 832ms (809ms–909ms) | 328 MB |
| yarn 1.22.22 | 1.54s (1.44s–1.66s) | 1.15s (1.10s–1.28s) | 530ms (505ms–546ms) | 515ms (509ms–535ms) | 255ms (250ms–256ms) | 580ms (545ms–1.10s) | 161 MB |
| bun 1.3.14 | 1.08s (419ms–1.30s) | 218ms (205ms–282ms) | 67ms (67ms–67ms) | 67ms (67ms–67ms) | 11ms (11ms–11ms) | 143ms (123ms–195ms) | 40 MB |

| Tool | node_modules | Cache | One project, with its cache | A second copy adds |
|---|---|---|---|---|
| opal master | 4.3 MB | 7.6 MB | 8.4 MB | 0.8 MB |
| npm 11.17.0 | 4.3 MB | 2.1 MB | 6.5 MB | 4.3 MB |
| pnpm 11.17.0 | 4.7 MB | 6.6 MB | 7.7 MB | 1.1 MB |
| yarn 1.22.22 | 4.2 MB | 6.2 MB | 10.4 MB | 4.2 MB |
| bun 1.3.14 | 4.2 MB | 4.5 MB | 5.0 MB | 0.5 MB |

**Next.js 16.3.2** (364 packages)

| Tool | cold | ci | warm | ci-cached | noop | add | Peak RSS (cold) |
|---|---|---|---|---|---|---|---|
| opal master | 24.05s (24.03s–26.48s) | 19.23s (17.96s–19.81s) | 876ms (864ms–901ms) | 889ms (856ms–993ms) | 67ms (66ms–77ms) | 757ms (501ms–5.95s) | 489 MB |
| npm 11.17.0 | 25.51s (24.84s–27.73s) | 12.32s (12.00s–13.12s) | 10.73s (10.33s–11.72s) | 10.27s (9.88s–10.51s) | 586ms (578ms–600ms) | 781ms (764ms–927ms) | 424 MB |
| pnpm 11.17.0 | 19.90s (18.44s–21.08s) | 15.59s (15.04s–16.04s) | 2.18s (2.11s–2.32s) | 2.16s (2.10s–2.18s) | 474ms (469ms–492ms) | 4.16s (3.70s–8.70s) | 1811 MB |
| yarn 1.22.22 | 52.35s (51.00s–54.06s) | 44.92s (44.08s–45.85s) | 5.01s (4.54s–5.36s) | 4.95s (4.56s–5.01s) | 338ms (331ms–360ms) | 2.32s (2.31s–2.73s) | 638 MB |
| bun 1.3.14 | 16.58s (16.32s–17.32s) | 12.43s (12.14s–13.45s) | 1.09s (1.08s–1.17s) | 1.09s (1.08s–1.10s) | 17ms (16ms–21ms) | 155ms (115ms–202ms) | 596 MB |

| Tool | node_modules | Cache | One project, with its cache | A second copy adds |
|---|---|---|---|---|
| opal master | 573.2 MB | 633.4 MB | 643.9 MB | 10.5 MB |
| npm 11.17.0 | 463.0 MB | 110.7 MB | 573.7 MB | 463.0 MB |
| pnpm 11.17.0 | 453.8 MB | 652.6 MB | 666.3 MB | 13.7 MB |
| yarn 1.22.22 | 586.7 MB | 1972.0 MB | 2558.7 MB | 586.7 MB |
| bun 1.3.14 | 585.7 MB | 587.4 MB | 595.7 MB | 8.3 MB |

### What these show

- **ci-cached matches warm for every tool.** The frozen-lockfile commands do the same work as a plain install when the lockfile is already current, so this scenario confirms the warm numbers and doesn't change the order.
- **Adding a package:** bun is well ahead on both projects. Opal is level with npm on Next.js (757ms against 781ms) and on express (458ms against 495ms), and ahead of pnpm and yarn. Opal re-resolves the whole tree when one dependency is added, and that is where its time goes. Its Next.js range runs to 5.95s: one of the three rounds was slow.
- **Disk:** a second copy of the Next.js app costs 10.5 MB with Opal, 8.3 MB with bun, and 13.7 MB with pnpm, against 463 MB with npm and 587 MB with yarn. Sharing files from one store is what the three have in common; it is not an advantage Opal has over bun or pnpm. Opal's `node_modules` is the largest of the hardlinking tools' because it installs both the glibc and musl builds of native packages.
- **Download-bound scenarios are unchanged in order:** bun leads cold and ci on Next.js, and Opal is 1.6× slower than npm on ci.

## Preliminary: 2026-10-03, unreleased master build

These tables are for a build of `master` that adds parallel downloads and stores one package's files on several threads. It is not a release: v0.3.1 is still what the install script gives you, and its numbers are the 2026-09-26 tables below. The build reports `opal 0.3.1`.

Both machines have run it, but the build is unreleased, so treat these as preliminary. The run against the v0.4.0 release binary on both machines is [above](#results-2026-10-06-opal-040).

Tool versions as in the 2026-09-26 run. Each machine made 160 runs, and all of them passed.

### Laptop: AMD Ryzen 5 5625U (WSL limited to 8 of 12 threads), 16 GB RAM, Linux under WSL2

Built at [`2ba79e2`](https://github.com/saintparish4/opal/commit/2ba79e2). The SHA-256 of the binary that ran is `322e439b446b20fee317defc146773e1ac085226d95adabc13c579dc7f642ab2`. Raw samples: [`results/express-20261003-095838.json`](./results/express-20261003-095838.json) and [`results/next-20261003-101640.json`](./results/next-20261003-101640.json).

**express** (68 packages)

| | cold | ci | warm | noop | Peak memory (cold) |
|---|---|---|---|---|---|
| opal master | 946ms (940ms–1.00s) | 499ms (474–535ms) | 93ms (88–99ms) | 16ms (16–21ms) | **31 MB** |
| npm 11.17.0 | 1.69s (1.57–1.77s) | 1.01s (1.01–1.12s) | 648ms (625–705ms) | 357ms (355–378ms) | 154 MB |
| pnpm 11.17.0 | 1.35s (1.33–1.41s) | 1.27s (1.26–1.32s) | 818ms (778–895ms) | 502ms (497–508ms) | 329 MB |
| yarn 1.22.22 | 1.59s (1.56–1.71s) | 1.23s (1.22–1.24s) | 585ms (570–724ms) | 295ms (278–369ms) | 163 MB |
| bun 1.3.14 | **605ms** (417ms–1.32s) | **327ms** (230–418ms) | **78ms** (78–82ms) | **11ms** (11–11ms) | 41 MB |

**Next.js 16.3.2**

| | cold | ci | warm | noop | Peak memory (cold) | Packages installed |
|---|---|---|---|---|---|---|
| opal master | 30.35s (29.88–34.51s) | 24.02s (23.23–24.75s) | **951ms** (930ms–1.03s) | 83ms (73–88ms) | 499 MB | 364 |
| npm 11.17.0 | 33.03s (32.35–33.29s) | 15.27s (15.06–15.32s) | 11.87s (11.64–12.60s) | 628ms (618–657ms) | **432 MB** | 359 |
| pnpm 11.17.0 | 25.18s (24.94–27.37s) | 19.19s (18.65–19.37s) | 2.47s (2.41–2.53s) | 519ms (504–576ms) | 1,851 MB | 354 |
| yarn 1.22.22 | 57.70s (55.94–59.82s) | 48.04s (47.97–51.51s) | 5.63s (5.34–6.12s) | 363ms (358–373ms) | 650 MB | 365 |
| bun 1.3.14 | **20.09s** (19.71–21.72s) | **14.85s** (14.55–15.00s) | 1.17s (1.15–1.29s) | **21ms** (21–22ms) | 574 MB | 365 |

### Desktop: Intel Core i9-9900K (16 threads), 16 GB RAM, Linux under WSL2

Measured the same day. Built on that machine at [`ea72765`](https://github.com/saintparish4/opal/commit/ea72765), which is the same code: the one commit after `2ba79e2` changes only these notes and the site. It is a separate build, so its SHA-256 differs: `a797cbd9c5459cbd7e69b7b48cd10938ed37cf015c0235a81bdff7dc83c684c8`. Raw samples: [`results/express-20261003-182856.json`](./results/express-20261003-182856.json) and [`results/next-20261003-184524.json`](./results/next-20261003-184524.json).

**express** (68 packages)

| | cold | ci | warm | noop | Peak memory (cold) |
|---|---|---|---|---|---|
| opal master | 877ms (864–962ms) | **509ms** (488–522ms) | 103ms (103–150ms) | 21ms (21–37ms) | **36 MB** |
| npm 11.17.0 | 1.55s (1.46–1.77s) | 942ms (902ms–1.00s) | 600ms (589–631ms) | 313ms (303–318ms) | 158 MB |
| pnpm 11.17.0 | 1.24s (1.18–1.29s) | 1.10s (1.07–1.10s) | 785ms (744–928ms) | 436ms (421–446ms) | 416 MB |
| yarn 1.22.22 | 1.51s (1.48–1.53s) | 1.24s (1.24–1.30s) | 549ms (527–621ms) | 241ms (236–247ms) | 163 MB |
| bun 1.3.14 | **385ms** (381ms–1.27s) | 612ms (452–638ms) | **42ms** (41–42ms) | **6ms** (6–6ms) | 39 MB |

**Next.js 16.3.2**

| | cold | ci | warm | noop | Peak memory (cold) | Packages installed |
|---|---|---|---|---|---|---|
| opal master | 26.10s (24.76–26.45s) | 20.74s (20.26–30.91s) | **652ms** (647–929ms) | 67ms (67–77ms) | 495 MB | 364 |
| npm 11.17.0 | 28.83s (27.62–29.03s) | 15.62s (14.99–15.74s) | 13.37s (13.22–14.19s) | 621ms (606–669ms) | **441 MB** | 359 |
| pnpm 11.17.0 | 19.07s (18.71–19.49s) | 15.19s (14.52–16.03s) | 1.81s (1.79–2.93s) | 468ms (447–478ms) | 1,950 MB | 354 |
| yarn 1.22.22 | 56.72s (56.14–60.07s) | 50.61s (48.51–54.80s) | 6.55s (6.39–9.66s) | 339ms (329–360ms) | 630 MB | 365 |
| bun 1.3.14 | **17.81s** (16.64–18.18s) | **12.89s** (12.22–13.12s) | 668ms (641–677ms) | **16ms** (16–16ms) | 712 MB | 365 |

### What the preliminary numbers show

- **express:** on both machines Opal is ahead of npm, pnpm, and yarn in every scenario, and behind bun on warm and noop. On a cold install bun's median is lower, but its range spans Opal's on both machines. On ci bun is ahead on the laptop; on the desktop Opal's median is lower (509ms against 612ms) and bun's range spans Opal's.
- **Next.js cold:** ahead of npm on the desktop (26.10s against 28.83s, and the ranges don't overlap), level with it on the laptop (the ranges overlap). Behind pnpm by 1.2–1.4× and bun by 1.5× on both.
- **Next.js ci:** behind npm, pnpm, and bun on both machines: 1.3–1.6× slower than npm, 1.25–1.4× slower than pnpm, 1.6× slower than bun. One of the desktop's three Opal runs took 30.91s, nearly all of the extra in the download; the median is unaffected.
- **Next.js warm:** the fastest of the five on the laptop. On the desktop it is level with bun (652ms against 668ms, and the ranges overlap) and ahead of the other three.
- **Memory:** the least of the five on express, second to npm on Next.js, on both machines.

## Results: 2026-09-26, opal 0.3.0

Tool versions: opal 0.3.0 (the `opal-linux-x64` asset from the GitHub Release, checked against `SHA256SUMS`), npm 11.17.0, pnpm 11.17.0, yarn 1.22.22, bun 1.3.14, Node 24.19.0. Each cell is the median, with min–max in parentheses; the fastest median is in bold. Each machine made 160 runs (5 tools × 16 rounds × 2 projects), and all of them passed.

### Laptop: AMD Ryzen 5 5625U (WSL limited to 8 of 12 threads), 16 GB RAM, Linux under WSL2

These are the numbers the README quotes. Every cell here was recomputed from the run's raw samples.

**express** (68 packages)

| | cold | ci | warm | noop | Peak memory (cold) |
|---|---|---|---|---|---|
| opal 0.3.0 | 8.24s (7.72–13.99s) | 5.55s (5.41–5.74s) | 101ms (96–107ms) | 21ms (16–22ms) | **15 MB** |
| npm 11.17.0 | 1.88s (1.79–2.18s) | 1.04s (1.01–1.11s) | 636ms (628–650ms) | 355ms (351–363ms) | 153 MB |
| pnpm 11.17.0 | 1.45s (1.41–1.48s) | 1.25s (1.21–1.25s) | 788ms (783–804ms) | 505ms (496–515ms) | 329 MB |
| yarn 1.22.22 | 1.71s (1.68–1.72s) | 1.32s (1.30–1.32s) | 598ms (587–612ms) | 290ms (282–294ms) | 160 MB |
| bun 1.3.14 | **519ms** (442ms–1.57s) | **328ms** (264–511ms) | **77ms** (76–82ms) | **11ms** (11–12ms) | 40 MB |

**Next.js 16.3.2**

| | cold | ci | warm | noop | Peak memory (cold) | Packages installed |
|---|---|---|---|---|---|---|
| opal 0.3.0 | 124.59s (121.76–128.27s) | 100.81s (98.34–101.28s) | **1.08s** (1.04–1.10s) | 96ms (94–103ms) | **285 MB** | 364 |
| npm 11.17.0 | 29.44s (29.21–31.95s) | 16.25s (15.92–16.64s) | 13.46s (13.43–13.70s) | 734ms (700–747ms) | 416 MB | 359 |
| pnpm 11.17.0 | 22.42s (22.36–22.54s) | 17.15s (16.96–17.23s) | 2.70s (2.30–2.77s) | 595ms (576–610ms) | 1,884 MB | 354 |
| yarn 1.22.22 | 59.98s (58.66–61.19s) | 53.90s (53.69–54.99s) | 6.70s (6.65–6.89s) | 414ms (411–422ms) | 633 MB | 365 |
| bun 1.3.14 | **19.27s** (18.84–19.54s) | **13.52s** (13.51–14.32s) | 1.32s (1.29–1.36s) | **22ms** (20–23ms) | 565 MB | 365 |

### Desktop: Intel Core i9-9900K (16 threads), 16 GB RAM, Linux under WSL2

Measured the same day on a different network. The same release asset was installed with `install.sh` and `OPAL_VERSION=v0.3.0`.

This machine's raw samples were not kept. The tables below were copied from the harness's printed summary, so they can't be recomputed, and the upper ends of the README's ranges (7× on a cold install, 13× on CI) come from them.

**express** (68 packages)

| | cold | ci | warm | noop | Peak memory (cold) |
|---|---|---|---|---|---|
| opal 0.3.0 | 7.53s (7.36–7.61s) | 6.07s (5.63–6.57s) | 93ms (93–98ms) | 16ms (16–21ms) | **15 MB** |
| npm 11.17.0 | 1.61s (1.58–1.91s) | 934ms (893–972ms) | 590ms (575–621ms) | 291ms (286–329ms) | 158 MB |
| pnpm 11.17.0 | 1.32s (1.31–1.35s) | 1.14s (1.13–1.17s) | 739ms (731–799ms) | 418ms (382–442ms) | 470 MB |
| yarn 1.22.22 | 1.61s (1.42–1.63s) | 1.25s (1.16–1.33s) | 560ms (534–575ms) | 225ms (219–242ms) | 162 MB |
| bun 1.3.14 | **480ms** (334ms–1.27s) | **557ms** (413ms–1.14s) | **42ms** (41–42ms) | **6ms** (6–6ms) | 40 MB |

**Next.js 16.3.2**

| | cold | ci | warm | noop | Peak memory (cold) | Packages installed |
|---|---|---|---|---|---|---|
| opal 0.3.0 | 180.29s (170.38–190.45s) | 177.91s (165.67–202.74s) | 673ms (600–868ms) | 77ms (72–104ms) | **277 MB** | 364 |
| npm 11.17.0 | 27.88s (27.44–27.91s) | 14.03s (13.82–14.26s) | 12.37s (12.00–12.97s) | 738ms (698–750ms) | 420 MB | 359 |
| pnpm 11.17.0 | 18.60s (18.28–20.10s) | 15.78s (15.21–16.54s) | 1.55s (1.44–1.60s) | 447ms (418–478ms) | 1,789 MB | 354 |
| yarn 1.22.22 | 56.11s (53.08–56.35s) | 48.00s (46.74–48.20s) | 6.36s (5.96–6.71s) | 319ms (301–329ms) | 649 MB | 365 |
| bun 1.3.14 | **16.87s** (15.56–18.39s) | **11.97s** (11.63–14.70s) | **641ms** (590–667ms) | **16ms** (11–16ms) | 718 MB | 365 |

### What the numbers show

- **Cold and CI installs are slow because Opal fetches one package at a time.** Every other tool downloads in parallel. A ci install is the fetch alone, which is why it tracks cold so closely. Parallel downloads are the next thing being built.
- **The desktop's Next.js cold and ci times are much worse for Opal**: 180s against the laptop's 125s. npm, pnpm, and bun were about the same speed or faster there. Opal's express fetch took about as long on both machines, so the difference comes from Next.js's large tarballs. The likely cause is slower single-stream downloads on that network, which only a one-at-a-time fetcher feels, but this wasn't measured.
- **Warm installs are where Opal wins.** On Next.js it's the fastest of the five on the laptop, and tied with bun on the desktop, where the ranges overlap.
- **Opal uses the least memory of the five** on every cold install, on both machines.
- **Package counts differ for two reasons.** Opal, yarn, and bun also install six musl builds of native packages that npm and pnpm skip (see [Limitations](../README.md#limitations)). pnpm stores each version once. Separately, Opal installs only `postcss` 8.5.23, where the others add 8.5.28 as well. Apart from that, all five install the same package versions.

## Reproducing

You need Python 3.9+, network access, and Node plus every tool being compared on `PATH`. yarn must be Yarn 1 (classic). A run takes about 2 minutes for express and about 21 minutes for Next.js.

```sh
python3 benchmarks/compare-pms.py express --opal "$(command -v opal)" \
  --pnpm "node $HOME/.cache/node/corepack/v1/pnpm/11.21.0/bin/pnpm.mjs"

python3 benchmarks/compare-pms.py next --opal "$(command -v opal)" \
  --pnpm "node $HOME/.cache/node/corepack/v1/pnpm/11.21.0/bin/pnpm.mjs"
```

- `--tools opal,npm` compares a subset of the tools.
- `--rounds cold=3,ci=3,warm=5,ci-cached=5,noop=5,add=3` changes how many rounds each scenario gets. A scenario given 0 rounds is skipped; `add` has five packages to add, so five rounds at most.
- `--no-disk` skips the disk-usage measurement.
- `--work DIR` sets the scratch directory (default `/tmp/opal-compare`).
- `--results DIR` sets where the raw samples go (default `benchmarks/results/`). The samples record the path of the Opal binary that ran, so with the default the harness refuses a binary that sits under the system's temporary folder. Keep the binary somewhere you're happy to publish, such as `~/opal-bench/`.

Raw samples for every run are written to `benchmarks/results/` as JSON, one file per run. A table published here is committed together with the file it was computed from, so anyone can recompute it. There are two exceptions. The 2026-09-26 tables predate the rule: the laptop's samples were kept outside the repository and the desktop's were not kept. And the desktop's 2026-10-06 samples exist but are still on that machine; its section says so.

For numbers comparable with the tables above, use a release binary rather than a local build. `opal --version` can't tell the two apart, so the harness also records the SHA-256 of the binary it ran (`opal_binary` in the JSON); for a release it equals `sha256sum` of the `opal` inside the release archive. The 2026-09-26 runs predate that field. Since 0.4.0, `opal install` also names its commit on its first line.

## The kill test

[`kill-test.py`](./kill-test.py) sends SIGKILL to real `opal install` runs against the public registry, then checks that running it again finishes the job. The crash-safety suite in the repository makes the same claim with small fixture packages served from a local folder; this makes it against a real project, real downloads, and a kill that arrives whenever it arrives.

- One clean install is the reference.
- Each trial starts from an empty project and an empty cache, runs `opal install`, and kills it after a random delay somewhere inside the time the clean install took, and a little past it.
- A trial is killed one to three times in a row, so a kill can land in the recovery from the one before.
- After every kill, `opal cache verify` must find every stored object matching its key.
- Then `opal install` runs to completion, and the result must equal the reference: the same `opal.lock`, and the same `node_modules` file for file, with the same contents, modes, and symlink targets.

A kill that arrives after the install has exited tested nothing, so kills are counted by where they landed, read from what was on disk at that moment: resolving (no `opal.lock` yet), fetching (lockfile written, `node_modules` not started), linking, or finished. **The number to quote is the kills that interrupted a running install, not the number of trials.**

What it doesn't cover: a kill of the machine and not the process (power loss, where what reached the disk depends on fsync), a full disk, and two installs racing. The reference and the trials resolve minutes apart against a registry that can publish in between; a release inside a floating range would show up as a lockfile difference and is reported as a failed trial, not explained away.

### Results: 2026-12-23, opal 0.6.0-rc.1

The published pre-release, on the slow-disk pod described [above](#slow-disk-runpod-cpu5c-eur-is-1). Every trial converged.

| Project | Trials converged | Kills | Interrupted a running install | Resolving | Fetching | Linking | After it exited |
|---|---|---|---|---|---|---|---|
| express (65 packages, clean install 0.6s) | 60 of 60 | 124 | 86 | 61 | 25 | 0 | 38 |
| Next.js (367 packages, clean install 2.8s) | 40 of 40 | 75 | 45 | 27 | 14 | 4 | 30 |

Raw results: [`results/kill-express-20261223-212402.json`](./results/kill-express-20261223-212402.json), [`results/kill-next-20261223-212952.json`](./results/kill-next-20261223-212952.json).

That is 131 kills that interrupted a running install, and a clean tree after every one: 645 with every run below.

### Results: 2026-12-23, 0.6.0 with everything in it

On the pod described under [Installing with 0.6.0](#installing-with-060), with a local release build of `1caf7cb`. Every trial converged.

| Project | Trials converged | Kills | Interrupted a running install | Resolving | Fetching | Linking | After it exited |
|---|---|---|---|---|---|---|---|
| express (65 packages, clean install 0.9s) | 60 of 60 | 119 | 70 | 56 | 13 | 1 | 49 |
| Next.js (367 packages, clean install 2.6s) | 40 of 40 | 74 | 45 | 28 | 14 | 3 | 29 |

Raw results: [`results/kill-express-20261223-202421.json`](./results/kill-express-20261223-202421.json), [`results/kill-next-20261223-202826.json`](./results/kill-next-20261223-202826.json).

That is 115 kills that interrupted a running install, and a clean tree after every one: 514 with every run below. "Resolving" now means more than it did, because packages are downloaded and stored before there is an `opal.lock`: a kill counted there can have landed in any of the three.

### Results: 2026-12-23, one sync per batch

The same pod and the same day as the run below, with a local release build of the change described under [Syncing the store](#syncing-the-store-before-and-after). Every trial converged.

| Project | Trials converged | Kills | Interrupted a running install | Resolving | Fetching | Linking | After it exited |
|---|---|---|---|---|---|---|---|
| express (65 packages, clean install 5.8s) | 60 of 60 | 116 | 83 | 59 | 24 | 0 | 33 |
| Next.js (373 packages, clean install 16.1s) | 16 of 16 | 30 | 25 | 21 | 4 | 0 | 5 |

Raw results: [`results/kill-express-20261223-183545.json`](./results/kill-express-20261223-183545.json), [`results/kill-next-20261223-184610.json`](./results/kill-next-20261223-184610.json).

That is 108 kills that interrupted a running install, and a clean tree after every one: 399 with every run below. As everywhere here, the process is killed and not the machine. That a file is on the disk before it gets its name rests on the order of the calls in the code. No power-cut test has been run.

### Results: 2026-12-23, opal 0.5.0

A Runpod CPU pod (cpu5c, 8 vCPU) with a slow disk, with the v0.5.0 release binary. Every trial converged.

| Project | Trials converged | Kills | Interrupted a running install | Resolving | Fetching | Linking | After it exited |
|---|---|---|---|---|---|---|---|
| express (65 packages, clean install 17.4s) | 60 of 60 | 129 | 35 | 27 | 8 | 0 | 94 |
| Next.js (373 packages, clean install 55.1s) | 12 of 12 | 24 | 4 | 0 | 4 | 0 | 20 |

Raw results: [`results/kill-express-20261223-185559.json`](./results/kill-express-20261223-185559.json), [`results/kill-next-20261223-190515.json`](./results/kill-next-20261223-190515.json).

That is 39 kills that interrupted a running install, and a clean tree after every one: 291 against the public registry with the runs below. Most kills came too late to count. Kill times are drawn from the time the clean install took, and on this pod it happened to be far slower than the installs after it.

### Results: 2026-10-06, opal 0.4.0

Laptop (AMD Ryzen 5 5625U, Linux under WSL2), with the v0.4.0 release binary, straight after the comparison above. Every trial converged.

| Project | Trials converged | Kills | Interrupted a running install | Resolving | Fetching | Linking | After it exited |
|---|---|---|---|---|---|---|---|
| express (68 packages, clean install 0.9s) | 60 of 60 | 114 | 75 | 38 | 30 | 7 | 39 |
| Next.js (364 packages, clean install 24.1s) | 12 of 12 | 25 | 15 | 4 | 11 | 0 | 10 |

Raw results: [`results/kill-express-20261006-002506.json`](./results/kill-express-20261006-002506.json), [`results/kill-next-20261006-003242.json`](./results/kill-next-20261006-003242.json).

That is 90 kills that interrupted a running install, and a clean tree after every one. With the two earlier runs below, 252 kills have interrupted a real install against the public registry, and every one converged. No Next.js kill landed in linking in this run either; the fixture suite reaches linking on purpose.

### Results: 2026-10-05, opal 0.4.0 candidate build

The laptop, with the local build described under [Pre-release](#pre-release-2026-10-05-the-same-source-before-the-tag). Every trial converged.

| Project | Trials converged | Kills | Interrupted a running install | Resolving | Fetching | Linking | After it exited |
|---|---|---|---|---|---|---|---|
| express (68 packages) | 60 of 60 | 121 | 87 | 51 | 28 | 8 | 34 |
| Next.js (364 packages) | 12 of 12 | 29 | 15 | 3 | 12 | 0 | 14 |

Raw results: [`results/kill-express-20261005-210418.json`](./results/kill-express-20261005-210418.json), [`results/kill-next-20261005-211242.json`](./results/kill-next-20261005-211242.json).

That is 102 kills that interrupted a running install, and a clean tree after every one. No Next.js kill landed in linking this time, and 8 express kills did.

### Results: 2026-10-04, unreleased master build

Laptop (AMD Ryzen 5 5625U, Linux under WSL2), with an uncommitted build on top of `10d96c0`; the SHA-256 of the binary is in each results file. Every trial converged.

| Project | Trials converged | Kills | Interrupted a running install | Resolving | Fetching | Linking | After it exited |
|---|---|---|---|---|---|---|---|
| express (68 packages, clean install 1.3s) | 60 of 60 | 112 | 41 | 19 | 15 | 7 | 71 |
| Next.js (364 packages, clean install 25.1s) | 12 of 12 | 27 | 19 | 4 | 14 | 1 | 8 |

Raw results: [`results/kill-express-20261004-173253.json`](./results/kill-express-20261004-173253.json), [`results/kill-next-20261004-174049.json`](./results/kill-next-20261004-174049.json).

That is 60 kills that interrupted a running install, and a clean tree after every one. Linking is the thin part: it is about a second of a 25-second Next.js install, so random delays seldom land in it, and 8 kills did across both projects. The fixture suite reaches it on purpose, through fault points placed mid-link and between packages.

```sh
python3 benchmarks/kill-test.py express --opal ~/opal-bench/opal --trials 60
python3 benchmarks/kill-test.py next --opal ~/opal-bench/opal --trials 12
```

`--seed N` replays a run's delays. They are delays, not positions, so the same seed lands its kills in the same places only on a machine and network of the same speed. A failed trial's project and cache are left in the scratch directory (`--work`, default `/tmp/opal-kill-test`) to look at.

## Syncing the store: before and after

Up to 0.5.0, storing a file synced it, read it back, and synced its folder: 44,000 syncs for the Next.js app. Since then a package's files are written together, made durable by one sync that packages finishing together share, and only then given their names. Requests to the registry went from 16 at a time to 64 in the same change.

**How to sync**, tried on the pod before choosing: 22,036 files, 380 packages, 529 MB, written by a small C program and nothing else.

| Method | Time | Syncs |
|---|---|---|
| As in 0.5.0: each file, and its folder | 40.9s | 44,072 |
| Each file once | 25–26s | |
| All of a package's files started, then waited for | 13.4s | |
| One `syncfs` shared by packages finishing together | 1.3–1.6s | 20–58 |
| None | 1.1–1.4s | 0 |

`syncfs` also waits for what other programs have written to that filesystem. With another program writing as fast as it could, it took 2.6–3.1s. macOS has no `syncfs`; there, each file gets a plain `fsync` and each package one `F_FULLFSYNC`. That path has been compiled and not timed.

**Installs of the Next.js app**, 2026-12-23, the 0.5.0 release binary against a local release build of the change, taking turns. Medians, with min–max.

| Where | Scenario | 0.5.0 | After | Rounds |
|---|---|---|---|---|
| Runpod cpu5c pod, slow disk | ci | 20.0s (19.8–21.0) | 5.0s (4.1–8.9) | 5 |
| | cold | 30.9s (29.8–50.2) | 17.2s (14.0–20.9) | 5 |
| Laptop | ci | 20.1s (19.7–21.7) | 17.2s (16.5–18.3) | 4 |
| | cold | 27.9s (25.4–28.5) | 23.4s (22.3–29.5) | 4 |
| Laptop through a relay, nothing added | ci | 19.2s (18.8–20.7) | 17.5s (16.8–18.3) | 3 |
| | cold | 24.6s (24.2–27.0) | 21.1s (21.1–21.5) | 3 |
| Laptop, 100 ms added | ci | 20.3s (19.8–20.9) | 16.8s (16.8–19.5) | 3 |
| | cold | 27.8s (27.6–27.9) | 23.0s (22.5–23.4) | 3 |
| Laptop, 150 ms added | ci | 22.2s (22.0–22.6) | 18.5s (17.8–18.7) | 3 |
| | cold | 32.0s (30.2–33.4) | 24.8s (22.3–25.8) | 3 |

- **On the slow disk the wait is gone:** the ci fetch went from 19.3s to 4.2s. What is left of a cold install there is resolving, 10–15s of it, which this doesn't touch.
- **On the laptop the network is most of the time**, so the gain is smaller. It grows with distance: 3.5s on a cold install with nothing added, 7.2s with 150 ms.
- **It costs memory.** A ci install on the pod peaked at 199–219 MB, from 157–169 MB.
- **The result is the same.** `node_modules` was identical file for file, the lockfile too, and `opal cache verify` found nothing wrong.

The added latency is a TCP relay that holds each direction's bytes back and limits nothing else. These timings were read from what `opal install` prints, so there are no raw sample files for them.

## Installing with 0.6.0

What came after [syncing the store](#syncing-the-store-before-and-after): a package's dependencies are looked up the moment its metadata arrives, packages are downloaded while the rest is resolved and stored while others download, a reinstall reads an index instead of 190 MB of JSON, and only the builds for the machine's own C library are installed.

Measured 2026-12-23 with a local release build of `16f58cb`, which still calls itself 0.5.0, on a Runpod cpu5c pod (8 vCPU, EUR-IS-1), a shared host. It is not the pod of the section above: 0.5.0 takes 7.2s for a ci install here and took 20.0s there, so compare within a table and not across.

**Next.js 16.3.2, against 0.5.0.** Taking turns, five rounds, median with min–max. The middle column is the build of the section above.

| Scenario | 0.5.0 | One sync per batch | `16f58cb` |
|---|---|---|---|
| cold | 10.53s (10.01–10.93) | 5.46s (4.44–6.34) | 2.33s (2.14–4.12) |
| ci | 7.18s (6.92–7.46) | 2.59s (2.39–3.40) | 1.52s (1.40–3.61) |
| warm | 660ms (640–680) | 700ms (670–800) | 170ms (150–200) |

**Next.js 16.3.2, against the others**, with [`compare-pms.py`](./compare-pms.py), five rounds, every run passed. npm is the one that comes with Node 24.19.0.

| Tool | cold | ci | warm | ci-cached | noop | add | Packages |
|---|---|---|---|---|---|---|---|
| opal `16f58cb` | 2.20s (2.11s–3.38s) | 1.88s (1.45s–2.32s) | 191ms (161ms–245ms) | 218ms (174ms–280ms) | 78ms (59ms–101ms) | 312ms (306ms–1.57s) | 373 |
| npm 11.17.0 | 19.76s (15.21s–40.64s) | 3.98s (3.74s–4.13s) | 2.58s (2.51s–2.62s) | 2.53s (2.52s–2.60s) | 280ms (264ms–285ms) | 537ms (528ms–608ms) | 367–368 |
| pnpm 12.30.1 | 2.55s (2.25s–2.95s) | 1.81s (1.73s–2.02s) | 249ms (219ms–269ms) | 250ms (200ms–285ms) | 15ms (15ms–16ms) | 442ms (415ms–2.17s) | 362 |
| bun 1.5.0 | 1.99s (1.76s–2.10s) | 1.04s (943ms–1.16s) | 139ms (134ms–177ms) | 147ms (144ms–158ms) | 10ms (10ms–10ms) | 233ms (228ms–355ms) | 365 |

| Tool | node_modules | Cache | One project, with its cache | A second copy adds |
|---|---|---|---|---|
| opal `16f58cb` | 453.3 MB | 457.6 MB | 462.6 MB | 5.0 MB |
| npm 11.17.0 | 464.5 MB | 108.0 MB | 572.4 MB | 464.5 MB |
| pnpm 12.30.1 | 450.7 MB | 598.9 MB | 602.6 MB | 3.6 MB |
| bun 1.5.0 | 463.0 MB | 463.0 MB | 465.6 MB | 2.6 MB |

**express**, the same way.

| Tool | cold | ci | warm | ci-cached | noop | add |
|---|---|---|---|---|---|---|
| opal `16f58cb` | 971ms (846ms–1.71s) | 296ms (285ms–317ms) | 22ms (21ms–31ms) | 31ms (21ms–32ms) | 26ms (10ms–41ms) | 249ms (238ms–759ms) |
| npm 11.17.0 | 1.97s (1.81s–2.42s) | 660ms (650ms–715ms) | 264ms (258ms–264ms) | 254ms (244ms–264ms) | 172ms (163ms–604ms) | 441ms (426ms–533ms) |
| pnpm 12.30.1 | 785ms (758ms–1.43s) | 680ms (478ms–755ms) | 38ms (31ms–51ms) | 51ms (41ms–58ms) | 16ms (10ms–16ms) | 375ms (365ms–512ms) |
| bun 1.5.0 | 749ms (608ms–1.10s) | 274ms (263ms–375ms) | 10ms (10ms–13ms) | 10ms (10ms–11ms) | 5ms (5ms–5ms) | 233ms (223ms–334ms) |

Raw samples: [`results/next-20261223-204534.json`](./results/next-20261223-204534.json), [`results/express-20261223-204039.json`](./results/express-20261223-204039.json).

**Against bun where the disk costs nothing.** Project and cache in memory (`/dev/shm`), seven rounds. The React project is what `create-vite` writes for its `react` template. This table and the one against 0.5.0 were timed with GNU time by a script on the pod, and have no raw sample files.

| Project | Where | Scenario | opal `16f58cb` | bun 1.5.0 | opal ÷ bun |
|---|---|---|---|---|---|
| Next.js | memory | cold | 1.66s (1.60–1.73) | 1.62s (1.56–1.69) | 1.0 |
| | | ci | 0.96s (0.94–0.97) | 0.80s (0.76–0.85) | 1.2 |
| | | warm | 80ms (70–100) | 60ms (50–70) | 1.3 |
| Vite React | pod disk | cold | 1.36s (1.27–2.39) | 1.19s (1.07–1.42) | 1.1 |
| | | ci | 0.59s (0.57–0.59) | 0.54s (0.54–0.73) | 1.1 |
| | memory | cold | 1.30s (1.20–1.41) | 1.19s (1.12–1.37) | 1.1 |

- **bun is still ahead** in every Next.js scenario: by 1.1× on a first install, 1.4× on a reinstall and 1.8× on a ci install. In memory the ci install is 1.2×. This said that waiting for the disk explained most of that difference. It doesn't: see [What the sync costs](#what-the-sync-costs).
- **A no-op is where opal is furthest behind:** 78ms, against 10ms for bun and 15ms for pnpm. It checks every file of every package in the store before saying there is nothing to do, and asks Node which C library it has. How much each costs hasn't been measured.
- **`add` with no metadata cached** is the slow round in its range, 1.57s. It was 10.07s for 0.5.0 on the laptop.
- **Memory didn't improve.** A first install of the Next.js app peaks at about 620 MB, against 205 MB for bun: every package's metadata is held while resolving.

**The harness changed on this day**, and reinstalls timed before it are a little unfair to opal. It made `node_modules` writable before deleting it, files included. They are hardlinks into opal's store, so every object there had been changed as far as opal could tell, and was hashed again: 0.41s to 0.95s for the warm install above, instead of 0.16s to 0.25s.

## What the sync costs

Opal makes sure a stored file is on the disk before giving it its name; bun makes no sync of any kind. So how much of bun's lead is that? 0.6.0 was built once more with a switch that turns its syncs off, and timed on 2026-12-24 against bun 1.5.0, taking turns.

A Runpod cpu3g pod, 8 vCPU of an AMD EPYC 7702P, in US-MO-1: the type of machine under [Fast disk](#fast-disk-runpod-cpu3g-us-md-1), which had none free. fsync median 0.20 ms, registry 1 to 2 ms away. What was waiting to be written was written out before each run, so that no run paid for the one before. Medians, with min–max.

| Next.js 16.3.2, nine rounds | cold | ci |
|---|---|---|
| 0.6.0, as released | 5.32s (5.17–5.48) | 4.82s (4.73–5.10) |
| the build with the switch, syncs on | 5.27s (5.19–5.46) | 4.79s (4.74–4.96) |
| without the store's syncs | 5.24s (5.09–5.42) | 4.73s (4.63–4.80) |
| without any sync | 5.18s (5.01–5.30) | 4.74s (4.59–5.01) |
| bun 1.5.0 | 3.15s (3.12–3.27) | 2.85s (2.68–2.90) |

| | bun's lead | of which syncs | Opal ÷ bun, with and without |
|---|---|---|---|
| Next.js cold | 2.12s | 0.09s, 4% | 1.67× → 1.64× |
| Next.js ci | 1.95s | 0.06s, 3% | 1.68× → 1.66× |
| Next.js cold, nothing written out first | 2.09s | 0.22s, 11% | 1.65× → 1.58× |
| Next.js ci, nothing written out first | 1.98s | 0.17s, 8% | 1.69× → 1.63× |
| express cold | 76ms | 36ms, 47% | 1.36× → 1.19× |
| express ci | 78ms | 35ms, 45% | 1.44× → 1.24× |

- **On a large app the sync is not what makes the difference.** A sync is running for about half of a ci install, but beside the work and not instead of it: other packages are unpacked and downloaded meanwhile.
- **On a small one it is nearly half**, some 35ms, because there is nothing left to do while the last one runs. Vite's React starter, in between, shows no difference larger than its noise.
- **Two of the differences are small enough to doubt.** The Next.js ranges overlap with and without, and leaving out the last six syncs made ci no faster. That they are small is what the runs agree on.

**Where the time goes instead is the kernel.** For the ci install, medians of five:

| | Wall | User CPU | System CPU |
|---|---|---|---|
| Opal, on the disk | 4.75s | 2.5s | 21.9s |
| bun, on the disk | 2.75s | 1.3s | 6.4s |
| Opal, in memory | 1.96s | 2.6s | 9.1s |
| bun, in memory | 1.51s | 1.2s | 3.0s |

Opal makes 321,000 system calls for it and bun 117,000. Of opal's, 85,000 ask whether a file is in the store already and hear that it isn't: four times for each file, twice where 0.5.0 would have put it. Another 21,000 each rename a file to its key, set its mode, and set its time. bun writes a package's files where they are to stay, in a folder it renames once. How much each of these costs hasn't been measured.

Raw samples: [`results/sync-cost-next-20261224.json`](./results/sync-cost-next-20261224.json), [`results/sync-cost-next-unflushed-20261224.json`](./results/sync-cost-next-unflushed-20261224.json), [`results/sync-cost-small-20261224.json`](./results/sync-cost-small-20261224.json), and in memory, where the syncs make no difference, [`results/sync-cost-next-memory-20261224.json`](./results/sync-cost-next-memory-20261224.json).

## Concurrent installs on one store

Every project on a machine shares one store, and until this harness nothing had run more than two installs against it at once. [`concurrent-installs.py`](./concurrent-installs.py) starts N `opal install`s together, each in its own copy of one project, all on one empty `OPAL_CACHE_DIR`, all through [`registry-proxy.py`](./registry-proxy.py), a proxy in front of the public registry that counts every request. Then it runs `opal cache verify` on the store and compares every project's `node_modules` and `opal.lock` with a reference install, file for file.

```sh
python3 benchmarks/concurrent-installs.py express --opal ~/opal-bench/<build>/opal --n 1,2,4,8,16,32
python3 benchmarks/concurrent-installs.py next --opal ~/opal-bench/<build>/opal --n 1,2,4,8
```

**Tarball requests per tarball** is 1.0 when each tarball was downloaded once for the whole run, and N when every install downloaded everything. **Peak memory** is each install's own, read through GNU time and summed. Read straight from `wait4` it would be wrong: on Linux, `exec` carries a parent's peak into its child's `ru_maxrss`, so every install would report at least the harness's own size (`/bin/true` started by a 500 MB process reads 511 MB). The figures in the tables from 0.4.0 and before come from `wait4` too, and stand: `compare-pms.py`'s own size was about 11 MB then, under every figure it reported.

### Results: 2026-10-15, master `3045ff6` (0.4.0 plus the v0.4.1 changes)

Laptop: AMD Ryzen 5 5625U (WSL limited to 8 of 12 threads), 16 GB RAM, Linux under WSL2. Binary SHA-256 `51a82cbbe36b4bd6ab1c612d35fbdb198e21deb43f9309d4ef63a2dca3aa0d82`. Raw results: [`concurrent-express-20261015-085359.json`](./results/concurrent-express-20261015-085359.json), [`concurrent-next-20261015-091207.json`](./results/concurrent-next-20261015-091207.json).

**express** (68 packages):

| N | Wall | vs N = 1 | Failed | Peak memory, summed | `cache verify` | Trees equal | Store | Tarball requests per tarball | Packument requests per package |
|---|---|---|---|---|---|---|---|---|---|
| 1 | 1.39s | 1.00× | 0 | 25 MB | clean | 1 of 1 | 10 MB | 1.0 | 1.0 |
| 2 | 1.50s | 1.08× | 0 | 46 MB | clean | 2 of 2 | 10 MB | 2.0 | 1.57 |
| 4 | 2.02s | 1.46× | 0 | 82 MB | clean | 4 of 4 | 10 MB | 3.0 | 2.12 |
| 8 | 2.79s | 2.00× | 0 | 195 MB | clean | 8 of 8 | 10 MB | 6.43 | 3.28 |
| 16 | 3.82s | 2.75× | 0 | 272 MB | clean | 16 of 16 | 10 MB | 5.28 | 4.89 |
| 32 | 6.53s | 4.70× | 0 | 405 MB | clean | 32 of 32 | 10 MB | 4.38 | 6.86 |

**Next.js** (418 package names):

| N | Wall | vs N = 1 | Failed | Peak memory, summed | `cache verify` | Trees equal | Store | Tarball requests per tarball | Packument requests per package |
|---|---|---|---|---|---|---|---|---|---|
| 1 | 56.82s | 1.00× | 0 | 501 MB | clean | 1 of 1 | 820 MB | 1.0 | 1.0 |
| 2 | 71.37s | 1.26× | 0 | 996 MB | clean | 2 of 2 | 820 MB | 1.94 | 1.6 |
| 4 | 93.20s | 1.64× | 0 | 1951 MB | clean | 4 of 4 | 820 MB | 3.52 | 2.55 |
| 8 | 199.24s | 3.51× | 0 | 3816 MB | clean | 8 of 8 | 820 MB | 5.68 | 2.45 |

### What these show

- **The store stays correct.** At every N, up to 32 on express and 8 on Next.js, `cache verify` was clean and every project's tree and lockfile equalled the reference's.
- **Installs don't queue behind one another.** Each holds the store's lock shared, so nothing serializes them there. Wall time grows with the bytes the run downloads, not with N times one install: express at N = 32 took 4.7× one install, Next.js at N = 8 3.5×.
- **They do download the same tarballs.** Opal shares a download only within one process, so installs started together fetch what they need for themselves: 5.7 requests per tarball for Next.js at N = 8, where 8 would mean every install fetched everything. The rest found the package already stored, having started a moment later. On express the ratio peaks at 6.4 (N = 8) and falls to 4.4 at N = 32, as 32 start times spread further apart. Next.js is bandwidth-bound, so those extra bytes are most of its 3.5×.
- **Memory is per install.** Eight Next.js installs at once peak at 3.8 GB in all, about 480 MB each, the same as one install alone.

Two earlier runs were wrong because of the harness, not Opal. The proxy listened with Python's default backlog of 5, so at N = 32 dropped connections waited on TCP's retransmit and 4 of 32 installs took 30s. It also read each packument whole before sending any of it, so on a saturated link a Next.js packument outlasted Opal's 30-second time-to-first-byte limit, and 2 of 8 installs failed after their retries. Both are fixed in the proxy, and neither result is in a table.

## The internal install benchmark

`cargo bench -p opal-pm --bench install-pipeline` measures Opal alone against a synthetic `file://` registry with a simulated round-trip time, so it doesn't depend on the public registry or the network:

```sh
cargo bench -p opal-pm --bench install-pipeline -- --rtt-ms 25 --scenario cold
```

Its scenarios are `cold`, `resolve`, `link`, and `noop`. CI runs it on every push and posts the numbers to the job summary (the "Install benchmark (tracked, not gated)" job). It never fails a build, because benchmarks are noisier than tests.

It has two workloads, and they answer different questions:

- **The default** is 64 small packages whose files compress to almost nothing, so a download costs one round trip and no transfer time. It shows time spent waiting on round trips and local work, and nothing about download size. A change that overlaps requests looks several times better here than it is on a real network: parallel fetching measured 6.8× on this workload and about 2.4× on the real Next.js tree.
- **`--workload scaffold`** has the Next.js scaffold's totals, measured on 2026-10-01: 364 packages, about 20,000 files, about 540 MB unpacked, and about 153 MiB of tarballs. Pair it with `--bandwidth-mbit`, which charges every response's bytes against one link that all requests share, so overlapping requests can't shorten the transfer:

  ```sh
  cargo bench -p opal-pm --bench install-pipeline -- --workload scaffold \
    --rtt-ms 70 --bandwidth-mbit 37 --scenario cold --iterations 2
  ```

  37 Mbit/s and 70 ms are what one network measured on one afternoon (157 MB in 34s over 16 connections), not constants; set them to the network you care about. At those values the benchmark's fetch took 41s where the real tree's took 43–44s the same afternoon. Generating the fixture takes one to two minutes.

  **Read this workload as a floor on transfer time, not a prediction of a real install.** It models one shared link and nothing else: no limit on what a single connection carries, and a bandwidth that never changes. So it credits parallel downloading with more than a real network gives: it measured parallel fetching at about 5× where the real tree, in the same machine state, showed 2.7×. Use it to see whether a change adds or removes transfer and round trips, and measure the real tree before quoting a speedup.

### Scaling: package count and peak memory

`--workload wide-N` is N packages the project depends on directly, each with 12 published versions and 6 small files: install cost as a plain function of package count. Every scenario also reports the peak memory of one more install, done by a copy of the benchmark that does nothing else and reads its own peak (`VmHWM`, for the reason given under [Concurrent installs](#concurrent-installs-on-one-store)). The other named workloads are `deep-N`, `dedup-heavy`, `diamond`, and `conflicting-ranges`; `--help` says what each asks.

```sh
cargo bench -p opal-pm --bench install-pipeline -- --workload wide-1000 --rtt-ms 25 --iterations 3
```

**Results: 2026-10-15,** laptop as above, 25 ms simulated round trip, median of 3, master `85a84e6` for wide-100 and wide-500 and `fc87d19` for the rest (the benchmark's code is the same in both). Raw results: [`results/scaling-*-20261015.json`](./results/).

| Workload | Placements | cold | resolve | link | noop | Peak, cold | resolve | link | noop | Tarballs |
|---|---|---|---|---|---|---|---|---|---|---|
| wide-100 | 100 | 0.75s | 0.02s | 0.12s | 0.01s | 23 MiB | 5 MiB | 5 MiB | 5 MiB | 0 MiB |
| wide-500 | 500 | 3.32s | 0.05s | 0.53s | 0.05s | 32 MiB | 11 MiB | 10 MiB | 10 MiB | 1 MiB |
| wide-1000 | 1,000 | 6.74s | 0.09s | 1.04s | 0.11s | 39 MiB | 17 MiB | 16 MiB | 16 MiB | 2 MiB |
| wide-2500 | 2,500 | 17.26s | 0.22s | 2.70s | 0.22s | 60 MiB | 36 MiB | 34 MiB | 34 MiB | 6 MiB |
| wide-5000 | 5,000 | 34.51s | 0.41s | 5.01s | 0.50s | 92 MiB | 68 MiB | 64 MiB | 64 MiB | 12 MiB |
| wide-10000 | 10,000 | 73.11s | 0.98s | 11.16s | 0.85s | 158 MiB | 132 MiB | 125 MiB | 123 MiB | 24 MiB |
| scaffold | 409 | 6.08s | - | - | 0.04s | 85 MiB | - | - | 12 MiB | 153 MiB |
| dedup-heavy | 4,521 | 12.46s | - | - | 0.52s | 58 MiB | - | - | 32 MiB | 4 MiB |

What it shows:

- **Time grows linearly with packages:** about 7 ms per package for a cold install at a 25 ms round trip, most of it fetching.
- **So does memory, and it stays small:** about 14 KiB per package cold and 12 KiB warm, on top of about 22 MiB. 10,000 packages peak at 158 MiB.
- **Package count doesn't explain Opal's 491 MB on the Next.js app; its metadata does.** Measured the same day with GNU time on the real app, a cold install, which resolves, peaked at 494 MiB, and a lockfile-only install, which reads no metadata, at 172 MiB. Those 418 packuments are 185 MiB of JSON on disk, and the resolver keeps every one for the whole run. The packuments here have 12 versions each; real ones have hundreds or thousands.
- **Bytes in flight come next.** The scaffold workload, with real-sized tarballs, peaks at 85 MiB cold against 12 MiB for a no-op: up to 16 tarballs are held in memory at once.

## Bundling: esbuild's three.js benchmark

`opal build` against esbuild, rolldown, and bun on the fixture esbuild's own published numbers use (`make bench-three` in esbuild's repository): three.js r108's `src` copied ten times, 3,701 files, and an entry that imports each copy as a namespace and re-exports it. The harness is [`compare-bundlers.py`](./compare-bundlers.py).

The method is this file's:

- **Same work.** Every tool writes one ES module with a source map, unminified, since opal does not minify. esbuild with `--minify`, its published configuration, is timed too, for scale.
- **Correctness.** Before timing, each tool's bundle is imported under Node, and its export names and a `Vector3` computation are compared with the unbundled program's. A tool whose bundle fails gets no number.
- **Interleaving.** 2 untimed rounds, then 10 timed ones. Each round runs every tool once, starting from a different tool each round.
- **Measurement.** Wall time and peak RSS come from `wait4` on the tool's process. esbuild runs as its native binary, not the Node shim npm installs; rolldown's CLI is a Node program and runs as one.
- **opal twice.** With its module graph cache emptied before each run (untimed), and with the cache warm, which is a rebuild of an unchanged project. Its phase timers (`--timings`) are the median of 5 more builds of each kind.

### Results: 2026-10-25, `bundler-p0` at `17dbd45`

AMD Ryzen 5 5625U (WSL limited to 8 of 12 threads), 16 GB RAM, Linux under WSL2, Node 24.19.0. Raw samples: [`results/bundlers-20261025-020040.json`](./results/bundlers-20261025-020040.json). The run's `repository` field reads `c66e870-dirty`: the binary was built from `c66e870` with the parallel build uncommitted, and that change was then committed unaltered as `17dbd45`. Its `opal --revision` reads `84c7a7f`, a stale value the build script did not refresh in this worktree; the SHA-256 of the binary is recorded too.

| | Median | Min | Max | Peak memory | Bundle |
|---|---|---|---|---|---|
| opal, graph cache empty | 867 ms | 806 ms | 1128 ms | 302 MB | 11.1 MB |
| opal, graph cache warm | 654 ms | 624 ms | 755 ms | 302 MB | 11.1 MB |
| opal before `17dbd45`, cache warm | 1111 ms | 1079 ms | 1573 ms | 285 MB | 11.1 MB |
| esbuild 0.28.2 | 708 ms | 693 ms | 772 ms | 535 MB | 10.8 MB |
| esbuild 0.28.2 `--minify` | 714 ms | 658 ms | 816 ms | 532 MB | 6.1 MB |
| rolldown 1.2.13 | 1682 ms | 1651 ms | 1766 ms | 722 MB | 10.1 MB |
| bun 1.4.2 | **418 ms** | **402 ms** | **437 ms** | 336 MB | 10.6 MB |

opal's phases, median of 5 builds each:

| | resolve | parse | link | print | write |
|---|---|---|---|---|---|
| graph cache empty | 278 ms | 160 ms | 64 ms | 170 ms | 527 ms |
| graph cache warm | 57 ms | 187 ms | 67 ms | 175 ms | 83 ms |
| before `17dbd45`, warm | 56 ms | 409 ms | 187 ms | 299 ms | 83 ms |

### What these show

- **bun is fastest, opal with a warm graph is second, and esbuild is close behind.** Without the graph cache, opal is about 20% slower than esbuild. rolldown, which starts in Node, is slowest.
- **Parallel parse and print made opal 1.7× faster on this fixture.** The row before `17dbd45` is the sequential build, timed on the same rounds; the harness checked that both builds wrote the same bundle and map, byte for byte.
- **opal has the lowest peak memory of the five,** 302 MB against bun's 336 MB and esbuild's 535 MB.
- **The empty-cache write phase is an artifact of the method.** Each of those builds runs right after the cache directory is deleted. On a three-copy fixture, the cold write phase measured the same as the warm one.
- **The bundles do not all promise the same.** opal keeps every function's and class's `.name` and the program's evaluation order, as [SEMANTICS.md](../crates/opal-bundler/SEMANTICS.md) requires. esbuild by default does not keep names, and [the arbiter runs](../crates/opal-bundler/tests/arbiters/RESULTS.md) show where each bundler's output behaves differently from the program.

### Reproducing

You need git, Node, bun on `PATH`, and `npm ci` in `crates/opal-bundler/tools` for esbuild and rolldown. The first run clones three.js r108 into `target/bench-bundlers`. A run takes a few minutes.

```sh
cargo build --release -p opal-cli
python3 benchmarks/compare-bundlers.py --opal target/release/opal
```

- `--baseline <binary>` times a second opal build on the same rounds, and checks that it writes the same bundle.
- `--runs N` sets the number of timed rounds (default 10).
- `--results DIR` sets where the raw samples go (default `benchmarks/results/`).

## opal test

`opal test` against the runners it stands in for, on the same tests: [`test-runners.py`](./test-runners.py). Every file holds the same ten tests:

- a describe block with a `beforeEach`;
- `toBe`, `toEqual`, `toThrow`, an async test, `toMatch`, `toContain`, `toBeFalsy`, `toBeCloseTo`, `toBeNull` and a counter.

node --test gets them written for `node:test`. The project is 1, 40 or 400 such files.

What a row costs depends on its isolation model, what one test file can see of another, so each row names it:

- **opal test** gives every file a fresh `vm` context and its own module registry, as Jest does. It runs them in long-lived Node workers, which keep the compiled framework and the V8 code cache between files.
- **Jest** builds the same per-file `vm` context in worker processes it starts for the run.
- **Vitest** isolates each file in its own worker with its own module graph, unless `--no-isolate` lets the files in a worker share modules.
- **node --test** starts a process per file.
- **bun test** runs every file in one global scope, so nothing isolates one file from the next.

The method is the engine-floor harness's:

- **Rounds.** Each round runs a short hyperfine block per command, in an order shuffled per round. All samples are pooled, and min and median come from the pool, so a slow minute lands on every runner.
- **Defaults and caches.** Each runner runs with its own defaults: its own worker count, and its own caches warm from warmup runs.
- **Checked first.** Before timing, every command runs once and has to report all its tests passing.
- **Ratios.** They are medians against opal test's median at the same size.

```sh
python3 benchmarks/test-runners.py           # 1, 40 and 400 files
python3 benchmarks/test-runners.py --quick   # one round, to check the commands
```

### Results: 2026-10-25, `32da493`

Laptop: AMD Ryzen 5 5625U (WSL limited to 8 of 12 threads), Linux 6.6 under WSL2. Node 24.19.0, Jest 30.5.2, Vitest 4.1.12, bun 1.4.2, hyperfine 1.20.0. No other process was runnable when any block started. Raw samples: [`results/test-runners-20261025-174232.json`](./results/test-runners-20261025-174232.json).

**1 file, 10 tests** (5 rounds of 6 runs each):

| runner | isolation | min | median | × opal test |
|---|---|---:|---:|---:|
| opal test | vm context per file, warm Node workers | 73 ms | 79 ms | 1.00 |
| jest 30.5.2 | vm context per file, worker processes | 550 ms | 569 ms | 7.21 |
| vitest 4.1.12 | worker and module graph per file | 508 ms | 521 ms | 6.59 |
| vitest 4.1.12 --no-isolate | modules shared within a worker | 508 ms | 525 ms | 6.65 |
| bun test 1.4.2 | none: one global scope | 8 ms | 9 ms | 0.11 |
| node --test 24.19 | process per file | 119 ms | 124 ms | 1.57 |

**40 files, 400 tests** (3 rounds of 4):

| runner | isolation | min | median | × opal test |
|---|---|---:|---:|---:|
| opal test | vm context per file, warm Node workers | 219 ms | 225 ms | 1.00 |
| jest 30.5.2 | vm context per file, worker processes | 1.00 s | 1.03 s | 4.59 |
| vitest 4.1.12 | worker and module graph per file | 1.97 s | 2.02 s | 8.98 |
| vitest 4.1.12 --no-isolate | modules shared within a worker | 761 ms | 771 ms | 3.42 |
| bun test 1.4.2 | none: one global scope | 19 ms | 20 ms | 0.09 |
| node --test 24.19 | process per file | 712 ms | 739 ms | 3.29 |

**400 files, 4,000 tests** (3 rounds of 2):

| runner | isolation | min | median | × opal test |
|---|---|---:|---:|---:|
| opal test | vm context per file, warm Node workers | 965 ms | 1.00 s | 1.00 |
| jest 30.5.2 | vm context per file, worker processes | 3.17 s | 3.20 s | 3.18 |
| vitest 4.1.12 | worker and module graph per file | 16.42 s | 16.63 s | 16.57 |
| vitest 4.1.12 --no-isolate | modules shared within a worker | 1.99 s | 2.02 s | 2.02 |
| bun test 1.4.2 | none: one global scope | 102 ms | 105 ms | 0.10 |
| node --test 24.19 | process per file | 6.57 s | 6.69 s | 6.67 |

What these show:

- **Isolation sets the floor.** bun test, which isolates nothing, stays about 10 times faster than opal test at every size. Among the runners that give each file its own globals and modules, opal test is the fastest at every size.
- **Against Jest, the gap narrows as files are added:** 7.2× at 1 file, 4.6× at 40, 3.2× at 400. Most of what opal saves is Jest's start: about 500 ms of Node workers, configuration and haste map before the first test runs. Per file, opal still spends about 10 ms of a worker's time, and that is what decides the larger sizes:
  - a fresh context;
  - Jest's framework evaluated in it, chalk and `expect` included, as Jest evaluates them per file;
  - the run;
  - the report.
- **Against Vitest, the gap widens with files:** 6.6× at 1 file, 16.6× at 400. Vitest isolates by giving each file its own worker and module graph, and that costs it about 40 ms a file here. With `--no-isolate` it takes 2.0× opal's time at 400 files, and its files then share their modules.
- **node --test** starts a Node process per file, which on this machine costs about 30 ms before the file does anything.

An earlier run the same day, at `e23f7eb`, before the per-file changes in `32da493`, measured opal test at 82 ms, 242 ms and 1.14 s ([raw](./results/test-runners-20261025-173046.json)).

On the Nest 12 scaffold's suite, one test file loading 401 ES modules that opal transforms, `opal test` takes 690 ms and `vitest run` 877 ms (hyperfine, 5 runs each, same session, `e23f7eb`).

## Budgets

A budget is a ratio Opal is meant to stay under: its median time over another tool's median for the same work, on the same machine, in the same run. A ratio holds across hardware where a time doesn't, so each is stated once. [`budgets.py`](./budgets.py) lists them and [`budgets.json`](./budgets.json) is where Opal stood when they were last recorded.

Nothing fails on these yet. They are the numbers each budget is held to once it becomes a CI check, and a budget that turns out wrong gets changed in `budgets.py`, in a commit that says why. Startup's syscalls and page faults are gated already, by [`runtime-budget.json`](./runtime-budget.json).

`budgets.py` measures nothing. It divides medians from three benchmarks' raw samples:

- **Running a file**: [`compare-runtimes.py bench`](./compare-runtimes.py), the `hello` and `hello-ts` workloads. `hello-ts` is the same one line with a type annotation, in a `.ts` file. Runs are warm, so Opal reads the stripped source from its cache, as it does on every run of a file after the first.
- **Installing**: [`compare-pms.py next`](./compare-pms.py), the scenarios run with each tool's frozen-lockfile command. `ci-cached` has the lockfile and a full cache and no `node_modules`; `ci-frozen` has the lockfile alone, so it downloads everything.
- **Testing**: [`test-suites.py hono`](./test-suites.py), hono's own suite at a pinned commit under Vitest and under `opal test`. The two are timed against each other only if every test that passes under Vitest passes under `opal test`; a runner that skips part of a suite would win by it.

### Baseline: 2026-12-21, opal 0.5.0

Laptop: AMD Ryzen 5 5625U (WSL limited to 8 of 12 threads), 16 GB RAM, Linux under WSL2. A local release build of 0.5.0, node 24.19.0, npm 12.0.2, bun 1.4.2, Vitest 5.0.1. Raw samples: [runtimes](./results/runtimes-20261221-223812.json) (10 rounds of 20 runs), [installs](./results/next-20261221-224921.json) (3 rounds of `ci-frozen`, 5 of `ci-cached`), [hono](./results/test-suites-hono-20261221-225227.json).

| Timed | Opal | Against | Its time | Ratio | Budget | |
|---|---|---|---|---|---|---|
| `opal run hello.js` | 10.9 ms | node | 27.9 ms | 0.39× | at most 0.5× | met |
| `opal run hello.js` | 10.9 ms | bun | 4.9 ms | 2.20× | at most 2× | **not met** |
| `opal run hello.ts` | 11.4 ms | node | 69.3 ms | 0.16× | at most 0.5× | met |
| `opal install --frozen-lockfile`, store full, no `node_modules`, Next.js starter | 1.41 s | `npm ci` | 15.25 s | 0.09× | at most 0.25× | met |
| `opal install --frozen-lockfile`, store full, no `node_modules`, Next.js starter | 1.41 s | `bun install --frozen-lockfile` | 1.22 s | 1.16× | at most 1.5× | met |
| `opal install --frozen-lockfile`, empty store, Next.js starter | 22.79 s | `npm ci` | 20.65 s | 1.10× | at most 0.6× | **not met** |
| `opal test` on hono's suite | - | vitest | - | - | at most 1× | not measured: opal test passes 3,500 of the 5,713 tests vitest passes, and reports no test at all in 24 of the 112 files |

Four of the seven are met, two are missed, and one can't be measured yet.

- **`hello.js` against bun is 10% over.** Opal takes 10.9 ms and bun 4.9 ms. `opal --version`, which starts no engine, takes 2.5 ms, so about 8 ms is V8 starting from its snapshot and the bootstrap.
- **A cold install is download-bound, and Opal's download is the slowest of the three.** Of Opal's 22.8 s, its own summary puts 21.6 s in fetching; `npm ci` takes 20.7 s and bun 12.4 s for the same tarballs over the same connection. The budget of 0.6× `npm ci` is a long way off: this run measured 1.10×.
- **`opal test` doesn't run hono's suite yet**, so there is no time to compare. Of the 5,713 tests that pass under Vitest, 3,500 pass under `opal test`. 24 of the 112 test files report no test at all, for four reasons:
  - 11 need `punycode/`, a specifier with a trailing slash that jsdom's dependencies use to get the package and not Node's built-in, and that `opal test` doesn't resolve;
  - 7 give `describe` an `async` callback, which Vitest allows and Jest's rules, which `opal test` follows, refuse;
  - 4 import through a cycle that reads `baseMimes` before the module defining it has run;
  - 2 need the JSX import source the project sets in `vitest.config.ts`, which `opal test` doesn't read.

  One run of each, for scale and not as a ratio: `opal test` 10.3 s, over all 152 test files it finds in the repository; Vitest 14.4 s over the 112 of its `main` project.

To record a new baseline, with a release build of opal on `PATH` or passed as `--opal`:

```sh
python3 benchmarks/compare-runtimes.py bench
python3 benchmarks/compare-pms.py next --tools opal,npm,bun --no-disk \
    --rounds cold=1,ci=3,ci-frozen=3,warm=5,ci-cached=5,noop=0,add=0
python3 benchmarks/test-suites.py hono --opal "$(command -v opal)"
python3 benchmarks/budgets.py record --runtimes benchmarks/results/runtimes-<stamp>.json \
    --installs benchmarks/results/next-<stamp>.json --tests benchmarks/results/test-suites-hono-<stamp>.json
```
