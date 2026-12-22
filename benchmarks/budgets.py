#!/usr/bin/env python3
"""Opal's performance budgets, and where it stands against each.

    python3 benchmarks/budgets.py record --runtimes FILE --installs FILE [--tests FILE]
    python3 benchmarks/budgets.py show

A budget is a ratio: opal's median time over another tool's median for the
same work, on the same machine, in the same run. A ratio holds on any
hardware where an absolute time doesn't, so a budget can be stated once.
BUDGETS below is the list; each names the benchmark it is measured by and
which of that benchmark's rows it divides.

`record` measures nothing itself. It reads the raw samples those benchmarks
wrote under benchmarks/results/ and writes benchmarks/budgets.json: each
budget, the two medians, their ratio, and whether the budget is met. The
samples are committed beside it, so every number there can be recomputed.

  --runtimes  a `compare-runtimes.py bench` record (hello.js, hello.ts)
  --installs  a `compare-pms.py next --rounds ci-frozen=3,...` record
  --tests     a `test-suites.py hono` record; without it that budget is
              written as not measured

`show` prints budgets.json as the table in BENCHMARKS.md.

Nothing fails on these yet. The file is the starting point each budget is
held to once it becomes a CI check, and a budget that turns out wrong is
changed here, in a commit that says why. Startup's syscalls and page faults
have a gate already: runtime-budget.json, checked by `compare-runtimes.py
gate`.
"""

import argparse
import json
import statistics
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
OUT = HERE / "budgets.json"

# (id, what is timed, benchmark, row for opal, row for the other tool,
#  the other tool, limit)
BUDGETS = [
    ("run-js-node", "`opal run hello.js`", "runtimes", ("hello", "opal"), ("hello", "node"), "node", 0.5),
    ("run-js-bun", "`opal run hello.js`", "runtimes", ("hello", "opal"), ("hello", "bun"), "bun", 2.0),
    ("run-ts-node", "`opal run hello.ts`", "runtimes", ("hello-ts", "opal"), ("hello-ts", "node"), "node", 0.5),
    ("install-warm-npm", "`opal install --frozen-lockfile`, store full, no `node_modules`, Next.js starter",
     "installs", ("ci-cached", "opal"), ("ci-cached", "npm"), "`npm ci`", 0.25),
    ("install-warm-bun", "`opal install --frozen-lockfile`, store full, no `node_modules`, Next.js starter",
     "installs", ("ci-cached", "opal"), ("ci-cached", "bun"), "`bun install --frozen-lockfile`", 1.5),
    ("install-cold-npm", "`opal install --frozen-lockfile`, empty store, Next.js starter",
     "installs", ("ci-frozen", "opal"), ("ci-frozen", "npm"), "`npm ci`", 0.6),
    ("test-hono-vitest", "`opal test` on hono's suite", "tests", ("hono", "opal"), ("hono", "vitest"), "vitest", 1.0),
]


def runtimes_median(record, row):
    workload, tool = row
    times = [t for s in record["samples"] if s["workload"] == workload and s["tool"] == tool and s["ok"]
             for t in s["times_ms"]]
    return statistics.median(times) if times else None


def installs_median(record, row):
    scenario, tool = row
    # compare-pms.py records seconds, and counts a run only if the install
    # exited 0 and the project then loads.
    times = [s["wall"] * 1000 for s in record["results"]
             if s["scenario"] == scenario and s["tool"] == tool and s["exit"] == 0 and s["runs"]]
    return statistics.median(times) if times else None


def tests_median(record, row):
    suite, tool = row
    times = [t for s in record["samples"] if s["suite"] == suite and s["tool"] == tool and s["ok"]
             for t in s["times_ms"]]
    return statistics.median(times) if times else None


MEDIAN = {"runtimes": runtimes_median, "installs": installs_median, "tests": tests_median}


def versions(record):
    meta = record["meta"]
    return {**meta.get("versions", {}), **({"node": meta["node"]} if "node" in meta else {})}


def record(args):
    sources = {"runtimes": args.runtimes, "installs": args.installs, "tests": args.tests}
    records = {kind: json.loads(Path(path).read_text()) for kind, path in sources.items() if path}
    rows = []
    for name, what, kind, ours, theirs, other, limit in BUDGETS:
        row = {"id": name, "measure": what, "against": other, "budget": limit,
               "opal_ms": None, "other_ms": None, "ratio": None, "met": None}
        if kind in records:
            row["opal_ms"] = MEDIAN[kind](records[kind], ours)
            row["other_ms"] = MEDIAN[kind](records[kind], theirs)
            if row["opal_ms"] is None or row["other_ms"] is None:
                # The benchmark ran and one side has no passing sample: its
                # own record says why.
                row["note"] = records[kind]["meta"].get("unmeasured", {}).get(
                    ours[0], "no passing sample for one side in the benchmark's record")
            else:
                row["ratio"] = row["opal_ms"] / row["other_ms"]
                row["met"] = row["ratio"] <= limit
                for key in ("opal_ms", "other_ms"):
                    row[key] = round(row[key], 2)
                row["ratio"] = round(row["ratio"], 3)
        else:
            row["note"] = f"not measured: no {kind} record was given"
        rows.append(row)
    out = {
        "note": "Opal's performance budgets as ratios of medians, and the ratios measured when this "
                "was recorded. Written by `benchmarks/budgets.py record` from the benchmark records "
                "named in `sources`; nothing fails on these yet.",
        "sources": {
            kind: {
                "file": str(Path(path).resolve().relative_to(HERE.parent)),
                "date": records[kind]["meta"]["date"],
                "host": records[kind]["meta"].get("host"),
                "cpu": records[kind]["meta"].get("cpu"),
                "versions": versions(records[kind]),
            }
            for kind, path in sources.items() if path
        },
        "budgets": rows,
    }
    OUT.write_text(json.dumps(out, indent=1) + "\n")
    show(args)
    return 0


def fmt(ms):
    if ms is None:
        return "-"
    return f"{ms / 1000:.2f} s" if ms >= 1000 else f"{ms:.1f} ms"


def show(_args):
    data = json.loads(OUT.read_text())
    print("| Timed | Opal | Against | Its time | Ratio | Budget | |")
    print("|---|---|---|---|---|---|---|")
    for row in data["budgets"]:
        if row["ratio"] is None:
            verdict, ratio = row["note"], "-"
        else:
            verdict, ratio = ("met" if row["met"] else "**not met**"), f"{row['ratio']:.2f}×"
        print(f"| {row['measure']} | {fmt(row['opal_ms'])} | {row['against']} | {fmt(row['other_ms'])} "
              f"| {ratio} | at most {row['budget']:g}× | {verdict} |")
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    write = sub.add_parser("record")
    write.add_argument("--runtimes", required=True)
    write.add_argument("--installs", required=True)
    write.add_argument("--tests")
    sub.add_parser("show")
    args = parser.parse_args()
    return record(args) if args.command == "record" else show(args)


if __name__ == "__main__":
    sys.exit(main())
