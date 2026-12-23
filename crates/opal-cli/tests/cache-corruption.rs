//! A store written correctly, then damaged: what `opal cache verify` reports,
//! and what `opal install` does next.
//!
//! The crash-safety suites cover a store that a kill interrupted. This one
//! covers a store that finished and was then changed underneath: a file
//! deleted, truncated, or rewritten, a mode or a marker changed. Every test
//! asserts both halves, because a suite that only asserted detection would
//! say nothing about the thing users care about, which is whether the next
//! install hands them the damage.
//!
//! Where today's install keeps the damage, the test says `known_gap` in its
//! name and asserts what happens now; each one is still to be flipped. 1 of
//! the 10 tests below is `known_gap`.
//!
//! Before a stored package is linked, every file of it is checked (one
//! `lstat` against the seal its object was stored with, a re-hash for any
//! other) and its index is re-hashed. A package that fails is downloaded
//! again. A project linked to the damaged inode before keeps it: its files
//! are its own, and an edit there may have been on purpose. The warning says
//! so.
//!
//! Each attack is made on the real files with the binary under test, against
//! the fixture registry, so nothing here can drift from what a user's machine
//! does.

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use opal_core::hash::ContentHash;
use opal_pm::fixtures::{FixtureRegistry, Package, write_project};
use opal_pm::packuments::{PackumentCache, Record};

const OPAL: &str = env!("CARGO_BIN_EXE_opal");
const LEAF_JS: &str = "module.exports = 'leaf, as published';\n";

/// One registry and one store, with as many projects on that store as a
/// test needs: most of what can go wrong only shows in the next project.
struct Store {
    directory: tempfile::TempDir,
    registry: FixtureRegistry,
}

impl Store {
    fn new() -> Self {
        let directory = tempfile::tempdir().expect("temp dir");
        let mut registry = FixtureRegistry::new(directory.path().join("registry"));
        registry
            .publish(Package::new("leaf", "1.0.0").file("index.js", LEAF_JS))
            .publish(Package::new("other", "1.0.0").file("index.js", "module.exports = 2;\n"));
        Self {
            directory,
            registry,
        }
    }

    fn cache(&self) -> PathBuf {
        self.directory.path().join("cache")
    }

    /// A project depending on `leaf`, installed.
    fn installed(&self, name: &str) -> PathBuf {
        let project = self.project(name);
        let output = self.opal(&project, &["install"]);
        assert!(output.status.success(), "install: {}", stderr(&output));
        project
    }

    fn project(&self, name: &str) -> PathBuf {
        let project = self.directory.path().join(name);
        write_project(
            &project,
            serde_json::json!({ "name": name, "dependencies": { "leaf": "^1.0.0" } }),
        );
        project
    }

    fn opal(&self, project: &Path, arguments: &[&str]) -> Output {
        Command::new(OPAL)
            .args(arguments)
            .arg("--root")
            .arg(project)
            .arg("--cache-dir")
            .arg(self.cache())
            .arg("--registry")
            .arg(self.registry.url())
            .output()
            .expect("run opal")
    }

    fn verify(&self) -> Output {
        Command::new(OPAL)
            .args(["cache", "verify", "--cache-dir"])
            .arg(self.cache())
            .output()
            .expect("run opal cache verify")
    }

    fn object(&self, hash: &ContentHash) -> PathBuf {
        let hex = hash.to_hex();
        self.cache()
            .join("cas")
            .join("objects")
            .join(&hex[0..2])
            .join(&hex[2..4])
            .join(&hex)
    }

    /// The store's copy of `leaf/index.js`: the object its content hashes to.
    fn leaf_object(&self) -> PathBuf {
        self.object(&ContentHash::of(LEAF_JS.as_bytes()))
    }

    /// The package index object `leaf`'s marker names.
    fn leaf_index(&self, project: &Path) -> PathBuf {
        let marker = std::fs::read_to_string(project.join("node_modules/leaf/.opal-package"))
            .expect("leaf's marker");
        let hash = marker.split_whitespace().nth(2).expect("an index hash");
        self.object(&ContentHash::parse_hex(hash).expect("a hash"))
    }
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn leaf_js(project: &Path) -> String {
    std::fs::read_to_string(project.join("node_modules/leaf/index.js")).expect("leaf/index.js")
}

/// Store objects are read-only by design, so damaging one in place starts
/// with what a user, or a script they ran, would have to do first.
fn writable(path: &Path) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
}

fn assert_clean(output: &Output) {
    assert!(output.status.success(), "{}", stderr(output));
    assert!(stdout(output).contains("all objects match their hash keys"));
}

/// The warning an install prints when the store's copy of `leaf` was damaged
/// and had to be downloaded again.
fn assert_repaired(output: &Output) {
    assert!(output.status.success(), "{}", stderr(output));
    assert!(
        stderr(output).contains("the store's copy of leaf@1.0.0 had changed since it was stored"),
        "{}",
        stderr(output)
    );
}

fn assert_corrupt(output: &Output, object: &Path) {
    let name = object.file_name().unwrap().to_string_lossy();
    assert!(
        !output.status.success(),
        "verify passed: {}",
        stdout(output)
    );
    assert!(
        stderr(output).contains(&format!("corrupt: {name}")),
        "{}",
        stderr(output)
    );
}

#[test]
fn test_deleted_object_verify_reports_clean_and_install_downloads_it_again() {
    let store = Store::new();
    let first = store.installed("first");
    std::fs::remove_file(store.leaf_object()).expect("delete the object");

    // `verify` re-hashes the objects present. Nothing tells it which should
    // be, since it reads no package index. An install does read one.
    assert_clean(&store.verify());

    // The first project's file is its own name for the inode, so it is
    // untouched; the store's copy is put back.
    let output = store.opal(&first, &["install"]);
    assert_repaired(&output);
    assert_eq!(leaf_js(&first), LEAF_JS);
    assert!(store.leaf_object().is_file());

    let second = store.installed("second");
    assert_eq!(leaf_js(&second), LEAF_JS);
}

#[test]
fn test_object_truncated_in_place_is_reported_and_only_the_project_that_shares_it_keeps_it() {
    let store = Store::new();
    let first = store.installed("first");
    let object = store.leaf_object();
    writable(&object);
    std::fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(&object)
        .expect("truncate the object");

    assert_corrupt(&store.verify(), &object);

    // One inode: the project's copy is the store's, so it is empty too, and
    // stays as it is. The store gets a good copy back.
    let output = store.opal(&first, &["install"]);
    assert_repaired(&output);
    assert_eq!(leaf_js(&first), "");
    let second = store.installed("second");
    assert_eq!(leaf_js(&second), LEAF_JS);
    assert_clean(&store.verify());
}

#[test]
fn test_object_replaced_by_rename_is_reported_and_the_next_project_gets_the_published_file() {
    let store = Store::new();
    let first = store.installed("first");
    let object = store.leaf_object();
    let replacement = object.with_extension("new");
    std::fs::write(&replacement, "module.exports = 'not what was published';\n")
        .expect("write the replacement");
    std::fs::rename(&replacement, &object).expect("rename over the object");

    assert_corrupt(&store.verify(), &object);

    // A new inode under the store's name, without the seal: the first
    // project keeps the old inode, and the new one is re-hashed and refused.
    let output = store.opal(&first, &["install"]);
    assert_repaired(&output);
    assert_eq!(leaf_js(&first), LEAF_JS);
    let second = store.installed("second");
    assert_eq!(leaf_js(&second), LEAF_JS);
}

#[test]
fn test_edit_through_a_hardlink_is_reported_and_stays_in_the_project_that_made_it() {
    let store = Store::new();
    let first = store.installed("first");
    let file = first.join("node_modules/leaf/index.js");
    writable(&file);
    std::fs::write(&file, "module.exports = 'edited in place';\n").expect("edit");

    assert_corrupt(&store.verify(), &store.leaf_object());

    let output = store.opal(&first, &["install"]);
    assert_repaired(&output);
    assert_eq!(leaf_js(&first), "module.exports = 'edited in place';\n");
    let second = store.installed("second");
    assert_eq!(leaf_js(&second), LEAF_JS);
}

#[test]
fn test_object_made_writable_verify_reports_clean_and_install_seals_it_again() {
    let store = Store::new();
    let first = store.installed("first");
    let object = store.leaf_object();
    writable(&object);

    // A mode is not content, and `verify` only hashes content. The mode is
    // what stood between a stray write and every project sharing the inode.
    assert_clean(&store.verify());

    // The install's check sees the mode, re-hashes, finds the bytes intact,
    // and seals the object again; nothing is downloaded.
    let output = store.opal(&first, &["install"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        !stderr(&output).contains("had changed"),
        "{}",
        stderr(&output)
    );
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&object), 0o444);
    assert_eq!(mode(&first.join("node_modules/leaf/index.js")), 0o444);
    assert_eq!(leaf_js(&first), LEAF_JS);
}

#[test]
fn test_deleted_package_directory_is_clean_and_install_rebuilds_it() {
    let store = Store::new();
    let first = store.installed("first");
    std::fs::remove_dir_all(first.join("node_modules/leaf")).expect("delete leaf");

    assert_clean(&store.verify());

    let output = store.opal(&first, &["install"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(leaf_js(&first), LEAF_JS);
}

#[test]
fn test_deleted_marker_is_clean_and_install_rebuilds_the_package() {
    let store = Store::new();
    let first = store.installed("first");
    std::fs::remove_file(first.join("node_modules/leaf/.opal-package")).expect("delete marker");
    std::fs::write(first.join("node_modules/leaf/stray.js"), "left behind").expect("stray");

    assert_clean(&store.verify());

    let output = store.opal(&first, &["install"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(first.join("node_modules/leaf/.opal-package").is_file());
    assert!(
        !first.join("node_modules/leaf/stray.js").exists(),
        "a rebuilt package starts from nothing"
    );
}

#[test]
fn test_corrupt_package_index_is_reported_and_install_downloads_the_package_again() {
    let store = Store::new();
    let first = store.installed("first");
    let index = store.leaf_index(&first);
    writable(&index);
    std::fs::write(&index, "not an index").expect("overwrite the index");

    assert_corrupt(&store.verify(), &index);

    // Every install reads the index of every package it plans, and re-hashes
    // it, so a bad one is neither trusted nor fatal: the package is fetched
    // again, which writes the index back.
    let output = store.opal(&first, &["install"]);
    assert_repaired(&output);
    assert_eq!(leaf_js(&first), LEAF_JS, "and left the project alone");
    assert_clean(&store.verify());

    let second = store.installed("second");
    assert_eq!(leaf_js(&second), LEAF_JS);
}

#[test]
fn test_unknown_cas_version_is_refused_by_verify_and_install() {
    let store = Store::new();
    let first = store.installed("first");
    std::fs::write(store.cache().join("cas/CAS_VERSION"), "999\n").expect("edit CAS_VERSION");

    let verify = store.verify();
    assert!(!verify.status.success());
    assert!(
        stderr(&verify).contains("has layout version 999, this build understands 1"),
        "{}",
        stderr(&verify)
    );

    let output = store.opal(&first, &["install"]);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("has layout version 999"),
        "{}",
        stderr(&output)
    );
}

/// A record damaged on disk: a bad sector, an edit, or a write a power cut
/// ended early. It carries its body's hash, so it reads as absent.
#[test]
fn test_a_packument_record_damaged_on_disk_is_fetched_again() {
    let store = Store::new();
    let first = store.installed("first");
    let packuments = PackumentCache::new(store.cache().join("packuments"));
    let mut damaged = 0;
    for shard in std::fs::read_dir(packuments.root()).unwrap() {
        for record in std::fs::read_dir(shard.unwrap().path()).unwrap() {
            let path = record.unwrap().path();
            let mut bytes = std::fs::read(&path).unwrap();
            let last = bytes.len() - 2;
            bytes[last] ^= 0x20;
            std::fs::write(&path, bytes).unwrap();
            damaged += 1;
        }
    }
    assert!(damaged > 0);
    assert!(packuments.get(&store.registry.url(), "leaf").is_none());

    let output = store.opal(&first, &["add", "other"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(packuments.get(&store.registry.url(), "leaf").is_some());
}

/// One the registry sent that way, whole and hashed as such.
#[test]
fn test_garbled_packument_record_known_gap_fails_every_add_that_keeps_the_package() {
    let store = Store::new();
    let first = store.installed("first");
    let packuments = PackumentCache::new(store.cache().join("packuments"));
    let base = store.registry.url();
    let record = packuments.get(&base, "leaf").expect("leaf's record");
    packuments.put(
        &base,
        "leaf",
        &Record {
            body: b"\x00 not json".to_vec(),
            ..record
        },
    );

    // The packument cache isn't in the CAS, so `verify` doesn't read it.
    assert_clean(&store.verify());

    // With the lockfile matching, nothing reads metadata.
    let output = store.opal(&first, &["install"]);
    assert!(output.status.success(), "{}", stderr(&output));

    // An add re-resolves. The record parses as a package with no versions,
    // so `leaf` can't be kept: an error, not a panic. Ageing doesn't heal it.
    // A kept package's record is read at any age, and a revalidation the
    // server answers with 304 keeps the body and restarts its clock, so even
    // `opal cache gc`'s 30-day pruning never reaches it while it is in use.
    let output = store.opal(&first, &["add", "other"]);
    assert!(!output.status.success(), "the add read a garbled record");
    assert!(stderr(&output).contains("leaf"), "{}", stderr(&output));
    assert!(!stderr(&output).contains("panicked"), "{}", stderr(&output));
}
