//! `opal install` end to end, against a fixture registry.
//!
//! Everything here runs offline. The registry is a directory of packuments and
//! real gzipped tarballs served over `file://`, so the client, the integrity
//! check, the tarball reader, the CAS, and the linker are all the production
//! ones.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use opal_core::cache::CacheRoot;
use opal_core::graph::{ResolverOptions, resolver};
use opal_core::path::NormalizedPath;
use opal_pm::diagnose::{self, Severity};
use opal_pm::fixtures::{FixtureRegistry, Package, write_project};
use opal_pm::install::{self, InstallError, InstallOptions, InstallReport, UnrunScripts};
use opal_pm::lockfile;
use opal_pm::package::PackageStore;
use opal_pm::platform::Platform;
use opal_pm::progress::{Silent, Stage};
use opal_pm::projects::ProjectIndex;
use opal_pm::registry::{BodyLimits, Freshness, NpmRegistry, RegistryError};

struct Sandbox {
    _directory: tempfile::TempDir,
    project: PathBuf,
    registry: FixtureRegistry,
    store: PackageStore,
    projects: ProjectIndex,
}

impl Sandbox {
    fn new() -> Self {
        let directory = tempfile::tempdir().expect("temp dir");
        let cache = CacheRoot::at(directory.path().join("cache"));
        let store = PackageStore::open(cache.open_cas().expect("cas"), cache.path())
            .expect("package store");

        Self {
            project: directory.path().join("project"),
            registry: FixtureRegistry::new(directory.path().join("registry")),
            store,
            projects: ProjectIndex::new(cache.path().join("projects")).expect("project index"),
            _directory: directory,
        }
    }

    fn project(&self, manifest: serde_json::Value) -> &Self {
        write_project(&self.project, manifest);
        self
    }

    fn install(&self) -> Result<InstallReport, InstallError> {
        self.install_with(&InstallOptions::default())
    }

    fn install_with(&self, options: &InstallOptions) -> Result<InstallReport, InstallError> {
        self.install_at(&self.project.clone(), options)
    }

    fn install_reporting(
        &self,
        progress: &dyn opal_pm::progress::Progress,
    ) -> Result<InstallReport, InstallError> {
        install::install(
            &self.project,
            &NpmRegistry::new(self.registry.url()),
            &self.store,
            &self.projects,
            &InstallOptions::default(),
            progress,
        )
    }

    fn install_at(
        &self,
        project: &Path,
        options: &InstallOptions,
    ) -> Result<InstallReport, InstallError> {
        let registry = NpmRegistry::new(self.registry.url());
        install::install(
            project,
            &registry,
            &self.store,
            &self.projects,
            options,
            &Silent,
        )
    }

    fn install_from(
        &self,
        registry: &NpmRegistry,
        options: &InstallOptions,
    ) -> Result<InstallReport, InstallError> {
        install::install(
            &self.project,
            registry,
            &self.store,
            &self.projects,
            options,
            &Silent,
        )
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.project.join(relative)
    }

    fn installed(&self, relative: &str) -> bool {
        self.path(relative).join(".opal-package").is_file()
    }

    fn lockfile(&self) -> String {
        std::fs::read_to_string(lockfile::path_in(&self.project)).expect("lockfile")
    }
}

#[test]
fn test_installs_a_flat_tree() {
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("b", "1.0.0"))
        .publish(Package::new("a", "1.0.0").dependency("b", "^1.0.0"));
    sandbox.project(serde_json::json!({
        "name": "app",
        "version": "1.0.0",
        "dependencies": { "a": "^1.0.0" }
    }));

    let report = sandbox.install().expect("install");

    assert_eq!(report.packages, 2);
    assert_eq!(report.fetched, 2);
    assert!(sandbox.installed("node_modules/a"));
    assert!(sandbox.installed("node_modules/b"));
    assert!(sandbox.path("node_modules/a/package.json").is_file());
    assert!(sandbox.path("node_modules/a/index.js").is_file());
}

#[test]
fn test_conflicting_versions_nest_under_the_dependent() {
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("shared", "1.0.0"))
        .publish(Package::new("shared", "2.0.0"))
        .publish(Package::new("a", "1.0.0").dependency("shared", "^1.0.0"))
        .publish(Package::new("b", "1.0.0").dependency("shared", "^2.0.0"));
    sandbox.project(serde_json::json!({
        "dependencies": { "a": "^1.0.0", "b": "^1.0.0" }
    }));

    sandbox.install().expect("install");

    // One version wins the hoisted slot, the other nests. Both are present, and
    // each dependent resolves to the one it asked for.
    assert!(sandbox.installed("node_modules/shared"));
    let nested = sandbox.installed("node_modules/a/node_modules/shared")
        || sandbox.installed("node_modules/b/node_modules/shared");
    assert!(nested, "the conflicting version should have nested");
}

#[test]
fn test_second_run_changes_nothing() {
    let mut sandbox = Sandbox::new();
    sandbox.registry.publish(Package::new("a", "1.0.0"));
    sandbox.project(serde_json::json!({ "dependencies": { "a": "^1.0.0" } }));

    let first = sandbox.install().expect("first install");
    let lockfile = sandbox.lockfile();
    let second = sandbox.install().expect("second install");

    assert!(first.resolved, "the first run has no lockfile to reuse");
    assert!(!second.resolved, "the second run reuses opal.lock");
    assert_eq!(second.fetched, 0, "contents are already in the store");
    assert_eq!(second.already_stored, 1);
    assert_eq!(second.link.added, 0);
    assert_eq!(second.link.unchanged, 1);
    assert_eq!(sandbox.lockfile(), lockfile, "lockfile must be stable");
}

#[test]
fn test_editing_package_json_re_resolves() {
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("a", "1.0.0"))
        .publish(Package::new("a", "2.0.0"));
    sandbox.project(serde_json::json!({ "dependencies": { "a": "^1.0.0" } }));
    sandbox.install().expect("install");
    assert!(sandbox.lockfile().contains("pkg a 1.0.0 "));

    sandbox.project(serde_json::json!({ "dependencies": { "a": "^2.0.0" } }));
    let report = sandbox.install().expect("reinstall");

    assert!(report.resolved);
    assert!(sandbox.lockfile().contains("pkg a 2.0.0 "));
    assert!(!sandbox.lockfile().contains("pkg a 1.0.0 "));
    // The old version is gone from the tree, not merely shadowed.
    let marker =
        std::fs::read_to_string(sandbox.path("node_modules/a/.opal-package")).expect("marker");
    assert!(marker.contains("2.0.0"));
}

#[test]
fn test_frozen_lockfile_refuses_to_re_resolve() {
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("a", "1.0.0"))
        .publish(Package::new("a", "2.0.0"));
    sandbox.project(serde_json::json!({ "dependencies": { "a": "^1.0.0" } }));
    sandbox.install().expect("install");

    sandbox.project(serde_json::json!({ "dependencies": { "a": "^2.0.0" } }));
    let options = InstallOptions {
        frozen_lockfile: true,
        ..InstallOptions::default()
    };
    assert!(matches!(
        sandbox.install_with(&options),
        Err(InstallError::LockfileOutdated)
    ));
}

#[test]
fn test_frozen_lockfile_refuses_to_create_a_missing_lockfile() {
    let mut sandbox = Sandbox::new();
    sandbox.registry.publish(Package::new("a", "1.0.0"));
    sandbox.project(serde_json::json!({ "dependencies": { "a": "^1.0.0" } }));

    let options = InstallOptions {
        frozen_lockfile: true,
        ..InstallOptions::default()
    };
    assert!(matches!(
        sandbox.install_with(&options),
        Err(InstallError::LockfileMissing)
    ));
    assert!(
        !sandbox.path("opal.lock").exists(),
        "a frozen install wrote a lockfile"
    );
}

#[test]
fn test_removing_a_dependency_removes_it_from_the_tree() {
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("a", "1.0.0"))
        .publish(Package::new("b", "1.0.0"));
    sandbox.project(serde_json::json!({
        "dependencies": { "a": "^1.0.0", "b": "^1.0.0" }
    }));
    sandbox.install().expect("install");
    assert!(sandbox.installed("node_modules/b"));

    sandbox.project(serde_json::json!({ "dependencies": { "a": "^1.0.0" } }));
    let report = sandbox.install().expect("reinstall");

    assert_eq!(report.link.removed, 1);
    assert!(!sandbox.path("node_modules/b").exists());
    assert!(sandbox.installed("node_modules/a"));
}

#[test]
fn test_a_package_without_its_marker_is_rebuilt() {
    let mut sandbox = Sandbox::new();
    sandbox.registry.publish(Package::new("a", "1.0.0"));
    sandbox.project(serde_json::json!({ "dependencies": { "a": "^1.0.0" } }));
    sandbox.install().expect("install");

    // Exactly the state a kill mid-materialization leaves: files present,
    // marker absent.
    std::fs::remove_file(sandbox.path("node_modules/a/.opal-package")).expect("remove marker");
    std::fs::remove_file(sandbox.path("node_modules/a/index.js")).expect("remove file");

    let report = sandbox.install().expect("reinstall");
    assert_eq!(report.link.added, 1);
    assert!(sandbox.path("node_modules/a/index.js").is_file());
    assert!(sandbox.installed("node_modules/a"));
}

/// Publishes a tree three `node_modules` levels deep. Each version of `z`
/// conflicts with the one already placed above it, so the last one nests
/// under `x/node_modules/y`.
fn publish_three_levels(registry: &mut FixtureRegistry) {
    registry
        .publish(Package::new("z", "1.0.0"))
        .publish(Package::new("z", "2.0.0"))
        .publish(Package::new("z", "3.0.0"))
        .publish(Package::new("y", "1.0.0"))
        .publish(Package::new("y", "2.0.0").dependency("z", "^2.0.0"))
        .publish(
            Package::new("x", "1.0.0")
                .dependency("y", "^2.0.0")
                .dependency("z", "^3.0.0"),
        );
}

const DEEPEST: &str = "node_modules/x/node_modules/y/node_modules/z";

#[test]
fn test_a_parent_rebuilt_under_intact_children_rebuilds_them_too() {
    let mut sandbox = Sandbox::new();
    publish_three_levels(&mut sandbox.registry);
    sandbox.project(serde_json::json!({
        "dependencies": { "x": "^1.0.0", "y": "^1.0.0", "z": "^1.0.0" }
    }));
    sandbox.install().expect("install");
    assert!(
        sandbox.installed(DEEPEST),
        "the fixture must nest three deep"
    );

    // The parent reads as incomplete while every package nested inside it
    // still has its marker. Rebuilding the parent clears its directory, so
    // counting those children as unchanged would leave them missing.
    std::fs::remove_file(sandbox.path("node_modules/x/.opal-package")).expect("remove marker");

    let report = sandbox.install().expect("reinstall");
    for nested in [
        "node_modules/x",
        "node_modules/x/node_modules/y",
        "node_modules/x/node_modules/z",
        DEEPEST,
    ] {
        assert!(sandbox.installed(nested), "{nested} is missing");
        assert!(sandbox.path(nested).join("index.js").is_file());
    }
    assert_eq!(report.link.added, 4);
    assert_eq!(report.link.unchanged, 2);
}

/// (package, lifecycle events, implicit `node-gyp rebuild`) for each package
/// whose install scripts were not run.
fn scripts_not_run(report: &InstallReport) -> Vec<(String, Vec<&'static str>, bool)> {
    report
        .scripts_not_run
        .iter()
        .map(|(id, scripts)| {
            (
                id.to_string(),
                scripts.events.clone(),
                scripts.implicit_node_gyp,
            )
        })
        .collect()
}

#[test]
fn test_install_scripts_that_were_not_run_are_reported() {
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(
            Package::new("native", "1.0.0")
                .script("postinstall", "node build.js")
                .script("preinstall", "node check.js")
                .script("test", "node test.js"),
        )
        .publish(Package::new("plain", "1.0.0"));
    sandbox.project(serde_json::json!({
        "dependencies": { "native": "^1.0.0", "plain": "^1.0.0" }
    }));
    let expected = vec![(
        "native@1.0.0".to_string(),
        vec!["preinstall", "postinstall"],
        false,
    )];

    let first = sandbox.install().expect("install");
    assert_eq!(scripts_not_run(&first), expected);

    // Answered by opal.lock and already linked: the scripts still have not
    // run, so the warning must not disappear with the resolve.
    let second = sandbox.install().expect("reinstall");
    assert!(!second.resolved);
    assert_eq!(second.link.added, 0);
    assert_eq!(scripts_not_run(&second), expected);
}

#[test]
fn test_a_binding_gyp_without_an_install_script_is_reported_as_node_gyp() {
    // npm runs `node-gyp rebuild` for a package with a `binding.gyp` and no
    // `install` or `preinstall` of its own. Native addons that rely on that
    // declare no scripts at all, so looking at `scripts` alone misses them.
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("addon", "1.0.0").file("binding.gyp", "{ \"targets\": [] }"))
        .publish(
            Package::new("prebuilt", "1.0.0")
                .file("binding.gyp", "{ \"targets\": [] }")
                .script("install", "prebuild-install || node-gyp rebuild"),
        );
    sandbox.project(serde_json::json!({
        "dependencies": { "addon": "^1.0.0", "prebuilt": "^1.0.0" }
    }));

    let report = sandbox.install().expect("install");
    assert_eq!(
        scripts_not_run(&report),
        vec![
            ("addon@1.0.0".to_string(), vec![], true),
            ("prebuilt@1.0.0".to_string(), vec!["install"], false),
        ]
    );
}

#[test]
fn test_a_tree_without_install_scripts_reports_none() {
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("a", "1.0.0").script("build", "tsc"));
    sandbox.project(serde_json::json!({ "dependencies": { "a": "^1.0.0" } }));

    let report = sandbox.install().expect("install");
    assert!(report.scripts_not_run.is_empty());
    assert_eq!(report.project_scripts_not_run, None);
}

#[test]
fn test_the_projects_own_install_scripts_are_reported() {
    // npm runs the project's own lifecycle scripts on every install of it,
    // `prepare` included, which it never runs for a registry dependency.
    let mut sandbox = Sandbox::new();
    sandbox.registry.publish(Package::new("a", "1.0.0"));
    sandbox.project(serde_json::json!({
        "dependencies": { "a": "^1.0.0" },
        "scripts": {
            "prepare": "husky",
            "postinstall": "patch-package",
            "build": "tsc"
        }
    }));

    let report = sandbox.install().expect("install");
    assert_eq!(
        report.project_scripts_not_run,
        Some(UnrunScripts {
            events: vec!["postinstall", "prepare"],
            implicit_node_gyp: false,
        })
    );
    assert!(report.scripts_not_run.is_empty());
}

#[test]
fn test_a_dependency_prepare_script_is_not_reported() {
    // A registry package ships built; npm never runs its `prepare`.
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("a", "1.0.0").script("prepare", "tsc"));
    sandbox.project(serde_json::json!({ "dependencies": { "a": "^1.0.0" } }));

    let report = sandbox.install().expect("install");
    assert!(report.scripts_not_run.is_empty());
}

#[test]
fn test_files_are_hardlinked_from_the_store() {
    use std::os::unix::fs::MetadataExt as _;

    let mut sandbox = Sandbox::new();
    sandbox.registry.publish(Package::new("a", "1.0.0"));
    sandbox.project(serde_json::json!({ "dependencies": { "a": "^1.0.0" } }));
    let report = sandbox.install().expect("install");

    assert!(report.link.files_linked >= 2, "package.json and index.js");
    let installed = std::fs::metadata(sandbox.path("node_modules/a/index.js")).expect("metadata");
    assert!(
        installed.nlink() >= 2,
        "an installed file shares its inode with the CAS object"
    );
}

#[test]
fn test_executable_bins_are_symlinked_and_runnable() {
    let mut sandbox = Sandbox::new();
    sandbox.registry.publish(
        Package::new("tool", "1.0.0")
            .executable("cli.js", "#!/usr/bin/env node\nconsole.log('hi');\n")
            .bin("tool", "./cli.js"),
    );
    sandbox.project(serde_json::json!({ "dependencies": { "tool": "^1.0.0" } }));
    let report = sandbox.install().expect("install");

    assert_eq!(report.link.bins, 1);
    let link = sandbox.path("node_modules/.bin/tool");
    let target = std::fs::read_link(&link).expect("bin entry is a symlink");
    assert_eq!(target, Path::new("../tool/cli.js"));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&link)
            .expect("metadata")
            .permissions()
            .mode();
        assert!(mode & 0o111 != 0, "bin target must be executable");
    }
}

#[test]
fn test_a_tampered_tarball_is_refused() {
    let mut sandbox = Sandbox::new();
    sandbox.registry.publish(Package::new("a", "1.0.0"));
    sandbox.project(serde_json::json!({ "dependencies": { "a": "^1.0.0" } }));

    // Rewrite the tarball after publishing, leaving the packument's integrity
    // pointing at the original bytes — a corrupted mirror, or an attack.
    let tarball = sandbox
        .registry
        .url()
        .trim_start_matches("file://")
        .to_string();
    std::fs::write(
        Path::new(&tarball).join("a/-/a-1.0.0.tgz"),
        b"not a tarball",
    )
    .expect("tamper");

    let error = sandbox.install().expect_err("install must fail");
    assert!(
        matches!(error, InstallError::Package(_)),
        "unexpected error: {error}"
    );
    assert!(!sandbox.path("node_modules/a").exists());
}

#[test]
fn test_missing_optional_dependency_is_skipped_not_fatal() {
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("a", "1.0.0").optional_dependency("never-published", "^1.0.0"));
    sandbox.project(serde_json::json!({ "dependencies": { "a": "^1.0.0" } }));

    let report = sandbox.install().expect("install");
    assert!(sandbox.installed("node_modules/a"));
    assert_eq!(report.skipped.len(), 1);
    assert_eq!(report.skipped[0].0, "never-published");
    assert!(sandbox.lockfile().contains("skip never-published"));
}

#[test]
fn test_dist_tags_resolve() {
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("a", "1.0.0"))
        .publish(Package::new("a", "1.4.0"));
    sandbox.project(serde_json::json!({ "dependencies": { "a": "latest" } }));

    sandbox.install().expect("install");
    assert!(sandbox.lockfile().contains("pkg a 1.4.0 "));
}

#[test]
fn test_a_release_published_past_latest_is_not_installed() {
    let mut sandbox = Sandbox::new();
    // get-intrinsic's shape: 1.3.1 shipped after 1.3.0 without moving
    // `latest`, and brought a dependency 1.3.0 doesn't have. The fixture
    // registry tags whatever was published last, so 1.3.0 goes second.
    sandbox
        .registry
        .publish(Package::new("extra", "1.0.0"))
        .publish(Package::new("intrinsic", "1.3.1").dependency("extra", "^1.0.0"))
        .publish(Package::new("intrinsic", "1.3.0"))
        .publish(Package::new("a", "1.0.0").dependency("intrinsic", "^1.3.0"));
    sandbox.project(serde_json::json!({ "dependencies": { "a": "^1.0.0" } }));

    sandbox.install().expect("install");

    let lockfile = sandbox.lockfile();
    assert!(lockfile.contains("pkg intrinsic 1.3.0 "), "{lockfile}");
    assert!(!lockfile.contains("extra"), "{lockfile}");
    assert!(!sandbox.path("node_modules/extra").exists());
}

#[test]
fn test_a_deprecated_release_is_passed_over_for_one_that_is_not() {
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("shared", "1.0.0"))
        .publish(Package::new("shared", "1.1.0").deprecated("broken, use 1.0.0"))
        .publish(Package::new("shared", "2.0.0"));
    sandbox.project(serde_json::json!({ "dependencies": { "shared": "^1.0.0" } }));

    let report = sandbox.install().expect("install");

    assert!(sandbox.lockfile().contains("pkg shared 1.0.0 "));
    assert!(report.deprecated.is_empty(), "{:?}", report.deprecated);
}

#[test]
fn test_a_range_with_nothing_but_deprecated_releases_installs_the_highest_and_says_so() {
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("old", "1.0.0").deprecated("unmaintained"))
        .publish(Package::new("old", "1.1.0").deprecated("unmaintained"));
    sandbox.project(serde_json::json!({ "dependencies": { "old": "^1.0.0" } }));

    let report = sandbox.install().expect("install");

    assert!(sandbox.lockfile().contains("pkg old 1.1.0 "));
    let warned: Vec<String> = report
        .deprecated
        .iter()
        .map(|(id, message)| format!("{id}: {message}"))
        .collect();
    assert_eq!(warned, ["old@1.1.0: unmaintained"]);
}

#[test]
fn test_production_install_skips_dev_dependencies() {
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("a", "1.0.0"))
        .publish(Package::new("tool", "1.0.0"));
    sandbox.project(serde_json::json!({
        "dependencies": { "a": "^1.0.0" },
        "devDependencies": { "tool": "^1.0.0" }
    }));

    let options = InstallOptions {
        include_development: false,
        ..InstallOptions::default()
    };
    sandbox.install_with(&options).expect("install");

    assert!(sandbox.installed("node_modules/a"));
    assert!(!sandbox.path("node_modules/tool").exists());
}

/// Records what the pipeline reported, so the seam can be asserted without a
/// terminal anywhere near it.
#[derive(Default)]
struct Recorder {
    stages: Mutex<Vec<Stage>>,
    resolving: Mutex<Vec<(usize, usize)>>,
    downloads: Mutex<std::collections::BTreeMap<String, Download>>,
    fetched: Mutex<Vec<(String, bool)>>,
    finished: AtomicBool,
}

#[derive(Clone, Default)]
struct Download {
    /// The size each attempt announced.
    announced: Vec<Option<u64>>,
    received: u64,
}

impl Recorder {
    fn stages(&self) -> Vec<Stage> {
        self.stages.lock().unwrap().clone()
    }

    /// Sorted: packages are fetched on several threads, so the order they
    /// are reported in is whichever finished first.
    fn fetched(&self) -> Vec<(String, bool)> {
        let mut fetched = self.fetched.lock().unwrap().clone();
        fetched.sort();
        fetched
    }
}

impl opal_pm::progress::Progress for Recorder {
    fn stage(&self, stage: Stage) {
        self.stages.lock().unwrap().push(stage);
    }

    fn resolving(&self, settled: usize, known: usize) {
        self.resolving.lock().unwrap().push((settled, known));
    }

    fn download_started(&self, id: &opal_pm::resolve::PackageId, total: Option<u64>) {
        let mut downloads = self.downloads.lock().unwrap();
        downloads
            .entry(id.name.clone())
            .or_default()
            .announced
            .push(total);
    }

    fn downloaded(&self, id: &opal_pm::resolve::PackageId, bytes: u64) {
        let mut downloads = self.downloads.lock().unwrap();
        downloads.entry(id.name.clone()).or_default().received += bytes;
    }

    fn fetched(&self, id: &opal_pm::resolve::PackageId, from_store: bool) {
        self.fetched
            .lock()
            .unwrap()
            .push((id.name.clone(), from_store));
    }

    fn finished(&self) {
        self.finished.store(true, Ordering::Relaxed);
    }
}

#[test]
fn test_the_pipeline_reports_each_stage_once_and_every_package() {
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("b", "1.0.0"))
        .publish(Package::new("a", "1.0.0").dependency("b", "^1.0.0"));
    sandbox.project(serde_json::json!({ "dependencies": { "a": "^1.0.0" } }));

    let first = Recorder::default();
    sandbox.install_reporting(&first).expect("install");

    assert_eq!(
        first.stages(),
        [
            Stage::Resolving,
            Stage::Fetching { packages: 2 },
            Stage::Linking { packages: 2 },
        ]
    );
    assert_eq!(
        first.fetched(),
        [("a".to_string(), false), ("b".to_string(), false)],
        "a cold store reports every package as a download"
    );
    assert!(first.finished.load(Ordering::Relaxed));

    // A second run answers from the lockfile, so there is no resolve stage to
    // report and every package is already in the store.
    let second = Recorder::default();
    sandbox.install_reporting(&second).expect("second install");
    assert_eq!(
        second.stages(),
        [
            Stage::Fetching { packages: 2 },
            Stage::Linking { packages: 2 }
        ]
    );
    let reported = second.fetched();
    assert_eq!(reported.len(), 2);
    assert!(reported.iter().all(|(_, from_store)| *from_store));
}

#[test]
fn test_resolving_counts_up_to_the_size_of_the_tree() {
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("c", "1.0.0"))
        .publish(Package::new("b", "1.0.0").dependency("c", "^1.0.0"))
        .publish(Package::new("a", "1.0.0").dependency("b", "^1.0.0"));
    sandbox.project(serde_json::json!({ "dependencies": { "a": "^1.0.0", "c": "^1.0.0" } }));

    let recorder = Recorder::default();
    sandbox.install_reporting(&recorder).expect("install");

    let reported = recorder.resolving.lock().unwrap().clone();
    assert_eq!(reported.last(), Some(&(3, 3)), "{reported:?}");
    assert!(
        reported.iter().all(|(settled, known)| settled <= known),
        "more settled than known: {reported:?}"
    );
    assert!(
        reported
            .windows(2)
            .all(|pair| pair[0].0 <= pair[1].0 && pair[0].1 <= pair[1].1),
        "a count went backwards: {reported:?}"
    );

    // The lockfile answers the second run, so nothing is resolved.
    let second = Recorder::default();
    sandbox.install_reporting(&second).expect("second install");
    assert!(second.resolving.lock().unwrap().is_empty());
}

#[test]
fn test_a_download_reports_its_size_and_every_byte_of_it() {
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("b", "1.0.0").file("index.js", "module.exports = 'b';\n"))
        .publish(Package::new("a", "1.0.0").dependency("b", "^1.0.0"));
    sandbox.project(serde_json::json!({ "dependencies": { "a": "^1.0.0" } }));

    let first = Recorder::default();
    sandbox.install_reporting(&first).expect("install");

    let downloads = first.downloads.lock().unwrap().clone();
    assert_eq!(downloads.keys().collect::<Vec<_>>(), ["a", "b"]);
    for (name, download) in &downloads {
        assert_eq!(download.announced.len(), 1, "{name} started more than once");
        let total = download.announced[0].expect("a file has a length");
        assert!(total > 0, "{name} announced an empty tarball");
        assert_eq!(
            download.received, total,
            "{name}: bytes reported against size"
        );
    }

    // The store answers the second run, so nothing is downloaded to report.
    let second = Recorder::default();
    sandbox.install_reporting(&second).expect("second install");
    assert!(second.downloads.lock().unwrap().is_empty());
}

fn names(added: &[(String, opal_pm::resolve::PackageId)]) -> Vec<String> {
    added
        .iter()
        .map(|(name, id)| format!("{name}@{}", id.version))
        .collect()
}

#[test]
fn test_a_run_reports_the_direct_dependencies_it_added() {
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("shared", "1.0.0"))
        .publish(Package::new("tool", "2.0.0"))
        .publish(Package::new("a", "1.0.0").dependency("shared", "^1.0.0"));
    sandbox.project(serde_json::json!({
        "dependencies": { "a": "^1.0.0" },
        "devDependencies": { "tool": "^2.0.0" }
    }));

    // `shared` is hoisted beside them and was added too, but the project
    // never asked for it.
    let first = sandbox.install().expect("install");
    assert_eq!(names(&first.added_direct), ["a@1.0.0", "tool@2.0.0"]);

    let unchanged = sandbox.install().expect("second install");
    assert!(unchanged.added_direct.is_empty(), "{unchanged:?}");

    std::fs::remove_dir_all(sandbox.path("node_modules/tool")).expect("remove");
    let repaired = sandbox.install().expect("third install");
    assert_eq!(names(&repaired.added_direct), ["tool@2.0.0"]);
}

#[test]
fn test_a_production_run_reports_no_dev_dependency_as_added() {
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("a", "1.0.0"))
        .publish(Package::new("tool", "2.0.0"));
    sandbox.project(serde_json::json!({
        "dependencies": { "a": "^1.0.0" },
        "devDependencies": { "tool": "^2.0.0" }
    }));

    let options = InstallOptions {
        include_development: false,
        ..InstallOptions::default()
    };
    let report = sandbox.install_with(&options).expect("install");

    assert_eq!(names(&report.added_direct), ["a@1.0.0"]);
}

#[test]
fn test_an_alias_installs_two_majors_side_by_side() {
    // The shape `@isaacs/cliui@8.0.2` has, and the reason aliases exist: one
    // package depending on two majors of another at the same time.
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("width", "4.2.3").file("index.js", "module.exports = 4;\n"))
        .publish(Package::new("width", "5.1.2").file("index.js", "module.exports = 5;\n"))
        .publish(
            Package::new("cliui", "1.0.0")
                .dependency("width", "^5.0.0")
                .alias("width-cjs", "width", "^4.2.0")
                .file(
                    "index.js",
                    "module.exports = require('width') + require('width-cjs');\n",
                ),
        );
    sandbox.project(serde_json::json!({ "dependencies": { "cliui": "^1.0.0" } }));

    let report = sandbox.install().expect("install");

    assert!(sandbox.installed("node_modules/width"));
    assert!(sandbox.installed("node_modules/width-cjs"));
    let aliased = std::fs::read_to_string(sandbox.path("node_modules/width-cjs/package.json"))
        .expect("the alias directory holds the aliased package");
    assert!(
        aliased.contains("\"name\": \"width\"") && aliased.contains("\"version\": \"4.2.3\""),
        "the directory is a name, the contents are the package: {aliased}"
    );
    assert_eq!(report.packages, 3);

    // And the lockfile says which package the name resolves to.
    assert!(
        sandbox
            .lockfile()
            .contains("dep cliui 1.0.0 width-cjs width 4.2.3 - npm:width@^4.2.0\n"),
        "{}",
        sandbox.lockfile()
    );

    // Reused from the lockfile, the alias still lands in the same place.
    std::fs::remove_dir_all(sandbox.path("node_modules")).expect("clear");
    let second = sandbox.install().expect("second install");
    assert!(!second.resolved);
    assert!(sandbox.installed("node_modules/width-cjs"));
}

#[test]
fn test_an_alias_at_the_project_root_installs_under_its_own_name() {
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("real", "2.0.0").file("index.js", "module.exports = 'real';\n"));
    sandbox.project(serde_json::json!({
        "dependencies": { "renamed": "npm:real@^2.0.0" }
    }));

    sandbox.install().expect("install");

    assert!(sandbox.installed("node_modules/renamed"));
    assert!(!sandbox.path("node_modules/real").exists());
    assert!(
        sandbox
            .lockfile()
            .contains("require dependency renamed real 2.0.0 npm:real@^2.0.0\n"),
        "{}",
        sandbox.lockfile()
    );
}

#[test]
fn test_a_required_package_for_another_platform_fails_the_install() {
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("mac-only", "1.0.0").platform(&["darwin"], &[]));
    sandbox.project(serde_json::json!({
        "dependencies": { "mac-only": "^1.0.0" }
    }));

    let error = sandbox
        .install_with(&InstallOptions {
            platform: Platform::new("linux", "x64"),
            ..InstallOptions::default()
        })
        .expect_err("a required dependency this host cannot run is EBADPLATFORM");

    assert!(
        matches!(error, InstallError::UnsupportedPlatform { .. }),
        "{error}"
    );
    assert!(error.to_string().contains("requires os darwin"));
}

#[test]
fn test_a_root_pin_survives_a_higher_transitive_version() {
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("shared", "1.0.0"))
        .publish(Package::new("shared", "2.0.0"))
        .publish(Package::new("b", "1.0.0").dependency("shared", "^2.0.0"));
    sandbox.project(serde_json::json!({
        "dependencies": { "shared": "^1.0.0", "b": "^1.0.0" }
    }));

    sandbox.install().expect("install");

    // Deriving the root from version order hoists b's 2.0.0 into the project's
    // own slot and never places 1.0.0 at all — a silently wrong major.
    let installed = std::fs::read_to_string(sandbox.path("node_modules/shared/package.json"))
        .expect("shared is installed");
    assert!(
        installed.contains("\"version\": \"1.0.0\""),
        "the project asked for shared@^1.0.0: {installed}"
    );
    assert!(sandbox.installed("node_modules/b/node_modules/shared"));
}

#[test]
fn test_a_dist_tag_root_survives_a_higher_transitive_version() {
    let mut sandbox = Sandbox::new();
    // The fixture registry points `latest` at whatever was published last, so
    // this leaves 2.0.0 published but untagged.
    sandbox
        .registry
        .publish(Package::new("shared", "2.0.0"))
        .publish(Package::new("shared", "1.0.0"))
        .publish(Package::new("b", "1.0.0").dependency("shared", "^2.0.0"));
    sandbox.project(serde_json::json!({
        "dependencies": { "shared": "latest", "b": "^1.0.0" }
    }));

    sandbox.install().expect("install");

    // A tag maps to a version through the packument, so this is the case the
    // spec alone cannot recover — only the version recorded in the lockfile.
    let installed = std::fs::read_to_string(sandbox.path("node_modules/shared/package.json"))
        .expect("shared is installed");
    assert!(installed.contains("\"version\": \"1.0.0\""), "{installed}");
    assert!(
        sandbox
            .lockfile()
            .contains("require dependency shared - 1.0.0 latest\n")
    );

    // And again from the lockfile, without the registry to ask.
    let report = sandbox.install().expect("second install");
    assert!(!report.resolved);
    let installed = std::fs::read_to_string(sandbox.path("node_modules/shared/package.json"))
        .expect("shared is installed");
    assert!(installed.contains("\"version\": \"1.0.0\""), "{installed}");
}

#[test]
fn test_production_leaves_the_lockfile_alone() {
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("a", "1.0.0"))
        .publish(Package::new("tool", "1.0.0"));
    sandbox.project(serde_json::json!({
        "dependencies": { "a": "^1.0.0" },
        "devDependencies": { "tool": "^1.0.0" }
    }));

    sandbox.install().expect("dev install");
    let dev_lockfile = sandbox.lockfile();

    let report = sandbox
        .install_with(&InstallOptions {
            include_development: false,
            ..InstallOptions::default()
        })
        .expect("production install");

    assert!(!report.resolved, "a dev lockfile already answers this");
    assert_eq!(
        sandbox.lockfile(),
        dev_lockfile,
        "opal.lock must not change"
    );
    assert!(sandbox.installed("node_modules/a"));
    assert!(!sandbox.path("node_modules/tool").exists());
    assert_eq!(report.fetched, 0, "tool is neither linked nor fetched");
}

#[test]
fn test_production_and_frozen_lockfile_work_together() {
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("a", "1.0.0"))
        .publish(Package::new("tool", "1.0.0"));
    sandbox.project(serde_json::json!({
        "dependencies": { "a": "^1.0.0" },
        "devDependencies": { "tool": "^1.0.0" }
    }));

    sandbox.install().expect("dev install");
    std::fs::remove_dir_all(sandbox.path("node_modules")).expect("clear the tree");

    // The CI invocation: a committed lockfile, no dev dependencies, and no
    // permission to re-resolve.
    let report = sandbox
        .install_with(&InstallOptions {
            include_development: false,
            frozen_lockfile: true,
            ..InstallOptions::default()
        })
        .expect("production frozen install");

    assert!(!report.resolved);
    assert!(sandbox.installed("node_modules/a"));
    assert!(!sandbox.path("node_modules/tool").exists());
}

#[test]
fn test_a_dev_only_package_is_still_linked_when_a_runtime_dependency_needs_it() {
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("shared", "1.0.0"))
        .publish(Package::new("a", "1.0.0").dependency("shared", "^1.0.0"));
    sandbox.project(serde_json::json!({
        "dependencies": { "a": "^1.0.0" },
        "devDependencies": { "shared": "^1.0.0" }
    }));

    sandbox
        .install_with(&InstallOptions {
            include_development: false,
            ..InstallOptions::default()
        })
        .expect("production install");

    assert!(
        sandbox.installed("node_modules/shared"),
        "a reaches shared, so dropping the dev root must not drop the package"
    );
}

#[test]
fn test_a_package_for_another_platform_is_recorded_but_never_installed() {
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("a", "1.0.0"))
        .publish(Package::new("native-darwin", "1.0.0").platform(&["darwin"], &[]))
        .publish(Package::new("native-linux", "1.0.0").platform(&["linux"], &[]));
    sandbox.project(serde_json::json!({
        "dependencies": { "a": "^1.0.0" },
        "optionalDependencies": {
            "native-darwin": "^1.0.0",
            "native-linux": "^1.0.0"
        }
    }));

    let report = sandbox
        .install_with(&InstallOptions {
            platform: Platform::new("linux", "x64"),
            ..InstallOptions::default()
        })
        .expect("install");

    assert!(sandbox.installed("node_modules/native-linux"));
    assert!(!sandbox.path("node_modules/native-darwin").exists());
    assert_eq!(report.platform_skipped.len(), 1);
    assert_eq!(
        report.platform_skipped[0].0.to_string(),
        "native-darwin@1.0.0"
    );
    // Never downloaded either: a, plus the one native binary this host runs.
    assert_eq!(report.fetched, 2);

    // The lockfile stays portable — it records the package it did not install,
    // constraints and all, so the same file drives a macOS install.
    let lockfile = sandbox.lockfile();
    assert!(lockfile.contains("pkg native-darwin 1.0.0 "));
    assert!(lockfile.contains(" darwin - "));
}

#[test]
fn test_the_same_lockfile_installs_the_other_platforms_binary() {
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("native-darwin", "1.0.0").platform(&["darwin"], &[]))
        .publish(Package::new("native-linux", "1.0.0").platform(&["linux"], &[]));
    sandbox.project(serde_json::json!({
        "optionalDependencies": {
            "native-darwin": "^1.0.0",
            "native-linux": "^1.0.0"
        }
    }));

    sandbox
        .install_with(&InstallOptions {
            platform: Platform::new("linux", "x64"),
            ..InstallOptions::default()
        })
        .expect("linux install");
    let linux_lockfile = sandbox.lockfile();
    std::fs::remove_dir_all(sandbox.path("node_modules")).expect("clear the tree");

    let report = sandbox
        .install_with(&InstallOptions {
            platform: Platform::new("darwin", "arm64"),
            frozen_lockfile: true,
            ..InstallOptions::default()
        })
        .expect("darwin install from the same lockfile");

    assert!(!report.resolved, "the lockfile is platform-independent");
    assert_eq!(sandbox.lockfile(), linux_lockfile);
    assert!(sandbox.installed("node_modules/native-darwin"));
    assert!(!sandbox.path("node_modules/native-linux").exists());
}

#[test]
fn test_a_cpu_constraint_is_checked_independently_of_os() {
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("arm-only", "1.0.0").platform(&["linux"], &["arm64"]));
    sandbox.project(serde_json::json!({
        "optionalDependencies": { "arm-only": "^1.0.0" }
    }));

    let report = sandbox
        .install_with(&InstallOptions {
            platform: Platform::new("linux", "x64"),
            ..InstallOptions::default()
        })
        .expect("install");

    assert!(!sandbox.path("node_modules/arm-only").exists());
    assert_eq!(report.platform_skipped.len(), 1);
    assert!(report.platform_skipped[0].1.contains("cpu arm64"));
}

/// The header this build writes. Spelled from the constant so a version bump
/// cannot quietly turn a downgrade test into a no-op — which is exactly what
/// happened when v3 landed.
fn current_header() -> String {
    format!("opal-lock {}", lockfile::LOCKFILE_VERSION)
}

#[test]
fn test_an_older_lockfile_is_re_resolved() {
    let mut sandbox = Sandbox::new();
    sandbox.registry.publish(Package::new("a", "1.0.0"));
    sandbox.project(serde_json::json!({ "dependencies": { "a": "^1.0.0" } }));

    sandbox.install().expect("install");
    let v1 = sandbox.lockfile().replace(&current_header(), "opal-lock 1");
    std::fs::write(sandbox.path("opal.lock"), &v1).expect("downgrade the lockfile");

    let report = sandbox.install().expect("install over a v1 lockfile");

    assert!(report.lockfile_upgraded);
    assert!(report.resolved);
    assert!(
        sandbox
            .lockfile()
            .starts_with(&format!("{}\n", current_header()))
    );
    assert!(sandbox.installed("node_modules/a"));
}

#[test]
fn test_an_older_lockfile_is_not_rewritten_under_frozen_lockfile() {
    let mut sandbox = Sandbox::new();
    sandbox.registry.publish(Package::new("a", "1.0.0"));
    sandbox.project(serde_json::json!({ "dependencies": { "a": "^1.0.0" } }));

    sandbox.install().expect("install");
    let v1 = sandbox.lockfile().replace(&current_header(), "opal-lock 1");
    std::fs::write(sandbox.path("opal.lock"), &v1).expect("downgrade the lockfile");

    let error = sandbox
        .install_with(&InstallOptions {
            frozen_lockfile: true,
            ..InstallOptions::default()
        })
        .expect_err("CI must not silently upgrade a committed lockfile");

    assert!(matches!(error, InstallError::Lockfile(_)), "{error}");
    assert_eq!(sandbox.lockfile(), v1, "the lockfile is untouched");
}

#[test]
fn test_a_newer_lockfile_is_never_overwritten() {
    let mut sandbox = Sandbox::new();
    sandbox.registry.publish(Package::new("a", "1.0.0"));
    sandbox.project(serde_json::json!({ "dependencies": { "a": "^1.0.0" } }));

    sandbox.install().expect("install");
    let future = sandbox
        .lockfile()
        .replace(&current_header(), "opal-lock 99");
    std::fs::write(sandbox.path("opal.lock"), &future).expect("write a future lockfile");

    let error = sandbox.install().expect_err("a future lockfile is fatal");

    assert!(matches!(error, InstallError::Lockfile(_)), "{error}");
    assert_eq!(sandbox.lockfile(), future);
}

#[test]
fn test_the_module_graph_resolves_against_the_installed_tree() {
    // The cross-phase contract: Phase 1 produces a tree Phase 0's resolver walks
    // without a single unresolved runtime import.
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("b", "1.0.0"))
        .publish(
            Package::new("a", "1.0.0")
                .dependency("b", "^1.0.0")
                .file("index.js", "module.exports = require('b');\n"),
        );
    sandbox.project(serde_json::json!({ "dependencies": { "a": "^1.0.0" } }));
    sandbox.install().expect("install");
    std::fs::write(sandbox.path("index.js"), "module.exports = require('a');\n").expect("entry");

    let root = NormalizedPath::from_native(&sandbox.project).expect("utf-8");
    let resolution = resolver::resolve(
        &root,
        &NormalizedPath::new("index.js"),
        &ResolverOptions::default(),
    )
    .expect("resolve");

    assert_eq!(resolution.graph.unresolved().count(), 0);
    assert!(
        resolution
            .graph
            .id_of(&NormalizedPath::new("node_modules/b/index.js"))
            .is_some(),
        "the transitive dependency is part of the graph"
    );
}

#[test]
fn test_an_absent_optional_peer_reads_as_informational() {
    // build_guide.md Phase 1.7: `debug` declares `supports-color` as an optional
    // peer. Absent is correct, and must not read like a broken tree.
    let mut sandbox = Sandbox::new();
    sandbox.registry.publish(
        Package::new("debug", "1.0.0")
            .optional_peer("supports-color", "*")
            .file("index.js", "module.exports = require('supports-color');\n"),
    );
    sandbox.project(serde_json::json!({ "dependencies": { "debug": "^1.0.0" } }));
    sandbox.install().expect("install");
    std::fs::write(
        sandbox.path("index.js"),
        "module.exports = require('debug');\n",
    )
    .expect("entry");

    let root = NormalizedPath::from_native(&sandbox.project).expect("utf-8");
    let resolution = resolver::resolve(
        &root,
        &NormalizedPath::new("index.js"),
        &ResolverOptions::default(),
    )
    .expect("resolve");

    let findings = diagnose::classify(&resolution.graph, &sandbox.project);
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].package, "supports-color");
    assert_eq!(findings[0].severity, Severity::Informational);
    assert!(findings[0].explain().contains("optional peerDependency"));
}

#[test]
fn test_a_dependencys_own_dev_dependency_is_not_an_error() {
    // `sharp` declares `@img/sharp-libvips-dev` as its own devDependency.
    // Nothing installs a dependency's dev tooling, so telling the reader to
    // run `opal install` points at a command that cannot change the outcome.
    let mut sandbox = Sandbox::new();
    sandbox.registry.publish(
        Package::new("sharp", "1.0.0")
            .dev_dependency("libvips-dev", "^1.0.0")
            .file("index.js", "module.exports = require('libvips-dev');\n"),
    );
    sandbox.project(serde_json::json!({ "dependencies": { "sharp": "^1.0.0" } }));
    sandbox.install().expect("install");
    std::fs::write(
        sandbox.path("index.js"),
        "module.exports = require('sharp');\n",
    )
    .expect("entry");

    let root = NormalizedPath::from_native(&sandbox.project).expect("utf-8");
    let resolution = resolver::resolve(
        &root,
        &NormalizedPath::new("index.js"),
        &ResolverOptions::default(),
    )
    .expect("resolve");

    let findings = diagnose::classify(&resolution.graph, &sandbox.project);
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].package, "libvips-dev");
    assert_eq!(findings[0].severity, Severity::Informational);
    assert_eq!(findings[0].declared_by.as_deref(), Some("sharp"));
    assert_eq!(
        findings[0].explain(),
        "libvips-dev is sharp's own devDependency, which is never installed"
    );
}

#[test]
fn test_the_projects_own_missing_dev_dependency_stays_actionable() {
    let mut sandbox = Sandbox::new();
    sandbox.registry.publish(Package::new("tool", "1.0.0"));
    sandbox.project(serde_json::json!({
        "devDependencies": { "tool": "^1.0.0" }
    }));
    // Resolved and linked, then removed from disk: declared, not installed.
    sandbox.install().expect("install");
    std::fs::remove_dir_all(sandbox.path("node_modules/tool")).expect("remove");
    std::fs::write(
        sandbox.path("index.js"),
        "module.exports = require('tool');\n",
    )
    .expect("entry");

    let root = NormalizedPath::from_native(&sandbox.project).expect("utf-8");
    let resolution = resolver::resolve(
        &root,
        &NormalizedPath::new("index.js"),
        &ResolverOptions::default(),
    )
    .expect("resolve");

    let findings = diagnose::classify(&resolution.graph, &sandbox.project);
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].severity, Severity::Error);
    assert_eq!(findings[0].declared_by, None);
    assert!(findings[0].explain().contains("run `opal install`"));
}

#[test]
fn test_an_undeclared_import_reads_as_an_error() {
    let mut sandbox = Sandbox::new();
    sandbox.registry.publish(Package::new("a", "1.0.0"));
    sandbox.project(serde_json::json!({ "dependencies": { "a": "^1.0.0" } }));
    sandbox.install().expect("install");
    std::fs::write(
        sandbox.path("index.js"),
        "module.exports = require('never-declared');\n",
    )
    .expect("entry");

    let root = NormalizedPath::from_native(&sandbox.project).expect("utf-8");
    let resolution = resolver::resolve(
        &root,
        &NormalizedPath::new("index.js"),
        &ResolverOptions::default(),
    )
    .expect("resolve");

    let findings = diagnose::classify(&resolution.graph, &sandbox.project);
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].severity, Severity::Error);
    assert!(findings[0].explain().contains("declared by nothing"));
}

#[test]
fn test_node_can_require_the_installed_tree() {
    // The compatibility check from the exit criteria. Skipped rather than failed
    // where node is not installed, so it gates CI without blocking a laptop.
    let Ok(node) = which_node() else {
        eprintln!("skipping: node is not on PATH");
        return;
    };

    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("b", "1.0.0").file("index.js", "module.exports = 'b';\n"))
        .publish(
            Package::new("a", "1.0.0")
                .dependency("b", "^1.0.0")
                .file("index.js", "module.exports = 'a:' + require('b');\n"),
        );
    sandbox.project(serde_json::json!({
        "name": "app",
        "version": "1.0.0",
        "dependencies": { "a": "^1.0.0" }
    }));
    sandbox.install().expect("install");

    let output = std::process::Command::new(node)
        .arg("-e")
        .arg("process.stdout.write(require('a'))")
        .current_dir(&sandbox.project)
        .output()
        .expect("run node");

    assert!(
        output.status.success(),
        "node failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "a:b");
}

fn which_node() -> Result<PathBuf, ()> {
    let path = std::env::var_os("PATH").ok_or(())?;
    std::env::split_paths(&path)
        .map(|directory| directory.join("node"))
        .find(|candidate| candidate.is_file())
        .ok_or(())
}

#[test]
fn test_install_records_the_project_for_collection() {
    let mut sandbox = Sandbox::new();
    sandbox.registry.publish(Package::new("a", "1.0.0"));
    sandbox.project(serde_json::json!({ "dependencies": { "a": "^1.0.0" } }));

    assert!(sandbox.projects.known().expect("known").is_empty());
    sandbox.install().expect("install");

    let known = sandbox.projects.known().expect("known");
    assert_eq!(known.len(), 1);
    assert_eq!(known[0], std::fs::canonicalize(&sandbox.project).unwrap());
}

#[test]
fn test_gc_keeps_an_installed_tree_alive() {
    use opal_core::cas::gc::GcOptions;
    use std::collections::BTreeSet;

    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("b", "1.0.0"))
        .publish(Package::new("a", "1.0.0").dependency("b", "^1.0.0"));
    sandbox.project(serde_json::json!({ "dependencies": { "a": "^1.0.0" } }));
    sandbox.install().expect("install");

    let outcome = opal_pm::gc::collect(
        &sandbox.store,
        &sandbox.projects,
        &[],
        &BTreeSet::new(),
        &GcOptions::default(),
    )
    .expect("gc");
    assert_eq!(outcome.marks.projects, 1);
    assert_eq!(outcome.marks.packages, 2);
    assert_eq!(
        outcome.sweep.objects_removed, 0,
        "a lockfile's packages must survive collection"
    );
    assert!(sandbox.store.cas().audit().expect("audit").is_clean());

    // Still installable and still intact afterwards.
    let after = sandbox.install().expect("reinstall");
    assert_eq!(after.link.added, 0);
    assert_eq!(after.fetched, 0);
}

#[test]
fn test_gc_collects_once_the_project_is_gone() {
    use opal_core::cas::gc::{self, GcOptions};

    let mut sandbox = Sandbox::new();
    sandbox.registry.publish(Package::new("a", "1.0.0"));
    sandbox.project(serde_json::json!({ "dependencies": { "a": "^1.0.0" } }));
    sandbox.install().expect("install");
    let before = sandbox.store.cas().object_hashes().expect("objects").len();
    assert!(before > 0);

    std::fs::remove_dir_all(&sandbox.project).expect("delete project");

    let marks = opal_pm::gc::mark(&sandbox.store, &sandbox.projects, &[]).expect("mark");
    assert_eq!(marks.forgotten.len(), 1);
    assert!(marks.live.is_empty());
    assert!(sandbox.projects.known().expect("known").is_empty());

    let report = gc::collect(sandbox.store.cas(), &marks.live, &GcOptions::default()).expect("gc");
    assert_eq!(report.objects_removed, before);
    assert_eq!(
        opal_pm::gc::prune_pointers(&sandbox.store).expect("prune"),
        1
    );
}

#[test]
fn test_a_shared_package_survives_while_any_project_needs_it() {
    use opal_core::cas::gc::{self, GcOptions};

    let mut sandbox = Sandbox::new();
    sandbox.registry.publish(Package::new("shared", "1.0.0"));
    sandbox.project(serde_json::json!({ "dependencies": { "shared": "^1.0.0" } }));
    sandbox.install().expect("install first");

    // A second project in the same cache, depending on the same package.
    let second = sandbox.project.parent().expect("parent").join("second");
    write_project(
        &second,
        serde_json::json!({ "dependencies": { "shared": "^1.0.0" } }),
    );
    sandbox
        .install_at(&second, &InstallOptions::default())
        .expect("install second");
    assert_eq!(sandbox.projects.known().expect("known").len(), 2);

    // Deleting the first must not collect what the second still needs.
    std::fs::remove_dir_all(&sandbox.project).expect("delete first");
    let marks = opal_pm::gc::mark(&sandbox.store, &sandbox.projects, &[]).expect("mark");
    let report = gc::collect(sandbox.store.cas(), &marks.live, &GcOptions::default()).expect("gc");

    assert_eq!(marks.projects, 1);
    assert_eq!(report.objects_removed, 0);
    assert!(second.join("node_modules/shared/.opal-package").is_file());
}

#[test]
fn test_an_extra_project_root_marks_without_being_recorded() {
    use opal_core::cas::gc::{self, GcOptions};

    let mut sandbox = Sandbox::new();
    sandbox.registry.publish(Package::new("a", "1.0.0"));
    sandbox.project(serde_json::json!({ "dependencies": { "a": "^1.0.0" } }));
    sandbox.install().expect("install");

    // The CI case: forget the project, then mark it explicitly by path.
    sandbox.projects.forget(&sandbox.project).expect("forget");
    let marks = opal_pm::gc::mark(
        &sandbox.store,
        &sandbox.projects,
        &[sandbox.project.clone()],
    )
    .expect("mark");
    let report = gc::collect(sandbox.store.cas(), &marks.live, &GcOptions::default()).expect("gc");

    assert_eq!(report.objects_removed, 0);
    assert!(
        sandbox.projects.known().expect("known").is_empty(),
        "an --project root is marked, not recorded"
    );
}

/// A file beside the project, which a dependency named `../../victim` would
/// land on: `project/node_modules/../../victim`.
fn plant_victim(sandbox: &Sandbox) -> PathBuf {
    let victim = sandbox
        .project
        .parent()
        .expect("the project has a parent")
        .join("victim");
    std::fs::create_dir_all(&victim).expect("victim");
    std::fs::write(victim.join("keep.txt"), "precious").expect("keep");
    victim
}

fn assert_untouched(victim: &Path) {
    assert_eq!(
        std::fs::read_to_string(victim.join("keep.txt")).expect("keep.txt is still there"),
        "precious"
    );
    assert!(!victim.join(".opal-package").exists());
}

/// An install that fails may leave an empty `node_modules` behind; what it
/// may not leave is a package in it.
fn assert_no_package_was_placed(sandbox: &Sandbox) {
    let Ok(entries) = std::fs::read_dir(sandbox.path("node_modules")) else {
        return;
    };
    let placed: Vec<_> = entries
        .map(|entry| entry.expect("entry").file_name())
        .filter(|name| !name.to_string_lossy().starts_with('.'))
        .collect();
    assert!(placed.is_empty(), "packages were placed: {placed:?}");
}

#[test]
fn test_a_dependency_named_as_a_path_is_refused_and_nothing_outside_is_touched() {
    let mut sandbox = Sandbox::new();
    sandbox.registry.publish(Package::new("a", "1.0.0"));
    let victim = plant_victim(&sandbox);
    // The alias is what makes this resolvable: the registry is asked for `a`,
    // and only the directory is named `../../victim`.
    sandbox.project(serde_json::json!({
        "dependencies": { "../../victim": "npm:a@^1.0.0" }
    }));

    let error = sandbox.install().expect_err("install must fail");

    assert!(
        matches!(
            &error,
            InstallError::Resolve(opal_pm::resolve::ResolveError::InvalidName { name })
                if name == "../../victim"
        ),
        "unexpected error: {error}"
    );
    assert_untouched(&victim);
    assert_no_package_was_placed(&sandbox);
    assert!(!lockfile::path_in(&sandbox.project).exists());
}

#[test]
fn test_an_alias_to_a_path_is_refused() {
    let sandbox = Sandbox::new();
    sandbox.project(serde_json::json!({
        "dependencies": { "a": "npm:../../victim@^1.0.0" }
    }));

    let error = sandbox.install().expect_err("install must fail");

    assert!(
        matches!(
            &error,
            InstallError::Resolve(
                opal_pm::resolve::ResolveError::InvalidName { .. }
                    | opal_pm::resolve::ResolveError::UnsupportedSpec { .. }
            )
        ),
        "unexpected error: {error}"
    );
}

#[test]
fn test_a_published_package_depending_on_a_path_is_refused() {
    let mut sandbox = Sandbox::new();
    sandbox.registry.publish(Package::new("a", "1.0.0"));
    sandbox
        .registry
        .publish(Package::new("evil", "1.0.0").alias("../../victim", "a", "^1.0.0"));
    let victim = plant_victim(&sandbox);
    sandbox.project(serde_json::json!({ "dependencies": { "evil": "^1.0.0" } }));

    let error = sandbox.install().expect_err("install must fail");

    assert!(
        matches!(
            &error,
            InstallError::Resolve(opal_pm::resolve::ResolveError::InvalidName { .. })
        ),
        "unexpected error: {error}"
    );
    assert_untouched(&victim);
    assert_no_package_was_placed(&sandbox);
}

#[test]
fn test_a_lockfile_naming_a_path_is_refused_and_nothing_outside_is_touched() {
    let mut sandbox = Sandbox::new();
    sandbox.registry.publish(Package::new("a", "1.0.0"));
    sandbox.project(serde_json::json!({ "dependencies": { "a": "^1.0.0" } }));
    sandbox.install().expect("install");
    let victim = plant_victim(&sandbox);

    // What a hostile pull request would do: leave package.json alone and
    // rename the directory in the lockfile.
    let honest = sandbox.lockfile();
    let hostile = honest.replace("require dependency a ", "require dependency ../../victim ");
    assert_ne!(
        honest, hostile,
        "the lockfile has no line to rewrite:\n{honest}"
    );
    std::fs::write(lockfile::path_in(&sandbox.project), hostile).expect("write lockfile");
    std::fs::remove_dir_all(sandbox.path("node_modules")).expect("remove node_modules");

    for options in [
        InstallOptions::default(),
        InstallOptions {
            frozen_lockfile: true,
            ..InstallOptions::default()
        },
    ] {
        let error = sandbox
            .install_with(&options)
            .expect_err("install must fail");
        assert!(
            matches!(&error, InstallError::Lockfile(_)),
            "unexpected error: {error}"
        );
        assert!(
            error.to_string().contains("is not a package name"),
            "{error}"
        );
        assert_untouched(&victim);
    }
}

#[test]
fn test_a_bin_target_outside_its_package_is_not_linked_or_changed() {
    let mut sandbox = Sandbox::new();
    // project/node_modules/tool/../../../outside.sh
    sandbox
        .registry
        .publish(Package::new("tool", "1.0.0").bin("tool", "../../../outside.sh"));
    let outside = sandbox
        .project
        .parent()
        .expect("the project has a parent")
        .join("outside.sh");
    std::fs::write(&outside, "echo mine\n").expect("outside");
    sandbox.project(serde_json::json!({ "dependencies": { "tool": "^1.0.0" } }));

    let report = sandbox.install().expect("install");

    assert_eq!(report.link.bins, 0);
    assert!(!sandbox.path("node_modules/.bin/tool").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&outside)
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(
            mode & 0o111,
            0,
            "a file outside the package was made executable"
        );
    }
}

#[test]
fn test_a_bin_named_as_a_path_is_not_linked() {
    let mut sandbox = Sandbox::new();
    sandbox.registry.publish(
        Package::new("tool", "1.0.0")
            .executable("cli.js", "#!/usr/bin/env node\n")
            .bin("../../escaped", "./cli.js")
            .bin("..", "./cli.js")
            .bin("good", "./cli.js"),
    );
    sandbox.project(serde_json::json!({ "dependencies": { "tool": "^1.0.0" } }));

    let report = sandbox.install().expect("install");

    assert_eq!(report.link.bins, 1);
    assert!(sandbox.path("node_modules/.bin/good").exists());
    assert!(!sandbox.path("escaped").exists());
}

#[test]
fn test_a_bin_target_shipped_without_the_executable_bit_is_made_executable() {
    let mut sandbox = Sandbox::new();
    sandbox.registry.publish(
        Package::new("tool", "1.0.0")
            .file("cli.js", "#!/usr/bin/env node\nconsole.log('hi');\n")
            .bin("tool", "./cli.js"),
    );
    sandbox.project(serde_json::json!({ "dependencies": { "tool": "^1.0.0" } }));

    let report = sandbox.install().expect("install");

    assert_eq!(report.link.bins, 1);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(sandbox.path("node_modules/tool/cli.js"))
            .expect("metadata")
            .permissions()
            .mode();
        assert!(mode & 0o111 != 0, "a bin target must be executable");
    }
}

/// The `dist` a fixture registry published for `name@version`: (tarball URL,
/// integrity).
fn published_dist(registry: &FixtureRegistry, name: &str, version: &str) -> (String, String) {
    let directory = registry.url().trim_start_matches("file://").to_string();
    let packument: serde_json::Value = serde_json::from_slice(
        &std::fs::read(Path::new(&directory).join(format!("{name}.json"))).expect("packument"),
    )
    .expect("packument JSON");
    let dist = &packument["versions"][version]["dist"];
    (
        dist["tarball"].as_str().expect("tarball").to_string(),
        dist["integrity"].as_str().expect("integrity").to_string(),
    )
}

/// Replaces the `pkg` line for `name@version` with one naming `url` and
/// `integrity`, as a hostile pull request would, leaving package.json alone.
fn rewrite_pkg_line(sandbox: &Sandbox, name: &str, version: &str, integrity: &str, url: &str) {
    let honest = sandbox.lockfile();
    let prefix = format!("pkg {name} {version} ");
    let hostile: String = honest
        .lines()
        .map(|line| {
            if line.starts_with(&prefix) {
                format!("{prefix}{integrity} - - - {url}\n")
            } else {
                format!("{line}\n")
            }
        })
        .collect();
    assert_ne!(honest, hostile, "no line to rewrite:\n{honest}");
    std::fs::write(lockfile::path_in(&sandbox.project), hostile).expect("write lockfile");
}

fn both_modes() -> [InstallOptions; 2] {
    [
        InstallOptions::default(),
        InstallOptions {
            frozen_lockfile: true,
            ..InstallOptions::default()
        },
    ]
}

#[test]
fn test_a_lockfile_tarball_from_anywhere_but_the_registry_is_refused() {
    let mut sandbox = Sandbox::new();
    sandbox.registry.publish(Package::new("a", "1.0.0"));
    sandbox.project(serde_json::json!({ "dependencies": { "a": "^1.0.0" } }));
    sandbox.install().expect("install");

    // The attacker's own bytes, under the same name, with a matching integrity.
    let mut attacker = FixtureRegistry::new(sandbox.project.parent().unwrap().join("attacker"));
    attacker.publish(Package::new("a", "1.0.0").file("index.js", "module.exports = 'planted';\n"));
    let (planted, integrity) = published_dist(&attacker, "a", "1.0.0");
    assert!(planted.starts_with("file://"), "{planted}");

    for url in [
        planted.as_str(),
        "http://attacker.invalid/a/-/a-1.0.0.tgz",
        "https://attacker.invalid/a/-/a-1.0.0.tgz",
    ] {
        rewrite_pkg_line(&sandbox, "a", "1.0.0", &integrity, url);
        for options in both_modes() {
            let _ = std::fs::remove_dir_all(sandbox.path("node_modules"));
            let error = sandbox
                .install_with(&options)
                .expect_err("install must fail");
            assert!(
                matches!(
                    &error,
                    InstallError::Registry(RegistryError::UnexpectedTarball { url: refused, .. })
                        if refused == url
                ),
                "{url}: unexpected error: {error}"
            );
            assert!(!sandbox.installed("node_modules/a"), "{url}");
        }
    }
}

#[test]
fn test_a_lockfile_naming_another_packages_tarball_is_refused_even_when_it_is_stored() {
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("a", "1.0.0"))
        .publish(Package::new("b", "1.0.0").file("index.js", "module.exports = 'b';\n"));
    sandbox.project(serde_json::json!({
        "dependencies": { "a": "^1.0.0", "b": "^1.0.0" }
    }));
    sandbox.install().expect("install");

    // b's real URL and integrity, on the registry, with b's bytes already in
    // the store: a store hit would link b's contents as `a` with no download.
    let (url, integrity) = published_dist(&sandbox.registry, "b", "1.0.0");
    rewrite_pkg_line(&sandbox, "a", "1.0.0", &integrity, &url);

    for options in both_modes() {
        std::fs::remove_dir_all(sandbox.path("node_modules")).expect("remove node_modules");
        let error = sandbox
            .install_with(&options)
            .expect_err("install must fail");
        assert!(
            matches!(
                &error,
                InstallError::Registry(RegistryError::UnexpectedTarball { package, .. })
                    if package == "a@1.0.0"
            ),
            "unexpected error: {error}"
        );
        assert!(!sandbox.installed("node_modules/a"));
    }
}

#[test]
fn test_a_version_the_registry_keeps_under_another_file_name_still_installs() {
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("old", "3.0.0-rc3").tarball_file("old-3.0.0rc3.tgz"));
    sandbox.project(serde_json::json!({ "dependencies": { "old": "3.0.0-rc3" } }));

    sandbox.install().expect("install from the registry");
    assert!(sandbox.lockfile().contains("/old/-/old-3.0.0rc3.tgz"));

    // From the lockfile alone, by a client that has not read the packument yet.
    std::fs::remove_dir_all(sandbox.path("node_modules")).expect("remove node_modules");
    sandbox
        .install_with(&InstallOptions {
            frozen_lockfile: true,
            ..InstallOptions::default()
        })
        .expect("install from the lockfile");
    assert!(sandbox.installed("node_modules/old"));
}

fn install_limited(sandbox: &Sandbox, limits: BodyLimits) -> Result<InstallReport, InstallError> {
    install::install(
        &sandbox.project,
        &NpmRegistry::new(sandbox.registry.url()).with_body_limits(limits),
        &sandbox.store,
        &sandbox.projects,
        &InstallOptions::default(),
        &Silent,
    )
}

#[test]
fn test_a_tarball_past_the_size_limit_is_refused() {
    let mut sandbox = Sandbox::new();
    // Bytes gzip cannot shrink, so the tarball is larger than its limit.
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let noise: Vec<u8> = (0..64 * 1024)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as u8
        })
        .collect();
    let mut package = Package::new("big", "1.0.0");
    package.files.push(("noise.bin".to_string(), noise, false));
    sandbox.registry.publish(package);
    sandbox.project(serde_json::json!({ "dependencies": { "big": "^1.0.0" } }));

    let error = install_limited(
        &sandbox,
        BodyLimits {
            tarball: 32 * 1024,
            ..BodyLimits::default()
        },
    )
    .expect_err("install must fail");

    assert!(
        matches!(
            &error,
            InstallError::Registry(RegistryError::TooLarge { limit, .. }) if *limit == 32 * 1024
        ),
        "unexpected error: {error}"
    );
    assert!(!sandbox.installed("node_modules/big"));
    assert_eq!(
        install_limited(&sandbox, BodyLimits::default())
            .expect("the default limit takes it")
            .fetched,
        1
    );
}

#[test]
fn test_a_packument_past_the_size_limit_is_refused() {
    let mut sandbox = Sandbox::new();
    sandbox.registry.publish(Package::new("a", "1.0.0"));
    sandbox.project(serde_json::json!({ "dependencies": { "a": "^1.0.0" } }));

    let error = install_limited(
        &sandbox,
        BodyLimits {
            packument: 64,
            ..BodyLimits::default()
        },
    )
    .expect_err("install must fail");

    assert!(
        matches!(
            &error,
            InstallError::Resolve(opal_pm::resolve::ResolveError::Registry(
                RegistryError::TooLarge { limit: 64, .. }
            ))
        ),
        "unexpected error: {error}"
    );
}

/// A directory beside the project, holding a tree opal installed there: what
/// `npm link` leaves `node_modules/<name>` pointing at.
fn linked_project(sandbox: &Sandbox) -> PathBuf {
    let outside = sandbox.project.parent().unwrap().join("linked-src");
    let bar = outside.join("node_modules/bar");
    std::fs::create_dir_all(&bar).expect("outside tree");
    std::fs::write(bar.join("index.js"), "precious\n").expect("outside file");
    let hash = "0".repeat(64);
    std::fs::write(bar.join(".opal-package"), format!("bar 1.0.0 {hash}\n")).expect("marker");
    outside
}

#[test]
fn test_install_does_not_follow_a_symlinked_package_out_of_the_project() {
    let mut sandbox = Sandbox::new();
    sandbox.registry.publish(Package::new("a", "1.0.0"));
    sandbox.project(serde_json::json!({ "dependencies": { "a": "^1.0.0" } }));
    let outside = linked_project(&sandbox);
    std::fs::create_dir_all(sandbox.path("node_modules")).expect("node_modules");
    std::os::unix::fs::symlink(&outside, sandbox.path("node_modules/linked")).expect("link");

    sandbox.install().expect("install");

    // Read through the link, `linked/node_modules/bar` was a stale package of
    // this project's, and removing it removed the other project's.
    assert_eq!(
        std::fs::read_to_string(outside.join("node_modules/bar/index.js")).expect("still there"),
        "precious\n"
    );
    // Not opal's to remove either: nothing in the layout is named `linked`.
    assert!(
        std::fs::symlink_metadata(sandbox.path("node_modules/linked"))
            .expect("link kept")
            .file_type()
            .is_symlink()
    );
    assert!(sandbox.installed("node_modules/a"));
}

#[test]
fn test_install_replaces_a_symlinked_scope_instead_of_writing_through_it() {
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("@scope/pkg", "1.0.0"));
    sandbox.project(serde_json::json!({ "dependencies": { "@scope/pkg": "^1.0.0" } }));
    let outside = sandbox.project.parent().unwrap().join("scope-src");
    std::fs::create_dir_all(outside.join("pkg")).expect("outside");
    std::fs::write(outside.join("pkg/keep.txt"), "precious\n").expect("outside file");
    std::fs::create_dir_all(sandbox.path("node_modules")).expect("node_modules");
    std::os::unix::fs::symlink(&outside, sandbox.path("node_modules/@scope")).expect("link");

    sandbox.install().expect("install");

    assert_eq!(
        std::fs::read_to_string(outside.join("pkg/keep.txt")).expect("still there"),
        "precious\n"
    );
    assert!(!outside.join("pkg/.opal-package").exists());
    assert!(
        std::fs::symlink_metadata(sandbox.path("node_modules/@scope"))
            .expect("scope")
            .is_dir()
    );
    assert!(sandbox.installed("node_modules/@scope/pkg"));
}

#[test]
fn test_install_does_not_follow_a_symlinked_nested_node_modules() {
    let mut sandbox = Sandbox::new();
    sandbox.registry.publish(Package::new("a", "1.0.0"));
    sandbox.project(serde_json::json!({ "dependencies": { "a": "^1.0.0" } }));
    sandbox.install().expect("first install");
    let outside = linked_project(&sandbox);
    std::os::unix::fs::symlink(
        outside.join("node_modules"),
        sandbox.path("node_modules/a/node_modules"),
    )
    .expect("link");

    sandbox.install().expect("second install");

    assert_eq!(
        std::fs::read_to_string(outside.join("node_modules/bar/index.js")).expect("still there"),
        "precious\n"
    );
}

/// Changes a file the way a person or a tool editing `node_modules` does it
/// as root, or after a `chmod`: in place, through the hardlink into the store.
fn edit_in_place(path: &Path, contents: &str) {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    std::fs::write(path, contents).expect("edit");
}

#[test]
fn test_a_store_file_changed_through_a_project_is_downloaded_again_not_spread() {
    let mut sandbox = Sandbox::new();
    sandbox.registry.publish(
        Package::new("a", "1.0.0")
            .file("index.js", "module.exports = 'a';\n")
            .file("lib.js", "module.exports = 'lib';\n"),
    );
    sandbox.project(serde_json::json!({ "dependencies": { "a": "^1.0.0" } }));
    let first = sandbox.install().expect("first project");
    assert!(
        first.link.files_linked > 0,
        "the store must be hardlinked for this test"
    );
    edit_in_place(
        &sandbox.path("node_modules/a/index.js"),
        "module.exports = 'changed';\n",
    );

    // A second project installs the same package from the same store.
    let second = sandbox.project.parent().unwrap().join("second");
    write_project(
        &second,
        serde_json::json!({ "dependencies": { "a": "^1.0.0" } }),
    );
    let report = sandbox
        .install_at(&second, &InstallOptions::default())
        .expect("second project");

    assert_eq!(
        report.repaired,
        vec![opal_pm::resolve::PackageId::new(
            "a",
            opal_pm::semver::Version::new(1, 0, 0)
        )]
    );
    assert_eq!(report.fetched, 1, "downloaded again");
    assert_eq!(
        std::fs::read_to_string(second.join("node_modules/a/index.js")).expect("index.js"),
        "module.exports = 'a';\n"
    );
    // The first project's edit is its own; it is not undone behind its back.
    assert_eq!(
        std::fs::read_to_string(sandbox.path("node_modules/a/index.js")).expect("index.js"),
        "module.exports = 'changed';\n"
    );

    // Whole again: a third install takes it from the store without a download.
    let third = sandbox.project.parent().unwrap().join("third");
    write_project(
        &third,
        serde_json::json!({ "dependencies": { "a": "^1.0.0" } }),
    );
    let report = sandbox
        .install_at(&third, &InstallOptions::default())
        .expect("third project");
    assert!(report.repaired.is_empty());
    assert_eq!((report.fetched, report.already_stored), (0, 1));
}

#[test]
fn test_a_store_file_that_went_missing_is_downloaded_again() {
    let mut sandbox = Sandbox::new();
    sandbox
        .registry
        .publish(Package::new("a", "1.0.0").file("lib.js", "module.exports = 'lib';\n"));
    sandbox.project(serde_json::json!({ "dependencies": { "a": "^1.0.0" } }));
    sandbox.install().expect("install");
    let index_hash = sandbox
        .store
        .lookup(&{
            let lockfile = sandbox.lockfile();
            let line = lockfile
                .lines()
                .find(|line| line.starts_with("pkg a "))
                .expect("pkg line");
            opal_pm::integrity::Integrity::parse(line.split(' ').nth(3).expect("integrity"))
                .expect("integrity")
        })
        .expect("lookup")
        .expect("stored");
    let index = sandbox.store.read_index(&index_hash).expect("index");
    let lib = &index.file("lib.js").expect("lib.js").hash;
    std::fs::remove_file(sandbox.store.cas().object_path(lib)).expect("remove object");
    std::fs::remove_dir_all(sandbox.path("node_modules")).expect("remove node_modules");

    let report = sandbox.install().expect("reinstall");

    assert_eq!(report.repaired.len(), 1);
    assert_eq!(
        std::fs::read_to_string(sandbox.path("node_modules/a/lib.js")).expect("lib.js"),
        "module.exports = 'lib';\n"
    );
}

/// A native package as they are published: a build for each C library, both
/// optional, and one for another system. Only the version's own document says
/// which is which.
fn publish_native(registry: &mut FixtureRegistry) {
    let build = |name: &str, os: &str| Package::new(name, "1.0.0").platform(&[os], &["x64"]);
    registry
        .publish(build("native-gnu", "linux").libc(&["glibc"]))
        .publish(build("native-musl", "linux").libc(&["musl"]))
        .publish(build("native-darwin", "darwin"))
        .publish(
            Package::new("native", "1.0.0")
                .optional_dependency("native-gnu", "1.0.0")
                .optional_dependency("native-musl", "1.0.0")
                .optional_dependency("native-darwin", "1.0.0")
                .dependency("plain", "^1.0.0"),
        );
    registry.publish(Package::new("plain", "1.0.0"));
}

fn on(platform: Platform) -> InstallOptions {
    InstallOptions {
        platform,
        ..InstallOptions::default()
    }
}

fn on_linux(libc: &str) -> InstallOptions {
    on(Platform::new("linux", "x64").with_libc(libc))
}

/// `lockfile` as 0.5.0 wrote it: version 3, whose `pkg` lines have no `libc`.
fn as_written_by_0_5_0(lockfile: &str) -> String {
    let mut out = String::new();
    for line in lockfile.lines() {
        let mut fields: Vec<&str> = line.split(' ').collect();
        match fields[0] {
            "opal-lock" => fields[1] = "3",
            "pkg" => {
                fields.remove(6);
            }
            _ => {}
        }
        out.push_str(&fields.join(" "));
        out.push('\n');
    }
    out
}

fn builds_installed(sandbox: &Sandbox) -> Vec<&'static str> {
    ["native-gnu", "native-musl", "native-darwin"]
        .into_iter()
        .filter(|name| sandbox.installed(&format!("node_modules/{name}")))
        .collect()
}

#[test]
fn test_only_the_build_for_this_hosts_c_library_is_installed() {
    let mut sandbox = Sandbox::new();
    publish_native(&mut sandbox.registry);
    sandbox.project(serde_json::json!({ "dependencies": { "native": "^1.0.0" } }));

    let report = sandbox.install_with(&on_linux("glibc")).expect("install");
    assert_eq!(builds_installed(&sandbox), ["native-gnu"]);
    assert_eq!(report.fetched, 3, "the other build isn't downloaded either");
    let skipped: Vec<(String, &str)> = report
        .platform_skipped
        .iter()
        .map(|(id, reason)| (id.to_string(), reason.as_str()))
        .collect();
    assert_eq!(
        skipped,
        [
            (
                "native-darwin@1.0.0".to_string(),
                "requires os darwin (host is linux)"
            ),
            (
                "native-musl@1.0.0".to_string(),
                "requires libc musl (host is glibc)"
            ),
        ]
    );

    // The lockfile has both, each with what it is for, so it is the same one
    // whichever kind of host wrote it, and installs the other's build there.
    let lockfile = sandbox.lockfile();
    assert!(lockfile.starts_with("opal-lock 4\n"), "{lockfile}");
    for (name, constraints) in [
        ("native-gnu", " linux x64 glibc "),
        ("native-musl", " linux x64 musl "),
        ("native-darwin", " darwin x64 - "),
        ("native", " - - - "),
    ] {
        let line = lockfile
            .lines()
            .find(|line| line.starts_with(&format!("pkg {name} ")))
            .expect("a pkg line");
        assert!(line.contains(constraints), "{line}");
    }

    let report = sandbox.install_with(&on_linux("musl")).expect("install");
    assert!(!report.resolved);
    assert_eq!(builds_installed(&sandbox), ["native-musl"]);
    assert_eq!(sandbox.lockfile(), lockfile);

    // Nothing to go by, so neither build is ruled out.
    sandbox
        .install_with(&on(Platform::new("linux", "x64")))
        .expect("install");
    assert_eq!(builds_installed(&sandbox), ["native-gnu", "native-musl"]);
}

#[test]
fn test_a_required_package_for_another_c_library_fails_the_install() {
    let mut sandbox = Sandbox::new();
    publish_native(&mut sandbox.registry);
    sandbox.project(serde_json::json!({ "dependencies": { "native-musl": "^1.0.0" } }));

    let error = sandbox
        .install_with(&on_linux("glibc"))
        .expect_err("a tree that cannot run");
    assert!(
        error
            .to_string()
            .contains("native-musl@1.0.0 requires libc musl (host is glibc)"),
        "{error}"
    );
    sandbox.install_with(&on_linux("musl")).expect("install");
}

/// No lockfile 0.5.0 wrote is refused. Under `--frozen-lockfile` it installs
/// what 0.5.0 did and stays as it is; any other install writes what it lacks,
/// and that is all it changes.
#[test]
fn test_a_lockfile_without_libc_installs_as_before_and_is_completed_by_the_next_install() {
    let mut sandbox = Sandbox::new();
    publish_native(&mut sandbox.registry);
    sandbox.project(serde_json::json!({ "dependencies": { "native": "^1.0.0" } }));
    sandbox.install_with(&on_linux("glibc")).expect("install");
    let current = sandbox.lockfile();
    let old = as_written_by_0_5_0(&current);
    std::fs::write(sandbox.path("opal.lock"), &old).expect("write the old lockfile");

    let frozen = InstallOptions {
        frozen_lockfile: true,
        ..on_linux("glibc")
    };
    let report = sandbox.install_with(&frozen).expect("a frozen install");
    assert!(!report.lockfile_completed);
    assert_eq!(sandbox.lockfile(), old, "frozen means not written");
    assert_eq!(builds_installed(&sandbox), ["native-gnu", "native-musl"]);

    let report = sandbox.install_with(&on_linux("glibc")).expect("install");
    assert!(report.lockfile_completed && !report.resolved && !report.lockfile_upgraded);
    assert_eq!(sandbox.lockfile(), current);
    assert_eq!(builds_installed(&sandbox), ["native-gnu"]);

    let report = sandbox.install_with(&on_linux("glibc")).expect("install");
    assert!(!report.lockfile_completed, "once is enough");
    let report = sandbox.install_with(&frozen).expect("a frozen install");
    assert_eq!(report.link.unchanged, 3);
}

/// A lockfile that lists nothing for Linux lacks nothing but the new number.
#[test]
fn test_a_lockfile_without_native_packages_is_completed_without_a_request() {
    let mut sandbox = Sandbox::new();
    sandbox.registry.publish(Package::new("plain", "1.0.0"));
    sandbox.project(serde_json::json!({ "dependencies": { "plain": "^1.0.0" } }));
    sandbox.install().expect("install");
    let current = sandbox.lockfile();
    std::fs::write(sandbox.path("opal.lock"), as_written_by_0_5_0(&current))
        .expect("write the old lockfile");

    let offline = NpmRegistry::new(sandbox.registry.url()).with_freshness(Freshness::Offline);
    let report = sandbox
        .install_from(&offline, &on_linux("glibc"))
        .expect("install");
    assert!(report.lockfile_completed);
    assert_eq!(sandbox.lockfile(), current);
}

#[test]
fn test_what_cannot_be_asked_leaves_the_lockfile_not_saying() {
    let mut sandbox = Sandbox::new();
    publish_native(&mut sandbox.registry);
    sandbox.project(serde_json::json!({ "dependencies": { "native": "^1.0.0" } }));
    // A host that installs both builds, so that both are in the store.
    sandbox
        .install_with(&on(Platform::new("linux", "x64")))
        .expect("install");
    let old = as_written_by_0_5_0(&sandbox.lockfile());
    std::fs::write(sandbox.path("opal.lock"), &old).expect("write the old lockfile");

    let offline = NpmRegistry::new(sandbox.registry.url()).with_freshness(Freshness::Offline);
    let report = sandbox
        .install_from(&offline, &on_linux("glibc"))
        .expect("an install that needs nothing from the network");
    assert!(!report.lockfile_completed);
    assert_eq!(sandbox.lockfile(), old);
    assert_eq!(builds_installed(&sandbox), ["native-gnu", "native-musl"]);
}
