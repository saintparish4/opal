<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset=".github/assets/opal-horizontal-paper.svg">
    <img src=".github/assets/opal-horizontal-ink.svg" alt="Opal" width="400">
  </picture>
</p>

**Opal is a JavaScript and TypeScript toolkit written in Rust and shipped as one binary, `opal`.** It installs packages from the npm registry, runs package.json scripts and JS/TS files, bundles, and runs Jest and Vitest test suites.

> **Status**: beta, pre-1.0. Expect rough edges, and breaking changes between minor versions. The `opal.lock` format can change too, so don't point Opal at a project you can't reinstall.

## Why Opal?

- **One binary for the everyday commands.** Install, add and remove dependencies, run scripts, run a file, bundle, and run tests, without installing a separate tool for each.
- **Installs that match npm's.** Opal picks the versions npm would, with a few [documented differences](#limitations), and lays out `node_modules` the way npm does, so Node loads it as usual.
- **A shared store.** Files are hardlinked into `node_modules` from one content-addressed store shared by all your projects. A second copy of the same project adds little disk space (see [Benchmarks](#benchmarks)).
- **Faster than npm at installing.** On two cloud machines, 0.6.0 installed a Next.js app faster than npm in every scenario: 18 to 19× on a reinstall, 4 to 6× on a first install, and 2× in CI. Bun is faster than Opal in most scenarios, and pnpm in several (see [Benchmarks](#benchmarks)).
- **Checked against the originals.** Resolution is cross-checked against npm's, `opal run` against `npm run`, the runtime against Node's output, and `opal test` against Jest and Vitest. Where Opal differs, the difference is written down.

## Install

Supported platforms:

| Platform | Status |
|---|---|
| Linux x64 | Supported. Prebuilt binary on every [GitHub Release](https://github.com/saintparish4/opal/releases). |
| Linux arm64 | Supported. Prebuilt binary on every GitHub Release. |
| macOS, Apple Silicon (arm64) | Supported. Prebuilt binary on every GitHub Release so far. GitHub is short of the machines that build it until about February 2027, so a release may go out without one; its notes then say so, and `install.sh` names the newest release that has it. |
| macOS, Intel (x64) | Supported. Prebuilt binary on every GitHub Release. |
| Windows, inside WSL2 | Works through the Linux binaries, because WSL2 reports itself as Linux. |
| Windows, native | **Not supported.** `install.sh` stops on Windows. Native Windows is not built. |
| Alpine and other musl-based Linux | Not supported. The Linux binaries link against glibc. |

The Linux binaries need glibc 2.34 or newer (Ubuntu 22.04+, Debian 12+, Fedora 35+, RHEL 9+). Check yours with `ldd --version`. v0.3.1 is the exception and needs glibc 2.39. `install.sh` runs the downloaded binary once and, if it doesn't start, installs no binary and changes no shell file.

```sh
# install script (recommended)
curl -fsSL https://opalx.dev/install.sh | bash

# a specific version
curl -fsSL https://opalx.dev/install.sh | OPAL_VERSION=v0.6.0 bash

# from source (prerequisites are in CONTRIBUTING.md)
git clone https://github.com/saintparish4/opal && cd opal
cargo build --release   # binary at ./target/release/opal
```

Installing with npm or Homebrew is planned. Until then, use the install script.

The script picks the binary for your OS and CPU from the [GitHub Release](https://github.com/saintparish4/opal/releases), checks it against the release's `SHA256SUMS`, and installs it to `~/.opal/bin/opal`. It adds that directory to your `PATH` with two lines, a `# added by opal's install.sh` comment and an `export PATH=...` line, in `~/.zshrc`, `~/.bashrc`, or `~/.profile`. To uninstall, delete the directory `opal cache path` prints, then `~/.opal` and those two lines.

The checksum only shows that the download is complete, because it comes from the same release. To check where an archive was built, download it from the release page and verify its build provenance with the [GitHub CLI](https://cli.github.com/) (releases after 0.4.2):

```sh
gh attestation verify opal-linux-x64.tar.gz --repo saintparish4/opal
```

This succeeds only for an archive built from a tagged commit by this repository's release workflow, and it names that commit.

### Upgrade

```sh
opal upgrade         # latest release
opal upgrade 0.3.1   # a specific version, older or newer
```

`opal upgrade` downloads the release for your platform from GitHub, checks it against the release's `SHA256SUMS`, and runs it once before replacing the binary, so a failed upgrade leaves the old one in place. Running the install script again works too.

If the new version changed the lockfile format, the next `opal install` in each project rewrites `opal.lock` and says so. Commit the rewritten file, and upgrade everyone who shares it: an older opal refuses a newer lockfile. `opal install --frozen-lockfile` reads the format 0.5.0 wrote and leaves it as it is; it refuses one from before 0.2.0, which has to be resolved again.

There is no canary channel. Every release is a tagged [GitHub Release](https://github.com/saintparish4/opal/releases), and [CHANGELOG.md](./CHANGELOG.md) lists what changed in each. A release may have candidates before it, tagged like `v0.5.0-rc.1` and published as pre-releases: `opal upgrade` and the install script never pick one on their own, so a candidate is installed by name, with `opal upgrade v0.5.0-rc.1` or `OPAL_VERSION=v0.5.0-rc.1`, and `opal upgrade` from a candidate moves to the release once it is out. To run unreleased changes from `master`, build from source.

## Quickstart

```sh
opal install                 # install the dependencies in package.json, write opal.lock
opal add express             # add a dependency
opal add -D typescript@^5    # add a devDependency
opal run build               # run a package.json script, as npm run does
opal test                    # run Jest or Vitest suites (needs node on PATH)
```

Commit `opal.lock`. In CI, run `opal install --frozen-lockfile`, which installs exactly what `opal.lock` records and fails instead of changing it.

## Commands

Opal has ten commands: `install`, `add`, `remove`, `run`, `x`, `test`, `build`, `graph`, `cache`, and `upgrade`. `opal <command> --help` lists each one's flags.

| Command | What it does |
|---|---|
| `opal install` | Installs the dependencies in `package.json` and writes `opal.lock`. |
| `opal add <pkg>` | Adds a dependency to `package.json`, updates `opal.lock`, and installs. `opal install <pkg>` does the same. |
| `opal remove <pkg>` | Removes a dependency from every dependency group and from `node_modules`. Aliases: `rm`, `uninstall`. |
| `opal run [script]` | Runs a package.json script, or lists the scripts when given no name. |
| `opal run <file>` | Runs a JavaScript or TypeScript file on an embedded V8. |
| `opal x <pkg>` | Runs a package's command, as `npx` does. |
| `opal test` | Runs the project's tests with Jest's semantics, and Vitest's dialect for Vitest projects. Needs `node` on `PATH`. |
| `opal build <entry>` | Bundles an entry file into one ES module with a source map. |
| `opal graph <entry>` | Resolves and prints the module graph of an entry file. |
| `opal cache verify\|gc\|path` | Checks the shared store for corruption, deletes store files no project uses, or prints where the cache is. |
| `opal upgrade [version]` | Upgrades Opal in place. |

`update`, `why`, `outdated`, `audit`, and `publish` aren't implemented, so the binary doesn't have them.

### Adding and removing dependencies

```sh
opal add express                 # the latest release, saved as a ^ range on it
opal add express@4.21.2          # a version you typed is saved as typed: 4.21.2
opal add 'express@^4.0.0'        # and so is a range: ^4.0.0
opal add -D vitest               # devDependencies (-O for optionalDependencies)
opal add -E zod                  # the exact version instead of a ^ range
opal add old-ms@npm:ms@^2.0.0    # an alias
```

- **Only what you name moves.** Every other package keeps the version in `opal.lock`, even when the registry has something newer. The same holds after you edit `package.json` by hand and run `opal install`.
- **A package you name gets what the registry has now**, and anything else that depends on it moves to that same version when its range allows, so you don't end up with two copies.
- **`package.json` keeps its formatting.** Every top-level value outside the edited group is written back byte for byte, in its original key order, with the file's own indentation and line endings. The spacing between top-level keys is rewritten one key per line, so a one-line file comes back multi-line. The edited group is sorted by name, and a group the edit empties is removed.
- **Nothing is written unless the change resolves.** A mistyped package name or a range nothing satisfies leaves `package.json` and `opal.lock` untouched. So does `opal remove` of a name that isn't a dependency, which is an error and not a silent success.
- **To re-resolve everything from scratch**, delete `opal.lock` and run `opal install`.

Not supported yet: `--peer`, `--global`, `git:` and `file:` specifiers, and `opal add` in a directory that has no `package.json`.

### Running scripts and package commands

```sh
opal run                         # list package.json's scripts
opal run build                   # prebuild, build, postbuild, as npm runs them
opal run test --watch            # everything after the name is the script's
opal x tsc --noEmit              # a command from node_modules/.bin
opal x cowsay@1.6.0 hello        # installed once into the cache, then run
```

`opal run` follows npm's own source (`@npmcli/run-script`): the script runs in the project folder with every `node_modules/.bin` from there up on `PATH`, sees the `npm_package_*` and `npm_lifecycle_*` variables tools read, and ends opal with its own exit code or signal. Where it differs: npm's own settings (`npm_config_cache` and the like) aren't exported, the shell is `/bin/sh` (npm's `script-shell` isn't read), workspaces aren't supported, and flags after the script's name are the script's, where npm would read them as its own.

`opal x` installs a package the first time it's asked for and reuses that install after, so a range or tag (`cowsay`, `cowsay@latest`) is resolved once, not on every run. Before that first install it asks, when it is run at a terminal, and only `y` or `yes` goes ahead, since what it is about to run is code nobody has read and a typo of a popular name is a different package. `opal x --yes cowsay` skips the question; in a script or CI, with no terminal on stdin, there is none, as with `npx`. opal's own options go before the package (`opal x --yes cowsay`); everything after it is the command's, as with `npx`.

### Running files

`opal run` runs a JavaScript or TypeScript file on an embedded V8, the way Node 24 runs it.

```sh
opal run app.js                  # CommonJS or an ES module, as Node decides
opal run script.ts --verbose     # types stripped as Node 24 strips them; arguments go to the script
opal run ./bin/tool              # a name with a `/` in it is a file, not a script
```

It aims to be exact rather than complete. Most of what a program reaches is Node's own library code, copied unmodified from Node 24.19.0: `util.inspect`, `events`, `path`, `buffer`, `fs`, `assert`, timers, and the error messages and codes, over native code that does what Node's C++ does. So `console.log` of any object prints what Node prints, byte for byte. A failed `readFileSync` or an uncaught error prints Node's message, source excerpt and your own stack frames; only the loader frames and the closing version line are Opal's.

What it does: CommonJS, ES modules and JSON with Node's resolution, `require()` of an ES module, `import()`, `import.meta`, top-level `await`, TypeScript files (`.ts` and `.cts`; a `.mts` file runs as an ES module, but its types aren't stripped yet), `console`, `process` (argv, env, exit codes, `nextTick`, warnings, `uncaughtException`), `path`, `Buffer`, `events`, `util` (in part), the `fs` functions in their synchronous, callback and promise forms (`FileHandle`, `fs.opendir` and fs's streams included), `stream`, `os`, `string_decoder`, `async_hooks` (`AsyncLocalStorage`), `AbortController` and `EventTarget`, `assert`, and timers (`timers/promises` too).

What it doesn't do yet: `fs.watch`, `fs.watchFile`, `fs.cp`, `fs.glob`, `fs.openAsBlob`, web streams, `child_process`, `net` and `http`, `worker_threads`, `crypto`, `url`, and Node's command-line flags. Requiring one of those fails with an error that says Opal doesn't implement it yet, rather than with something that half works.

How it is checked: nine corpora (inspect, buffer, fs in each of its three forms, streams, os, modules, ES modules) are run under `opal run` and under node 24.19.0 in CI and must print the same bytes; the TypeScript stripper matches Node's on 18,522 real-world files and on 22,586 of the 24,009 JavaScript files in test262's `test/language` (the other 1,423 are files one of the two parsers calls a syntax error and the other doesn't, each one recorded), and resolution matches Node's on 198,352 generated cases. Node's own tests for these areas run unmodified through [`compat/node-tests.py`](./compat/node-tests.py): 557 of 873 passed in the last recorded run (2026-12-21, opal 0.5.0), file by file in [compat/NODE-TESTS.md](./compat/NODE-TESTS.md), with the reason for nearly every failure, and CI fails when one of the 557 stops passing.

How fast it starts: a script that loads `fs`, `path`, `util`, `assert` and `events` starts in 16.4 ms, as fast as bun (1.02×); `opal run hello.js`, which loads none of Node's library, takes 10.9 ms, 2.20× bun's time and 0.39× node's. Both were measured on 2026-12-21 with [`benchmarks/compare-runtimes.py`](./benchmarks/compare-runtimes.py) on a Ryzen 5 5625U laptop under WSL2 (medians of 10 rounds, against bun 1.4.2).

### Testing

```sh
opal test                          # run the project's tests
opal test utils                    # only test files whose path matches
opal test -t 'parses'              # only tests whose full name matches
opal test --findRelatedTests src/a.ts
opal test -o                       # tests related to what git says changed
opal test --watch                  # rerun related tests on each change
opal test -u                       # rewrite snapshots
```

`opal test` runs Jest suites with Jest 30.5.2's semantics, and Vitest suites with Vitest's API, snapshot files and test names. Each test file gets its own `vm` context and module registry, as in Jest; the files run in long-lived Node worker processes, which is why `node` has to be on `PATH`. It reads Jest config, including a project's own transformers such as ts-jest and babel-jest, and supports snapshots, mock functions, module mocks, `--listTests`, `--json`, and watch mode (without Jest's interactive prompt).

How it is checked: 5,000 of 5,000 generated test files ran identically to Jest, in verdicts and in the order every hook and test ran; `expect`, mocks and snapshot printing are compared against Jest's own installed builds; and the real suites of luxon, jest-extended and es-toolkit agree with their own runners test for test, apart from declared differences. The rules and results are in [crates/opal-test/SEMANTICS.md](./crates/opal-test/SEMANTICS.md), and the Vitest differences in [crates/opal-test/COMPATIBILITY.md](./crates/opal-test/COMPATIBILITY.md).

Not yet: fake timers (`jest.useFakeTimers` throws rather than passing), Jest's full failure output (opal's frames stay in the stack, and there is no code frame), asynchronous-only transformers, describe-level retries, `--randomize`, and custom test environments.

Speed against Jest, Vitest, bun test and node `--test`, measured on WSL2 on 2026-10-25, is in [benchmarks/BENCHMARKS.md](./benchmarks/BENCHMARKS.md#opal-test).

### Bundling

`opal build` bundles an entry file and everything it imports into one ES module, with a source map, from the same module graph `opal graph` prints.

```sh
opal build src/main.ts --root .                    # writes dist/main.mjs and dist/main.mjs.map
opal build src/main.ts --root . --target browser   # resolves with the browser condition
opal build src/main.ts --root . --external react   # keeps a package out of the bundle
opal build src/main.ts --root . --define process.env.NODE_ENV='"production"'
opal build src/main.ts --root . --why node_modules/ms/index.js   # the import chain that pulls a module in
opal build src/main.tsx --root . --target browser --assets       # images and stylesheets, as Vite imports them
```

`--root` is the project folder: packages are looked up under it, and the bundle goes to its `dist/`. Without it, the root is the entry file's folder, so `opal build src/main.ts` writes `src/dist/main.mjs` and can't see the project's `node_modules`.

It aims to be small and exact rather than complete. A bundle has to be indistinguishable from the unbundled program when Node runs it: same output, same exit code, same uncaught error, same evaluation order, same `.name` on every function and class, same CommonJS and JSON semantics. The contract is [crates/opal-bundler/SEMANTICS.md](./crates/opal-bundler/SEMANTICS.md), and most of its rules cite their ECMA-262 clause or Node source line. Where the bundler cannot keep a rule, it refuses with a code (`E-TLA`, `E-LINK`, …) that names the module and line, instead of writing a bundle that might behave differently.

What it does: ES modules and CommonJS in any mix, cycles, live bindings, dynamic `import()`, TypeScript and JSX compiled as `tsc` compiles them, JSON, `import.meta`, Node builtins, externals, `--define`, and tree shaking of declarations that provably do nothing.

What it refuses, on purpose: top-level `await` outside the entry module, `require()` of an ES module, direct `eval` in an ES module, non-JavaScript imports unless `--assets` is given, and output formats other than ES modules. Code splitting, plugins, minification, CSS processing, and HTML entry points are out of scope.

How it is checked: every test fixture runs unbundled and bundled under Node and the two runs are compared; generated module graphs are fuzzed the same way, 157,547 programs in the last two-hour run with none diverging ([fuzzing](./fuzz/README.md#the-bundler)); test262's module tests run through it ([results](./crates/opal-bundler/test262/RESULTS.md)); esbuild and rollup are held to the same Node runs of the same fixtures ([results](./crates/opal-bundler/tests/arbiters/RESULTS.md)); the CommonJS export lexer is a port of Node's own, checked against Node on 20,998 files from npm, the compat starters' dependencies; and the Nest, Express, and vite-react starters run from their bundles in the [compatibility matrix](./compat/COMPATIBILITY.md).

How fast it is: on esbuild's three.js benchmark (3,701 files), a rebuild with the module graph cached takes 654 ms, against 708 ms for esbuild and 418 ms for bun, and a build from nothing takes 867 ms. Measured on WSL2 on 2026-10-25; the method and every number are in [benchmarks/BENCHMARKS.md](./benchmarks/BENCHMARKS.md#bundling-esbuilds-threejs-benchmark).

## Compatibility

[compat/COMPATIBILITY.md](./compat/COMPATIBILITY.md) checks whether a project Opal installed builds, passes its tests, and serves. Seven starters (Next.js, Vite React, Vite Vue, Astro, SvelteKit, Nest, and Express) are each installed with `opal install`, then built, tested and started with the framework's own tools, where the starter has those steps. In the runs recorded there (2026-10-14 with the v0.4.0 release binary, and 2026-10-24/25 with later builds, including one where `opal run` started every script), every install, build, test and server check passed. The matrix runs nightly against `master`.

## Benchmarks

Opal 0.6.0-rc.1, the release candidate that became 0.6.0 with no change but its version number, against npm, pnpm, yarn and bun, each installing the same `package.json`. Measured on 2026-12-23 with [`benchmarks/compare-pms.py`](./benchmarks/compare-pms.py) on two cloud machines, one with a fast disk and one with a slow one. Each cell is the median of 5 runs, with the fastest in bold.

Scenarios:

- **cold**: no lockfile, cache, or `node_modules` (a first install)
- **ci**: a lockfile, but no cache or `node_modules` (a fresh CI runner)
- **warm**: a lockfile and a cache, but no `node_modules` (a reinstall on your machine)
- **noop**: everything already installed
- **add**: one new dependency added to an installed project

### Fast disk: Runpod, Maryland

Runpod cpu3g, 8 vCPU of an AMD EPYC 7702P, 32 GB RAM, US-MD-1, shared host, Ubuntu 24.04. A sync to disk takes 0.12 ms, and the registry is 2 to 3 ms away. Node 24.19.0. All 300 runs passed.

**Next.js 16.3.2**, the `create-next-app` defaults (362–379 packages, depending on the tool)

| | cold | ci | warm | noop | add |
|---|---|---|---|---|---|
| opal 0.6.0-rc.1 | 4.97 s | 3.95 s | **518 ms** | 212 ms | 493 ms |
| npm 12.2.3 | 21.08 s | 9.41 s | 9.69 s | 852 ms | 923 ms |
| pnpm 12.30.1 | 3.63 s | 3.37 s | 682 ms | 42 ms | 454 ms |
| yarn 1.22.22 | 28.62 s | 19.81 s | 4.68 s | 422 ms | 2.00 s |
| bun 1.5.0 | **2.97 s** | **2.22 s** | 598 ms | **36 ms** | **108 ms** |

**express** (`{"dependencies": {"express": "^5"}}`, 65 packages)

| | cold | ci | warm | noop | add |
|---|---|---|---|---|---|
| opal 0.6.0-rc.1 | 308 ms | 272 ms | 36 ms | 27 ms | 89 ms |
| npm 12.2.3 | 1.70 s | 1.10 s | 729 ms | 497 ms | 611 ms |
| pnpm 12.30.1 | 403 ms | 403 ms | 121 ms | 36 ms | 192 ms |
| yarn 1.22.22 | 1.31 s | 1.09 s | 542 ms | 323 ms | 633 ms |
| bun 1.5.0 | **211 ms** | **153 ms** | **24 ms** | **11 ms** | **67 ms** |

### Slow disk: Runpod, Iceland

Runpod cpu5c, 8 vCPU of an AMD EPYC 4564P, 16 GB RAM, EUR-IS-1, Ubuntu 24.04. A sync to disk takes 1.44 ms, twelve times as long, and the registry is 22 ms away. The host was busy with other work and its network was losing about one connection in fifteen when checked afterwards, so the ranges are wide: they are in [BENCHMARKS.md](./benchmarks/BENCHMARKS.md#results-2026-12-23-opal-060-rc1).

**Next.js 16.3.2**

| | cold | ci | warm | noop | add |
|---|---|---|---|---|---|
| opal 0.6.0-rc.1 | 2.79 s | 2.57 s | **227 ms** | 105 ms | 316 ms |
| npm 12.2.3 | 15.64 s | 5.15 s | 4.17 s | 380 ms | 526 ms |
| pnpm 12.30.1 | **2.37 s** | 2.35 s | 413 ms | 15 ms | 403 ms |
| yarn 1.22.22 | 16.69 s | 11.00 s | 2.08 s | 208 ms | 1.01 s |
| bun 1.5.0 | 2.69 s | **1.61 s** | 312 ms | **15 ms** | **127 ms** |

### Against 0.5.0

The same Next.js app on the Maryland machine, the two releases taking turns, medians of 5:

| | cold | ci | warm |
|---|---|---|---|
| opal 0.5.0 | 8.41 s | 6.46 s | 1.80 s |
| opal 0.6.0-rc.1 | **4.81 s** | **4.34 s** | **500 ms** |

The slower the disk, the more it gains. 0.5.0 synced every file it stored, twice; 0.6.0 syncs once for many packages. On another pod in Iceland, a cold install went from 10.53 s to 2.33 s and a CI install from 7.18 s to 1.52 s.

### What these show

- **Faster than npm in every scenario above.** On the fast disk, a Next.js reinstall is 19× faster, a first install 4.2× and a CI install 2.4×. On the slow one they are 18×, 5.6× and 2.0×. Up to 0.5.0, npm was faster at CI installs of a large app. The one time npm was ahead was a CI install of express on the Iceland machine, 766 ms against 1.17 s, which on that network took opal anything from 0.44 s to 2.43 s.
- **A Next.js reinstall is the one scenario where opal is the fastest of the five**, on both machines. That isn't true everywhere: on a third machine bun took 139 ms and opal 191 ms.
- **bun is faster in everything else, and pnpm in several.** On the fast disk, bun is 1.7× faster on a first install of the Next.js app and 1.8× on a CI install. With everything in memory both are 1.3×: opal asks more of the filesystem for each file it stores, and a filesystem on a disk makes that cost more. Making sure files are on the disk, which bun doesn't do, is not much of it: [without that](./benchmarks/BENCHMARKS.md#what-the-sync-costs), the same installs are 1 to 4% faster.
- **Finding nothing to do is where opal is furthest behind**: 212 ms on the Next.js app, against 36 ms for bun and 42 ms for pnpm.
- **Disk.** A second copy of the Next.js app adds 5.4 MB with opal, 3.0 MB with bun and 4.1 MB with pnpm, against 465 MB with npm and 593 MB with yarn.
- **Memory.** A first install of express peaks at 39 MB, second lowest of the five. On the Next.js app it is 630 MB, more than npm's 487 MB and bun's 282 MB.

### Method

- **Isolation**: every tool gets its own copy of the project and its own empty cache, on one filesystem, so every tool that hardlinks can. The OS page cache isn't dropped between runs, so "cold" means a cold package-manager cache.
- **Interleaving**: runs take turns round by round, starting from a different tool each round, so a swing in network speed hits every tool.
- **Same work**: install scripts are off for every tool, because Opal doesn't run them.
- **Correctness**: after every run, the installed tree has to pass a `require` check.
- **Rounds**: 5 per scenario.

Absolute times depend on the machine and the network, so compare tools within one table, not across tables or machines. The harness also measures CI with a restored cache; that, the ranges, the full method and earlier results, 0.4.3 on a Xeon machine among them, are in [benchmarks/BENCHMARKS.md](./benchmarks/BENCHMARKS.md).

To reproduce:

```sh
# install opal, npm, pnpm, yarn and bun
for p in express next; do
  python3 benchmarks/compare-pms.py $p --opal "$(command -v opal)" --tools opal,npm,pnpm,yarn,bun \
    --rounds cold=5,ci=5,warm=5,ci-cached=5,noop=5,add=5
done
```

## Known issues

- **Every `opal add` re-resolves the whole tree, and the first one after a lockfile install also fetches metadata for every package.** On the Runpod run, the first add on the Next.js project spent 3.6 s of its 4.06 s resolving (433 packages); the later adds resolved in under 400 ms. `opal add` with nothing cached is also described under [Limitations](#limitations).

## Limitations

Worth knowing before you point Opal at a project:

- **Lifecycle scripts (`preinstall`/`install`/`postinstall`) do not run.** Packages shipping prebuilt binaries (`esbuild`, `sharp`, `@next/swc`) work; a package that needs `node-gyp` to compile at install time installs but does not build. `opal install` says so on every run: it names each dependency whose install scripts were skipped (including native addons that declare none and rely on npm running `node-gyp rebuild` for their `binding.gyp`), and the project's own lifecycle scripts, `prepare` included.
- **Workspaces aren't supported, and a `workspaces` field is ignored without a warning.** `opal install` installs only the root `package.json`'s dependencies, doesn't link workspace packages into `node_modules`, and `opal run` doesn't run workspace scripts.
- **`opal add` and `opal remove` with nothing cached ask the registry about every package in the tree**, not only the one being changed. On a Next.js app (418 package names) that took 5–7s on the machine where it was measured with 0.4, and 1.6s on a cloud machine with 0.6.0; npm takes under a second. With metadata cached, however old, an add takes about half a second.
- **Peers are recorded and classified, never auto-installed.**
- **`opal test` needs Node.** It runs test files in Node worker processes, so `node` has to be on `PATH`.
- **`opal build` refuses more than other bundlers.** It refuses what it cannot bundle exactly (see [Bundling](#bundling)). The bundle reads its own location to find the original files' paths for `__filename`, `import.meta.url`, and runtime `require()`, so keep it next to the project it was built from.
- **Versions can differ slightly from npm's.** Opal reuses a version already in the tree whenever it satisfies a range, where npm sometimes adds a newer copy. Opal doesn't prefer versions whose `engines` match your Node, which npm does. And it doesn't honor `bundleDependencies`: packages a dependency ships inside its own tarball are also resolved and downloaded from the registry, though Node still loads the bundled copy.
- **`package-lock.json` is ignored.** In a project npm already installed, the first `opal install` resolves every version and downloads every package again.
- **`git:` and `file:` specifiers are unsupported** and reported as such; dependencies come from a registry only.
- **If your project and cache sit on different filesystems** (a project on `/mnt/c` under WSL2 with the default cache, for instance), every file is copied instead of hardlinked and the install warns. Keep both on the same filesystem, or set `OPAL_CACHE_DIR` to a directory on the project's filesystem to move the shared store there.
- **Native Windows isn't supported.** Use WSL2.

## How it works

- **Resolution.** `opal install` resolves `package.json` against the npm registry in npm's order: the `latest` dist-tag when it satisfies the range and isn't deprecated, then the newest version that isn't deprecated, then the newest. Each package's dependencies are looked up as soon as its metadata arrives, and it writes `opal.lock`.
- **One build per machine.** Of a native package's builds, only the one for this machine's OS, CPU and C library is installed. `opal.lock` lists them all, with what each is for, so one lockfile serves every machine. glibc or musl is what Node's own report says, then what `ldd` says; if nothing says, both builds are installed.
- **Download and verify.** Tarballs download while the rest is still being resolved, with at most 64 requests at a time, over `https://` only (or `file://` from a registry on this machine). Each is checked against the registry's integrity hash before any of its files enter the store; a large one is unpacked to a temporary folder while it arrives.
- **Store and link.** Files go into one content-addressed store shared by every project, and are hardlinked from there into `node_modules` (executable files are copied), laid out as npm lays it out. Stored files are sealed read-only, and a changed one is downloaded again.
- **Crash safety.** Installs are crash-safe: if one is killed partway through, running `opal install` again finishes the job. A file is on the disk before it gets its name in the store, so not even a power cut leaves a torn one there. What a power cut can take is the last packages stored, which are then downloaded again.
- **One module graph.** `opal-core` works out what every file imports and where each import resolves, and caches that answer by content hash. `opal graph` and `opal build` use that cached graph, and the related-test selection in `opal test` uses the same resolver.

## Security

Opal downloads packages from a public registry and unpacks them onto your machine. Please report vulnerabilities privately, as described in [SECURITY.md](./SECURITY.md), not in a public issue.

## Contributing

See [CONTRIBUTING.md](./CONTRIBUTING.md) to build Opal from source, run the tests, and check a change before opening a pull request.

## License

MIT. See [LICENSE](./LICENSE).
