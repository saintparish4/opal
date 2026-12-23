//! npm registry client.
//!
//! Speaks the registry protocol over `https://` and `file://`. The second scheme
//! is not a convenience: it lets the entire install pipeline — including the
//! crash-safety and concurrency suites — run against a fixture registry with no
//! network and no HTTP server, exercising exactly the code path production uses.
//!
//! Nothing else is spoken. Plain `http://` is refused before a connection is
//! made, and on every redirect, because the bytes that come back decide which
//! packages an install chooses; and every response stops at a ceiling, because
//! a server that never stops sending would otherwise fill memory.

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use opal_core::fault::{self, FaultPoint};
use serde::Deserialize;
use serde_json::Value;
use serde_json::value::RawValue;
use ureq::config::Config;
use ureq::http::Uri;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

use crate::integrity::Integrity;
use crate::manifest::Manifest;
use crate::packuments::{self, PackumentCache, Record, Stored};
use crate::parallel;
use crate::semver::Version;

/// Part of the tarball is on the wire; the rest is not.
pub const FAULT_MID_DOWNLOAD: FaultPoint = FaultPoint::new("pm-mid-download");
pub const DEFAULT_REGISTRY: &str = "https://registry.npmjs.org";
/// Points the client at another registry — a fixture directory, in tests.
pub const REGISTRY_ENV: &str = "OPAL_REGISTRY";

const CHUNK_BYTES: usize = 64 * 1024;

/// The most a packument response may be. The largest on the public registry,
/// measured 2026-11-22, is `renovate`'s: 37 MB abbreviated and 76 MB in full,
/// which is what a registry that ignores `Accept` sends. This is three times
/// the full one.
pub const MAX_PACKUMENT_BYTES: u64 = 256 * 1024 * 1024;
/// The most a tarball response may be. The largest measured the same day is
/// `onnxruntime-node` 1.31.1, at 115 MB; this is four times that.
pub const MAX_TARBALL_BYTES: u64 = 512 * 1024 * 1024;

/// Asks for the install subset of a packument rather than every README of every
/// version ever published. Roughly half the bytes on a typical package, and the
/// fields an install actually reads — `dependencies`, `dist`, `bin`, `os`,
/// `cpu`, `deprecated`, `peerDependenciesMeta` — are all in it.
pub const ABBREVIATED_PACKUMENT: &str = "application/vnd.npm.install-v1+json";

#[derive(Debug, thiserror::Error)]
pub enum RegistryError {
    #[error("{url}: {message}")]
    Transport { url: String, message: String },
    #[error("{url}: HTTP {status}")]
    Status { url: String, status: u16 },
    #[error("package {0:?} is not in the registry")]
    NotFound(String),
    #[error("{url}: registry response is not valid JSON: {source}")]
    Json {
        url: String,
        #[source]
        source: serde_json::Error,
    },
    #[error("package {name:?} has no version matching {tag:?}")]
    UnknownTag { name: String, tag: String },
    #[error("{0} is not in the local cache, and this install is offline")]
    NotCached(String),
    #[error("{url}: opal downloads only over https://, or file:// from a registry on this machine")]
    Insecure { url: String },
    #[error("{url}: the response is larger than {limit} bytes, the most opal accepts")]
    TooLarge { url: String, limit: u64 },
    #[error("{url}: the download was no longer needed")]
    Abandoned { url: String },
    /// `package` is `name@version`, one string, which keeps this error, and
    /// every error that carries it, small.
    #[error(
        "{package} is to be downloaded from {url}, but the registry keeps it at {expected}; \
         if opal.lock was written against another registry, delete it and install again"
    )]
    UnexpectedTarball {
        package: String,
        url: String,
        expected: String,
    },
}

/// Hears a response body arrive, for a caller that wants to show it arriving.
///
/// `Sync` because the transport that calls it is shared between threads. It
/// only ever hears; nothing it is told changes what is downloaded.
pub trait BodyObserver: Sync {
    /// A response has begun. `total` is its `Content-Length` when the server
    /// sent one. A retried request begins again, and so does the count.
    fn started(&self, total: Option<u64>);

    /// `bytes` more of the body are here.
    fn received(&self, bytes: u64);

    /// [`Self::received`], for one that has a use for the bytes themselves.
    fn arrived(&self, bytes: &[u8]) {
        self.received(bytes.len() as u64);
    }

    /// Whether nobody wants the rest. Asked as the body is read, which then
    /// ends with [`RegistryError::Abandoned`].
    fn abandoned(&self) -> bool {
        false
    }
}

/// One request to whatever is standing in for the network.
#[derive(Clone, Copy)]
pub struct Request<'a> {
    pub url: &'a str,
    /// Set for metadata, absent for tarballs — which is also how a caller can
    /// tell the two apart without parsing the URL.
    pub accept: Option<&'a str>,
    /// Revalidates rather than re-downloads when the server agrees.
    pub etag: Option<&'a str>,
    /// Told about the body as it is read. Carried on the request so that a
    /// transport wrapped around another (retries, the benchmark's meter)
    /// passes it down without knowing it exists.
    pub observer: Option<&'a dyn BodyObserver>,
    /// The most body the response may have. Past it the request fails, having
    /// held no more than this in memory.
    pub limit: u64,
}

#[derive(Clone, Debug)]
pub struct Response {
    pub body: Vec<u8>,
    pub etag: Option<String>,
    /// From `Cache-Control`, when the server sent one.
    pub max_age: Option<Duration>,
}

#[derive(Clone, Debug)]
pub enum Fetched {
    Fresh(Response),
    /// The server confirmed the cached copy is still good.
    NotModified,
}

/// Everything below the client: the one place bytes actually move.
///
/// A seam rather than a hard-coded `ureq` call so the benchmark can price the
/// wire *underneath* the metadata cache. Metering above it would charge a cache
/// hit for a round trip it never made, and then no amount of caching could show
/// up as an improvement.
///
/// `Send + Sync` because one client is shared by every thread that fetches.
pub trait Transport: Send + Sync {
    fn get(&self, request: &Request<'_>) -> Result<Fetched, RegistryError>;
}

/// How long to wait for a connection, and for a server to start answering.
///
/// Deliberately not a deadline on the whole call: a 10 MB native binary over a
/// slow link is a legitimate slow request, and capping total time would fail it
/// for being large. What these bound is the case with no progress at all — a
/// host that accepts a connection and then says nothing.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
pub const RESPONSE_TIMEOUT: Duration = Duration::from_secs(30);

/// Looks each host up once.
///
/// `ureq` asks for a host's address before every request, whether or not it
/// then opens a connection, and an install makes 800 requests of one host. A
/// lookup is a round trip to a name server, which can be slower than the
/// registry is. The answer is kept for as long as the process runs: an
/// install is minutes at most.
#[derive(Debug, Default)]
struct Addresses {
    lookup: DefaultResolver,
    /// Held during a lookup, so that the first requests, which all start at
    /// once, share it.
    known: Mutex<HashMap<String, ResolvedSocketAddrs>>,
}

impl Resolver for Addresses {
    fn resolve(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let host = uri
            .scheme()
            .zip(uri.authority())
            .and_then(|(scheme, authority)| DefaultResolver::host_and_port(scheme, authority));
        let Some(host) = host else {
            return self.lookup.resolve(uri, config, timeout);
        };
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(addresses) = known.get(&host) {
            return Ok(addresses.clone());
        }
        // A failure is not kept: the request is retried, and asks again.
        let addresses = self.lookup.resolve(uri, config, timeout)?;
        known.insert(host, addresses.clone());
        Ok(addresses)
    }
}

/// `https://` through `ureq`, `file://` straight off the disk.
pub struct HttpTransport {
    agent: ureq::Agent,
}

impl Default for HttpTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpTransport {
    pub fn new() -> Self {
        // One agent, not one per request: it holds the connection pool, and an
        // install is hundreds of requests to the same host.
        //
        // The pool keeps three idle connections per host unless told
        // otherwise. With more threads than that asking, every connection
        // past the third would be closed when its request finished and opened
        // again, TLS handshake included, for the next one.
        //
        // `https_only` is checked again on every redirect, which is the one
        // place a URL this client did not choose can still arrive.
        let config = ureq::Agent::config_builder()
            .https_only(true)
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .timeout_recv_response(Some(RESPONSE_TIMEOUT))
            .max_idle_connections(parallel::REQUESTS)
            .max_idle_connections_per_host(parallel::REQUESTS)
            .build();
        Self {
            agent: ureq::Agent::with_parts(config, DefaultConnector::new(), Addresses::default()),
        }
    }
}

impl Transport for HttpTransport {
    fn get(&self, request: &Request<'_>) -> Result<Fetched, RegistryError> {
        if let Some(path) = request.url.strip_prefix("file://") {
            // A local file has no validators and no staleness worth modelling.
            return Ok(Fetched::Fresh(Response {
                body: read_file(request, path)?,
                etag: None,
                max_age: None,
            }));
        }
        // Refused here rather than left to `https_only`, whose error would
        // read as a dropped connection and be retried.
        if !request.url.starts_with("https://") {
            return Err(RegistryError::Insecure {
                url: request.url.to_string(),
            });
        }
        read_http(&self.agent, request)
    }
}

/// How many times to try, and how long to wait between attempts.
#[derive(Clone, Copy, Debug)]
pub struct RetryPolicy {
    /// Total attempts, including the first. One means no retrying.
    pub attempts: u32,
    /// Doubled after each failure.
    pub backoff: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            attempts: 3,
            backoff: Duration::from_millis(250),
        }
    }
}

/// Retries what is worth retrying.
///
/// An install is hundreds of requests, so it is hundreds of chances for one
/// transient failure to end the whole run. A decorator rather than
/// something baked into the HTTP layer, so a test can drive it without a
/// network and the benchmark can leave it out of a measurement.
pub struct RetryingTransport<T> {
    inner: T,
    policy: RetryPolicy,
}

impl<T> RetryingTransport<T> {
    pub fn new(inner: T, policy: RetryPolicy) -> Self {
        Self { inner, policy }
    }
}

/// Whether trying again could plausibly give a different answer. A 4xx is the
/// server describing the request, and repeating it repeats the answer.
fn is_transient(error: &RegistryError) -> bool {
    match error {
        RegistryError::Transport { .. } => true,
        RegistryError::Status { status, .. } => *status >= 500 || *status == 429,
        _ => false,
    }
}

impl<T: Transport> Transport for RetryingTransport<T> {
    fn get(&self, request: &Request<'_>) -> Result<Fetched, RegistryError> {
        let mut backoff = self.policy.backoff;
        for _ in 1..self.policy.attempts.max(1) {
            match self.inner.get(request) {
                Err(error) if is_transient(&error) => {
                    if !backoff.is_zero() {
                        std::thread::sleep(backoff);
                    }
                    backoff *= 2;
                }
                outcome => return outcome,
            }
        }
        // The last attempt's result stands, whatever it is: retrying past the
        // budget would be unbounded, and reporting an earlier attempt's error
        // would describe a request that is not the one that finally failed.
        self.inner.get(request)
    }
}

/// What to do when a cached packument is not fresh.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Freshness {
    /// Revalidate against the registry, which is one small round trip rather
    /// than one large download.
    #[default]
    Revalidate,
    /// Take whatever is cached, however old. Only a miss reaches the network.
    PreferOffline,
    /// Never reach the network. A miss is an error.
    Offline,
}

#[derive(Clone, Debug)]
pub struct VersionMetadata {
    pub version: Version,
    pub tarball: String,
    pub integrity: Integrity,
    /// Dependencies as declared by that published version.
    pub manifest: Manifest,
    /// The maintainer's message. Mutable registry state, so it steers which
    /// version gets picked but is never written to the lockfile.
    pub deprecated: Option<String>,
}

/// Where a version's entry is inside its packument's document.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Span {
    pub start: usize,
    pub length: usize,
}

#[derive(Clone, Debug)]
pub struct Packument {
    pub name: String,
    /// The document as the registry sent it.
    body: Box<[u8]>,
    /// Every published version, and where in `body` its entry is.
    ///
    /// A packument lists every version a package ever shipped — 130,000 of
    /// them across a Next.js tree's 418 packages — and resolution reads the
    /// body of exactly the one it picks. Eagerly building a `Manifest` for all
    /// of them cost 61s of a 4-minute install, plus 25s to free again, to
    /// answer a question that only needs the keys.
    versions: BTreeMap<Version, Span>,
    pub dist_tags: BTreeMap<String, Version>,
}

/// The shape actually read off a registry response: version bodies stay as
/// slices of it, so nothing below the top level is walked until it is wanted.
#[derive(Default, Deserialize)]
struct RawPackument<'a> {
    #[serde(default, rename = "dist-tags")]
    dist_tags: BTreeMap<String, String>,
    #[serde(borrow, default)]
    versions: BTreeMap<String, &'a RawValue>,
}

impl Packument {
    pub fn parse(name: &str, bytes: &[u8]) -> Self {
        Self::of(name, bytes.to_vec())
    }

    /// [`Self::parse`], keeping `body` instead of copying it.
    pub fn of(name: &str, body: Vec<u8>) -> Self {
        let body = body.into_boxed_slice();
        let raw: RawPackument<'_> = serde_json::from_slice(&body).unwrap_or_default();
        let base = body.as_ptr() as usize;
        // A version the registry lists but Opal cannot parse is skipped
        // rather than fatal: one malformed entry must not make a package
        // uninstallable. Only the key is examined here — whether the body
        // is usable is decided when something asks for it.
        let versions = raw
            .versions
            .into_iter()
            .filter_map(|(text, entry)| {
                let entry = entry.get();
                let span = Span {
                    start: entry.as_ptr() as usize - base,
                    length: entry.len(),
                };
                Some((Version::parse(&text).ok()?, span))
            })
            .collect();
        let dist_tags = raw
            .dist_tags
            .into_iter()
            .filter_map(|(tag, text)| Some((tag, Version::parse(&text).ok()?)))
            .collect();
        Self {
            name: name.to_string(),
            body,
            versions,
            dist_tags,
        }
    }

    /// A packument whose versions were found on an earlier run. The caller
    /// has checked that every span is inside `body`.
    pub(crate) fn indexed(
        name: &str,
        body: Vec<u8>,
        versions: BTreeMap<Version, Span>,
        dist_tags: BTreeMap<String, Version>,
    ) -> Self {
        Self {
            name: name.to_string(),
            body: body.into_boxed_slice(),
            versions,
            dist_tags,
        }
    }

    /// The registry's document, as it was sent.
    pub fn body(&self) -> &[u8] {
        &self.body
    }

    pub(crate) fn spans(&self) -> impl ExactSizeIterator<Item = (&Version, Span)> {
        self.versions.iter().map(|(version, span)| (version, *span))
    }

    fn entry(&self, span: Span) -> &[u8] {
        &self.body[span.start..span.start + span.length]
    }

    /// Published versions, in order. The whole answer to "which one satisfies
    /// this range", and the only thing most packuments are ever asked.
    pub fn versions(&self) -> impl DoubleEndedIterator<Item = &Version> {
        self.versions.keys()
    }

    pub fn published(&self) -> usize {
        self.versions.len()
    }

    /// Everything about one version, parsed now rather than at fetch time.
    ///
    /// Returns `None` for a version whose body cannot be installed from — no
    /// `dist`, no tarball, no usable integrity — which is the same leniency
    /// the eager parser applied, just deferred to the point of use.
    pub fn version(&self, version: &Version) -> Option<VersionMetadata> {
        let entry: Value = serde_json::from_slice(self.entry(*self.versions.get(version)?)).ok()?;
        let distribution = entry.get("dist")?;
        let tarball = distribution.get("tarball").and_then(Value::as_str)?;
        let integrity = distribution
            .get("integrity")
            .and_then(Value::as_str)
            .and_then(|text| Integrity::parse(text).ok())
            .or_else(|| {
                // Packages published before 2017 carry only a shasum.
                distribution
                    .get("shasum")
                    .and_then(Value::as_str)
                    .and_then(|hex| Integrity::from_shasum(hex).ok())
            })?;

        Some(VersionMetadata {
            version: version.clone(),
            tarball: tarball.to_string(),
            integrity,
            manifest: Manifest::from_value(&entry),
            deprecated: deprecation(&entry),
        })
    }

    /// Every deprecated version, with its message.
    ///
    /// Most entries don't mention the field at all, and looking for its name
    /// is far cheaper than parsing 130,000 of them to find that out.
    pub(crate) fn deprecations(&self) -> BTreeMap<&Version, String> {
        let field = memchr::memmem::Finder::new(br#""deprecated""#);
        self.versions
            .iter()
            .filter_map(|(version, span)| {
                let entry = self.entry(*span);
                field.find(entry)?;
                let entry: Value = serde_json::from_slice(entry).ok()?;
                Some((version, deprecation(&entry)?))
            })
            .collect()
    }
}

/// The maintainer's message on a version's entry.
///
/// Empty is how a version gets un-deprecated, and npm tests the field for
/// truthiness, so `""` has to read as not deprecated.
fn deprecation(entry: &Value) -> Option<String> {
    entry
        .get("deprecated")
        .and_then(Value::as_str)
        .filter(|message| !message.is_empty())
        .map(str::to_string)
}

/// `Sync` so a `&dyn Registry` can be handed to worker threads.
pub trait Registry: Sync {
    fn packument(&self, name: &str) -> Result<Arc<Packument>, RegistryError>;

    /// A packument wanted only to read versions a lockfile already settled.
    ///
    /// A published version's record never changes, so a cached copy of any
    /// age answers what that caller reads: the version's dependencies, and
    /// whether it is listed. Without this, a seeded resolve revalidated every
    /// package in the tree once its metadata passed `max-age`, which made
    /// `opal add` of one package take 2s on a Next.js app instead of 0.7s.
    ///
    /// A version missing from such a copy may only have been published after
    /// it, so a caller asks [`Registry::packument`] before calling it
    /// withdrawn, and asks it for anything that chooses a version. Once a copy
    /// taken this way has been asked for with [`Registry::packument`], it is
    /// brought current first.
    fn settled_packument(&self, name: &str) -> Result<Arc<Packument>, RegistryError> {
        self.packument(name)
    }

    fn tarball(&self, url: &str) -> Result<Vec<u8>, RegistryError>;

    /// Refuses `url` unless it is where this registry keeps `name@version`.
    ///
    /// A tarball's URL and the integrity it is checked against travel
    /// together, and both can come from `opal.lock`, a file a pull request can
    /// change. Checking the bytes against an integrity the same line supplied
    /// proves nothing about which package they are. Holding the URL to the
    /// registry does: there, `name@version` has one set of bytes, and the
    /// integrity becomes a check on them again.
    ///
    /// No default, so a new registry has to decide what its tarballs' URLs are.
    fn verify_tarball_url(
        &self,
        name: &str,
        version: &Version,
        url: &str,
    ) -> Result<(), RegistryError>;

    /// [`Registry::tarball`], reporting the download to `observer` as it
    /// happens. A registry with no wire to watch reports nothing.
    fn tarball_observed(
        &self,
        url: &str,
        _observer: &dyn BodyObserver,
    ) -> Result<Vec<u8>, RegistryError> {
        self.tarball(url)
    }

    /// The C libraries `name@version` is built for, empty when it doesn't say.
    ///
    /// Asked for on its own because [`ABBREVIATED_PACKUMENT`] leaves the field
    /// out: the public registry has it in the full packument, which is many
    /// times the size, and in the document of the one version, which is about
    /// a kilobyte. Asked only of packages that could have one
    /// ([`crate::platform::may_need_libc`]), and once: it goes in `opal.lock`.
    ///
    /// An error is that the registry couldn't be asked. One that has no such
    /// document has nothing to say about `libc`.
    fn libc(&self, _name: &str, _version: &Version) -> Result<Vec<String>, RegistryError> {
        Ok(Vec::new())
    }

    /// What the registry says against installing `name@version`, if metadata
    /// already here says anything, and never a request.
    ///
    /// Worth reporting but not worth waiting for: going to the network for it
    /// on an install that the lockfile already answered would undo the whole
    /// point of the metadata cache, which is that a warm re-install makes no
    /// round trips at all.
    fn deprecation(&self, _name: &str, _version: &Version) -> Option<String> {
        None
    }
}

/// The real client: an in-process packument cache over an on-disk one over a
/// transport.
///
/// Shareable across threads, and it never holds a lock across a request, so
/// callers on different threads fetch at the same time.
pub struct NpmRegistry {
    base: String,
    transport: Box<dyn Transport>,
    /// Dedupes repeat lookups inside one resolve — the resolver asks for the
    /// same name several times — and saves re-parsing what it already parsed.
    memory: Mutex<HashMap<String, Remembered>>,
    /// What each `name@version` was built for. Whoever asks first holds the
    /// lock on that one until it is answered, so the rest wait and don't ask.
    libc: Mutex<HashMap<String, Arc<Mutex<LibcAnswer>>>>,
    /// Carries metadata between runs. Absent means every run starts cold, which
    /// is what a bare `NpmRegistry::new` is for in tests.
    disk: Option<PackumentCache>,
    freshness: Freshness,
    limits: BodyLimits,
}

/// The most each kind of response may be. The defaults are the public
/// registry's sizes with room to grow; a test wanting to reach one does not
/// have to publish half a gigabyte to get there.
#[derive(Clone, Copy, Debug)]
pub struct BodyLimits {
    pub packument: u64,
    pub tarball: u64,
}

impl Default for BodyLimits {
    fn default() -> Self {
        Self {
            packument: MAX_PACKUMENT_BYTES,
            tarball: MAX_TARBALL_BYTES,
        }
    }
}

/// The C libraries one version is built for, once someone has asked.
type LibcAnswer = Option<Vec<String>>;

/// One name's packument for the rest of this run.
#[derive(Clone)]
struct Remembered {
    packument: Arc<Packument>,
    /// Taken from a record past its `max-age` without asking the registry,
    /// which is enough to read a settled version and not enough to choose one.
    unchecked: bool,
}

impl NpmRegistry {
    pub fn new(base: impl Into<String>) -> Self {
        Self::with_transport(
            base,
            Box::new(RetryingTransport::new(
                HttpTransport::new(),
                RetryPolicy::default(),
            )),
        )
    }

    pub fn with_transport(base: impl Into<String>, transport: Box<dyn Transport>) -> Self {
        Self {
            base: base.into().trim_end_matches('/').to_string(),
            transport,
            memory: Mutex::new(HashMap::new()),
            libc: Mutex::default(),
            disk: None,
            freshness: Freshness::default(),
            limits: BodyLimits::default(),
        }
    }

    /// `$OPAL_REGISTRY`, else the public registry.
    pub fn discover() -> Self {
        Self::new(std::env::var(REGISTRY_ENV).unwrap_or_else(|_| DEFAULT_REGISTRY.to_string()))
    }

    #[must_use]
    pub fn with_packument_cache(mut self, cache: PackumentCache) -> Self {
        self.disk = Some(cache);
        self
    }

    #[must_use]
    pub fn with_freshness(mut self, freshness: Freshness) -> Self {
        self.freshness = freshness;
        self
    }

    #[must_use]
    pub fn with_body_limits(mut self, limits: BodyLimits) -> Self {
        self.limits = limits;
        self
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    /// Where npm's registry keeps a version's tarball, and so where every
    /// registry that copies its layout does: `<base>/@scope/name/-/name-1.0.0.tgz`.
    pub fn canonical_tarball_url(&self, name: &str, version: &Version) -> String {
        let unscoped = name.rsplit('/').next().unwrap_or(name);
        format!("{}/{name}/-/{unscoped}-{version}.tgz", self.base)
    }

    fn packument_url(&self, name: &str) -> String {
        if self.base.starts_with("file://") {
            // Fixture layout: one JSON file per package, scopes as directories.
            format!("{}/{name}.json", self.base)
        } else {
            // The registry wants the scope separator escaped.
            format!("{}/{}", self.base, name.replace('/', "%2f"))
        }
    }

    /// Where the registry keeps the document of one version.
    fn version_url(&self, name: &str, version: &Version) -> String {
        if self.base.starts_with("file://") {
            format!("{}/{name}/{version}.json", self.base)
        } else {
            format!("{}/{version}", self.packument_url(name))
        }
    }

    /// [`Registry::libc`], from the cache or the registry.
    ///
    /// Cached beside the packuments, as a record of a package by the name of
    /// `name@version`, which no package can have. Its age doesn't matter: a
    /// published version's document never changes.
    fn obtain_libc(
        &self,
        key: &str,
        name: &str,
        version: &Version,
    ) -> Result<Vec<String>, RegistryError> {
        let libc_of = |document: &[u8]| {
            serde_json::from_slice(document)
                .map(|document| Manifest::from_value(&document).libc)
                .unwrap_or_default()
        };
        if let Some(record) = self
            .disk
            .as_ref()
            .and_then(|disk| disk.get(&self.base, key))
        {
            return Ok(libc_of(&record.body));
        }
        if self.freshness == Freshness::Offline {
            return Err(RegistryError::NotCached(key.to_string()));
        }
        let fetched = self.transport.get(&Request {
            url: &self.version_url(name, version),
            accept: Some("application/json"),
            etag: None,
            observer: None,
            limit: self.limits.packument,
        });
        let libc = match fetched {
            Ok(Fetched::Fresh(response)) => libc_of(&response.body),
            Ok(Fetched::NotModified) => Vec::new(),
            Err(RegistryError::Status {
                status: 400..=499, ..
            }) => Vec::new(),
            Err(error) => return Err(error),
        };
        if let Some(disk) = &self.disk {
            let record = Record {
                body: serde_json::json!({ "libc": libc }).to_string().into_bytes(),
                etag: None,
                fetched: SystemTime::now(),
                max_age: packuments::DEFAULT_MAX_AGE,
            };
            disk.put(&self.base, key, &record);
        }
        Ok(libc)
    }

    fn memory(&self) -> MutexGuard<'_, HashMap<String, Remembered>> {
        // The lock only ever covers one map operation, which can't leave the
        // map half-updated, so a poisoned lock still guards a valid map.
        self.memory.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn remembered(&self, name: &str) -> Option<Remembered> {
        self.memory().get(name).cloned()
    }

    /// Keeps the first packument recorded for a name, and returns that one,
    /// unless the one kept is unchecked and this one isn't.
    ///
    /// Two threads can miss on the same name and both fetch it. Holding the
    /// lock across the request would prevent that by serializing every fetch,
    /// which is the thing sharing the client exists to avoid, so the
    /// duplicate request is accepted. Keeping the first answer is what stops
    /// it from becoming two different packuments inside one resolve.
    ///
    /// The one exception moves only forward: an unchecked copy gives way to
    /// the registry's current answer, never the reverse. A version that copy
    /// listed was published and so is still listed, with the same record, in
    /// the current one, so nothing already read from it changes.
    fn remember(&self, name: &str, packument: Packument, unchecked: bool) -> Arc<Packument> {
        let remembered = Remembered {
            packument: Arc::new(packument),
            unchecked,
        };
        let mut memory = self.memory();
        match memory.entry(name.to_string()) {
            Entry::Occupied(mut kept) => {
                if kept.get().unchecked && !unchecked {
                    kept.insert(remembered);
                }
                Arc::clone(&kept.get().packument)
            }
            Entry::Vacant(slot) => Arc::clone(&slot.insert(remembered).packument),
        }
    }

    /// A packument from the freshest place that has it, and whether it came
    /// from a record past its `max-age` without asking.
    fn obtain(&self, name: &str, freshness: Freshness) -> Result<(Packument, bool), RegistryError> {
        let cached = self
            .disk
            .as_ref()
            .and_then(|disk| disk.load(&self.base, name));

        // Fresh enough, or the caller asked not to care: no round trip at all.
        // This is the case that turns a re-resolve from minutes into
        // milliseconds, and it is why revalidation alone is not enough — a 304
        // costs one round trip less than nothing, and round trips are the cost.
        let usable = match (&cached, freshness) {
            (None, Freshness::Offline) => return Err(RegistryError::NotCached(name.to_string())),
            (None, _) => false,
            (Some(_), Freshness::PreferOffline | Freshness::Offline) => true,
            (Some(stored), Freshness::Revalidate) => stored.is_fresh(SystemTime::now()),
        };
        if usable {
            let stored = cached.expect("a usable record is a record");
            let stale = !stored.is_fresh(SystemTime::now());
            return Ok((stored.packument, stale));
        }

        let url = self.packument_url(name);
        let request = Request {
            url: &url,
            accept: Some(ABBREVIATED_PACKUMENT),
            etag: cached.as_ref().and_then(|stored| stored.etag.as_deref()),
            observer: None,
            limit: self.limits.packument,
        };
        let fetched = match self.transport.get(&request) {
            Ok(fetched) => fetched,
            Err(RegistryError::Status { status: 404, .. }) => {
                return Err(RegistryError::NotFound(name.to_string()));
            }
            Err(error) => return Err(error),
        };

        let stored = match (fetched, cached) {
            // Confirmed still good: keep the body, restart its clock.
            (Fetched::NotModified, Some(stored)) => Stored {
                fetched: SystemTime::now(),
                ..stored
            },
            // A 304 with nothing to apply it to should not happen, since the
            // request only carries a validator when there is a record.
            (Fetched::NotModified, None) => {
                return Err(RegistryError::Transport {
                    url,
                    message: "server answered 304 for a request with no validator".to_string(),
                });
            }
            (Fetched::Fresh(response), _) => Stored {
                packument: Packument::of(name, response.body),
                etag: response.etag,
                fetched: SystemTime::now(),
                max_age: response.max_age.unwrap_or(packuments::DEFAULT_MAX_AGE),
            },
        };

        if let Some(disk) = &self.disk {
            disk.store(&self.base, name, &stored);
        }
        // Moved, not cloned: a packument is measured in megabytes, and this
        // path runs once per package in the tree.
        Ok((stored.packument, false))
    }

    /// Under `Revalidate`, a copy taken past its `max-age` without asking is
    /// unchecked. Under the other policies every packument is taken that way
    /// on purpose, so nothing is ever brought current later.
    fn unchecked(&self, stale: bool) -> bool {
        stale && self.freshness == Freshness::Revalidate
    }
}

impl Registry for NpmRegistry {
    fn packument(&self, name: &str) -> Result<Arc<Packument>, RegistryError> {
        if let Some(cached) = self.remembered(name)
            && !cached.unchecked
        {
            return Ok(cached.packument);
        }
        let (packument, stale) = self.obtain(name, self.freshness)?;
        Ok(self.remember(name, packument, self.unchecked(stale)))
    }

    fn settled_packument(&self, name: &str) -> Result<Arc<Packument>, RegistryError> {
        if let Some(cached) = self.remembered(name) {
            return Ok(cached.packument);
        }
        let freshness = match self.freshness {
            Freshness::Revalidate => Freshness::PreferOffline,
            other => other,
        };
        let (packument, stale) = self.obtain(name, freshness)?;
        Ok(self.remember(name, packument, self.unchecked(stale)))
    }

    fn libc(&self, name: &str, version: &Version) -> Result<Vec<String>, RegistryError> {
        let key = format!("{name}@{version}");
        let entry = Arc::clone(
            self.libc
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(key.clone())
                .or_default(),
        );
        let mut known = entry.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(libc) = &*known {
            return Ok(libc.clone());
        }
        let libc = self.obtain_libc(&key, name, version)?;
        *known = Some(libc.clone());
        Ok(libc)
    }

    fn deprecation(&self, name: &str, version: &Version) -> Option<String> {
        if let Some(cached) = self.remembered(name) {
            return cached.packument.version(version)?.deprecated;
        }
        // Freshness is not consulted: a stale deprecation notice is a better
        // answer than a round trip, and this is the one caller that would
        // rather have nothing than wait.
        self.disk.as_ref()?.deprecation(&self.base, name, version)
    }

    fn tarball(&self, url: &str) -> Result<Vec<u8>, RegistryError> {
        self.fetch_tarball(url, None)
    }

    fn verify_tarball_url(
        &self,
        name: &str,
        version: &Version,
        url: &str,
    ) -> Result<(), RegistryError> {
        let expected = self.canonical_tarball_url(name, version);
        if url == expected {
            return Ok(());
        }
        // A few old versions are kept under another file name: express
        // 3.0.0-rc3 is `express-3.0.0rc3.tgz`, and its package.json says
        // `3.0.0rc3`, the version it was published as (33 of 21,491 versions
        // across 40 popular packages, measured 2026-11-22). For those the
        // registry's own record
        // is the authority. A published version's record never changes, so a
        // cached copy of any age answers, and only one that predates the
        // version sends this to the registry.
        let listed =
            |packument: Arc<Packument>| packument.version(version).map(|metadata| metadata.tarball);
        let mut found = listed(self.settled_packument(name)?);
        if found.is_none() {
            found = listed(self.packument(name)?);
        }
        if found.as_deref() == Some(url) {
            return Ok(());
        }
        Err(RegistryError::UnexpectedTarball {
            package: format!("{name}@{version}"),
            url: url.to_string(),
            expected,
        })
    }

    fn tarball_observed(
        &self,
        url: &str,
        observer: &dyn BodyObserver,
    ) -> Result<Vec<u8>, RegistryError> {
        self.fetch_tarball(url, Some(observer))
    }
}

impl NpmRegistry {
    fn fetch_tarball(
        &self,
        url: &str,
        observer: Option<&dyn BodyObserver>,
    ) -> Result<Vec<u8>, RegistryError> {
        // Offline is offline. The store already answered "do I have this"
        // before the pipeline asked for a tarball at all, so reaching here
        // means it is genuinely missing and there is no local way to get it.
        if self.freshness == Freshness::Offline {
            return Err(RegistryError::NotCached(url.to_string()));
        }
        // Never cached here: a tarball's bytes go straight into the CAS, which
        // is content-addressed and already answers "do I have this".
        match self.transport.get(&Request {
            url,
            accept: None,
            etag: None,
            observer,
            limit: self.limits.tarball,
        })? {
            Fetched::Fresh(response) => Ok(response.body),
            Fetched::NotModified => Err(RegistryError::Transport {
                url: url.to_string(),
                message: "server answered 304 for a request with no validator".to_string(),
            }),
        }
    }
}

fn read_file(request: &Request<'_>, path: &str) -> Result<Vec<u8>, RegistryError> {
    let url = request.url;
    let file = std::fs::File::open(path).map_err(|source| match source.kind() {
        std::io::ErrorKind::NotFound => RegistryError::Status {
            url: url.to_string(),
            status: 404,
        },
        _ => RegistryError::Transport {
            url: url.to_string(),
            message: source.to_string(),
        },
    })?;
    if let Some(observer) = request.observer {
        observer.started(file.metadata().ok().map(|metadata| metadata.len()));
    }
    read_chunked(url, file, request.observer, request.limit)
}

fn read_http(agent: &ureq::Agent, request: &Request<'_>) -> Result<Fetched, RegistryError> {
    let url = request.url;
    let mut call = agent.get(url);
    if let Some(accept) = request.accept {
        call = call.header("Accept", accept);
    }
    if let Some(etag) = request.etag {
        call = call.header("If-None-Match", etag);
    }

    let mut response = call.call().map_err(|error| match &error {
        ureq::Error::StatusCode(status) => RegistryError::Status {
            url: url.to_string(),
            status: *status,
        },
        // A redirect to plain http://. The URL is the one redirected to.
        ureq::Error::RequireHttpsOnly(target) => RegistryError::Insecure {
            url: target.clone(),
        },
        _ => RegistryError::Transport {
            url: url.to_string(),
            message: error.to_string(),
        },
    })?;

    let status = response.status().as_u16();
    if status == 304 {
        return Ok(Fetched::NotModified);
    }
    if status >= 400 {
        return Err(RegistryError::Status {
            url: url.to_string(),
            status,
        });
    }

    let etag = header(&response, "etag");
    let max_age = header(&response, "cache-control")
        .as_deref()
        .and_then(max_age_of);
    let total: Option<u64> =
        header(&response, "content-length").and_then(|length| length.parse().ok());
    // Refused before a byte of it is read. A server can also send no length,
    // or a false one, so `read_chunked` counts as well.
    if total.is_some_and(|total| total > request.limit) {
        return Err(RegistryError::TooLarge {
            url: url.to_string(),
            limit: request.limit,
        });
    }
    if let Some(observer) = request.observer {
        observer.started(total);
    }
    Ok(Fetched::Fresh(Response {
        body: read_chunked(
            url,
            response.body_mut().as_reader(),
            request.observer,
            request.limit,
        )?,
        etag,
        max_age,
    }))
}

fn header<T>(response: &ureq::http::Response<T>, name: &str) -> Option<String> {
    response
        .headers()
        .get(name)?
        .to_str()
        .ok()
        .map(str::to_string)
}

/// `Cache-Control: public, max-age=300` — the only directive that changes what
/// this cache does. `no-store` and `no-cache` both come back as zero, which
/// makes every later read revalidate.
fn max_age_of(value: &str) -> Option<Duration> {
    let lowered = value.to_ascii_lowercase();
    if lowered.contains("no-store") || lowered.contains("no-cache") {
        return Some(Duration::ZERO);
    }
    lowered
        .split(',')
        .filter_map(|directive| {
            directive
                .trim()
                .strip_prefix("max-age=")?
                .parse::<u64>()
                .ok()
        })
        .next()
        .map(Duration::from_secs)
}

/// Reads in chunks so the download has an interruptible midpoint, and stops
/// before holding more than `limit` bytes.
fn read_chunked(
    url: &str,
    mut reader: impl Read,
    observer: Option<&dyn BodyObserver>,
    limit: u64,
) -> Result<Vec<u8>, RegistryError> {
    let mut bytes = Vec::new();
    let mut buffer = vec![0u8; CHUNK_BYTES];
    let mut first = true;
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|source| RegistryError::Transport {
                url: url.to_string(),
                message: source.to_string(),
            })?;
        if read == 0 {
            break;
        }
        if (bytes.len() + read) as u64 > limit {
            return Err(RegistryError::TooLarge {
                url: url.to_string(),
                limit,
            });
        }
        bytes.extend_from_slice(&buffer[..read]);
        if let Some(observer) = observer {
            observer.arrived(&buffer[..read]);
            if observer.abandoned() {
                return Err(RegistryError::Abandoned {
                    url: url.to_string(),
                });
            }
        }
        if first {
            first = false;
            fault::checkpoint(FAULT_MID_DOWNLOAD);
        }
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    fn sample() -> Value {
        serde_json::json!({
            "name": "demo",
            "dist-tags": { "latest": "1.2.0", "next": "2.0.0-rc.1" },
            "versions": {
                "1.0.0": {
                    "version": "1.0.0",
                    "dependencies": { "left-pad": "^1.0.0" },
                    "dist": { "tarball": "https://example.invalid/demo-1.0.0.tgz", "integrity": "sha512-Zm9vYmFy" }
                },
                "1.2.0": {
                    "version": "1.2.0",
                    "dist": { "tarball": "https://example.invalid/demo-1.2.0.tgz", "shasum": "0beec7b5ea3f0fdbc95d0dd47f3c5bc275da8a33" }
                },
                "not-a-version": { "dist": { "tarball": "x", "integrity": "sha512-Zm9vYmFy" } },
                "1.3.0": { "version": "1.3.0" }
            }
        })
    }

    #[test]
    fn test_parses_versions_and_tags() {
        let packument = Packument::parse("demo", &serde_json::to_vec(&sample()).unwrap());
        // Three keys parse; `1.3.0` has no `dist`, so it is listed but not
        // installable — a distinction that only exists now bodies are lazy.
        assert_eq!(packument.published(), 3);
        assert!(packument.version(&Version::new(1, 3, 0)).is_none());
        assert_eq!(
            packument.dist_tags.get("latest").map(ToString::to_string),
            Some("1.2.0".to_string())
        );

        let metadata = packument.version(&Version::new(1, 0, 0)).unwrap();
        assert_eq!(metadata.manifest.requirements.len(), 1);
        assert_eq!(metadata.tarball, "https://example.invalid/demo-1.0.0.tgz");
    }

    #[test]
    fn test_skips_unusable_entries_rather_than_failing() {
        let packument = Packument::parse("demo", &serde_json::to_vec(&sample()).unwrap());
        // "not-a-version" is unparseable and "1.3.0" has no dist; neither can be
        // installed, and neither prevents installing the rest.
        assert!(packument.version(&Version::new(1, 3, 0)).is_none());
    }

    #[test]
    fn test_an_empty_deprecation_message_is_not_a_deprecation() {
        let entry = |deprecated: &str| {
            serde_json::json!({
                "dist": { "tarball": "https://example.invalid/demo.tgz", "integrity": "sha512-Zm9vYmFy" },
                "deprecated": deprecated,
            })
        };
        let document = serde_json::json!({
            "versions": { "1.0.0": entry("use 2.x"), "1.0.1": entry("") }
        });
        let packument = Packument::parse("demo", &serde_json::to_vec(&document).unwrap());

        let deprecated = |version| packument.version(&version).unwrap().deprecated;
        assert_eq!(
            deprecated(Version::new(1, 0, 0)).as_deref(),
            Some("use 2.x")
        );
        assert_eq!(deprecated(Version::new(1, 0, 1)), None);
    }

    #[test]
    fn test_falls_back_to_shasum_when_integrity_is_absent() {
        let packument = Packument::parse("demo", &serde_json::to_vec(&sample()).unwrap());
        let metadata = packument.version(&Version::new(1, 2, 0)).unwrap();
        assert!(metadata.integrity.to_string().starts_with("sha1-"));
    }

    /// Fails a fixed number of times before answering, counting attempts.
    struct Flaky {
        failures: u32,
        attempts: AtomicU32,
        error: fn() -> RegistryError,
    }

    impl Flaky {
        fn new(failures: u32, error: fn() -> RegistryError) -> Self {
            Self {
                failures,
                attempts: AtomicU32::new(0),
                error,
            }
        }

        fn attempts(&self) -> u32 {
            self.attempts.load(Ordering::Relaxed)
        }
    }

    impl Transport for &Flaky {
        fn get(&self, _request: &Request<'_>) -> Result<Fetched, RegistryError> {
            let earlier_attempts = self.attempts.fetch_add(1, Ordering::Relaxed);
            if earlier_attempts < self.failures {
                return Err((self.error)());
            }
            Ok(Fetched::Fresh(Response {
                body: b"{}".to_vec(),
                etag: None,
                max_age: None,
            }))
        }
    }

    fn immediate(attempts: u32) -> RetryPolicy {
        RetryPolicy {
            attempts,
            backoff: Duration::ZERO,
        }
    }

    fn fetch(transport: &impl Transport) -> Result<Fetched, RegistryError> {
        transport.get(&Request {
            url: "https://registry.example/demo",
            accept: None,
            etag: None,
            observer: None,
            limit: MAX_PACKUMENT_BYTES,
        })
    }

    fn server_error() -> RegistryError {
        RegistryError::Status {
            url: "https://registry.example/demo".to_string(),
            status: 503,
        }
    }

    fn not_found() -> RegistryError {
        RegistryError::Status {
            url: "https://registry.example/demo".to_string(),
            status: 404,
        }
    }

    #[test]
    fn test_a_transient_failure_is_retried_until_it_succeeds() {
        for error in [
            server_error as fn() -> RegistryError,
            || RegistryError::Transport {
                url: "https://registry.example/demo".to_string(),
                message: "connection reset".to_string(),
            },
            || RegistryError::Status {
                url: "https://registry.example/demo".to_string(),
                status: 429,
            },
        ] {
            let flaky = Flaky::new(2, error);
            let transport = RetryingTransport::new(&flaky, immediate(3));
            assert!(fetch(&transport).is_ok());
            assert_eq!(flaky.attempts(), 3);
        }
    }

    #[test]
    fn test_a_client_error_is_never_retried() {
        let flaky = Flaky::new(1, not_found);
        let transport = RetryingTransport::new(&flaky, immediate(5));

        let error = fetch(&transport).expect_err("404 stands");
        assert!(matches!(error, RegistryError::Status { status: 404, .. }));
        assert_eq!(flaky.attempts(), 1, "repeating it repeats the answer");
    }

    #[test]
    fn test_retrying_is_bounded_and_reports_the_last_failure() {
        let flaky = Flaky::new(u32::MAX, server_error);
        let transport = RetryingTransport::new(&flaky, immediate(3));

        let error = fetch(&transport).expect_err("never recovers");
        assert!(matches!(error, RegistryError::Status { status: 503, .. }));
        assert_eq!(flaky.attempts(), 3, "exactly the budget, no more");
    }

    #[test]
    fn test_one_attempt_means_no_retrying() {
        let flaky = Flaky::new(1, server_error);
        let transport = RetryingTransport::new(&flaky, immediate(1));
        assert!(fetch(&transport).is_err());
        assert_eq!(flaky.attempts(), 1);
    }

    #[test]
    fn test_cache_control_directives() {
        assert_eq!(
            max_age_of("public, max-age=300"),
            Some(Duration::from_secs(300))
        );
        assert_eq!(
            max_age_of("MAX-AGE=60, must-revalidate"),
            Some(Duration::from_secs(60))
        );
        // A server that says not to store gets a record that is never fresh.
        assert_eq!(max_age_of("no-store"), Some(Duration::ZERO));
        assert_eq!(max_age_of("no-cache, max-age=300"), Some(Duration::ZERO));
        assert_eq!(max_age_of("public"), None);
    }

    #[test]
    fn test_packument_url_shapes() {
        let http = NpmRegistry::new("https://registry.npmjs.org/");
        assert_eq!(
            http.packument_url("@scope/pkg"),
            "https://registry.npmjs.org/@scope%2fpkg"
        );
        let file = NpmRegistry::new("file:///tmp/fixture");
        assert_eq!(
            file.packument_url("@scope/pkg"),
            "file:///tmp/fixture/@scope/pkg.json"
        );
        let version = Version::new(1, 2, 3);
        assert_eq!(
            http.version_url("@scope/pkg", &version),
            "https://registry.npmjs.org/@scope%2fpkg/1.2.3"
        );
        assert_eq!(
            file.version_url("@scope/pkg", &version),
            "file:///tmp/fixture/@scope/pkg/1.2.3.json"
        );
    }

    #[test]
    fn test_canonical_tarball_url_shapes() {
        let registry = NpmRegistry::new("https://registry.npmjs.org/");
        assert_eq!(
            registry.canonical_tarball_url("is-number", &Version::new(7, 0, 0)),
            "https://registry.npmjs.org/is-number/-/is-number-7.0.0.tgz"
        );
        // The scope stays in the directory, unescaped, and leaves the file name.
        assert_eq!(
            registry.canonical_tarball_url("@types/node", &Version::parse("24.0.0-rc.1").unwrap()),
            "https://registry.npmjs.org/@types/node/-/node-24.0.0-rc.1.tgz"
        );
    }

    #[test]
    fn test_plain_http_is_refused_without_a_connection_and_not_retried() {
        let transport = HttpTransport::new();
        for url in [
            "http://127.0.0.1:9/demo",
            "http://registry.npmjs.org/demo",
            "ftp://registry.example/demo",
            "HTTPS://registry.example/demo",
        ] {
            let error = transport
                .get(&Request {
                    url,
                    accept: None,
                    etag: None,
                    observer: None,
                    limit: MAX_PACKUMENT_BYTES,
                })
                .expect_err("only https:// and file:// are spoken");
            assert!(
                matches!(&error, RegistryError::Insecure { url: refused } if refused == url),
                "{url}: {error}"
            );
            assert!(!is_transient(&error), "asking again gives the same answer");
        }
    }

    #[test]
    fn test_a_body_that_never_ends_stops_at_its_limit() {
        // `repeat` never returns 0: without a limit this loop never ends.
        let error = read_chunked("file:///dev/zero", std::io::repeat(0), None, 1024 * 1024)
            .expect_err("an endless body must be refused");
        assert!(
            matches!(error, RegistryError::TooLarge { limit, .. } if limit == 1024 * 1024),
            "{error}"
        );
        assert!(!is_transient(&error));
    }

    #[test]
    fn test_a_body_exactly_at_its_limit_is_accepted() {
        let body = vec![7u8; 3 * CHUNK_BYTES + 5];
        let limit = body.len() as u64;
        assert_eq!(
            read_chunked("file:///x", body.as_slice(), None, limit).expect("at the limit"),
            body
        );
        assert!(matches!(
            read_chunked("file:///x", body.as_slice(), None, limit - 1),
            Err(RegistryError::TooLarge { .. })
        ));
    }
}
