//! `typescript::strip_types` against Node's own stripper,
//! `module.stripTypeScriptTypes` (swc's strip-only mode), on the same
//! inputs: tests/strip/cases.json, one TypeScript program per entry, aimed at
//! the stripper's rules (where a `;` goes when a statement is erased, which
//! commas go with a `type` specifier, what is refused), and every `.ts` file
//! under the directories named by $OPAL_STRIP_CORPUS (colon-separated), for
//! real code. Where node accepts a program, the output must be node's byte
//! for byte; where node refuses one, it must be refused with the same error
//! code.
//!
//! `test262_matches_node` does the same over test262's `test/language`: every
//! file there is JavaScript, most of it written to sit on an edge of the
//! grammar, and a stripper has to hand JavaScript back untouched or refuse it
//! exactly where node's does. Where the two differ today is recorded, file by
//! file, in tests/strip/test262.json, and the test fails when a file joins
//! that list or leaves it. `OPAL_WRITE_TEST262=1` rewrites the record.
//!
//! Both need node 24.19.0 on PATH, so they are `#[ignore]`d in the ordinary
//! suite:
//!
//! ```text
//! cargo test -p opal-core --test integration -- --ignored --nocapture strip_cross_check::
//! ```
//!
//! The test262 one takes its checkout from $OPAL_TEST262, or clones the
//! pinned commit's `test/language` into target/test262-language on first use.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use opal_core::typescript::strip_types;
use serde_json::{Value, json};

/// The commit crates/opal-bundler/test262/run.py pins.
const TEST262_COMMIT: &str = "d53ebc8b1931d9f1541e43d59650776e4b766248";
const TEST262_URL: &str = "https://github.com/tc39/test262";

const NODE_STRIP: &str = r#"
const { stripTypeScriptTypes } = require("node:module");
const inputs = JSON.parse(require("fs").readFileSync(0, "utf8"));
const results = inputs.map((source) => {
  try {
    return { ok: true, output: stripTypeScriptTypes(source) };
  } catch (error) {
    return { ok: false, code: error.code, message: error.message };
  }
});
process.stdout.write(JSON.stringify(results));
"#;

fn files(dir: &Path, extensions: &[&str], out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            files(&path, extensions, out);
        } else if path
            .extension()
            .is_some_and(|e| extensions.iter().any(|x| e == *x))
            && !path.to_string_lossy().ends_with(".d.ts")
        {
            out.push(path);
        }
    }
}

/// What node's stripper makes of each source, in order.
fn node_strips(sources: &[&str]) -> Vec<Value> {
    let mut results = Vec::with_capacity(sources.len());
    // In batches, so node never holds the whole corpus and its output at once.
    for batch in sources.chunks(4096) {
        let mut node = Command::new("node")
            .args(["--no-warnings", "-e", NODE_STRIP])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("run node");
        let payload = serde_json::to_vec(batch).unwrap();
        node.stdin.take().unwrap().write_all(&payload).unwrap();
        let output = node.wait_with_output().unwrap();
        let batch: Vec<Value> = serde_json::from_slice(&output.stdout).expect("node's results");
        results.extend(batch);
    }
    results
}

/// What a stripper did with a source: its output, or the error's code and
/// message.
type Outcome = Result<String, (String, String)>;

enum Verdict {
    SameOutput,
    SameRefusal,
    Differs { node: Outcome, opal: Outcome },
}

fn compare(source: &str, expected: &Value) -> Verdict {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    let node: Outcome = if expected["ok"].as_bool().unwrap() {
        Ok(text(&expected["output"]))
    } else {
        Err((text(&expected["code"]), text(&expected["message"])))
    };
    let opal: Outcome =
        strip_types(source).map_err(|error| (error.kind.code().to_string(), error.message));
    match (&node, &opal) {
        (Ok(theirs), Ok(ours)) if theirs == ours => Verdict::SameOutput,
        (Err((theirs, _)), Err((ours, _))) if theirs == ours => Verdict::SameRefusal,
        _ => Verdict::Differs { node, opal },
    }
}

#[test]
#[ignore = "needs node on PATH"]
fn matches_node() {
    let cases_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/strip/cases.json");
    let cases: Vec<String> =
        serde_json::from_str(&std::fs::read_to_string(cases_path).unwrap()).unwrap();
    let mut inputs: Vec<(String, String)> = cases
        .into_iter()
        .enumerate()
        .map(|(i, c)| (format!("case {i}"), c))
        .collect();
    if let Some(dirs) = std::env::var_os("OPAL_STRIP_CORPUS") {
        let mut found = Vec::new();
        for dir in std::env::split_paths(&dirs) {
            files(&dir, &["ts", "mts", "cts"], &mut found);
        }
        for file in found {
            if let Ok(source) = std::fs::read_to_string(&file) {
                inputs.push((file.display().to_string(), source));
            }
        }
    }

    let sources: Vec<&str> = inputs.iter().map(|(_, s)| s.as_str()).collect();
    let results = node_strips(&sources);

    let mut failures = Vec::new();
    let (mut same_output, mut same_refusal) = (0, 0);
    for ((name, source), expected) in inputs.iter().zip(&results) {
        match compare(source, expected) {
            Verdict::SameOutput => same_output += 1,
            Verdict::SameRefusal => same_refusal += 1,
            Verdict::Differs { node, opal } => failures.push(format!(
                "{name}: {source:?}\n  node: {node:?}\n  opal: {opal:?}"
            )),
        }
    }
    println!(
        "{} inputs: {same_output} stripped as node strips them, {same_refusal} refused as node refuses them, {} differ",
        inputs.len(),
        failures.len()
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// test262's `test/language` at the pinned commit: $OPAL_TEST262 when set,
/// otherwise a sparse clone under target/, made on first use.
///
/// A clone that is already there is not taken to be whole. CI restores
/// target/ from a cache, and the cache's cleanup had left this clone its
/// `.git` and none of its files, so the test found nothing to strip. An
/// existing clone is asked to put back whatever it is missing, and one that
/// can't, or still has no files, is removed and cloned again.
fn test262_language() -> PathBuf {
    if let Some(checkout) = std::env::var_os("OPAL_TEST262") {
        return PathBuf::from(checkout).join("test/language");
    }
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/test262-language")
        .join(TEST262_COMMIT);
    let language = checkout.join("test/language");
    let path = checkout.to_str().unwrap();
    let git = |arguments: &[&str]| {
        Command::new("git")
            .args(arguments)
            .status()
            .expect("run git")
            .success()
    };
    let check_out = || git(&["-C", path, "checkout", "--quiet", "--force", TEST262_COMMIT]);
    let has_files =
        || std::fs::read_dir(&language).is_ok_and(|mut entries| entries.next().is_some());

    if !(checkout.join(".git").exists() && check_out() && has_files()) {
        let _ = std::fs::remove_dir_all(&checkout);
        std::fs::create_dir_all(checkout.parent().unwrap()).unwrap();
        let cloned = git(&[
            "clone",
            "--quiet",
            "--filter=blob:none",
            "--no-checkout",
            "--sparse",
            TEST262_URL,
            path,
        ]) && git(&["-C", path, "sparse-checkout", "set", "test/language"])
            && check_out();
        assert!(cloned, "could not clone test262 into {path}");
    }
    language
}

#[test]
#[ignore = "needs node on PATH and test262, which it clones on first use"]
fn test262_matches_node() {
    let record_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/strip/test262.json");
    let node_version = Command::new("node")
        .arg("--version")
        .output()
        .expect("run node");
    let node_version = String::from_utf8(node_version.stdout)
        .unwrap()
        .trim()
        .to_string();

    let root = test262_language();
    let mut found = Vec::new();
    files(&root, &["js"], &mut found);
    found.sort();
    assert!(
        !found.is_empty(),
        "no test262 files under {}",
        root.display()
    );
    let inputs: Vec<(String, String)> = found
        .iter()
        .filter_map(|file| {
            // A few test262 files are deliberately not UTF-8; node's stripper
            // takes a string, so there is nothing to compare them on.
            let source = std::fs::read_to_string(file).ok()?;
            let name = file
                .strip_prefix(&root)
                .unwrap()
                .to_str()?
                .replace('\\', "/");
            Some((format!("test/language/{name}"), source))
        })
        .collect();
    let sources: Vec<&str> = inputs.iter().map(|(_, s)| s.as_str()).collect();
    let results = node_strips(&sources);

    // How the two differ, then the message of whichever refused, then the
    // files: a file's place in this is what the record holds it to.
    let mut differ: BTreeMap<&str, BTreeMap<String, Vec<&str>>> = BTreeMap::new();
    let (mut same_output, mut same_refusal) = (0, 0);
    for ((name, source), expected) in inputs.iter().zip(&results) {
        let (how, message) = match compare(source, expected) {
            Verdict::SameOutput => {
                same_output += 1;
                continue;
            }
            Verdict::SameRefusal => {
                same_refusal += 1;
                continue;
            }
            Verdict::Differs {
                node: Err((_, message)),
                opal: Ok(_),
            } => ("node refuses, opal strips", message),
            Verdict::Differs {
                node: Ok(_),
                opal: Err((_, message)),
            } => ("node strips, opal refuses", message),
            Verdict::Differs {
                node: Ok(_),
                opal: Ok(_),
            } => ("both strip, to different text", String::new()),
            Verdict::Differs {
                node: Err((theirs, _)),
                opal: Err((ours, _)),
            } => (
                "both refuse, with different codes",
                format!("node {theirs}, opal {ours}"),
            ),
        };
        differ
            .entry(how)
            .or_default()
            .entry(message)
            .or_default()
            .push(name);
    }
    let how_many = |how: &str| -> usize {
        differ
            .get(how)
            .map_or(0, |m| m.values().map(Vec::len).sum())
    };
    let differing: usize = differ.keys().map(|how| how_many(how)).sum();
    println!(
        "test262 {} test/language, node {node_version}: {} files, {same_output} stripped as node strips them, {same_refusal} refused as node refuses them, {differing} differ",
        &TEST262_COMMIT[..12],
        inputs.len(),
    );
    for how in differ.keys() {
        println!("  {how}: {}", how_many(how));
    }

    if std::env::var_os("OPAL_WRITE_TEST262").is_some() {
        let record = json!({
            "note": "The type stripper against node's module.stripTypeScriptTypes on every file of test262's test/language, written by strip_cross_check::test262_matches_node under OPAL_WRITE_TEST262=1. `differ` is how the two differ, then the message of the one that refused, then the files. The test fails when a file joins a way of differing or leaves it.",
            "test262": TEST262_COMMIT,
            "node": node_version,
            "files": inputs.len(),
            "same_output": same_output,
            "same_refusal": same_refusal,
            "differing": differing,
            "differ": differ,
        });
        let text = serde_json::to_string_pretty(&record).unwrap() + "\n";
        std::fs::write(&record_path, text).unwrap();
        return;
    }

    let record: Value = serde_json::from_str(
        &std::fs::read_to_string(&record_path).expect("tests/strip/test262.json"),
    )
    .unwrap();
    assert_eq!(
        record["test262"], TEST262_COMMIT,
        "the record is of another test262 commit"
    );
    assert_eq!(
        record["node"], node_version,
        "the record was made against another node; the comparison is to that release's stripper"
    );
    // Before the lists are compared: with files missing, every difference
    // among them would read as one that had gone away.
    assert_eq!(
        record["files"].as_u64(),
        Some(inputs.len() as u64),
        "{} does not hold the files the record was made from; remove it and run again",
        root.display()
    );
    let by_file = |differ: &Value| -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        for (how, messages) in differ.as_object().unwrap() {
            for names in messages.as_object().unwrap().values() {
                for name in names.as_array().unwrap() {
                    out.insert(name.as_str().unwrap().to_string(), how.clone());
                }
            }
        }
        out
    };
    let recorded = by_file(&record["differ"]);
    let now = by_file(&serde_json::to_value(&differ).unwrap());
    let new: Vec<String> = now
        .iter()
        .filter(|(name, how)| recorded.get(*name) != Some(*how))
        .map(|(name, how)| format!("{name}: {how}"))
        .collect();
    let gone: Vec<&String> = recorded
        .keys()
        .filter(|name| !now.contains_key(*name))
        .collect();
    assert!(
        new.is_empty(),
        "{} files differ from node in a way the record doesn't list:\n{}",
        new.len(),
        new.join("\n")
    );
    assert!(
        gone.is_empty(),
        "{} files in the record no longer differ; rewrite it with OPAL_WRITE_TEST262=1:\n{gone:#?}",
        gone.len()
    );
}
