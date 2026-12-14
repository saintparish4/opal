# opal vs npm, pnpm and bun: Runpod CPU pod benchmark, 2026-12-13

Benchmark of opal v0.4.3 against npm, pnpm and bun with the repository's own harness, `benchmarks/compare-pms.py` at commit `5b71e39`, run unchanged on a Runpod CPU pod. Every one of the 240 runs (120 per project) succeeded.

Compare tools within one run, never across runs (from the harness docstring).

## Contents

- [Run summary](#run-summary)
- [Machine](#machine)
- [Tool versions](#tool-versions)
- [Commands](#commands)
- [express results](#express-results)
- [next results](#next-results)
- [Failed runs](#failed-runs)
- [Runs more than 2x slower than their median](#runs-more-than-2x-slower-than-their-median)
- [Caveats](#caveats)
- [All samples: express](#all-samples-express)
- [All samples: next](#all-samples-next)
- [Files and checksums](#files-and-checksums)

## Run summary

| | |
|---|---|
| Pod | `3u1mzqo8fst3ey`, Runpod Secure Cloud CPU pod, flavor `cpu5c` (Compute-Optimized), 8 vCPU, 16 GB RAM, 50 GB container disk, no volume |
| Data center | EUR-IS-1 |
| Price | $0.28/hr ($0.035 per vCPU-hour, from the Runpod CPU catalog) |
| Pod lifetime | created 2026-12-13 21:45:39 UTC, terminated about 21:59 UTC; termination confirmed by get-pod returning 404 |
| Benchmark | express 21:47:59 to 21:49:13 UTC, next 21:49:13 to 21:57:46 UTC, both exit 0 |
| Cost | $0.06 for the pod's lifetime |
| Rounds | cold=5, ci=5, warm=5, ci-cached=5, noop=5, add=5 |
| Tools | opal, npm, pnpm, bun (yarn not included) |
| Outcome | 240 of 240 runs exited 0 and passed the harness's `node -e` check |

## Machine

| | |
|---|---|
| CPU model (`lscpu`) | AMD EPYC 9575F 64-Core Processor (family 26, model 2), x86_64, max 5008 MHz, 256 MiB L3 |
| Host topology | 1 socket, 64 cores per socket, 2 threads per core, 128 logical CPUs, 1 NUMA node |
| CPUs given to the pod | 8 logical CPUs (cpuset 12,24,40,45,76,88,104,109); `nproc` = 8; cgroup `cpu.max` = `max 100000` (no quota) |
| Host load | load average about 42 on the 128-thread host at setup (shared machine) |
| Memory limit | cgroup `memory.max` = 16000000000 bytes (16 GB) |
| Kernel (`uname -r`) | 6.8.0-147-generic |
| OS (`/etc/os-release`) | Ubuntu 24.04.5 LTS (Noble Numbat) |
| Image | `runpod/base:3.1.0-ubuntu2404` (official Runpod template "CPU · Ubuntu 24.04 · 3.1.0") |
| Work folder | `/root/bench/work` on the container disk; `/workspace` is a plain folder, not a mounted volume |

`free -g` (inside the container this shows the host's memory, not the pod's 16 GB limit):

```
               total        used        free      shared  buff/cache   available
Mem:             503          67         115           1         326         435
Swap:              0           0           0
```

`df -T /root/bench/work`:

```
Filesystem     Type    1K-blocks   Used Available Use% Mounted on
overlay        overlay  52428800 737432  51691368   2% /
```

`free -m` as the harness recorded it at the start of the express run:

```
               total        used        free      shared  buff/cache   available
Mem:          515239       70321      114502        2003      336779      444918
Swap:              0           0           0
```

## Tool versions

| Tool | Version | How it was installed |
|---|---|---|
| Harness | `5b71e39ad8b232ca7d24d920d148eac0ddce53a4` | `git clone https://github.com/saintparish4/opal && git checkout 5b71e39` |
| opal | 0.4.3 (build `v0.4.3 (c9cfa3b)`) | `curl -fsSL https://opalx.dev/install.sh \| OPAL_VERSION=v0.4.3 bash`, which downloaded `opal-linux-x64.tar.gz` and reported "checksum verified" |
| Node | v24.22.3 | nvm (`nvm install 24.22.3`) |
| npm | 12.2.3 | `npm i -g npm@12.2.3` |
| pnpm | 12.29.0 | `npm i -g pnpm@12.29.0`; `pnpm` on PATH is the native `@pnpm/exe.linux-x64` ELF binary |
| bun | 1.4.5 | `curl -fsSL https://bun.sh/install \| bash -s bun-v1.4.5` |
| Python | 3.12.3 | from the image |

opal release binary check:

- SHA-256 of the binary that ran (recorded by the harness): `b9129755a90d98a657346ddeec21fd9fb7d11426b01d89acbfd099a3448c33d5`
- SHA-256 of the `opal` inside `https://github.com/saintparish4/opal/releases/download/v0.4.3/opal-linux-x64.tar.gz`, downloaded separately on the pod: `b9129755a90d98a657346ddeec21fd9fb7d11426b01d89acbfd099a3448c33d5` (identical)
- SHA-256 of that archive: `15fe14b9e0e2b0837b4b38f7a21c079b92fe99851ffd1969f08351c30848fd5d`

## Commands

```
mkdir -p /root/bench/results
for p in express next; do
  python3 benchmarks/compare-pms.py $p --opal "$(command -v opal)" --tools opal,npm,pnpm,bun \
    --rounds cold=5,ci=5,warm=5,ci-cached=5,noop=5,add=5 \
    --work /root/bench/work --results /root/bench/results
done
```

The install and add commands each tool ran, as the harness recorded them (`<work>` is the scratch folder):

| Tool | install | add |
|---|---|---|
| opal | `/root/.opal/bin/opal install --cache-dir <work>/cache/opal` | `/root/.opal/bin/opal add --cache-dir <work>/cache/opal <package>@<version>` |
| npm | `npm install --cache <work>/cache/npm --ignore-scripts --no-audit --no-fund --no-update-notifier` | `npm install --cache <work>/cache/npm --ignore-scripts --no-audit --no-fund --no-update-notifier <package>@<version>` |
| pnpm | `pnpm install --store-dir <work>/cache/pnpm-store --cache-dir <work>/cache/pnpm-cache --ignore-scripts --config.update-notifier=false` | `pnpm add --store-dir <work>/cache/pnpm-store --cache-dir <work>/cache/pnpm-cache --ignore-scripts --config.update-notifier=false <package>@<version>` |
| bun | `bun install --ignore-scripts` | `bun add --ignore-scripts <package>@<version>` |

`ci-cached` uses each tool's frozen-lockfile form (`opal install --frozen-lockfile`, `npm ci`, `pnpm install --frozen-lockfile`, `bun install --frozen-lockfile`) with the same flags.

## express results

Harness run started 2026-12-13T21:47:59. Raw samples: [`express-20261213-214913.json`](express-20261213-214913.json).

### express: median wall time (min–max), 2026-12-13T21:47:59

As printed by the harness:

| Tool | cold | ci | warm | ci-cached | noop | add | Peak RSS (cold) | Packages |
|---|---|---|---|---|---|---|---|---|
| opal 0.4.3 | 1.65s (1.63s–1.99s) | 868ms (801ms–2.41s) | 118ms (113ms–123ms) | 114ms (110ms–122ms) | 17ms (16ms–21ms) | 351ms (330ms–1.24s) | 93 MB | 65 |
| npm 12.2.3 | 2.41s (2.23s–2.50s) | 741ms (736ms–868ms) | 327ms (308ms–340ms) | 332ms (318ms–356ms) | 207ms (201ms–216ms) | 544ms (535ms–694ms) | 136 MB | 65 |
| pnpm 12.29.0 | 919ms (896ms–936ms) | 586ms (554ms–648ms) | 49ms (43ms–58ms) | 52ms (46ms–57ms) | 16ms (16ms–21ms) | 438ms (432ms–601ms) | 181 MB | 65 |
| bun 1.4.5 | 715ms (693ms–1.25s) | 325ms (305ms–487ms) | 11ms (10ms–16ms) | 12ms (11ms–16ms) | 5ms (5ms–6ms) | 259ms (254ms–407ms) | 93 MB | 65 |

### express: disk usage, each file counted once

| Tool | node_modules | Cache | One project, with its cache | A second copy adds |
|---|---|---|---|---|
| opal 0.4.3 | 4.0 MB | 4.2 MB | 4.6 MB | 0.3 MB |
| npm 12.2.3 | 3.9 MB | 1.2 MB | 5.2 MB | 3.9 MB |
| pnpm 12.29.0 | 3.8 MB | 6.4 MB | 6.6 MB | 0.1 MB |
| bun 1.4.5 | 3.9 MB | 3.9 MB | 4.0 MB | 0.1 MB |

Exact bytes from the JSON:

| Tool | node_modules | Cache | Project and cache | Second copy adds | Second install exit |
|---|---|---|---|---|---|
| opal | 4,231,168 | 4,444,160 | 4,800,512 | 356,352 | 0 |
| npm | 4,141,056 | 1,265,664 | 5,406,720 | 4,141,056 | 0 |
| pnpm | 4,009,984 | 6,758,400 | 6,893,568 | 135,168 | 0 |
| bun | 4,108,288 | 4,112,384 | 4,194,304 | 73,728 | 0 |

Median peak RSS per scenario in MB (see the caveat on the 93 MB floor):

| Tool | cold | ci | warm | ci-cached | noop | add |
|---|---|---|---|---|---|---|
| opal | 93 | 93 | 93 | 93 | 93 | 93 |
| npm | 136 | 107 | 93 | 93 | 93 | 93 |
| pnpm | 181 | 148 | 93 | 93 | 93 | 116 |
| bun | 93 | 93 | 93 | 93 | 93 | 93 |

## next results

Harness run started 2026-12-13T21:49:13. Raw samples: [`next-20261213-215746.json`](next-20261213-215746.json).

### next: median wall time (min–max), 2026-12-13T21:49:13

As printed by the harness:

| Tool | cold | ci | warm | ci-cached | noop | add | Peak RSS (cold) | Packages |
|---|---|---|---|---|---|---|---|---|
| opal 0.4.3 | 20.46s (19.95s–22.32s) | 16.80s (16.68s–18.26s) | 1.26s (1.09s–1.38s) | 1.23s (1.11s–1.36s) | 103ms (99ms–144ms) | 587ms (556ms–4.06s) | 474 MB | 378 |
| npm 12.2.3 | 16.88s (16.07s–17.22s) | 4.96s (4.68s–5.22s) | 3.63s (3.20s–3.88s) | 3.55s (3.39s–3.79s) | 345ms (335ms–356ms) | 660ms (630ms–751ms) | 483 MB | 367/368 |
| pnpm 12.29.0 | 2.81s (2.70s–2.94s) | 2.61s (2.32s–2.86s) | 417ms (328ms–446ms) | 395ms (340ms–458ms) | 17ms (16ms–21ms) | 549ms (512ms–2.26s) | 858 MB | 362 |
| bun 1.4.5 | 2.17s (1.97s–2.40s) | 1.50s (1.40s–1.71s) | 188ms (180ms–237ms) | 201ms (187ms–225ms) | 16ms (16ms–17ms) | 279ms (269ms–416ms) | 383 MB | 365 |

### next: disk usage, each file counted once

| Tool | node_modules | Cache | One project, with its cache | A second copy adds |
|---|---|---|---|---|
| opal 0.4.3 | 575.8 MB | 578.5 MB | 583.9 MB | 5.4 MB |
| npm 12.2.3 | 464.5 MB | 107.9 MB | 572.4 MB | 464.5 MB |
| pnpm 12.29.0 | 450.9 MB | 613.4 MB | 617.5 MB | 4.1 MB |
| bun 1.4.5 | 463.0 MB | 463.1 MB | 466.0 MB | 2.9 MB |

Exact bytes from the JSON:

| Tool | node_modules | Cache | Project and cache | Second copy adds | Second install exit |
|---|---|---|---|---|---|
| opal | 603,758,592 | 606,642,176 | 612,274,176 | 5,632,000 | 0 |
| npm | 487,067,648 | 113,152,000 | 600,219,648 | 487,055,360 | 0 |
| pnpm | 472,784,896 | 643,182,592 | 647,499,776 | 4,308,992 | 0 |
| bun | 485,539,840 | 485,568,512 | 488,648,704 | 3,072,000 | 0 |

Median peak RSS per scenario in MB (see the caveat on the 93 MB floor):

| Tool | cold | ci | warm | ci-cached | noop | add |
|---|---|---|---|---|---|---|
| opal | 474 | 157 | 93 | 93 | 93 | 291 |
| npm | 483 | 365 | 758 | 754 | 99 | 106 |
| pnpm | 858 | 745 | 171 | 171 | 93 | 364 |
| bun | 383 | 146 | 93 | 93 | 93 | 93 |

## Failed runs

- express: 0 failed of 120
- next: 0 failed of 120

A run counts as failed when the tool exits non-zero or the harness's check fails (`node -e` requiring the project's packages; for `add`, the added package must also be in node_modules).

## Runs more than 2x slower than their median

Each run compared with the median of its own tool and scenario in the same project.

| Project | Scenario | Round | Tool | Wall | Median | Ratio | opal's own summary line |
|---|---|---|---|---|---|---|---|
| express | ci | 5 | opal | 2.41s | 868ms | 2.78x | 65 packages installed [2.3s]  (fetch 2.2s, link 108ms) |
| express | add | 1 | opal | 1.24s | 351ms | 3.53x | 66 packages installed [1.2s]  (resolve 1.0s, fetch 107ms, link 14ms) |
| express | add | 2 | opal | 1.16s | 351ms | 3.31x | 67 packages installed [1.1s]  (resolve 279ms, fetch 837ms, link 22ms) |
| next | add | 1 | opal | 4.06s | 587ms | 6.92x | 373 packages installed [3.9s]  (resolve 3.6s, fetch 302ms, link 49ms) |
| next | add | 2 | opal | 1.50s | 587ms | 2.56x | 374 packages installed [1.4s]  (resolve 391ms, fetch 957ms, link 70ms) |
| next | add | 1 | pnpm | 2.26s | 549ms | 4.11x | - |

In next, opal's first `add` re-resolved the whole tree (its log shows `Resolving [433/433]`, resolve 3.6s); the later adds resolved in about 350ms.

## Caveats

1. **Peak RSS has a floor of about 93 MB.** The harness takes RSS from `wait4`, and on Linux a child's reported peak never falls below the parent Python's own peak RSS. Before the first run the harness reads the whole 84 MB opal binary into memory to hash it, so the parent peaks at about 93 MB. Checked on the pod: `true`, spawned the same way from a fresh Python, reported exactly that Python's own peak (7168 KB). Every 93 MB in these results is the floor rather than the tool's real usage. That covers express's Peak RSS (cold) for opal and bun, and most warm, ci-cached and noop values. The next cold values (358 to 968 MB) are above the floor and real.
2. **opal's Next.js cold and ci times are almost all fetch.** Its fetch phase took 15.7s to 17.8s in every cold and ci round, while pnpm and bun installed the same tree in 2s to 3s on the same pod and network. Every round looks the same, so it isn't noise.
3. **pnpm ran as the native `@pnpm/exe` binary.** The commands don't pass `--pnpm`, so the harness ran `pnpm` from PATH, which is the native binary. The harness docstring says the README's numbers launched pnpm as `node <pnpm.mjs>`, so pnpm here isn't directly comparable with the README.
4. **The JSON's `host` field says "128 threads".** It comes from Python's `os.cpu_count()`, which counts the host's CPUs. The pod could use 8.
5. **The host was shared** (load average about 42 on 128 threads). The harness interleaves tools round by round, so swings land on every tool, but absolute times may differ on a quieter machine.
6. **The Packages column counts directories,** so it differs by tool (next: opal 378, npm 367/368, pnpm 362, bun 365). opal's own summary line says 372 packages installed.

## All samples: express

In run order. Wall time and peak RSS come from `wait4` on the tool's process.

| Scenario | Round | Tool | Wall | Wall (s, raw) | Peak RSS (MB) | Exit | Check | Packages | Added | opal summary |
|---|---|---|---|---|---|---|---|---|---|---|
| cold | 1 | opal | 1.99s | 1.9913 | 93 | 0 | ok | 65 | - | 65 packages installed [1.9s]  (resolve 1.0s, fetch 875ms, link 89ms) |
| cold | 1 | npm | 2.47s | 2.4658 | 130 | 0 | ok | 65 | - | - |
| cold | 1 | pnpm | 935ms | 0.9350 | 166 | 0 | ok | 65 | - | - |
| cold | 1 | bun | 693ms | 0.6927 | 93 | 0 | ok | 65 | - | - |
| cold | 2 | npm | 2.26s | 2.2584 | 135 | 0 | ok | 65 | - | - |
| cold | 2 | pnpm | 936ms | 0.9364 | 199 | 0 | ok | 65 | - | - |
| cold | 2 | bun | 715ms | 0.7153 | 93 | 0 | ok | 65 | - | - |
| cold | 2 | opal | 1.65s | 1.6498 | 93 | 0 | ok | 65 | - | 65 packages installed [1.6s]  (resolve 947ms, fetch 584ms, link 92ms) |
| cold | 3 | pnpm | 896ms | 0.8960 | 181 | 0 | ok | 65 | - | - |
| cold | 3 | bun | 823ms | 0.8235 | 93 | 0 | ok | 65 | - | - |
| cold | 3 | opal | 1.82s | 1.8217 | 93 | 0 | ok | 65 | - | 65 packages installed [1.7s]  (resolve 955ms, fetch 732ms, link 103ms) |
| cold | 3 | npm | 2.50s | 2.4970 | 139 | 0 | ok | 65 | - | - |
| cold | 4 | bun | 1.25s | 1.2469 | 93 | 0 | ok | 65 | - | - |
| cold | 4 | opal | 1.63s | 1.6284 | 93 | 0 | ok | 65 | - | 65 packages installed [1.6s]  (resolve 973ms, fetch 537ms, link 90ms) |
| cold | 4 | npm | 2.41s | 2.4078 | 136 | 0 | ok | 65 | - | - |
| cold | 4 | pnpm | 906ms | 0.9060 | 176 | 0 | ok | 65 | - | - |
| cold | 5 | opal | 1.64s | 1.6448 | 93 | 0 | ok | 65 | - | 65 packages installed [1.6s]  (resolve 958ms, fetch 563ms, link 91ms) |
| cold | 5 | npm | 2.23s | 2.2339 | 138 | 0 | ok | 65 | - | - |
| cold | 5 | pnpm | 919ms | 0.9187 | 182 | 0 | ok | 65 | - | - |
| cold | 5 | bun | 705ms | 0.7051 | 93 | 0 | ok | 65 | - | - |
| ci | 1 | opal | 868ms | 0.8681 | 93 | 0 | ok | 65 | - | 65 packages installed [845ms]  (fetch 718ms, link 115ms) |
| ci | 1 | npm | 767ms | 0.7670 | 108 | 0 | ok | 65 | - | - |
| ci | 1 | pnpm | 648ms | 0.6478 | 197 | 0 | ok | 65 | - | - |
| ci | 1 | bun | 310ms | 0.3098 | 93 | 0 | ok | 65 | - | - |
| ci | 2 | npm | 741ms | 0.7409 | 105 | 0 | ok | 65 | - | - |
| ci | 2 | pnpm | 580ms | 0.5797 | 175 | 0 | ok | 65 | - | - |
| ci | 2 | bun | 487ms | 0.4874 | 93 | 0 | ok | 65 | - | - |
| ci | 2 | opal | 1.03s | 1.0296 | 93 | 0 | ok | 65 | - | 65 packages installed [1.0s]  (fetch 907ms, link 94ms) |
| ci | 3 | pnpm | 554ms | 0.5542 | 144 | 0 | ok | 65 | - | - |
| ci | 3 | bun | 371ms | 0.3709 | 93 | 0 | ok | 65 | - | - |
| ci | 3 | opal | 817ms | 0.8174 | 93 | 0 | ok | 65 | - | 65 packages installed [790ms]  (fetch 681ms, link 102ms) |
| ci | 3 | npm | 740ms | 0.7401 | 108 | 0 | ok | 65 | - | - |
| ci | 4 | bun | 305ms | 0.3049 | 93 | 0 | ok | 65 | - | - |
| ci | 4 | opal | 801ms | 0.8008 | 93 | 0 | ok | 65 | - | 65 packages installed [784ms]  (fetch 678ms, link 97ms) |
| ci | 4 | npm | 868ms | 0.8684 | 107 | 0 | ok | 65 | - | - |
| ci | 4 | pnpm | 595ms | 0.5947 | 148 | 0 | ok | 65 | - | - |
| ci | 5 | opal | 2.41s | 2.4136 | 93 | 0 | ok | 65 | - | 65 packages installed [2.3s]  (fetch 2.2s, link 108ms) |
| ci | 5 | npm | 736ms | 0.7361 | 107 | 0 | ok | 65 | - | - |
| ci | 5 | pnpm | 586ms | 0.5862 | 142 | 0 | ok | 65 | - | - |
| ci | 5 | bun | 325ms | 0.3253 | 93 | 0 | ok | 65 | - | - |
| warm | 1 | opal | 123ms | 0.1227 | 93 | 0 | ok | 65 | - | 65 packages installed [117ms]  (fetch 7ms, link 97ms) |
| warm | 1 | npm | 308ms | 0.3085 | 94 | 0 | ok | 65 | - | - |
| warm | 1 | pnpm | 58ms | 0.0583 | 93 | 0 | ok | 65 | - | - |
| warm | 1 | bun | 16ms | 0.0160 | 93 | 0 | ok | 65 | - | - |
| warm | 2 | npm | 327ms | 0.3270 | 93 | 0 | ok | 65 | - | - |
| warm | 2 | pnpm | 43ms | 0.0426 | 93 | 0 | ok | 65 | - | - |
| warm | 2 | bun | 10ms | 0.0104 | 93 | 0 | ok | 65 | - | - |
| warm | 2 | opal | 118ms | 0.1175 | 93 | 0 | ok | 65 | - | 65 packages installed [112ms]  (fetch 7ms, link 93ms) |
| warm | 3 | pnpm | 49ms | 0.0489 | 93 | 0 | ok | 65 | - | - |
| warm | 3 | bun | 10ms | 0.0105 | 93 | 0 | ok | 65 | - | - |
| warm | 3 | opal | 115ms | 0.1148 | 93 | 0 | ok | 65 | - | 65 packages installed [108ms]  (fetch 6ms, link 90ms) |
| warm | 3 | npm | 340ms | 0.3400 | 93 | 0 | ok | 65 | - | - |
| warm | 4 | bun | 12ms | 0.0119 | 93 | 0 | ok | 65 | - | - |
| warm | 4 | opal | 113ms | 0.1129 | 93 | 0 | ok | 65 | - | 65 packages installed [109ms]  (fetch 6ms, link 92ms) |
| warm | 4 | npm | 329ms | 0.3289 | 94 | 0 | ok | 65 | - | - |
| warm | 4 | pnpm | 51ms | 0.0514 | 93 | 0 | ok | 65 | - | - |
| warm | 5 | opal | 122ms | 0.1220 | 93 | 0 | ok | 65 | - | 65 packages installed [116ms]  (fetch 6ms, link 100ms) |
| warm | 5 | npm | 327ms | 0.3270 | 93 | 0 | ok | 65 | - | - |
| warm | 5 | pnpm | 47ms | 0.0469 | 93 | 0 | ok | 65 | - | - |
| warm | 5 | bun | 11ms | 0.0112 | 93 | 0 | ok | 65 | - | - |
| ci-cached | 1 | opal | 110ms | 0.1097 | 93 | 0 | ok | 65 | - | 65 packages installed [104ms]  (fetch 5ms, link 90ms) |
| ci-cached | 1 | npm | 332ms | 0.3324 | 93 | 0 | ok | 65 | - | - |
| ci-cached | 1 | pnpm | 48ms | 0.0479 | 93 | 0 | ok | 65 | - | - |
| ci-cached | 1 | bun | 11ms | 0.0106 | 93 | 0 | ok | 65 | - | - |
| ci-cached | 2 | npm | 333ms | 0.3331 | 93 | 0 | ok | 65 | - | - |
| ci-cached | 2 | pnpm | 52ms | 0.0518 | 93 | 0 | ok | 65 | - | - |
| ci-cached | 2 | bun | 12ms | 0.0121 | 93 | 0 | ok | 65 | - | - |
| ci-cached | 2 | opal | 114ms | 0.1142 | 93 | 0 | ok | 65 | - | 65 packages installed [106ms]  (fetch 5ms, link 92ms) |
| ci-cached | 3 | pnpm | 52ms | 0.0523 | 93 | 0 | ok | 65 | - | - |
| ci-cached | 3 | bun | 11ms | 0.0112 | 93 | 0 | ok | 65 | - | - |
| ci-cached | 3 | opal | 122ms | 0.1217 | 93 | 0 | ok | 65 | - | 65 packages installed [114ms]  (fetch 7ms, link 92ms) |
| ci-cached | 3 | npm | 356ms | 0.3556 | 93 | 0 | ok | 65 | - | - |
| ci-cached | 4 | bun | 16ms | 0.0156 | 93 | 0 | ok | 65 | - | - |
| ci-cached | 4 | opal | 110ms | 0.1102 | 93 | 0 | ok | 65 | - | 65 packages installed [106ms]  (fetch 6ms, link 91ms) |
| ci-cached | 4 | npm | 318ms | 0.3183 | 93 | 0 | ok | 65 | - | - |
| ci-cached | 4 | pnpm | 46ms | 0.0461 | 93 | 0 | ok | 65 | - | - |
| ci-cached | 5 | opal | 121ms | 0.1205 | 93 | 0 | ok | 65 | - | 65 packages installed [116ms]  (fetch 7ms, link 93ms) |
| ci-cached | 5 | npm | 319ms | 0.3185 | 93 | 0 | ok | 65 | - | - |
| ci-cached | 5 | pnpm | 57ms | 0.0572 | 93 | 0 | ok | 65 | - | - |
| ci-cached | 5 | bun | 12ms | 0.0116 | 93 | 0 | ok | 65 | - | - |
| noop | 1 | opal | 16ms | 0.0157 | 93 | 0 | ok | 65 | - | 65 packages already installed [12ms] |
| noop | 1 | npm | 207ms | 0.2070 | 93 | 0 | ok | 65 | - | - |
| noop | 1 | pnpm | 16ms | 0.0156 | 93 | 0 | ok | 65 | - | - |
| noop | 1 | bun | 5ms | 0.0054 | 93 | 0 | ok | 65 | - | - |
| noop | 2 | npm | 201ms | 0.2009 | 93 | 0 | ok | 65 | - | - |
| noop | 2 | pnpm | 21ms | 0.0208 | 93 | 0 | ok | 65 | - | - |
| noop | 2 | bun | 5ms | 0.0054 | 93 | 0 | ok | 65 | - | - |
| noop | 2 | opal | 21ms | 0.0205 | 93 | 0 | ok | 65 | - | 65 packages already installed [15ms] |
| noop | 3 | pnpm | 16ms | 0.0162 | 93 | 0 | ok | 65 | - | - |
| noop | 3 | bun | 6ms | 0.0056 | 93 | 0 | ok | 65 | - | - |
| noop | 3 | opal | 16ms | 0.0157 | 93 | 0 | ok | 65 | - | 65 packages already installed [10ms] |
| noop | 3 | npm | 206ms | 0.2059 | 93 | 0 | ok | 65 | - | - |
| noop | 4 | bun | 5ms | 0.0054 | 93 | 0 | ok | 65 | - | - |
| noop | 4 | opal | 21ms | 0.0207 | 93 | 0 | ok | 65 | - | 65 packages already installed [13ms] |
| noop | 4 | npm | 211ms | 0.2112 | 93 | 0 | ok | 65 | - | - |
| noop | 4 | pnpm | 16ms | 0.0157 | 93 | 0 | ok | 65 | - | - |
| noop | 5 | opal | 17ms | 0.0171 | 93 | 0 | ok | 65 | - | 65 packages already installed [12ms] |
| noop | 5 | npm | 216ms | 0.2163 | 93 | 0 | ok | 65 | - | - |
| noop | 5 | pnpm | 21ms | 0.0208 | 93 | 0 | ok | 65 | - | - |
| noop | 5 | bun | 5ms | 0.0054 | 93 | 0 | ok | 65 | - | - |
| add | 1 | opal | 1.24s | 1.2376 | 93 | 0 | ok | 66 | mitt@3.0.1 | 66 packages installed [1.2s]  (resolve 1.0s, fetch 107ms, link 14ms) |
| add | 1 | npm | 535ms | 0.5350 | 93 | 0 | ok | 66 | mitt@3.0.1 | - |
| add | 1 | pnpm | 443ms | 0.4433 | 109 | 0 | ok | 66 | mitt@3.0.1 | - |
| add | 1 | bun | 255ms | 0.2549 | 93 | 0 | ok | 66 | mitt@3.0.1 | - |
| add | 2 | npm | 694ms | 0.6941 | 93 | 0 | ok | 67 | dayjs@1.11.13 | - |
| add | 2 | pnpm | 601ms | 0.6011 | 130 | 0 | ok | 67 | dayjs@1.11.13 | - |
| add | 2 | bun | 407ms | 0.4075 | 93 | 0 | ok | 67 | dayjs@1.11.13 | - |
| add | 2 | opal | 1.16s | 1.1620 | 93 | 0 | ok | 67 | dayjs@1.11.13 | 67 packages installed [1.1s]  (resolve 279ms, fetch 837ms, link 22ms) |
| add | 3 | pnpm | 438ms | 0.4376 | 117 | 0 | ok | 68 | kleur@4.1.5 | - |
| add | 3 | bun | 254ms | 0.2543 | 93 | 0 | ok | 68 | kleur@4.1.5 | - |
| add | 3 | opal | 351ms | 0.3509 | 93 | 0 | ok | 68 | kleur@4.1.5 | 68 packages installed [342ms]  (resolve 216ms, fetch 99ms, link 13ms) |
| add | 3 | npm | 537ms | 0.5375 | 93 | 0 | ok | 68 | kleur@4.1.5 | - |
| add | 4 | bun | 259ms | 0.2591 | 93 | 0 | ok | 69 | klona@2.0.6 | - |
| add | 4 | opal | 351ms | 0.3511 | 93 | 0 | ok | 69 | klona@2.0.6 | 69 packages installed [344ms]  (resolve 212ms, fetch 105ms, link 12ms) |
| add | 4 | npm | 544ms | 0.5439 | 93 | 0 | ok | 69 | klona@2.0.6 | - |
| add | 4 | pnpm | 432ms | 0.4317 | 116 | 0 | ok | 69 | klona@2.0.6 | - |
| add | 5 | opal | 330ms | 0.3303 | 93 | 0 | ok | 70 | dequal@2.0.3 | 70 packages installed [326ms]  (resolve 211ms, fetch 96ms, link 10ms) |
| add | 5 | npm | 568ms | 0.5683 | 93 | 0 | ok | 70 | dequal@2.0.3 | - |
| add | 5 | pnpm | 438ms | 0.4384 | 114 | 0 | ok | 70 | dequal@2.0.3 | - |
| add | 5 | bun | 260ms | 0.2596 | 93 | 0 | ok | 70 | dequal@2.0.3 | - |

## All samples: next

In run order. Wall time and peak RSS come from `wait4` on the tool's process.

| Scenario | Round | Tool | Wall | Wall (s, raw) | Peak RSS (MB) | Exit | Check | Packages | Added | opal summary |
|---|---|---|---|---|---|---|---|---|---|---|
| cold | 1 | opal | 20.25s | 20.2525 | 494 | 0 | ok | 378 | - | 372 packages installed [20.1s]  (resolve 3.4s, fetch 15.9s, link 704ms) |
| cold | 1 | npm | 16.80s | 16.8022 | 491 | 0 | ok | 368 | - | - |
| cold | 1 | pnpm | 2.79s | 2.7904 | 858 | 0 | ok | 362 | - | - |
| cold | 1 | bun | 1.97s | 1.9749 | 374 | 0 | ok | 365 | - | - |
| cold | 2 | npm | 16.07s | 16.0681 | 439 | 0 | ok | 368 | - | - |
| cold | 2 | pnpm | 2.70s | 2.6996 | 753 | 0 | ok | 362 | - | - |
| cold | 2 | bun | 2.06s | 2.0595 | 403 | 0 | ok | 365 | - | - |
| cold | 2 | opal | 20.59s | 20.5938 | 474 | 0 | ok | 378 | - | 372 packages installed [20.5s]  (resolve 3.6s, fetch 16.1s, link 661ms) |
| cold | 3 | pnpm | 2.94s | 2.9396 | 906 | 0 | ok | 362 | - | - |
| cold | 3 | bun | 2.40s | 2.4016 | 383 | 0 | ok | 365 | - | - |
| cold | 3 | opal | 22.32s | 22.3221 | 461 | 0 | ok | 378 | - | 372 packages installed [22.2s]  (resolve 3.6s, fetch 17.8s, link 657ms) |
| cold | 3 | npm | 16.88s | 16.8807 | 489 | 0 | ok | 368 | - | - |
| cold | 4 | bun | 2.17s | 2.1688 | 358 | 0 | ok | 365 | - | - |
| cold | 4 | opal | 19.95s | 19.9523 | 454 | 0 | ok | 378 | - | 372 packages installed [19.8s]  (resolve 3.4s, fetch 15.7s, link 666ms) |
| cold | 4 | npm | 17.22s | 17.2243 | 483 | 0 | ok | 368 | - | - |
| cold | 4 | pnpm | 2.86s | 2.8638 | 968 | 0 | ok | 362 | - | - |
| cold | 5 | opal | 20.46s | 20.4648 | 482 | 0 | ok | 378 | - | 372 packages installed [20.3s]  (resolve 3.4s, fetch 16.2s, link 644ms) |
| cold | 5 | npm | 16.94s | 16.9445 | 468 | 0 | ok | 368 | - | - |
| cold | 5 | pnpm | 2.81s | 2.8126 | 858 | 0 | ok | 362 | - | - |
| cold | 5 | bun | 2.21s | 2.2060 | 392 | 0 | ok | 365 | - | - |
| ci | 1 | opal | 16.68s | 16.6820 | 154 | 0 | ok | 378 | - | 372 packages installed [16.6s]  (fetch 15.9s, link 694ms) |
| ci | 1 | npm | 5.03s | 5.0319 | 381 | 0 | ok | 367 | - | - |
| ci | 1 | pnpm | 2.34s | 2.3447 | 745 | 0 | ok | 362 | - | - |
| ci | 1 | bun | 1.53s | 1.5317 | 146 | 0 | ok | 365 | - | - |
| ci | 2 | npm | 4.96s | 4.9642 | 358 | 0 | ok | 367 | - | - |
| ci | 2 | pnpm | 2.86s | 2.8582 | 767 | 0 | ok | 362 | - | - |
| ci | 2 | bun | 1.50s | 1.5008 | 128 | 0 | ok | 365 | - | - |
| ci | 2 | opal | 16.79s | 16.7904 | 157 | 0 | ok | 378 | - | 372 packages installed [16.7s]  (fetch 16.0s, link 641ms) |
| ci | 3 | pnpm | 2.61s | 2.6076 | 740 | 0 | ok | 362 | - | - |
| ci | 3 | bun | 1.45s | 1.4524 | 132 | 0 | ok | 365 | - | - |
| ci | 3 | opal | 17.08s | 17.0833 | 166 | 0 | ok | 378 | - | 372 packages installed [17.0s]  (fetch 16.3s, link 645ms) |
| ci | 3 | npm | 5.22s | 5.2220 | 357 | 0 | ok | 367 | - | - |
| ci | 4 | bun | 1.71s | 1.7087 | 149 | 0 | ok | 365 | - | - |
| ci | 4 | opal | 16.80s | 16.8007 | 157 | 0 | ok | 378 | - | 372 packages installed [16.7s]  (fetch 16.1s, link 621ms) |
| ci | 4 | npm | 4.78s | 4.7789 | 365 | 0 | ok | 367 | - | - |
| ci | 4 | pnpm | 2.62s | 2.6176 | 686 | 0 | ok | 362 | - | - |
| ci | 5 | opal | 18.26s | 18.2571 | 168 | 0 | ok | 378 | - | 372 packages installed [18.2s]  (fetch 17.5s, link 667ms) |
| ci | 5 | npm | 4.68s | 4.6771 | 373 | 0 | ok | 367 | - | - |
| ci | 5 | pnpm | 2.32s | 2.3226 | 762 | 0 | ok | 362 | - | - |
| ci | 5 | bun | 1.40s | 1.4032 | 160 | 0 | ok | 365 | - | - |
| warm | 1 | opal | 1.26s | 1.2588 | 93 | 0 | ok | 378 | - | 372 packages installed [1.2s]  (fetch 309ms, link 734ms) |
| warm | 1 | npm | 3.88s | 3.8756 | 762 | 0 | ok | 367 | - | - |
| warm | 1 | pnpm | 417ms | 0.4171 | 171 | 0 | ok | 362 | - | - |
| warm | 1 | bun | 188ms | 0.1877 | 93 | 0 | ok | 365 | - | - |
| warm | 2 | npm | 3.20s | 3.1982 | 736 | 0 | ok | 367 | - | - |
| warm | 2 | pnpm | 446ms | 0.4464 | 168 | 0 | ok | 362 | - | - |
| warm | 2 | bun | 228ms | 0.2283 | 93 | 0 | ok | 365 | - | - |
| warm | 2 | opal | 1.38s | 1.3844 | 93 | 0 | ok | 378 | - | 372 packages installed [1.3s]  (fetch 308ms, link 820ms) |
| warm | 3 | pnpm | 341ms | 0.3412 | 176 | 0 | ok | 362 | - | - |
| warm | 3 | bun | 180ms | 0.1798 | 93 | 0 | ok | 365 | - | - |
| warm | 3 | opal | 1.30s | 1.3031 | 93 | 0 | ok | 378 | - | 372 packages installed [1.2s]  (fetch 311ms, link 743ms) |
| warm | 3 | npm | 3.63s | 3.6339 | 758 | 0 | ok | 367 | - | - |
| warm | 4 | bun | 237ms | 0.2371 | 93 | 0 | ok | 365 | - | - |
| warm | 4 | opal | 1.24s | 1.2425 | 93 | 0 | ok | 378 | - | 372 packages installed [1.2s]  (fetch 323ms, link 739ms) |
| warm | 4 | npm | 3.72s | 3.7158 | 761 | 0 | ok | 367 | - | - |
| warm | 4 | pnpm | 445ms | 0.4452 | 168 | 0 | ok | 362 | - | - |
| warm | 5 | opal | 1.09s | 1.0902 | 93 | 0 | ok | 378 | - | 372 packages installed [1.0s]  (fetch 308ms, link 663ms) |
| warm | 5 | npm | 3.25s | 3.2541 | 735 | 0 | ok | 367 | - | - |
| warm | 5 | pnpm | 328ms | 0.3285 | 175 | 0 | ok | 362 | - | - |
| warm | 5 | bun | 184ms | 0.1844 | 93 | 0 | ok | 365 | - | - |
| ci-cached | 1 | opal | 1.23s | 1.2329 | 93 | 0 | ok | 378 | - | 372 packages installed [1.2s]  (fetch 306ms, link 724ms) |
| ci-cached | 1 | npm | 3.39s | 3.3889 | 759 | 0 | ok | 367 | - | - |
| ci-cached | 1 | pnpm | 340ms | 0.3398 | 165 | 0 | ok | 362 | - | - |
| ci-cached | 1 | bun | 187ms | 0.1872 | 93 | 0 | ok | 365 | - | - |
| ci-cached | 2 | npm | 3.47s | 3.4656 | 754 | 0 | ok | 367 | - | - |
| ci-cached | 2 | pnpm | 458ms | 0.4579 | 165 | 0 | ok | 362 | - | - |
| ci-cached | 2 | bun | 201ms | 0.2015 | 93 | 0 | ok | 365 | - | - |
| ci-cached | 2 | opal | 1.36s | 1.3642 | 93 | 0 | ok | 378 | - | 372 packages installed [1.3s]  (fetch 319ms, link 817ms) |
| ci-cached | 3 | pnpm | 402ms | 0.4025 | 177 | 0 | ok | 362 | - | - |
| ci-cached | 3 | bun | 195ms | 0.1949 | 93 | 0 | ok | 365 | - | - |
| ci-cached | 3 | opal | 1.34s | 1.3351 | 93 | 0 | ok | 378 | - | 372 packages installed [1.3s]  (fetch 325ms, link 750ms) |
| ci-cached | 3 | npm | 3.79s | 3.7855 | 751 | 0 | ok | 367 | - | - |
| ci-cached | 4 | bun | 225ms | 0.2253 | 93 | 0 | ok | 365 | - | - |
| ci-cached | 4 | opal | 1.11s | 1.1147 | 93 | 0 | ok | 378 | - | 372 packages installed [1.1s]  (fetch 310ms, link 723ms) |
| ci-cached | 4 | npm | 3.55s | 3.5512 | 762 | 0 | ok | 367 | - | - |
| ci-cached | 4 | pnpm | 388ms | 0.3878 | 177 | 0 | ok | 362 | - | - |
| ci-cached | 5 | opal | 1.17s | 1.1739 | 93 | 0 | ok | 378 | - | 372 packages installed [1.1s]  (fetch 320ms, link 725ms) |
| ci-cached | 5 | npm | 3.60s | 3.5986 | 748 | 0 | ok | 367 | - | - |
| ci-cached | 5 | pnpm | 395ms | 0.3955 | 171 | 0 | ok | 362 | - | - |
| ci-cached | 5 | bun | 203ms | 0.2034 | 93 | 0 | ok | 365 | - | - |
| noop | 1 | opal | 144ms | 0.1435 | 93 | 0 | ok | 378 | - | 372 packages already installed [135ms] |
| noop | 1 | npm | 356ms | 0.3560 | 100 | 0 | ok | 367 | - | - |
| noop | 1 | pnpm | 17ms | 0.0173 | 93 | 0 | ok | 362 | - | - |
| noop | 1 | bun | 16ms | 0.0156 | 93 | 0 | ok | 365 | - | - |
| noop | 2 | npm | 345ms | 0.3448 | 99 | 0 | ok | 367 | - | - |
| noop | 2 | pnpm | 16ms | 0.0157 | 93 | 0 | ok | 362 | - | - |
| noop | 2 | bun | 16ms | 0.0158 | 93 | 0 | ok | 365 | - | - |
| noop | 2 | opal | 104ms | 0.1040 | 93 | 0 | ok | 378 | - | 372 packages already installed [99ms] |
| noop | 3 | pnpm | 21ms | 0.0210 | 93 | 0 | ok | 362 | - | - |
| noop | 3 | bun | 16ms | 0.0160 | 93 | 0 | ok | 365 | - | - |
| noop | 3 | opal | 103ms | 0.1027 | 93 | 0 | ok | 378 | - | 372 packages already installed [98ms] |
| noop | 3 | npm | 345ms | 0.3447 | 99 | 0 | ok | 367 | - | - |
| noop | 4 | bun | 16ms | 0.0157 | 93 | 0 | ok | 365 | - | - |
| noop | 4 | opal | 102ms | 0.1023 | 93 | 0 | ok | 378 | - | 372 packages already installed [95ms] |
| noop | 4 | npm | 335ms | 0.3353 | 100 | 0 | ok | 367 | - | - |
| noop | 4 | pnpm | 17ms | 0.0169 | 93 | 0 | ok | 362 | - | - |
| noop | 5 | opal | 99ms | 0.0987 | 93 | 0 | ok | 378 | - | 372 packages already installed [90ms] |
| noop | 5 | npm | 335ms | 0.3350 | 99 | 0 | ok | 367 | - | - |
| noop | 5 | pnpm | 16ms | 0.0157 | 93 | 0 | ok | 362 | - | - |
| noop | 5 | bun | 17ms | 0.0166 | 93 | 0 | ok | 365 | - | - |
| add | 1 | opal | 4.06s | 4.0581 | 314 | 0 | ok | 379 | mitt@3.0.1 | 373 packages installed [3.9s]  (resolve 3.6s, fetch 302ms, link 49ms) |
| add | 1 | npm | 660ms | 0.6601 | 106 | 0 | ok | 368 | mitt@3.0.1 | - |
| add | 1 | pnpm | 2.26s | 2.2564 | 376 | 0 | ok | 363 | mitt@3.0.1 | - |
| add | 1 | bun | 279ms | 0.2788 | 93 | 0 | ok | 366 | mitt@3.0.1 | - |
| add | 2 | npm | 751ms | 0.7512 | 108 | 0 | ok | 369 | dayjs@1.11.13 | - |
| add | 2 | pnpm | 664ms | 0.6637 | 374 | 0 | ok | 364 | dayjs@1.11.13 | - |
| add | 2 | bun | 416ms | 0.4163 | 93 | 0 | ok | 367 | dayjs@1.11.13 | - |
| add | 2 | opal | 1.50s | 1.5039 | 293 | 0 | ok | 380 | dayjs@1.11.13 | 374 packages installed [1.4s]  (resolve 391ms, fetch 957ms, link 70ms) |
| add | 3 | pnpm | 531ms | 0.5309 | 353 | 0 | ok | 365 | kleur@4.1.5 | - |
| add | 3 | bun | 269ms | 0.2693 | 93 | 0 | ok | 368 | kleur@4.1.5 | - |
| add | 3 | opal | 564ms | 0.5643 | 284 | 0 | ok | 381 | kleur@4.1.5 | 375 packages installed [504ms]  (resolve 362ms, fetch 98ms, link 22ms) |
| add | 3 | npm | 669ms | 0.6688 | 106 | 0 | ok | 370 | kleur@4.1.5 | - |
| add | 4 | bun | 279ms | 0.2792 | 93 | 0 | ok | 369 | klona@2.0.6 | - |
| add | 4 | opal | 556ms | 0.5563 | 291 | 0 | ok | 382 | klona@2.0.6 | 376 packages installed [499ms]  (resolve 342ms, fetch 112ms, link 23ms) |
| add | 4 | npm | 633ms | 0.6333 | 104 | 0 | ok | 371 | klona@2.0.6 | - |
| add | 4 | pnpm | 549ms | 0.5494 | 364 | 0 | ok | 366 | klona@2.0.6 | - |
| add | 5 | opal | 587ms | 0.5866 | 284 | 0 | ok | 383 | dequal@2.0.3 | 377 packages installed [529ms]  (resolve 358ms, fetch 95ms, link 52ms) |
| add | 5 | npm | 630ms | 0.6300 | 105 | 0 | ok | 372 | dequal@2.0.3 | - |
| add | 5 | pnpm | 512ms | 0.5118 | 315 | 0 | ok | 367 | dequal@2.0.3 | - |
| add | 5 | bun | 269ms | 0.2692 | 93 | 0 | ok | 370 | dequal@2.0.3 | - |

## Files and checksums

The raw harness JSON sits beside this file. Results were copied off the pod with `runpodctl send`, and the archive's SHA-256 matched on the pod and locally.

| File | Contents | SHA-256 |
|---|---|---|
| [`express-20261213-214913.json`](express-20261213-214913.json) | raw harness JSON, express | `e47a72541b80bca5f03194bb50c7a27c5a0c26ec3fc7ca91f37fea7a86afa296` |
| [`next-20261213-215746.json`](next-20261213-215746.json) | raw harness JSON, next | `d67b6d1cd43552d1f10aa1ac63902d5a773239afeb76a51b699a7f16c007a775` |

The console output, setup logs and one log per tool run were also kept, but are not in the repository.

