#!/usr/bin/env python3
"""Node's own tests, run by `opal run`, with a pass/fail table per file.

The tests are test/parallel/*.js from the Node release the runtime is
measured against (PINNED_NODE), fetched once into a cache with a shallow,
sparse clone of that tag. Each selected file runs unmodified: first under
node, as a control (a file that fails under node on this machine says
nothing about Opal and is reported as such), then under opal. A file passes
when opal exits 0 within the timeout, which is what Node's own runner
(tools/test.py) asks of a test/parallel file.

test/common, the library every test requires first, runs as Node ships it
except for two things it needs as it loads that Opal doesn't have yet. Its
requires of modules Opal lacks (net, worker_threads, child_process, url)
are pointed at STAND_INS, which gives test/common the few values it reads
from them while loading and makes anything else a test asks of them an
error naming the module. And the globals it lists by bare name in its
known-globals set (AbortController, structuredClone, fetch) are read through
globalThis when Opal lacks them, so they are undefined there rather than a
ReferenceError. That is the whole difference; it is printed with the
results, and the node control runs against an unedited copy.

  compat/node-tests.py run [--opal PATH] [--only GLOB ...] [--jobs N]

writes compat/results/node-tests-<date>-<time>.json and compat/NODE-TESTS.md.

  compat/node-tests.py gate [--opal PATH] [--jobs N] [--results FILE] [--rebase]

is for CI: it fails when a file that passes in compat/node-tests-baseline.json
no longer does. The baseline is a list of file names, so the count can only
go up and a new failure can't hide behind a new pass. A file that fails in
the parallel run is run once more alone before it counts, because Node's
timing tests fail under load in node too; a file whose node control fails on
this machine isn't judged. `--results` gates a record `run` wrote instead of
running again, and `--rebase` rewrites the baseline from the run.
"""

from __future__ import annotations

import argparse
import concurrent.futures
import datetime
import fnmatch
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

PINNED_NODE = "v24.19.0"
REPO = "https://github.com/nodejs/node.git"
HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
CACHE = Path(os.environ.get("OPAL_NODE_TESTS_CACHE", Path.home() / ".cache" / "opal-node-tests"))
BASELINE = HERE / "node-tests-baseline.json"
TIMEOUT = 60

# The areas the runtime implements, by the test-file names Node gives them.
# A file outside these is about something Opal doesn't claim yet.
SELECTION = [
    "test-abort*.js",
    "test-assert*.js",
    "test-async-local-storage*.js",
    "test-buffer-*.js",
    "test-console-*.js",
    "test-event-emitter-*.js",
    "test-event-target*.js",
    "test-eventtarget*.js",
    "test-events-*.js",
    "test-fs-*.js",
    "test-module-*.js",
    "test-next-tick*.js",
    "test-os*.js",
    "test-path*.js",
    "test-process-*.js",
    "test-require-*.js",
    "test-stream*.js",
    "test-string-decoder*.js",
    "test-timers*.js",
    "test-util-format*.js",
    "test-util-inspect*.js",
    "test-util-types*.js",
    "test-util.js",
    "test-whatwg-events*.js",
]

# Modules test/common requires as it loads that Opal doesn't have, and what
# it reads from them while loading.
ABSENT = ["net", "worker_threads", "child_process", "url"]
STAND_INS = """\
'use strict';
// Written by Opal's compat/node-tests.py, not part of Node: what
// test/common reads, as it loads, from modules Opal doesn't have yet. Any
// other use of these modules is an error naming the module, so a test that
// needs one fails, saying so.

function absent(name, known) {
  return new Proxy(known, {
    get(target, key) {
      if (key in target) return target[key];
      return () => {
        throw new Error(`${name}.${String(key)}: node:${name} is not in Opal yet`);
      };
    },
  });
}

module.exports = {
  net: absent('net', {
    // Node's default (lib/net.js).
    getDefaultAutoSelectFamilyAttemptTimeout: () => 250,
    setDefaultAutoSelectFamilyAttemptTimeout() {},
  }),
  worker_threads: absent('worker_threads', {
    isMainThread: true,
    Worker: class Worker {
      constructor() {
        throw new Error('worker_threads.Worker: node:worker_threads is not in Opal yet');
      }
    },
  }),
  child_process: absent('child_process', {}),
  url: absent('url', {}),
};
"""


def node_tests() -> Path:
    """The pinned release's test/ tree, cloned into the cache if missing."""
    checkout = CACHE / f"node-{PINNED_NODE}"
    if not (checkout / "test" / "parallel").is_dir():
        CACHE.mkdir(parents=True, exist_ok=True)
        if checkout.exists():
            shutil.rmtree(checkout)
        subprocess.run(
            ["git", "clone", "--quiet", "--depth", "1", "--branch", PINNED_NODE,
             "--filter=blob:none", "--sparse", REPO, str(checkout)],
            check=True,
        )
        subprocess.run(
            ["git", "-C", str(checkout), "sparse-checkout", "set",
             "test/common", "test/parallel", "test/fixtures"],
            check=True,
        )
    return checkout / "test"


# Globals test/common names bare, as it loads.
COMMON_GLOBALS = ["AbortController", "structuredClone", "fetch"]


def missing_globals(opal: Path) -> list[str]:
    """Which of COMMON_GLOBALS opal doesn't have."""
    with tempfile.TemporaryDirectory() as scratch:
        probe = Path(scratch) / "probe.js"
        probe.write_text(f"console.log(JSON.stringify({json.dumps(COMMON_GLOBALS)}.filter((n) => !(n in globalThis))))\n")
        out = subprocess.run([str(opal), "run", str(probe)], capture_output=True, text=True, check=True)
    return json.loads(out.stdout)


def lay_out(source: Path, test: Path, files: list[str]) -> None:
    """Lays out `test` as Node's tests expect it."""
    shutil.copytree(source / "common", test / "common")
    (test / "fixtures").symlink_to(source / "fixtures")
    (test / "parallel").mkdir()
    for name in files:
        shutil.copy2(source / "parallel" / name, test / "parallel" / name)


def prepare(source: Path, test: Path, files: list[str], globals_missing: list[str]) -> list[str]:
    """Lays out `test` for opal. Returns the edits made to test/common, one
    line each."""
    lay_out(source, test, files)
    (test / "common" / "opal-stand-ins.js").write_text(STAND_INS)
    edits = []
    index = test / "common" / "index.js"
    text = index.read_text()
    start = text.index("const knownGlobals = new Set([")
    end = text.index("]);", start)
    block = text[start:end]
    for name in globals_missing:
        entry = f"\n  {name},\n"
        if entry not in block:
            raise SystemExit(f"node-tests: test/common/index.js no longer lists {name} as a known global")
        block = block.replace(entry, f"\n  globalThis.{name},\n")
        edits.append(f"common/index.js: known global {name} -> globalThis.{name}")
    index.write_text(text[:start] + block + text[end:])
    pattern = re.compile(r"require\('(?:node:)?(" + "|".join(ABSENT) + r")'\)")
    for path in sorted((test / "common").glob("*.js")):
        if path.name == "opal-stand-ins.js":
            continue
        text = path.read_text()
        changed, count = pattern.subn(lambda m: f"require('./opal-stand-ins').{m.group(1)}", text)
        if count:
            path.write_text(changed)
            for module in sorted(set(pattern.findall(text))):
                edits.append(f"common/{path.name}: require('{module}') -> the stand-in")
    return edits


def run_one(command: list[str], cwd: Path, env: dict) -> dict:
    try:
        done = subprocess.run(command, cwd=cwd, env=env, capture_output=True,
                              timeout=TIMEOUT, stdin=subprocess.DEVNULL)
    except subprocess.TimeoutExpired:
        return {"status": "timeout", "code": None, "error": f"no exit within {TIMEOUT} s"}
    status = "pass" if done.returncode == 0 else "fail"
    return {"status": status, "code": done.returncode, "error": first_error(done.stderr)}


def first_error(stderr: bytes) -> str:
    """The line of a failure's report that says what went wrong."""
    lines = stderr.decode("utf-8", "replace").splitlines()
    for line in lines:
        if re.match(r"^(\w*Error|Error)\b.*:", line) or line.startswith("AssertionError"):
            return line[:200]
    for line in lines:
        if line.strip():
            return line.strip()[:200]
    return ""


def measure(args, patterns: list[str], recheck: frozenset = frozenset()) -> dict | None:
    """Runs the files matching `patterns` and returns the record, or None
    when node isn't the pinned release. A file in `recheck` that doesn't
    pass in the parallel run, its node control included, is run again once
    the others are done, alone."""
    opal = Path(args.opal).resolve()
    version = subprocess.run(["node", "--version"], capture_output=True, text=True).stdout.strip()
    if version != PINNED_NODE:
        print(f"node-tests: node is {version}, the tests are {PINNED_NODE}'s", file=sys.stderr)
        return None
    source = node_tests()
    in_parallel = [name for name in os.listdir(source / "parallel") if name.endswith(".js")]
    files = sorted(name for name in in_parallel if any(fnmatch.fnmatch(name, p) for p in patterns))
    with tempfile.TemporaryDirectory(prefix="opal-node-tests-") as scratch:
        work = Path(scratch)
        lay_out(source, work / "node" / "test", files)
        edits = prepare(source, work / "opal" / "test", files, missing_globals(opal))
        results = {}

        def one(name: str) -> tuple[str, dict]:
            # Each test gets its own tmpdir (test/common/tmpdir.js names it by
            # NODE_TEST_DIR and the thread id), so tests can run in parallel.
            def env(tree: str) -> dict:
                return dict(os.environ, NODE_TEST_DIR=str(work / tree / "test"), TEST_THREAD_ID=name)

            node = run_one(["node", name], work / "node" / "test" / "parallel", env("node"))
            if node["status"] != "pass":
                return name, {"status": "node-fails", "node": node}
            opal_run = run_one([str(opal), "run", name], work / "opal" / "test" / "parallel", env("opal"))
            return name, {**opal_run, "node": node}

        with concurrent.futures.ThreadPoolExecutor(max_workers=args.jobs) as pool:
            for name, result in pool.map(one, files):
                results[name] = result
                if args.verbose:
                    print(f"{result['status']:10} {name} {result.get('error', '')}")
        for name in files:
            if name in recheck and results[name]["status"] != "pass":
                first = results[name]
                _, again = one(name)
                results[name] = {**again, "first_run": {k: first.get(k) for k in ("status", "code", "error")}}
                if args.verbose:
                    print(f"{again['status']:10} {name} (alone, after {first['status']} in the parallel run)")

    opal_version = subprocess.run([str(opal), "--version"], capture_output=True, text=True).stdout.strip()
    return {
        "date": datetime.datetime.now().isoformat(timespec="seconds"),
        "node": PINNED_NODE,
        "opal": opal_version,
        "selection": patterns,
        "parallel_files": len(in_parallel),
        "common_edits": edits,
        "results": results,
    }


def run(args) -> int:
    record = measure(args, args.only or SELECTION)
    if record is None:
        return 1
    stamp = datetime.datetime.now().strftime("%Y%m%d-%H%M%S")
    out = HERE / "results" / f"node-tests-{stamp}.json"
    out.parent.mkdir(exist_ok=True)
    out.write_text(json.dumps(record, indent=1) + "\n")
    if not args.only:
        (HERE / "NODE-TESTS.md").write_text(render(record))
    summary(record)
    print(f"results: {out}")
    return 0


def passing(record: dict) -> list[str]:
    return sorted(name for name, result in record["results"].items() if result["status"] == "pass")


def gate(args) -> int:
    path = Path(args.baseline)
    baseline = json.loads(path.read_text()) if path.exists() else None
    if baseline is None and not args.rebase:
        print(f"node-tests: no baseline at {path}; write one with gate --rebase", file=sys.stderr)
        return 1
    if args.results:
        record = json.loads(Path(args.results).read_text())
        if record["selection"] != SELECTION:
            print(f"node-tests: {args.results} is a run of {record['selection']}, not the whole selection",
                  file=sys.stderr)
            return 1
    else:
        record = measure(args, SELECTION, frozenset(baseline["passing"]) if baseline else frozenset())
        if record is None:
            return 1
    summary(record)
    results = record["results"]
    now = passing(record)

    if args.rebase:
        dropped = sorted(set(baseline["passing"]) - set(now)) if baseline else []
        path.write_text(json.dumps({
            "note": "The files of Node's test/parallel that pass under `opal run`, as compat/node-tests.py "
                    "last recorded them. `node-tests.py gate` fails when one of them stops passing; "
                    "`gate --rebase` rewrites the list from a run. A file leaves this list only in a "
                    "commit that says why.",
            "date": record["date"][:10],
            "node": record["node"],
            "opal": record["opal"],
            "selected": len(results),
            "parallel_files": record.get("parallel_files"),
            "passing": now,
        }, indent=1) + "\n")
        print(f"rebased {path}: {len(now)} passing")
        for name in dropped:
            print(f"  no longer in the baseline: {name} ({results.get(name, {}).get('status', 'not run')})")
        return 0

    regressed, unjudged, alone = [], [], []
    for name in baseline["passing"]:
        result = results.get(name)
        if result is None:
            regressed.append((name, "not run: the selection no longer has it"))
        elif result["status"] == "node-fails":
            unjudged.append(name)
        elif result["status"] != "pass":
            regressed.append((name, f"{result['status']}: {result.get('error', '')}"))
        elif "first_run" in result:
            alone.append((name, result["first_run"]))
    gained = sorted(set(now) - set(baseline["passing"]))
    judged = len(baseline["passing"]) - len(unjudged)
    print(f"baseline ({baseline['opal']}, {baseline['date']}): {len(baseline['passing'])} passing; "
          f"{judged - len(regressed)} of the {judged} judged here still pass")
    for name, first in alone:
        print(f"  passed alone after {first['status']} in the parallel run: {name}")
    for name in unjudged:
        print(f"  not judged, its node control fails on this machine: {name}")
    if gained:
        print(f"  {len(gained)} files pass that the baseline doesn't list; gate --rebase records them:")
        for name in gained:
            print(f"    {name}")
    if regressed:
        print(f"\n{len(regressed)} files that passed in the baseline no longer pass:")
        for name, why in regressed:
            print(f"  {name}: {why}")
        return 1
    return 0


def counts(results: dict) -> dict:
    out = {"pass": 0, "fail": 0, "timeout": 0, "node-fails": 0}
    for result in results.values():
        out[result["status"]] += 1
    return out


def area(name: str) -> str:
    for pattern in SELECTION:
        if fnmatch.fnmatch(name, pattern):
            return pattern
    return "other"


def summary(record: dict) -> None:
    c = counts(record["results"])
    ran = c["pass"] + c["fail"] + c["timeout"]
    print(f"{c['pass']}/{ran} pass ({c['fail']} fail, {c['timeout']} time out); "
          f"{c['node-fails']} fail under node here and aren't counted")


def render(record: dict) -> str:
    results = record["results"]
    lines = [
        "# Node's tests",
        "",
        f"Node's own tests (`test/parallel` from Node {record['node']}), run unmodified by "
        f"`opal run`, by [`node-tests.py`](./node-tests.py) on {record['date'][:10]} ({record['opal']}). "
        "A file passes when opal exits 0 within "
        f"{TIMEOUT} s, as Node's own runner requires. Every file first runs under node as a control; "
        "one that fails there is listed but not counted.",
        "",
        "The files are those for the areas the runtime implements (the selection below). "
        "`test/common` runs as Node ships it except for what it needs as it loads that Opal "
        "doesn't have yet: globals it lists by bare name are read through `globalThis`, and its "
        "requires of modules Opal lacks go to a stand-in that gives it what it reads from them "
        "while loading and makes any other use an error naming the module. The edits, all of them:",
        "",
    ]
    lines += [f"- {edit}" for edit in record["common_edits"]]
    lines += ["", "## By area", "", "| Area | Pass | Fail | Time out | Pass rate |", "|---|---|---|---|---|"]
    by_area: dict[str, dict] = {}
    for name, result in results.items():
        by_area.setdefault(area(name), {})[name] = result
    total = counts(results)
    for name in SELECTION:
        if name not in by_area:
            continue
        c = counts(by_area[name])
        ran = c["pass"] + c["fail"] + c["timeout"]
        rate = f"{100 * c['pass'] / ran:.0f}%" if ran else "-"
        lines.append(f"| `{name}` | {c['pass']} | {c['fail']} | {c['timeout']} | {rate} |")
    ran = total["pass"] + total["fail"] + total["timeout"]
    rate = f"{100 * total['pass'] / ran:.0f}%" if ran else "-"
    lines.append(f"| **all** | **{total['pass']}** | **{total['fail']}** | **{total['timeout']}** | **{rate}** |")
    lines += ["", f"{total['node-fails']} more files fail under node on the machine that ran them, "
              "so they say nothing about Opal and aren't counted.", ""]
    if record.get("parallel_files"):
        lines += [f"`test/parallel` has {record['parallel_files']:,} files in all, so the {total['pass']} "
                  f"passing here are {100 * total['pass'] / record['parallel_files']:.0f}% of it. The rest "
                  "are for areas outside the selection, and none of them is run.", ""]
    lines += ["## By file", "", "| File | Opal | What failed |", "|---|---|---|"]
    for name in sorted(results):
        result = results[name]
        status = {"pass": "pass", "fail": "**fail**", "timeout": "**time out**",
                  "node-fails": "(fails under node)"}[result["status"]]
        error = result.get("error", "") if result["status"] != "pass" else ""
        error = error.replace("|", "\\|").replace("`", "'")
        lines.append(f"| `{name}` | {status} | {error} |")
    lines.append("")
    return "\n".join(lines)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    go = sub.add_parser("run")
    go.add_argument("--opal", default=str(ROOT / "target" / "release" / "opal"))
    go.add_argument("--only", action="append", help="test-file glob; repeatable (no NODE-TESTS.md then)")
    go.add_argument("--jobs", type=int, default=os.cpu_count() or 4)
    go.add_argument("--verbose", "-v", action="store_true")
    check = sub.add_parser("gate")
    check.add_argument("--opal", default=str(ROOT / "target" / "release" / "opal"))
    check.add_argument("--jobs", type=int, default=os.cpu_count() or 4)
    check.add_argument("--verbose", "-v", action="store_true")
    check.add_argument("--baseline", default=str(BASELINE))
    check.add_argument("--results", help="gate this record of `run` instead of running")
    check.add_argument("--rebase", action="store_true", help="rewrite the baseline from the run")
    args = parser.parse_args()
    return gate(args) if args.command == "gate" else run(args)


if __name__ == "__main__":
    sys.exit(main())
