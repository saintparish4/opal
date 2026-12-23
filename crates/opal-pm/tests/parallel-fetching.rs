//! Fetching several things at once, held to what fetching one at a time does.
//!
//! Two claims, and each needs the other. Concurrency must change nothing an
//! install produces or asks for: the same lockfile, the same tree, the same
//! requests. And it must actually be concurrent, or the first claim is
//! trivially true of a loop.

use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use opal_core::cache::CacheRoot;
use opal_pm::fixtures::{FixtureRegistry, Package, write_project};
use opal_pm::install::{self, InstallOptions};
use opal_pm::lockfile;
use opal_pm::manifest::Manifest;
use opal_pm::package::PackageStore;
use opal_pm::packuments::PackumentCache;
use opal_pm::platform::Platform;
use opal_pm::progress::Silent;
use opal_pm::projects::ProjectIndex;
use opal_pm::registry::{
    Fetched, HttpTransport, NpmRegistry, RegistryError, Request, RetryPolicy, RetryingTransport,
    Transport,
};
use opal_pm::resolve::{self, ResolveError, ResolveOptions};

/// What reached the transport, and how many requests were ever in it at once.
#[derive(Default)]
struct Traffic {
    urls: Mutex<Vec<String>>,
    in_flight: Mutex<InFlight>,
    another_arrived: Condvar,
}

#[derive(Default)]
struct InFlight {
    now: usize,
    most: usize,
}

impl Traffic {
    /// Sorted, so two runs compare by what they asked for and not by which
    /// thread asked first.
    fn urls(&self) -> Vec<String> {
        let mut urls = self.urls.lock().unwrap().clone();
        urls.sort();
        urls
    }

    fn most_in_flight(&self) -> usize {
        self.in_flight.lock().unwrap().most
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Packument,
    Tarball,
}

/// The fixture registry's transport, observed.
struct Observed {
    inner: HttpTransport,
    traffic: Arc<Traffic>,
    /// The requests whose overlap is being measured. An install makes both
    /// kinds, and packuments overlapping says nothing about tarballs.
    watched: Kind,
    /// How long a watched request waits for company before going on alone.
    /// Zero for a run that only counts.
    linger: Duration,
}

impl Transport for Observed {
    fn get(&self, request: &Request<'_>) -> Result<Fetched, RegistryError> {
        self.traffic
            .urls
            .lock()
            .unwrap()
            .push(request.url.to_string());

        // Metadata carries an `Accept`; a tarball does not.
        let kind = if request.accept.is_some() {
            Kind::Packument
        } else {
            Kind::Tarball
        };
        if kind != self.watched {
            return self.inner.get(request);
        }

        let mut in_flight = self.traffic.in_flight.lock().unwrap();
        in_flight.now += 1;
        in_flight.most = in_flight.most.max(in_flight.now);
        self.traffic.another_arrived.notify_all();
        // Held until a second request shows up, so overlap is observed rather
        // than raced for. A sequential caller never sends one, and gives up
        // waiting instead of hanging the test.
        let (mut in_flight, _) = self
            .traffic
            .another_arrived
            .wait_timeout_while(in_flight, self.linger, |in_flight| in_flight.most < 2)
            .unwrap();
        in_flight.now -= 1;
        drop(in_flight);

        self.inner.get(request)
    }
}

struct Sandbox {
    _directory: tempfile::TempDir,
    project: PathBuf,
    registry: FixtureRegistry,
    cache: CacheRoot,
}

impl Sandbox {
    /// A tree three levels deep, wide enough at each that there is something
    /// to overlap, with the awkward edges fetching ahead has to leave alone: a
    /// package two dependents share, an optional dependency that does not
    /// exist, and a specifier that is never fetched at all.
    fn new() -> Self {
        let directory = tempfile::tempdir().expect("temp dir");
        let mut registry = FixtureRegistry::new(directory.path().join("registry"));
        registry
            .publish(Package::new("leaf", "1.0.0"))
            .publish(Package::new("leaf", "1.1.0"))
            .publish(Package::new("left", "1.0.0").dependency("leaf", "^1.0.0"))
            .publish(Package::new("right", "1.0.0").dependency("leaf", "~1.0.0"))
            .publish(
                Package::new("a", "1.0.0")
                    .dependency("left", "^1.0.0")
                    .optional_dependency("missing", "^1.0.0"),
            )
            .publish(Package::new("b", "1.0.0").dependency("right", "^1.0.0"))
            .publish(
                Package::new("c", "1.0.0")
                    .dependency("left", "^1.0.0")
                    .optional_dependency("from-git", "git+https://example.invalid/x.git"),
            );

        let project = directory.path().join("project");
        write_project(
            &project,
            serde_json::json!({
                "name": "app",
                "version": "1.0.0",
                "dependencies": { "a": "^1.0.0", "b": "^1.0.0", "c": "^1.0.0" }
            }),
        );
        Self {
            project,
            registry,
            cache: CacheRoot::at(directory.path().join("cache")),
            _directory: directory,
        }
    }

    fn client(&self, watched: Kind, linger: Duration) -> (NpmRegistry, Arc<Traffic>) {
        let traffic = Arc::new(Traffic::default());
        let transport = Observed {
            inner: HttpTransport::new(),
            traffic: Arc::clone(&traffic),
            watched,
            linger,
        };
        (
            NpmRegistry::with_transport(self.registry.url(), Box::new(transport)),
            traffic,
        )
    }

    fn manifest(&self) -> Manifest {
        Manifest::read(&self.project.join("package.json")).expect("manifest")
    }

    /// The lockfile text and the requests it took to resolve it.
    fn resolve(&self, concurrent_requests: usize) -> (String, Vec<String>) {
        let (registry, traffic) = self.client(Kind::Packument, Duration::ZERO);
        let resolution = resolve::resolve(
            &registry,
            &self.manifest(),
            &ResolveOptions {
                concurrent_requests,
                ..ResolveOptions::default()
            },
        )
        .expect("resolve");
        (
            lockfile::render(&resolution).expect("render"),
            traffic.urls(),
        )
    }
}

/// Long enough that a slow machine still gets a second thread to the
/// transport, and only ever waited out in full by a build that has regressed
/// to one request at a time.
const LINGER: Duration = Duration::from_secs(2);

#[test]
fn test_fetching_ahead_asks_for_exactly_what_resolving_alone_asks_for() {
    let sandbox = Sandbox::new();

    let (alone, alone_requests) = sandbox.resolve(1);
    let (ahead, ahead_requests) = sandbox.resolve(16);

    assert_eq!(ahead, alone, "the lockfile is byte-identical");
    assert_eq!(
        ahead_requests, alone_requests,
        "no request is added, repeated, or dropped"
    );
    assert!(
        alone_requests
            .iter()
            .any(|url| url.ends_with("/missing.json")),
        "the tree includes a package the registry refuses: {alone_requests:?}"
    );
}

#[test]
fn test_packuments_for_one_level_are_fetched_at_the_same_time() {
    let sandbox = Sandbox::new();
    let (registry, traffic) = sandbox.client(Kind::Packument, LINGER);

    resolve::resolve(&registry, &sandbox.manifest(), &ResolveOptions::default()).expect("resolve");

    assert!(
        traffic.most_in_flight() >= 2,
        "resolution asked for one packument at a time"
    );
}

/// Holds back one package's answer until another package has been asked for.
struct HeldBack {
    inner: HttpTransport,
    held: &'static str,
    until: &'static str,
    asked: Mutex<bool>,
    was_asked: Condvar,
    kept_waiting: Arc<Mutex<bool>>,
}

impl Transport for HeldBack {
    fn get(&self, request: &Request<'_>) -> Result<Fetched, RegistryError> {
        if request.url.ends_with(self.until) {
            *self.asked.lock().unwrap() = true;
            self.was_asked.notify_all();
        }
        if request.url.ends_with(self.held) {
            let (_asked, waited) = self
                .was_asked
                .wait_timeout_while(self.asked.lock().unwrap(), LINGER, |asked| !*asked)
                .unwrap();
            *self.kept_waiting.lock().unwrap() = waited.timed_out();
        }
        self.inner.get(request)
    }
}

/// `b` answers last, and everything under `a` and `c`, two levels further
/// down, is asked for meanwhile. A level at a time, `leaf` would not be.
#[test]
fn test_one_slow_answer_does_not_hold_up_the_rest_of_the_tree() {
    let sandbox = Sandbox::new();
    let kept_waiting = Arc::new(Mutex::new(false));
    let registry = NpmRegistry::with_transport(
        sandbox.registry.url(),
        Box::new(HeldBack {
            inner: HttpTransport::new(),
            held: "/b.json",
            until: "/leaf.json",
            asked: Mutex::new(false),
            was_asked: Condvar::new(),
            kept_waiting: Arc::clone(&kept_waiting),
        }),
    );
    let resolution = resolve::resolve(&registry, &sandbox.manifest(), &ResolveOptions::default())
        .expect("resolve");

    assert!(
        !*kept_waiting.lock().unwrap(),
        "`leaf` was only asked for once `b` had answered"
    );
    assert_eq!(
        lockfile::render(&resolution).expect("render"),
        sandbox.resolve(1).0,
        "and the answer is the same"
    );
}

#[test]
fn test_a_required_package_refused_while_fetching_ahead_fails_the_resolve() {
    let sandbox = Sandbox::new();
    write_project(
        &sandbox.project,
        serde_json::json!({
            "dependencies": { "a": "^1.0.0", "absent": "^1.0.0", "b": "^1.0.0" }
        }),
    );

    for concurrent_requests in [1, 16] {
        let (registry, _) = sandbox.client(Kind::Packument, Duration::ZERO);
        let error = resolve::resolve(
            &registry,
            &sandbox.manifest(),
            &ResolveOptions {
                concurrent_requests,
                ..ResolveOptions::default()
            },
        )
        .expect_err("a required package is missing");
        assert!(
            matches!(
                &error,
                ResolveError::Registry(RegistryError::NotFound(name)) if name == "absent"
            ),
            "{concurrent_requests} at a time: {error}"
        );
    }
}

#[test]
fn test_tarballs_are_downloaded_at_the_same_time_into_the_same_tree() {
    let sandbox = Sandbox::new();
    let store = PackageStore::open(sandbox.cache.open_cas().expect("cas"), sandbox.cache.path())
        .expect("package store");
    let projects = ProjectIndex::new(sandbox.cache.path().join("projects")).expect("project index");
    let (registry, traffic) = sandbox.client(Kind::Tarball, LINGER);

    let report = install::install(
        &sandbox.project,
        &registry,
        &store,
        &projects,
        &InstallOptions::default(),
        &Silent,
    )
    .expect("install");

    let tarballs = traffic
        .urls()
        .iter()
        .filter(|url| url.ends_with(".tgz"))
        .count();
    // Six names, and `leaf` at two versions: `right` pins the older one.
    assert_eq!(tarballs, 7, "each package is downloaded once");
    assert_eq!(report.fetched, 7);
    assert_eq!(report.already_stored, 0);
    assert!(
        traffic.most_in_flight() >= 2,
        "tarballs were downloaded one at a time"
    );
    for package in [
        "a",
        "b",
        "c",
        "left",
        "right",
        "leaf",
        "right/node_modules/leaf",
    ] {
        assert!(
            sandbox
                .project
                .join("node_modules")
                .join(package)
                .join(".opal-package")
                .is_file(),
            "{package} is installed"
        );
    }
}

/// Bytes gzip can't make smaller, so that a package of them is as large to
/// download as it is to unpack.
fn noise(length: usize) -> String {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    (0..length)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            char::from(b'!' + (state % 90) as u8)
        })
        .collect()
}

/// Delivers part of each tarball and then loses the connection, a set number
/// of times.
struct BreaksOff {
    inner: HttpTransport,
    times: Mutex<usize>,
}

impl Transport for BreaksOff {
    fn get(&self, request: &Request<'_>) -> Result<Fetched, RegistryError> {
        let Some(observer) = request.observer else {
            return self.inner.get(request);
        };
        let mut times = self.times.lock().unwrap();
        if *times == 0 {
            drop(times);
            return self.inner.get(request);
        }
        *times -= 1;
        drop(times);
        let Fetched::Fresh(response) = self.inner.get(&Request {
            observer: None,
            ..*request
        })?
        else {
            unreachable!("a file is always fresh");
        };
        observer.started(Some(response.body.len() as u64));
        observer.arrived(&response.body[..response.body.len() / 2]);
        Err(RegistryError::Transport {
            url: request.url.to_string(),
            message: "connection reset".to_string(),
        })
    }
}

/// A package large enough to be unpacked while it arrives, whose download is
/// cut off and starts over. What was unpacked of the first try is dropped,
/// and the package is as published.
#[test]
fn test_a_large_download_that_starts_over_is_stored_as_published() {
    let contents = noise(4 * 1024 * 1024);
    // Two retries: the third attempt is the last there is.
    for (failures, succeeds) in [(0, true), (2, true), (3, false)] {
        let mut sandbox = Sandbox::new();
        sandbox
            .registry
            .publish(Package::new("large", "1.0.0").file("data.txt", &contents));
        write_project(
            &sandbox.project,
            serde_json::json!({ "dependencies": { "large": "^1.0.0" } }),
        );
        let store =
            PackageStore::open(sandbox.cache.open_cas().expect("cas"), sandbox.cache.path())
                .expect("package store");
        let projects =
            ProjectIndex::new(sandbox.cache.path().join("projects")).expect("project index");
        let registry = NpmRegistry::with_transport(
            sandbox.registry.url(),
            Box::new(RetryingTransport::new(
                BreaksOff {
                    inner: HttpTransport::new(),
                    times: Mutex::new(failures),
                },
                RetryPolicy {
                    attempts: 3,
                    backoff: Duration::ZERO,
                },
            )),
        );

        let result = install::install(
            &sandbox.project,
            &registry,
            &store,
            &projects,
            &InstallOptions::default(),
            &Silent,
        );

        assert!(store.cas().temp_files().unwrap().is_empty());
        if succeeds {
            assert_eq!(result.expect("install").fetched, 1);
            let installed = sandbox.project.join("node_modules/large/data.txt");
            assert!(std::fs::read_to_string(installed).unwrap() == contents);
        } else {
            let error = result.expect_err("every attempt failed").to_string();
            assert!(error.contains("connection reset"), "{error}");
            assert!(store.cas().object_hashes().unwrap().is_empty());
        }
    }
}

/// What a package is built for takes a request the packument doesn't, so it
/// is made only for packages that can have an answer, and only once.
#[test]
fn test_libc_is_asked_about_once_and_only_for_linux_packages() {
    let mut sandbox = Sandbox::new();
    let build = |name: &str, os: &str| Package::new(name, "1.0.0").platform(&[os], &["x64"]);
    sandbox
        .registry
        .publish(build("gnu", "linux").libc(&["glibc"]))
        .publish(build("musl", "linux").libc(&["musl"]))
        .publish(build("undeclared", "linux"))
        .publish(build("darwin", "darwin"))
        .publish(
            Package::new("native", "1.0.0")
                .optional_dependency("gnu", "1.0.0")
                .optional_dependency("musl", "1.0.0")
                .optional_dependency("undeclared", "1.0.0")
                .optional_dependency("darwin", "1.0.0"),
        );
    write_project(
        &sandbox.project,
        serde_json::json!({ "dependencies": { "native": "^1.0.0" } }),
    );
    let store = PackageStore::open(sandbox.cache.open_cas().expect("cas"), sandbox.cache.path())
        .expect("package store");
    let projects = ProjectIndex::new(sandbox.cache.path().join("projects")).expect("project index");
    let packuments = PackumentCache::new(sandbox.cache.path().join("packuments"));
    let install = || {
        let (registry, traffic) = sandbox.client(Kind::Packument, Duration::ZERO);
        install::install(
            &sandbox.project,
            &registry.with_packument_cache(packuments.clone()),
            &store,
            &projects,
            &InstallOptions {
                platform: Platform::new("linux", "x64").with_libc("glibc"),
                ..InstallOptions::default()
            },
            &Silent,
        )
        .expect("install");
        let base = format!("{}/", sandbox.registry.url());
        traffic
            .urls()
            .into_iter()
            .map(|url| url.trim_start_matches(&base).to_string())
            .collect::<Vec<String>>()
    };

    let asked = install();
    let about: Vec<&String> = asked
        .iter()
        .filter(|url| url.ends_with("/1.0.0.json"))
        .collect();
    assert_eq!(
        about,
        ["gnu/1.0.0.json", "musl/1.0.0.json", "undeclared/1.0.0.json"]
    );
    assert!(
        !asked.iter().any(|url| url.ends_with("musl-1.0.0.tgz")),
        "{asked:?}"
    );

    // With the lockfile gone, everything it said is found in the cache.
    std::fs::remove_file(lockfile::path_in(&sandbox.project)).expect("remove the lockfile");
    assert_eq!(install(), Vec::<String>::new());
}
