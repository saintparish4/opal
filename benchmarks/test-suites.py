#!/usr/bin/env python3
"""A real project's own test suite, under its own runner and under opal
test, timed against each other.

    python3 benchmarks/test-suites.py hono --opal PATH [--rounds 5]

test-runners.py times the runners on generated files, which says what a
runner costs per file. This says what a suite someone wrote costs: the
project is pinned to a commit, cloned under target/repos/ (so the first run
needs the network) and installed the way its CI installs it.

The two are timed against each other only when they do the same work.
First each runs once with a JSON report, and the reports are compared test
by test, by file and full name: every test that passes under the project's
runner has to pass under opal test. If one doesn't, opal test's time is
the time to not run part of the suite, and a ratio of it would flatter.
The record then holds that one run of each, the counts, and the reason no
ratio is taken (`meta.unmeasured`), and budgets.py reports the budget as
not measured, with that reason.

When they agree, each round runs both, starting from the other one each
time, so a swing in machine state lands on both; the medians are of those
runs.

Raw samples are written as JSON to benchmarks/results/ (--results). The
opal binary's path and SHA-256 are recorded, as in compare-pms.py.

Needs Python 3.9+, node, git, the project's package manager (pnpm for hono),
and a release build of opal. This runs the project's own code, so only add
projects you trust.
"""

import argparse
import hashlib
import json
import os
import platform
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from datetime import datetime
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPOS = HERE.parent / "target" / "repos"

SUITES = {
    "hono": {
        "url": "https://github.com/honojs/hono.git",
        # v5.0.4
        "commit": "f740898a125172f74040fcbd6d75f3f5d1ea624e",
        "install": ["pnpm", "install", "--frozen-lockfile"],
        "runner": "vitest",
        "runner_version": ["node_modules/.bin/vitest", "--version"],
        # `pnpm run test` is `vp test --run` over every project in
        # vitest.config.ts; `main` is the library's own tests, the rest are
        # per-runtime suites for Deno, Bun, workerd and Fastly. Coverage is
        # on in the config and is not part of running the tests.
        "reference": ["node_modules/.bin/vitest", "run", "--project", "main",
                      "--coverage.enabled=false"],
        "report": ["--reporter=json", "--outputFile={out}"],
        "opal": ["--ci"],
    },
}
TIMEOUT = 3600


def checkout(name, spec):
    repo = REPOS / name
    if not (repo / ".git").exists():
        repo.mkdir(parents=True, exist_ok=True)
        subprocess.run(["git", "init", "-q"], cwd=repo, check=True)
        subprocess.run(["git", "remote", "add", "origin", spec["url"]], cwd=repo, check=True)
    head = subprocess.run(["git", "rev-parse", "HEAD"], cwd=repo, capture_output=True, text=True).stdout.strip()
    if head != spec["commit"]:
        subprocess.run(["git", "fetch", "-q", "--depth", "1", "origin", spec["commit"]], cwd=repo, check=True)
        subprocess.run(["git", "checkout", "-q", "FETCH_HEAD"], cwd=repo, check=True)
        shutil.rmtree(repo / "node_modules", ignore_errors=True)
    if not (repo / "node_modules").is_dir():
        done = subprocess.run(spec["install"], cwd=repo, capture_output=True, text=True)
        if done.returncode != 0:
            sys.exit(f"{name}: install failed\n{done.stdout[-2000:]}{done.stderr[-2000:]}")
    return repo


def timed(cmd, cwd):
    started = time.perf_counter()
    done = subprocess.run([str(c) for c in cmd], cwd=cwd, capture_output=True, text=True,
                          stdin=subprocess.DEVNULL, timeout=TIMEOUT)
    return (time.perf_counter() - started) * 1000, done.returncode


def statuses(report_path, repo):
    """{(file, full name, occurrence): status} and, per file, how many tests
    it reported. Tests can share a name in a file; the occurrence keeps
    them apart, in order."""
    report = json.loads(Path(report_path).read_text())
    out, per_file = {}, {}
    for result in report["testResults"]:
        file = os.path.relpath(result["name"], repo)
        per_file[file] = len(result["assertionResults"])
        for test in result["assertionResults"]:
            name = " ".join(test.get("ancestorTitles", []) + [test["title"]])
            occurrence = 0
            while (file, name, occurrence) in out:
                occurrence += 1
            out[(file, name, occurrence)] = test["status"]
    return out, per_file


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("suite", choices=SUITES)
    parser.add_argument("--opal", required=True)
    parser.add_argument("--rounds", type=int, default=5)
    parser.add_argument("--results", default=str(HERE / "results"))
    args = parser.parse_args()

    opal = Path(args.opal).resolve()
    scratch_root = Path(tempfile.gettempdir()).resolve()
    if args.results == parser.get_default("results") and opal.is_relative_to(scratch_root):
        sys.exit(f"test-suites: {opal} is under {scratch_root}, and its path is recorded in the results, "
                 f"which default to the repository ({args.results}).\nMove the binary to a folder you "
                 f"are happy to publish, or pass --results DIR for a run you won't commit.")
    spec = SUITES[args.suite]
    runner = spec["runner"]
    repo = checkout(args.suite, spec)
    commands = {runner: spec["reference"], "opal": [opal, "test", *spec["opal"]]}

    def version(cmd, cwd=None):
        return subprocess.run([str(c) for c in cmd], cwd=cwd, capture_output=True, text=True).stdout.strip()

    samples = []
    with tempfile.TemporaryDirectory(prefix="opal-test-suites-") as scratch:
        reports = {runner: Path(scratch) / "reference.json", "opal": Path(scratch) / "opal.json"}
        first = {}
        for tool, cmd in commands.items():
            report = ([part.replace("{out}", str(reports[tool])) for part in spec["report"]]
                      if tool == runner else ["--json", f"--outputFile={reports[tool]}"])
            first[tool] = timed([*cmd, *report], repo)
            if not reports[tool].exists():
                sys.exit(f"{args.suite}: {tool} wrote no report (exit {first[tool][1]})")
        reference, reference_files = statuses(reports[runner], repo)
        mine, my_files = statuses(reports["opal"], repo)

    passed = [key for key, status in reference.items() if status == "passed"]
    also = sum(1 for key in passed if mine.get(key) == "passed")
    silent = sorted(file for file, count in reference_files.items() if count and not my_files.get(file))
    counts = {
        f"{runner}_files": len(reference_files),
        f"{runner}_passed": len(passed),
        f"{runner}_failed": sum(1 for status in reference.values() if status == "failed"),
        "opal_files": len(my_files),
        "opal_passed_of_those": also,
        "opal_reports_no_test_in": len(silent),
    }
    unmeasured = {}
    if also < len(passed):
        unmeasured[args.suite] = (
            f"not measured: opal test passes {also:,} of the {len(passed):,} tests {runner} passes, "
            f"and reports no test at all in {len(silent)} of the {len(reference_files)} files")
        for tool in commands:
            samples.append({"suite": args.suite, "tool": tool, "round": 0, "ok": False,
                            "times_ms": [first[tool][0]], "exit": first[tool][1]})
            print(f"{tool:<8} {first[tool][0] / 1000:7.2f} s  exit {first[tool][1]}  (one run, not comparable)")
        print(unmeasured[args.suite])
    else:
        tools = list(commands)
        for round_index in range(args.rounds):
            shift = round_index % len(tools)
            for tool in tools[shift:] + tools[:shift]:
                wall, code = timed(commands[tool], repo)
                samples.append({"suite": args.suite, "tool": tool, "round": round_index + 1,
                                "ok": code == first[tool][1], "times_ms": [wall], "exit": code})
                print(f"round {round_index + 1} {tool:<8} {wall / 1000:7.2f} s  exit {code}", flush=True)
        medians = {tool: statistics.median(t for s in samples if s["tool"] == tool and s["ok"]
                                           for t in s["times_ms"]) for tool in tools}
        print(f"\nopal test {medians['opal'] / 1000:.2f} s, {runner} {medians[runner] / 1000:.2f} s, "
              f"ratio {medians['opal'] / medians[runner]:.2f}")

    dirty = subprocess.run(["git", "status", "--porcelain"], cwd=repo, capture_output=True, text=True).stdout
    if dirty.strip():
        subprocess.run(["git", "checkout", "-q", "--", "."], cwd=repo, check=True)
    meta = {
        "date": datetime.now().isoformat(timespec="seconds"),
        "host": f"{platform.system()} {platform.release()}, {os.cpu_count()} threads",
        "cpu": next((line.split(":", 1)[1].strip() for line in
                     Path("/proc/cpuinfo").read_text().splitlines()
                     if line.startswith("model name")), platform.processor())
               if Path("/proc/cpuinfo").exists() else platform.processor(),
        "versions": {"opal": version([opal, "--version"]).removeprefix("opal "),
                     "node": version(["node", "--version"]),
                     runner: version(spec["runner_version"], repo)},
        "opal_binary": {"path": str(opal), "sha256": hashlib.sha256(opal.read_bytes()).hexdigest()},
        "suite": {"name": args.suite, "url": spec["url"], "commit": spec["commit"],
                  "install": " ".join(spec["install"])},
        "commands": {tool: " ".join(str(c) for c in cmd).replace(str(opal), "opal")
                     for tool, cmd in commands.items()},
        "counts": counts,
        "files_with_no_test_under_opal": silent,
        "unmeasured": unmeasured,
        "rounds": args.rounds if not unmeasured else 0,
        "loadavg": os.getloadavg(),
    }
    results = Path(args.results)
    results.mkdir(parents=True, exist_ok=True)
    out = results / f"test-suites-{args.suite}-{datetime.now():%Y%m%d-%H%M%S}.json"
    out.write_text(json.dumps({"meta": meta, "samples": samples}, indent=1) + "\n")
    print(f"raw samples: {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
