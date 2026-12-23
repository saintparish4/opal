# Changelog

What changed in each Opal release, newest first.

Opal is pre-1.0, so a release can change behaviour you depend on. Anything that does is under **Breaking**, and every release says whether it changes the `opal.lock` format. Dates are when the release was published. The numbers are measurements made at the time on one machine, and they compare a release with the one before it. Opal against npm, pnpm, yarn, and bun is in [benchmarks/BENCHMARKS.md](./benchmarks/BENCHMARKS.md).

## [0.6.0] (2026-12-24)

A release about how long `opal install` takes. For a Next.js app on a cloud machine with a slow disk, against 0.5.0 on the same machine: a first install went from 10.5 s to 2.3 s, a CI install from 7.2 s to 1.5 s, and a reinstall from 0.66 s to 0.17 s. It is still behind bun, by 1.1 to 1.8 times there. It changes the `opal.lock` format; read **Breaking** before upgrading a project you share.

### Breaking

- **`opal.lock` is now version 4**, which records the C library (`libc`) each package is built for, beside its `os` and `cpu`. No lockfile written by 0.5.0 is refused. `opal install --frozen-lockfile` installs from one as 0.5.0 did and leaves it alone. The next plain `opal install` writes the new version and changes nothing else in it: commit that. Opal 0.5.0 and earlier refuse a version 4 lockfile, so upgrade everyone who shares one together.

### Added

- **Only the builds for your C library are installed.** A native package publishes one Linux build for glibc and one for musl, and opal installed both. On a Next.js app that was six packages and 129 MB more than npm, pnpm and bun install. Which one a machine has is what Node's own report says, then what `ldd` says, then whether there is a musl loader. A required package that is only built for the other one is an error, as in npm.

### Changed

- **First installs no longer wait for the slowest answer at each level of the tree.** A package's dependencies are looked up the moment its metadata arrives, and packages start downloading while the rest is still being resolved. The versions chosen are the same.
- **Packages are stored while others download**, by threads of their own, and one of 2 MB or more is unpacked while it arrives. None of its files enter the store before all of it has been checked.
- **Reinstalls no longer read 190 MB of metadata.** `opal install` parsed the registry's JSON for every package to find out which are deprecated. Cached metadata now has a small index in front of it, which is all that is read.
- **Large packages are linked by several threads.** `next` alone is 9,700 of the 21,500 files in a Next.js app.
- **First installs and CI installs no longer wait on the disk for every file.** Each file stored was synced to disk, read back, and had its folder synced after it: 44,000 syncs for a Next.js app. A package's files are now written together and made durable by one sync, which packages finishing together share. ([#33](https://github.com/saintparish4/opal/issues/33))
- **The store's promise is written down, and is slightly smaller.** A file in the store is whole whatever happens to the machine, a power cut included, as before. The last packages stored before a power cut may be missing afterwards, and are downloaded again.
- **The store has one level of folders instead of two.** It made 16,500 folders for the files of a Next.js app. What an earlier version stored is still used. An earlier version doesn't see what this one stores, and downloads it again.
- **64 requests to the registry at a time**, up from 16, as many as bun and pnpm use, and the registry's address is looked up once instead of before every request.
- **The download is a third smaller.** The binary has no symbol table, and each release also has an `.tar.xz`, which `install.sh` uses where there is `xz`. `opal upgrade` still uses the `.tar.gz`.

### Fixed

- A damaged entry in the package metadata cache is noticed and fetched again. It used to fail every `opal add` that needed the package until the cache was deleted. Entries written by earlier versions are fetched again once.
- What a killed install was in the middle of storing is removed by the next install, instead of staying in the cache until `opal cache gc`.

## [0.5.0] (2026-12-23)

Opal runs JavaScript and TypeScript files, runs Jest and Vitest suites, and bundles. None of that is new to the binary: 0.4.2 and 0.4.3 were built from `master` to carry their security fixes, so they contain it, and their notes described only the fixes. This is the release that describes the rest, and it adds the checks that hold it in place: a CI gate on Node's own tests, the type stripper held to Node's on test262, and a recorded baseline for each performance budget. It also fixes two bugs that 0.4.3 has: `opal build` left out code that packages such as gsap and three.js need, and `opal x` kept options meant for the command it runs. No `opal.lock` format change.

### Security

- **`serde_json` is 1.0.157**, which clears three advisories against earlier versions: RUSTSEC-2026-0649 (a `RawValue` made from a map skips validation), RUSTSEC-2026-0650 (a stack overflow parsing untrusted input into a `Value`) and RUSTSEC-2026-0659 (an error message that isn't UTF-8, for a boolean map key). Opal reads every package's `package.json` and the registry's metadata with it, some of it into a `Value`. 0.4.3 and earlier were built with a version the advisories cover.

### Added

- **`opal run <script>`** runs a package.json script the way `npm run` does: `pre` and `post` scripts around it, arguments appended to it alone, every `node_modules/.bin` from the project up on `PATH`, and the `npm_package_*`, `npm_lifecycle_*`, and other variables tools read. The exit code is the script's, and a script killed by a signal kills opal with the same signal. With no `pre`/`post` script, opal replaces itself with the shell instead of waiting on it. `opal run` alone lists the scripts. Everything after the script's name goes to the script, flags included. A test suite checks it against `npm run` on the same package.json, environment included.
- **`opal run <file>`** runs a JavaScript file on an embedded V8, started from a snapshot made at build time. The file runs as CommonJS, with `console`, `process`, timers, `setImmediate`, `queueMicrotask`, `Buffer`, `atob`/`btoa`, and `require` of `events`, `path`, `buffer`, `util` (in part), `timers` and `console`. Node's own library code provides most of it (`util.inspect`, `events`, `path`, `buffer`, and the error messages and codes), copied unmodified from Node 24.19.0, so `console.log` of any object prints what node prints, byte for byte, over a corpus checked in CI against node. An uncaught error or unhandled rejection is reported as node reports it and exits with code 1, after `exit` listeners run. A name is a file when it ends in `.js`, `.cjs`, `.mjs`, `.ts`, `.cts` or `.mts`, or has a `/` in it, and exists; anything else is still a package.json script.
- **`opal run <file.ts>`** runs TypeScript the way Node 24 does by default: types are replaced with whitespace, so every line and column in a stack trace is the source's, and TypeScript that only a compiler could run (enums, namespaces with values, parameter properties, `import x = require()`) is refused with Node's error, its code, and the same source excerpt. The stripped output is Node's own byte for byte: checked against `module.stripTypeScriptTypes` on 18,522 TypeScript files from real projects, every one stripped or refused as node does it. It is cached in the shared cache by a hash of the source, so a file is parsed once per version. Files under `node_modules` aren't stripped, as in Node.
- **`require()` of files and packages** follows Node's resolution exactly: `.js`, `.json` and `.node` probed in that order, directories by their package.json `main` then `index`, `node_modules` from the file up to `/`, `exports` and `imports` with Node's conditions (patterns, null blocks, fallback arrays, a package requiring itself by name), real paths for symlinks, and the same errors and deprecation warnings, message for message. Checked against node's own `require.resolve` and ES module resolver on 400 generated package trees, 198,352 resolutions, all identical. A require cycle gives the half-loaded exports, as in Node; JSON files load as JSON. Node built-ins Opal doesn't implement yet (`child_process`, `http`, ...) fail with an error that says so instead of being looked for on disk.
- **ES modules** run as Node runs them: `.mjs`, `.js` under `"type": "module"`, and a typeless `.js` or `.ts` file with module syntax (with Node's `MODULE_TYPELESS_PACKAGE_JSON` warning). `import` resolves with Node's ESM resolver and the `import` condition; CommonJS, JSON and built-ins import with Node's named exports (CommonJS names found by Node's own cjs-module-lexer); `import()`, `import.meta` (`url`, `filename`, `dirname`, `main`, `resolve`), top-level await and `require()` of an ES module all work. Link and evaluation errors print as node prints them, over a corpus checked in CI against node.
- **`fs`, synchronously**: every `*Sync` function Node 24 has, except `opendirSync`, `cpSync` and `globSync`, on Node's own lib/fs.js (vendored unmodified) over a native binding that makes the system calls libuv makes. Results, `Stats`, `Dirent`s, encodings and errors are Node's: `ENOENT: no such file or directory, open 'x'` with the same `errno`, `code`, `syscall`, `path` and `dest`, and the same argument errors, over a 200-case corpus checked in CI against node. `util.getSystemErrorName`, `getSystemErrorMessage` and `getSystemErrorMap` come with it. 
- **`fs`'s callback forms** (`fs.readFile`, `fs.stat`, `fs.open`, `fs.read`, `fs.rm` and the rest) run on an event loop with libuv's phases: a callback runs in a poll phase after the call that asked for it, never during it, and an immediate set in one runs before the next I/O callback, as in Node. A call that can't block (a regular file, a directory) runs at once and waits for the poll phase; one that can (a pipe, a FIFO, a terminal, a copy, or a transfer over 1 MiB) runs on a pool of four threads, so the loop keeps running. Errors are Node's, made outside any JavaScript as Node makes them, so they have no stack. Node's fs tests pass 83 of 258 (38 before), and a new 100-case corpus checks every callback's arguments and errors against node in CI.
- **`fs.promises`** (`require("fs/promises")`): Node's own, vendored unmodified, over the native calls the callback forms make, with `FileHandle` and the `Dir` of `fs.opendir` (in its promise, callback and sync forms). What each call resolves to and rejects with is node's, stack included, over a 117-case corpus checked in CI against node. Not there yet: `filehandle.readLines()` and the stream methods, which need streams, and the `signal` option, which needs `AbortController`. Node's fs tests pass 116 of 256 (83 before), and 162 with streams.
- **Streams**: `stream` and `stream/promises` are Node's own, vendored unmodified (`Readable`, `Writable`, `Duplex`, `Transform`, `pipeline`, `finished`, the operators, `addAbortSignal`), and so are fs's streams: `fs.createReadStream`, `fs.createWriteStream`, `filehandle.createReadStream()` and `filehandle.readLines()`. Reads and writes go straight to and from the Buffer's own memory, as Node's do. The order events arrive in, and what they carry, is node's over a 42-case corpus checked in CI; Node's stream tests pass 178 of 204. Reading a 200 MB file through a stream takes 345 ms against node's 1,047 ms, and copying it to another file 833 ms against 1,488 ms (medians of 10 runs on one busy 8-thread machine); copying it to `/dev/null`, a device, whose writes go to the thread pool, takes 4% longer than in node.
- **`AbortController`, `AbortSignal`, `EventTarget`, `Event` and `CustomEvent`** are Node's, vendored unmodified, as globals that load on first use; `AbortSignal.timeout` and `AbortSignal.any` included, and fs's `signal` options work. **`async_hooks`** is Node's too: `AsyncLocalStorage` keeps its store across fs callbacks, `process.nextTick`, timers, immediates, promises and stream events, as in Node. **`timers/promises`** is Node's.
- **`os`** is Node's, vendored unmodified, over a port of Node's `src/node_os.cc` and what libuv does under it on Linux and macOS, reading the same files and making the same system calls: `os.cpus()`, `networkInterfaces()`, `availableParallelism()` (a cgroup's CPU quota included), `userInfo()` and the rest give what node gives on the same machine, checked in CI. Assigning to `process.env` now changes the process's environment too, as in Node, so `os.tmpdir()` and `os.homedir()` see it. `string_decoder` is Node's, over a port of `src/string_decoder.cc`, and passes Node's three tests for it.
- **`assert` and `assert/strict`** are Node's own, vendored unmodified, with its messages and diffs: `assert(false)` quotes the expression it was given, as in Node. `util.getCallSites`, `process.umask`, `process.chdir`, `process.getuid`, `geteuid`, `getgid`, `getegid` and `getgroups` come with it.
- **Node's built-in modules load from code caches** made at build time, as Node embeds its own: the first `require` of `fs`, `util`, `assert` and the rest deserializes V8's compiled code instead of parsing and compiling the source. A script that loads fs, path, util, assert and events starts in 24.0 ms instead of 32.4 ms (1.20x bun, 0.61x node, on `compare-runtimes.py`'s new `modules` workload).
- **Timers are Node's own**: `setTimeout`, `setInterval`, `setImmediate` and their clear functions come from Node's `lib/timers.js` and `lib/internal/timers.js`, vendored unmodified, over a binding that does what Node's C++ does (one libuv-style timer, the loop's millisecond clock, the immediate counts), so ordering, `refresh()`, `unref()`, `_onTimeout` and the rest behave as in Node, and Node's timer tests pass 37 of 58 (31 before; the rest need `domain`, `timers/promises`, `child_process` or `--expose-internals`). They load the first time a script reads one of the globals, which costs that script about 8 ms of CPU on a loaded machine: they bring internal/errors, the validators, util.inspect and async_hooks with them.
- **Node's own tests, as an oracle**: [`compat/node-tests.py`](./compat/node-tests.py) runs Node 24.19.0's `test/parallel` files for the areas the runtime implements, unmodified, under node as a control and then under opal, and writes a pass/fail table per file to [`compat/NODE-TESTS.md`](./compat/NODE-TESTS.md). 557 of 873 pass today: 88% of `path`'s, 87% of `stream`'s, 78% of `buffer`'s, 96% of `EventEmitter`'s and 63% of `fs`'s; most of the rest need `node:test`, `child_process`, `worker_threads`, `fs.watch` or `--expose-internals`, which aren't there yet, and the table says which.
- **`opal test`** runs a project's Jest or Vitest suite: Jest suites with Jest 30.5.2's semantics, Vitest suites with Vitest's API, snapshot files and test names. Each test file gets a fresh `vm` context and its own module registry, as in Jest, in long-lived Node workers, so `node` has to be on `PATH`. TypeScript, decorators, JSX and ES modules are transformed as babel-jest does it, a project's own transformers (ts-jest, babel-jest) run when its config names them, and snapshots, mock functions, module mocks, `--watch`, `--findRelatedTests`, `--onlyChanged`, `--listTests` and `--json` work. On luxon, jest-extended and es-toolkit at pinned commits, 7,299 of 7,307 tests agree with the project's own runner, and the eight that don't are declared with their causes. Not yet: fake timers, custom test environments, asynchronous-only transformers, describe-level retries and `--randomize`. The rules are in [crates/opal-test/SEMANTICS.md](./crates/opal-test/SEMANTICS.md) and the Vitest differences in [crates/opal-test/COMPATIBILITY.md](./crates/opal-test/COMPATIBILITY.md).
- **CI fails when one of Node's tests that passed stops passing.** [`compat/node-tests-baseline.json`](./compat/node-tests-baseline.json) lists the files that pass and `compat/node-tests.py gate` checks every one of them, so the count can't fall and a new failure can't hide behind a new pass. Rerun for this release on the 0.5.0 binary: 557 of 873, the same 557 files as on 2026-10-26, which is 14% of the 3,970 files in Node's `test/parallel`.
- **The TypeScript stripper is held to Node's on test262.** Every file under test262's `test/language` is JavaScript, so a stripper has to return it untouched or refuse it where Node's does. Of 24,009 files, 20,219 come back byte for byte as from `module.stripTypeScriptTypes` and 2,367 are refused with the same error code. The other 1,423 are files one parser calls a syntax error and the other doesn't: Node refuses 941 that Opal strips (295 of them for a `with` statement) and Opal refuses 482 that Node strips. No file is stripped to different text. Each of the 1,423 is recorded in [`crates/opal-core/tests/strip/test262.json`](./crates/opal-core/tests/strip/test262.json), and CI fails when a file joins the record or leaves it.
- **Performance budgets, with a first measurement of each**, in [benchmarks/BENCHMARKS.md](./benchmarks/BENCHMARKS.md#budgets). A budget is a ratio of Opal's median time to another tool's for the same work on the same machine. On a Ryzen 5 5625U laptop under WSL2: `opal run hello.js` takes 0.39× node's time (budget 0.5×) and 2.20× bun's (budget 2×, missed); `opal run hello.ts` 0.16× node's (budget 0.5×); a warm install of the Next.js starter 0.09× `npm ci` (budget 0.25×) and 1.16× bun (budget 1.5×); a cold one 1.10× `npm ci` (budget 0.6×, missed, and nearly all of it download). `opal test` against Vitest on hono's suite can't be measured yet: 3,500 of the 5,713 tests that pass under Vitest pass under `opal test`. Nothing fails on the budgets yet.
- **A release can go out without its Apple Silicon build.** GitHub has been short of arm64 macOS machines since November 2026, and expects to be until about February 2027. A release waits about two hours for one, and is then published without that build and says so at the top of its notes. On a platform a release has no build for, `install.sh` names the newest release that has one, and `opal upgrade` says which platform is missing and leaves the installed opal in place; it used to say there was no such release.
- **Release candidates.** A release can have candidates before it, tagged like `v0.5.0-rc.1` and published as GitHub pre-releases. `opal upgrade` and `install.sh` install the latest release, which a pre-release never is, so a candidate is installed by name: `opal upgrade v0.5.0-rc.1`, or `OPAL_VERSION=v0.5.0-rc.1` for the install script. `opal upgrade` on a candidate leaves it in place while the latest release is older and moves to the release once it is published.
- **`opal x <package>`** runs a package's command, as `npx` does: a command already in `node_modules/.bin` (or the current package's own `bin`) first, otherwise the package is installed once into its own folder in the cache and its command run directly, with no shell in between. `opal x cowsay@1.6.0` pins a version.

- **`OPAL_TRACE_STARTUP=1`** prints where an opal command's startup time went: one line per checkpoint on stderr, with the time since the first and since the one before. Set `OPAL_TRACE_SPAWN_NS` to the parent's `CLOCK_MONOTONIC` reading in nanoseconds just before it started opal, and the timeline starts there, so the time before `main` shows too.
- [`benchmarks/compare-runtimes.py`](./benchmarks/compare-runtimes.py) measures startup and steady-state speed against node and bun, with an empty C program and `opal --version` in the same rounds as controls. A CI check fails a change that adds syscalls or page faults to an opal command's startup beyond its budget in `benchmarks/runtime-budget.json`.
- **`opal build`** bundles an entry file into one ES module with a source map, for Node (`--target node`, the default) or browsers (`--target browser`). The bundle behaves like the unbundled program under Node, by the contract in [crates/opal-bundler/SEMANTICS.md](./crates/opal-bundler/SEMANTICS.md), and anything the bundler cannot keep that way is refused with a code naming the module and line. `--why <module>` prints the import chain that pulls a module in. It parses and prints modules on every core: on esbuild's three.js benchmark (r108 copied ten times, 3,701 files), a rebuild with the module graph cached takes 654 ms (esbuild 708 ms, bun 418 ms), median of 10 rounds on one 8-thread machine; see [benchmarks/BENCHMARKS.md](./benchmarks/BENCHMARKS.md#bundling-esbuilds-threejs-benchmark).
- `opal graph` resolves a `.jsx`/`.tsx` file's JSX runtime import when asked to (the bundler asks), and can resolve JavaScript modules exactly as Node does, without the extensions and indexes TypeScript adds.

### Breaking

- **`opal x` passes everything after the package to its command**, as `npx` and `bunx` do. An option of opal's own right after the package was opal's: `opal x create-app --yes` ran `create-app` with no `--yes`, `opal x tsc --help` printed opal's help, and a `--` there was dropped. Put options for opal before the package: `opal x --yes cowsay`.

### Changed

- **Building from source takes less disk and time.** Each crate's integration tests build as one test binary, not one per file, and debug builds keep line tables for Opal's own crates and no debug info for dependencies: measured on one machine when the change was written, on 2026-10-26, `target/` after `cargo test --workspace --all-features` went from 5.8 GB to 2.4 GB and a rebuild after touching `opal-core` from 20.4 s to 4.6 s. A file's tests now run by module name, as in `cargo test -p opal-cli --test integration -- run_file::`; [CONTRIBUTING.md](./CONTRIBUTING.md) has the commands.
- **The binary is about ten times larger**, 71 MB instead of 7.4 MB, almost all of it V8. On Linux every opal command, not only `opal run`, starts about 1.5 ms later (`opal --version`: 2.6 ms before, 4.1 ms after, on one machine), most of it the loader relocating V8's data at startup.
- **Node's shared internals start ready.** `internal/errors`, the validators, `internal/util`, `util.inspect` and async_hooks are in the startup snapshot, so the first timer, the first `console.log` of an object, and the first `require` of a Node module don't build them: a script that loads `fs`, `path`, `util`, `assert` and `events` starts in 18.0 ms instead of 21.6 ms (0.99× bun), and one timer in 15.3 ms instead of 17.7 ms. A script that uses none of them, like hello world, starts 2 ms slower (10.6 to 12.7 ms) for the larger snapshot.
- **Release binaries for linux-arm64 and macos-x64 are built on machines of their own architecture**, not cross-compiled, because the build runs V8 for the target to make the startup snapshot.

### Fixed

- **`opal build` keeps the statements that set up what a package exports.** In a package that says `"sideEffects": false` (or lists files), it left out every top-level statement whose result nothing read, `Observer.register = init` in gsap and `Object3D.DEFAULT_UP = new Vector3(0, 1, 0)` in three.js among them, so the bundle built and then failed when it ran. The field says that a module nothing uses may be dropped, and that is now all it does: a module that is used keeps its effects, also when it only passes a binding on. Bundles made with 0.4.3 or earlier that include such a package should be rebuilt. The rule is in [SEMANTICS.md](./crates/opal-bundler/SEMANTICS.md), rule 15.
- `opal run`: an error made in a promise callback or a `process.nextTick` callback had one frame more in its stack than in Node (`at Object.drain`, Opal's own). The microtask queue now runs with no JavaScript frame under it when no tick is scheduled, as Node runs it, and otherwise under `process.processTicksAndRejections`, as in Node.
- `opal run`: `fs.watch(path, { recursive: true })` on Linux returned a watcher that never fired, because Node's recursive watcher ignores the error that each file's watch fails with. It now throws that Opal doesn't implement `fs.watch` yet, as the plain form does.
- `opal graph` no longer aborts with a stack overflow on a deeply nested module. It parsed on the main thread's 8 MiB, which overflowed at about 20,000 chained `?:`, a program Node runs; it now parses each module on a stack sized to the file, as `opal build` does. A module whose brackets nest more than 4,000 deep is not parsed, so its imports are not followed, and `--json` lists it under `diagnostics`.
- `opal run` of a TypeScript file nested deeper than the main thread's stack holds (20,000 chained `?:`, say) no longer aborts with a stack overflow: its types are stripped on a stack sized to the file. Nesting deeper than V8 compiles then fails with V8's `RangeError`, as the same file does as JavaScript, under Node too.
- `opal graph` resolves `pkg/sub`, in a package with no `package.json`, to the subpath; it gave the package's index. A relative specifier ending in `/`, or `.` or `..`, now resolves to a directory only, as in Node and TypeScript; `import "."` could pick a sibling `src.ts` over `src/index.ts`. Graphs cached by earlier versions are resolved again once.

## [0.4.3] (2026-11-23)

### Security

- **`opal.lock` can no longer choose where a tarball comes from.** A lockfile line carries a package's tarball URL and the integrity it is checked against, so an edited line could install any bytes as any package, under `--frozen-lockfile` too. Each package is now fetched only from where the registry keeps it, `<registry>/<name>/-/<name>-<version>.tgz` or the URL the registry itself lists for that version, and this is checked before the local store is used.
- **Downloads go over `https://` only** (or `file://` from a registry on this machine), redirects included, and a response stops at 256 MiB for a packument and 512 MiB for a tarball instead of being read without end.
- **The shared store is checked before a package is linked from it.** Its files are hardlinked into projects, so a file changed in place under one project's `node_modules` (as root, or after a `chmod`) was changed for every project installed after it. Every stored file is now sealed (read-only, with npm's fixed 1985 timestamp, which is what files under `node_modules` show), so a changed one is found with one `stat`, and its package is downloaded again with a warning. A store written by an earlier release is re-hashed once, on first use.
- **`opal install` no longer follows a symlink out of `node_modules`.** With `node_modules/<name>` linked to another project, as `npm link` does, packages inside that project were removed as stale; a symlinked scope directory was written through. Symlinks there are now left alone, or replaced when a package belongs at that path.
- **`opal x` asks before installing a package to run it**, when run at a terminal; only `y` goes ahead. `--yes` skips the question, and with no terminal on stdin, in a script or CI, there is none, as with `npx`.
- **`opal upgrade` reads releases from GitHub only.** A release build ignores `OPAL_INTERNAL_RELEASES_URL`, which let anything able to set an environment variable choose the binary an upgrade installs, with a `SHA256SUMS` from the same place.
- **The runtime no longer lets JavaScript free memory a native call is using.** A vectored read or write (`fs.readv`, `fs.writev` and their sync forms) reads every buffer of its array before using any, then holds each one's memory until the call ends, so an array element that is a getter freeing an earlier buffer can't make `readv` write into freed memory. That was a heap use-after-free on `master` before the asynchronous fs rewrite, found under AddressSanitizer, and never in a release; a nightly AddressSanitizer job now runs the attack. `Buffer`'s native operations take their numeric arguments only from primitives, for the same reason.
- **Release archives carry signed build provenance**, checked with `gh attestation verify <archive> --repo saintparish4/opal`, and the release workflow verifies it before publishing. Every action in CI is pinned to a commit hash, and a lint step refuses one that isn't.

### Breaking

- A registry configured as `http://` is refused.
- An `opal.lock` written against one registry is refused when installing from another. Delete it and install again.

No `opal.lock` format change. Affected: 0.4.2 and earlier. Upgrade with `opal upgrade`.

## [0.4.2] (2026-11-18)

### Security

- `opal install` no longer accepts a dependency whose name is a path. A `package.json` or `opal.lock` naming a dependency `../../x` made Opal delete that directory and write a package there. Names are now checked in the resolver, the lockfile parser and the linker, and the install fails with the name.
- A package's `bin` entry can no longer point outside the package. Such an entry is skipped.

Affected: every release up to 0.4.1. Upgrade with `opal upgrade`.

## [0.4.1] (2026-10-15)

A faster `opal add` over old metadata, release notes taken from this changelog, and new checks that what Opal installs builds and runs. No `opal.lock` format change.

### Added

- **`opal --revision`** prints the version and the commit a build came from, as in `opal 0.4.1 (1a2b3c4)`. `opal --version` still prints the version alone, because `opal upgrade` in 0.3.1 and 0.4.0 checks for exactly that.
- A framework compatibility matrix, [compat/COMPATIBILITY.md](./compat/COMPATIBILITY.md): the Next.js, Vite (React and Vue), Astro, SvelteKit, Nest, and Express starters, each installed by Opal, then built, tested, and served. It runs every night against `master`.
- Benchmarks of several installs sharing one store at once, and of how memory grows with package count, in [benchmarks/BENCHMARKS.md](./benchmarks/BENCHMARKS.md).

### Changed

- **`opal add` and `opal remove` no longer re-check packages the lockfile already holds.** Their cached metadata is used however old, since a published version never changes; anything the change needs a version chosen for is still checked against the registry. On a Next.js app with metadata a day old, an add took 3.0s with 0.4.0 and takes 0.56s now (median of five rounds each, one machine), about what it takes with fresh metadata. When no metadata is cached at all, as on a machine that installed from a lockfile, an add still takes 5–7s on that app.
- A version withdrawn from the registry after its metadata was cached is noticed when that metadata is next refreshed, not on the next add.

### Fixed

- The files in the release archives are owned by root, not by uid 1001. `install.sh` run as root, as in a Dockerfile, kept that owner on `~/.opal/bin/opal`.
- A GitHub release's notes are this changelog's section for that version. 0.3.1's and 0.4.0's were a list of Dependabot pull requests.

### Known issues

- A damaged entry in the package metadata cache makes every `opal add` that keeps that package fail, and rechecking it with the registry doesn't repair it. Deleting the `packuments` folder inside the cache (`opal cache path` shows where) does.
- `opal cache verify` doesn't notice a file deleted from the shared store, and the next project that needs that file fails to link. Deleting the cache folder clears it.

## [0.4.0] (2026-10-06)

Parallel downloads, `opal add` and `opal remove`, and an install that shows what it is doing. No `opal.lock` format change.

### Added

- **`opal add`, `opal remove` (`rm`, `uninstall`), and `opal install <pkg>`** change `package.json`, `opal.lock`, and `node_modules` in one step. `-D` and `-O` choose the dependency group, and `-E` saves the exact version. A version or range you typed is saved as typed; a bare name or a tag saves a `^` range on what was installed.
- `package.json` keeps its formatting when Opal edits it, and nothing is written unless the change resolves. `opal remove` of a name that isn't a dependency is an error, not a silent success.
- `opal install` opens by naming the build it came from: `opal install v0.4.0 (<commit>)`.
- Resolving shows a live `[settled/known]` package count on a terminal, and prints the final count once when piped.
- Downloads show one bar per tarball in flight, with its name and bytes of its total, under a line counting packages.
- The project's own dependencies that a run added are listed as `+ name@version` above the summary, five at most with the rest counted.

### Changed

- **Packages download 16 at a time** instead of one at a time, and one package's files are stored on several threads. A first install of a 364-package Next.js app takes about 24s where v0.3.0 took about 2m on the same machine, in separate sessions. Resolution is still sequential, so the lockfile it writes is the same.
- **A re-resolve keeps what is locked.** When `package.json` changes, Opal starts from the existing `opal.lock`, so adding or removing one package no longer moves the rest of the tree to newer versions. This applies to a hand edit followed by `opal install` too. Delete `opal.lock` to re-resolve from nothing.
- The summary's total is in brackets, `364 packages installed [26.5s]`, and result lines are coloured on a terminal. Piped output has no colour and no stage lines: the header, the resolve count, and the result. A script that reads Opal's output should check it against the new format.
- The Linux binaries are built on Ubuntu 22.04 and need glibc 2.34 again, so they run on Ubuntu 22.04, Debian 12, and RHEL 9.
- Dependencies: rustls 0.23.45 for RUSTSEC-2026-0285, oxc 0.152.0, and patch updates for blake3, flate2, ureq, clap, thiserror, and console.

### Fixed

- `install.sh` no longer installs a binary that can't run on the machine. It runs the new binary once and stops, leaving any existing install in place, if it doesn't start.
- A killed install could leave a `write-<pid>-….tmp` file in the project folder, and nothing removed it. The two files Opal writes into a project now go through `opal.lock.tmp` and `package.json.opal-tmp`, which the next run clears. Files already left by an earlier version are not removed.

### Known issues

- `opal add` and `opal remove` ask the registry about every package in the tree, not only the one being changed. On a Next.js app that is about half a second when the metadata was fetched in the last five minutes, about 2s when it is older, and 5–7s when none is cached, as on a machine that installed from a lockfile. A fix for the second case is planned for 0.4.1.

## [0.3.1] (2026-09-27)

Cleaner terminal output, a new download bar, and `opal upgrade`. Resolution, downloads, and linking are unchanged from 0.3.0. No `opal.lock` format change.

### Added

- **`opal upgrade`** installs the latest release, or a named one, in place. The download is checked against `SHA256SUMS` and run once before it replaces anything.

### Changed

- The download bar is a thin line in opal colours, and no line fills the terminal's last column.
- The summary is one line, plus one more only when it says something: what a re-run kept, or that the shared store supplied everything. A Next.js install ends in five lines instead of about seventy-five.
- A terminal install no longer leaves "Resolving dependencies" and "Installing N packages" on screen between stages.
- Packages built for other platforms print as one line instead of one each (66 on a Next.js app).
- Warnings print after the result, so they are the last thing on screen.
- `--frozen-lockfile` without an `opal.lock` says so, and how to create one.
- `--cache-dir` is described in `--help`.

### Known issues

- The Linux binaries need glibc 2.39, so they don't start on Ubuntu 22.04, Debian 12, or RHEL 9. Fixed in 0.4.0.

## [0.3.0] (2026-09-19)

Opal installs the versions npm would install. No `opal.lock` format change.

### Changed

- **Version choice follows npm's order**: the `latest` dist-tag when it satisfies the range and isn't deprecated, then the newest version that isn't deprecated, then the newest. It agrees with `npm-pick-manifest` on all 12,032 cases of a generated registry. On six edge-case fixtures the trees match npm's package for package, and on a 365-package Next.js scaffold 432 of npm's 433 package versions match.
- **Linking runs in parallel**, one `node_modules` depth at a time: about 2.7× faster than 0.2.1 on the same tree and machine.
- The graph cache misses once after upgrading, because of the `exports` fix below.

### Added

- An install names every package whose install scripts it didn't run, the project's own included.

### Fixed

- **`opal install --root .`, run again over an installed tree, deleted `../node_modules/<name>` outside the project** for every package it had installed. A project inside another project could lose the enclosing project's packages. The bug shipped in 0.2.1. A 0.2.2 with this fix was tagged and never published; 0.3.0 is the first release that carries it.
- A package's `exports` can no longer resolve to a file outside the package.
- The warning for a project and cache on different filesystems prints as one sentence.

### Tests

- Installs killed at random moments must converge when run again.
- Resolution is cross-checked against npm's on the same `package.json`.
- The resolver has a fuzz target and a property test.
- A benchmark job records numbers on every push and never fails the build.

## [0.2.1] (2026-08-29)

A performance fix for one finding: a 367-package Next.js install spent most of its time parsing package metadata it never used. No `opal.lock` format change.

### Changed

- **Version records are parsed on demand.** Opal was building the full dependency detail for every version of every package before selecting one: 130,246 published versions to choose 367. On that tree, with a warm store and warm metadata, an offline install went from 128.6s to 37.7s, the resolve phase from 74.3s to 8.4s, and an install with the network from 188.9s to 60.0s.
- The summary gives per-phase timings, `(resolve 43.2s, fetch 0.5s, link 13.5s)`, where it gave one total.
- Linking makes one `create_dir_all` call per directory, not one per file.
- The warning for a project and cache on different filesystems names the remedy: set `OPAL_CACHE_DIR` to the project's filesystem.
- A version the registry lists but that can't be installed (no tarball, or no usable integrity) is skipped in favour of the next best match.

## [0.2.0] (2026-08-29)

Correctness, speed, and visibility across the package manager. Four bugs fixed here produced a wrong `node_modules` without ever failing an install.

### Breaking

- **`opal.lock` is now v3.** A 0.1.0 binary refuses a v3 lockfile, so upgrade before sharing a lockfile with one. 0.2.0 replaces a v1 or v2 lockfile by re-resolving, except under `--frozen-lockfile`, where an older lockfile is an error.
- A required dependency this platform can't run is now `EBADPLATFORM`, matching npm. It used to install and produce a tree that couldn't run. A package in `optionalDependencies` is still skipped.
- The graph cache misses once after upgrading: the resolver walks files it used to skip.

### Fixed

- A root dependency could be linked at the wrong version. With `shared@^1` declared alongside a dependency on `shared@^2`, the tree got 2.x at the top level, and the version you asked for was downloaded and never placed.
- `--production` overwrote `opal.lock`, and `--production --frozen-lockfile` failed against a valid lockfile every time.
- Every platform variant of a native optional dependency installed. `esbuild` declares 25, totalling 256 MB, where one 9.8 MB binary belongs on a host. They stay recorded in `opal.lock`, so one committed file installs the right binary on every platform.
- **A dependency could write lines into your lockfile.** A range containing a newline was kept as written, and the lockfile is one fact per line, so a dependency's own `package.json` could append entries, including tarball URLs, to the lockfile of every project installing it. Found by fuzzing.

### Changed

- Registry metadata is cached across runs. Re-resolving a 74-package tree against a warm store went from 7.6s to 0.36s, with no round trips.
- Packuments are fetched in npm's abbreviated form, roughly half the bytes.
- The store hashes before writing, so content it already holds costs a hash and a `stat`, not a write.

### Added

- **`npm:` alias specifiers**, such as `"string-width-cjs": "npm:string-width@^4.2.0"`. This unblocks `glob@10`, `rimraf@5`, `node-gyp@10`, and `sucrase`, which could not be installed at all.
- `--offline` and `--prefer-offline`.
- Progress output: a spinner while resolving and linking, a bar while fetching, and one warning per deprecated package. Plain lines when stderr isn't a terminal.
- `opal cache gc` prunes graph records for deleted projects and registry metadata older than 30 days.
- Bounded retries and explicit timeouts on registry requests, and ceilings on what a tarball may unpack to.

## [0.1.0] (2026-08-22)

The first release.

### Added

- **`opal install`** resolves a `package.json` against the npm registry, writes `opal.lock`, and links `node_modules` from a content-addressed store shared by every project. `--production` skips devDependencies, and `--frozen-lockfile` fails when `opal.lock` doesn't match `package.json`.
- `opal graph` resolves a module graph from an entry file.
- `opal cache verify`, `opal cache gc`, and `opal cache path` inspect and prune the shared store.
- Prebuilt binaries for Linux and macOS, x64 and arm64, and an install script.

[0.4.0]: https://github.com/saintparish4/opal/releases/tag/v0.4.0
[0.3.1]: https://github.com/saintparish4/opal/releases/tag/v0.3.1
[0.3.0]: https://github.com/saintparish4/opal/releases/tag/v0.3.0
[0.2.1]: https://github.com/saintparish4/opal/releases/tag/v0.2.1
[0.2.0]: https://github.com/saintparish4/opal/releases/tag/v0.2.0
[0.1.0]: https://github.com/saintparish4/opal/releases/tag/v0.1.0
