---
title: "Opal v0.5.0"
description: "Opal now runs JavaScript and TypeScript files, runs Jest and Vitest suites, and bundles, as well as installing packages. It fixes two bugs in 0.4.3: opal build dropped code some packages need, and opal x kept options meant for the command it runs."
date: 2026-12-23T01:09:30Z
release: "https://github.com/saintparish4/opal/releases/tag/v0.5.0"
lede: "Opal is four tools now: `opal run` and `opal x`, `opal test`, and `opal build` join the package manager. All three are early, and this post says what each doesn't do as well as what it does."
summary: "Run scripts, packages, and JavaScript or TypeScript files, run a Jest or Vitest suite, and bundle, all from the one binary. If you bundled gsap or three.js with an earlier version, rebuild."
commands:
  - title: "To install Opal"
    id: post-install
    command: "curl -fsSL https://opalx.dev/install.sh | bash"
  - title: "To upgrade Opal"
    id: post-upgrade
    command: "opal upgrade"
---

These commands were already in the 0.4.2 and 0.4.3 binaries. Both were built from `master` to carry security fixes, and their notes described only the fixes. This is the release that describes the rest.

## Run scripts, packages, and files {#run}

- **`opal run <script>`** runs a `package.json` script as `npm run` does: `pre` and `post` scripts, `node_modules/.bin` on `PATH`, the variables tools read, and the script's own exit code. It is checked against `npm run` in CI.
- **`opal x <package>`** runs a package's command, as `npx` does. `opal x cowsay@1.6.0` pins a version.
- **`opal run <file>`** runs a JavaScript or TypeScript file on an embedded V8, the way Node 24 runs it. Most of what a program reaches is Node's own library code, so output and errors match Node's. 557 of the 873 Node test files chosen for these areas pass, and CI fails if one of them stops passing.

`opal run <file>` can't run a server yet. `http`, `net`, `crypto`, `child_process`, `worker_threads`, `url`, and `fs.watch` aren't built, and requiring one fails with an error that says so. Your `package.json` scripts still run on Node.

## Run Jest and Vitest suites {#test}

**`opal test`** runs a Jest suite with Jest 30.5.2's semantics, or a Vitest suite with Vitest's API and snapshot files, with `--watch`, `--onlyChanged`, `--findRelatedTests`, and `--json`. On luxon, jest-extended, and es-toolkit, 7,299 of 7,307 tests agree with the project's own runner.

It needs `node` on your `PATH`. It doesn't have fake timers or custom test environments, and doesn't fit every Vitest project: on hono's suite it passes 3,500 of the 5,713 tests that Vitest passes.

## Bundle {#build}

**`opal build`** bundles an entry file into one ES module with a source map, for Node or for browsers (`--target browser`). The bundle has to behave exactly as the unbundled program does under Node. What can't be kept that way is refused, with a code that names the module and line, instead of being bundled anyway.

It doesn't minify, split code, or take plugins.

## Fixed {#fixed}

- **`opal build` keeps the code that sets up what a package exports.** In a package that says `"sideEffects": false`, it left out statements like gsap's `Observer.register = init` and three.js's `Object3D.DEFAULT_UP = new Vector3(0, 1, 0)`. The build succeeded and the bundle failed when it ran. **If you bundled such a package with 0.4.3 or earlier, rebuild it.**
- The [changelog](https://github.com/saintparish4/opal/blob/master/CHANGELOG.md) has the smaller fixes to `opal run` and `opal graph`.

## Breaking {#breaking}

- **`opal x` passes everything after the package to its command**, as `npx` and `bunx` do. `opal x create-app --yes` ran `create-app` without the `--yes`, and `opal x tsc --help` printed Opal's help. Options for Opal itself go before the package: `opal x --yes cowsay`.

## Security {#security}

- **`serde_json` is updated to 1.0.157**, which clears RUSTSEC-2026-0649, RUSTSEC-2026-0650, and RUSTSEC-2026-0659. Opal reads every package's `package.json` and the registry's metadata with it.

## How fast it is {#speed}

Measured on one laptop (Ryzen 5 5625U, Linux under WSL2) on 21 December 2026, as Opal's time over the other tool's for the same work. Lower is faster.

| | Against | Ratio |
|---|---|---|
| `opal run hello.js` | node | 0.39× |
| `opal run hello.js` | bun | 2.20× |
| `opal run hello.ts` | node | 0.16× |
| Reinstalling a Next.js app, everything cached | `npm ci` | 0.09× |
| Reinstalling a Next.js app, everything cached | bun | 1.16× |
| Installing a Next.js app, nothing cached | `npm ci` | 1.10× |

A first install is where Opal is slow: nearly all of it is downloading, and bun does the whole install in about half the time. The method and raw samples are in the [benchmark notes](https://github.com/saintparish4/opal/blob/master/benchmarks/BENCHMARKS.md#budgets).

## Changed {#changed}

- **The binary is about ten times larger than 0.4.1's**, almost all of it V8, and every command starts about 1.5 ms later on Linux.
- **A release can go out without an Apple Silicon build.** GitHub is short of the machines that build it until about February 2027. A release without one says so at the top of its notes, and `install.sh` names the newest release that has it.

No `opal.lock` format change.

**Full Changelog**: [https://github.com/saintparish4/opal/compare/v0.4.3...v0.5.0](https://github.com/saintparish4/opal/compare/v0.4.3...v0.5.0)
