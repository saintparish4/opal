//! Packument metadata, cached across runs.
//!
//! `NpmRegistry`'s in-process cache dedupes repeat lookups inside one resolve
//! and then dies with the process, so a warm package store carried no memory of
//! the metadata fetched to build it. Re-resolving a 440-package tree with every
//! tarball already present still spent **596.4s** re-fetching packuments, and
//! the benchmark puts re-resolution at 87–97% round-trip stall against a fully
//! warm store. This is the other half of that store.
//!
//! **This is HTTP freshness, not cache invalidation.** The distinction matters
//! because mtime is banned from invalidation logic outright, and a record
//! here does carry a timestamp. Nothing content-addressed is keyed on it: a
//! record holds the time *inside its own body*, nothing reads a file's mtime,
//! and packuments live outside the CAS precisely so no content-addressed
//! invariant is weakened by a document the registry is free to change under us.
//!
//! # The record
//!
//! ```text
//! magic, format version
//! hash of the index, hash of the document
//! length of the index
//! index     when it was fetched, etag, dist-tags, and one line per version:
//!           where its entry is in the document, and its deprecation message
//! document  the registry's JSON, byte for byte
//! ```
//!
//! A Next.js tree's packuments are 190 MB of JSON, and finding the 130,000
//! versions in it is a parse of all of it. The index is that parse, done once
//! when the document arrives. It also answers the one question a warm install
//! has, whether what it installed is deprecated, without the document being
//! read at all.
//!
//! Each part carries its own hash, so a record that was damaged, or that
//! a power cut left half written, reads as absent and is fetched again. That
//! is what lets records be written without an fsync, of which a first install
//! of a Next.js app would otherwise wait for 860.

use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use opal_core::atomic::write_atomic_unsynced;
use opal_core::hash::{ContentHash, HASH_BYTES};

use crate::registry::{Packument, Span};
use crate::semver::Version;

/// A registry that sends no `Cache-Control` gets npm's own answer for
/// packuments, which is what the public registry sends today.
pub const DEFAULT_MAX_AGE: Duration = Duration::from_secs(300);

const MAGIC: &[u8; 8] = b"opalpkmt";
/// 2 added the body's hash; 3 is the first that isn't text. A record of
/// another version reads as absent.
const RECORD_VERSION: u32 = 3;
/// Magic, version, two hashes, and the index's length.
const HEADER_BYTES: usize = MAGIC.len() + 4 + 2 * HASH_BYTES + 8;

/// One cached packument response, as the bytes the registry sent.
#[derive(Clone, Debug)]
pub struct Record {
    pub body: Vec<u8>,
    pub etag: Option<String>,
    pub fetched: SystemTime,
    pub max_age: Duration,
}

/// One cached packument, ready to be asked about its versions.
#[derive(Debug)]
pub struct Stored {
    pub packument: Packument,
    pub etag: Option<String>,
    pub fetched: SystemTime,
    pub max_age: Duration,
}

impl Stored {
    pub fn is_fresh(&self, now: SystemTime) -> bool {
        is_fresh(self.fetched, self.max_age, now)
    }
}

impl Record {
    pub fn is_fresh(&self, now: SystemTime) -> bool {
        is_fresh(self.fetched, self.max_age, now)
    }
}

fn is_fresh(fetched: SystemTime, max_age: Duration, now: SystemTime) -> bool {
    now.duration_since(fetched).is_ok_and(|age| age < max_age)
}

/// What a record says besides the document.
struct Index {
    etag: Option<String>,
    fetched: SystemTime,
    max_age: Duration,
    dist_tags: BTreeMap<String, Version>,
    versions: BTreeMap<Version, Span>,
}

/// The parts of a header that say what follows it.
struct Header {
    index: ContentHash,
    document: ContentHash,
    index_bytes: usize,
}

impl Header {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let mut fields = Fields(bytes);
        if fields.take(MAGIC.len())? != MAGIC || fields.u32()? != RECORD_VERSION {
            return None;
        }
        Some(Self {
            index: fields.hash()?,
            document: fields.hash()?,
            index_bytes: usize::try_from(fields.u64()?).ok()?,
        })
    }
}

/// Reads an index front to back. Everything is `None` past the end.
struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    fn take(&mut self, length: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(length)?;
        self.0 = rest;
        Some(taken)
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    fn hash(&mut self) -> Option<ContentHash> {
        Some(ContentHash::from_bytes(
            self.take(HASH_BYTES)?.try_into().ok()?,
        ))
    }

    fn bytes(&mut self) -> Option<&'a [u8]> {
        let length = self.u32()? as usize;
        self.take(length)
    }

    fn text(&mut self) -> Option<&'a str> {
        std::str::from_utf8(self.bytes()?).ok()
    }
}

fn put_text(out: &mut Vec<u8>, text: &str) {
    // A length that doesn't fit is a string of 4 GB, in a document that may
    // be no more than 256 MB.
    out.extend_from_slice(&(text.len() as u32).to_le_bytes());
    out.extend_from_slice(text.as_bytes());
}

fn render(stored: &Stored) -> Vec<u8> {
    let packument = &stored.packument;
    let fetched = stored
        .fetched
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();

    let mut index = Vec::new();
    index.extend_from_slice(&fetched.to_le_bytes());
    index.extend_from_slice(&stored.max_age.as_secs().to_le_bytes());
    // No server sends an empty one, so empty is how "none" is written.
    put_text(&mut index, stored.etag.as_deref().unwrap_or_default());
    index.extend_from_slice(&(packument.dist_tags.len() as u32).to_le_bytes());
    for (tag, version) in &packument.dist_tags {
        put_text(&mut index, tag);
        put_text(&mut index, &version.to_string());
    }
    let deprecations = packument.deprecations();
    let spans = packument.spans();
    index.extend_from_slice(&(spans.len() as u32).to_le_bytes());
    for (version, span) in spans {
        put_text(&mut index, &version.to_string());
        index.extend_from_slice(&(span.start as u64).to_le_bytes());
        index.extend_from_slice(&(span.length as u64).to_le_bytes());
        put_text(
            &mut index,
            deprecations.get(version).map_or("", String::as_str),
        );
    }

    let document = packument.body();
    let mut out = Vec::with_capacity(HEADER_BYTES + index.len() + document.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&RECORD_VERSION.to_le_bytes());
    out.extend_from_slice(ContentHash::of(&index).as_bytes());
    out.extend_from_slice(ContentHash::of(document).as_bytes());
    out.extend_from_slice(&(index.len() as u64).to_le_bytes());
    out.extend_from_slice(&index);
    out.extend_from_slice(document);
    out
}

/// Malformed records read as absent rather than fatal: this is a cache, and
/// the answer to an unreadable one is to fetch again.
fn parse(name: &str, mut bytes: Vec<u8>) -> Option<Stored> {
    let header = Header::parse(&bytes)?;
    let end = HEADER_BYTES.checked_add(header.index_bytes)?;
    let index = bytes.get(HEADER_BYTES..end)?;
    let document = &bytes[end..];
    if ContentHash::of(index) != header.index || ContentHash::of(document) != header.document {
        return None;
    }
    let index = parse_index(index, document.len())?;
    bytes.drain(..end);
    Some(Stored {
        packument: Packument::indexed(name, bytes, index.versions, index.dist_tags),
        etag: index.etag,
        fetched: index.fetched,
        max_age: index.max_age,
    })
}

/// An index whose hash has been checked, over a document of `length` bytes.
fn parse_index(bytes: &[u8], length: usize) -> Option<Index> {
    let mut fields = Fields(bytes);
    let fetched = UNIX_EPOCH.checked_add(Duration::from_secs(fields.u64()?))?;
    let max_age = Duration::from_secs(fields.u64()?);
    let etag = Some(fields.text()?)
        .filter(|etag| !etag.is_empty())
        .map(str::to_string);
    let mut dist_tags = BTreeMap::new();
    for _ in 0..fields.u32()? {
        let tag = fields.text()?.to_string();
        dist_tags.insert(tag, Version::parse(fields.text()?).ok()?);
    }
    let mut versions = Vec::new();
    for _ in 0..fields.u32()? {
        let version = Version::parse(fields.text()?).ok()?;
        let span = Span {
            start: usize::try_from(fields.u64()?).ok()?,
            length: usize::try_from(fields.u64()?).ok()?,
        };
        if span.start.checked_add(span.length)? > length {
            return None;
        }
        fields.bytes()?;
        versions.push((version, span));
    }
    Some(Index {
        etag,
        fetched,
        max_age,
        dist_tags,
        // Written in order, so this builds the map without searching it.
        versions: versions.into_iter().collect(),
    })
}

/// `version`'s deprecation message, out of an index whose hash was checked.
fn find_deprecation(index: &[u8], version: &Version) -> Option<String> {
    let mut fields = Fields(index);
    fields.take(8 + 8)?;
    fields.bytes()?;
    for _ in 0..fields.u32()? {
        fields.bytes()?;
        fields.bytes()?;
    }
    let version = version.to_string();
    for _ in 0..fields.u32()? {
        let found = fields.bytes()? == version.as_bytes();
        fields.take(8 + 8)?;
        let message = fields.text()?;
        if found {
            return (!message.is_empty()).then(|| message.to_string());
        }
    }
    None
}

/// Where cached packuments live, one file per (registry, package).
#[derive(Clone, Debug)]
pub struct PackumentCache {
    root: PathBuf,
}

impl PackumentCache {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Keyed on the registry base as well as the name, so pointing `opal` at a
    /// different registry cannot serve it another one's answer.
    fn record_path(&self, base: &str, name: &str) -> PathBuf {
        let hash = ContentHash::of(format!("{base}\n{name}").as_bytes());
        let hex = hash.to_hex();
        self.root.join(&hex[0..2]).join(format!("{hex}.packument"))
    }

    pub fn get(&self, base: &str, name: &str) -> Option<Record> {
        let stored = self.load(base, name)?;
        Some(Record {
            body: stored.packument.body().to_vec(),
            etag: stored.etag,
            fetched: stored.fetched,
            max_age: stored.max_age,
        })
    }

    pub fn load(&self, base: &str, name: &str) -> Option<Stored> {
        parse(name, std::fs::read(self.record_path(base, name)).ok()?)
    }

    /// What the cached copy says against installing `version`, read from the
    /// record's index alone.
    pub fn deprecation(&self, base: &str, name: &str, version: &Version) -> Option<String> {
        let mut file = std::fs::File::open(self.record_path(base, name)).ok()?;
        let mut header = [0; HEADER_BYTES];
        file.read_exact(&mut header).ok()?;
        let header = Header::parse(&header)?;
        // A damaged length must not decide how much memory to ask for.
        if header.index_bytes as u64 > file.metadata().ok()?.len() {
            return None;
        }
        let mut index = vec![0; header.index_bytes];
        file.read_exact(&mut index).ok()?;
        if ContentHash::of(&index) != header.index {
            return None;
        }
        find_deprecation(&index, version)
    }

    /// A cache write that fails is not an install that fails — the body is
    /// already in hand, and the only cost of losing it is fetching it again.
    pub fn store(&self, base: &str, name: &str, stored: &Stored) {
        let path = self.record_path(base, name);
        let _ = write_atomic_unsynced(&path, &render(stored));
    }

    /// [`Self::store`], for a document nothing has parsed yet.
    pub fn put(&self, base: &str, name: &str, record: &Record) {
        let stored = Stored {
            packument: Packument::parse(name, &record.body),
            etag: record.etag.clone(),
            fetched: record.fetched,
            max_age: record.max_age,
        };
        self.store(base, name, &stored);
    }

    /// Drops records older than `keep`, and anything unreadable.
    ///
    /// This directory is bounded only by the number of packages ever resolved
    /// on the machine, so without a sweep it is the same monotonic leak memo
    /// records are. Nothing is lost by dropping one: the worst case is a fetch
    /// that would have been a cache hit.
    ///
    /// The age comes from the record's own `fetched` field, not from the
    /// file's mtime. That is the same distinction the record's own
    /// documentation draws, and it matters here too: a record copied or
    /// restored from a backup would carry a fresh mtime and a truthful
    /// `fetched`.
    pub fn prune(&self, keep: Duration, now: SystemTime, dry_run: bool) -> usize {
        let mut pruned = 0;
        let Ok(shards) = std::fs::read_dir(&self.root) else {
            return 0;
        };
        for shard in shards.flatten() {
            let Ok(records) = std::fs::read_dir(shard.path()) else {
                continue;
            };
            for record in records.flatten() {
                let path = record.path();
                let expired = match std::fs::read(&path).ok().and_then(|bytes| parse("", bytes)) {
                    Some(record) => now
                        .duration_since(record.fetched)
                        .is_ok_and(|age| age > keep),
                    // Unreadable is garbage by definition: nothing will ever
                    // serve from it.
                    None => true,
                };
                if !expired {
                    continue;
                }
                if !dry_run && std::fs::remove_file(&path).is_err() {
                    continue;
                }
                pruned += 1;
            }
        }
        pruned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(body: &str) -> Record {
        Record {
            body: body.as_bytes().to_vec(),
            etag: Some("W/\"abc\"".to_string()),
            fetched: UNIX_EPOCH + Duration::from_secs(1_700_000_000),
            max_age: DEFAULT_MAX_AGE,
        }
    }

    #[test]
    fn test_a_record_round_trips_through_the_cache() {
        let directory = tempfile::tempdir().unwrap();
        let cache = PackumentCache::new(directory.path());
        assert!(cache.get("https://registry.example", "left-pad").is_none());

        let stored = record("{\"name\":\"left-pad\"}");
        cache.put("https://registry.example", "left-pad", &stored);

        let read = cache.get("https://registry.example", "left-pad").unwrap();
        assert_eq!(read.body, stored.body);
        assert_eq!(read.etag, stored.etag);
        assert_eq!(read.fetched, stored.fetched);
        assert_eq!(read.max_age, stored.max_age);
    }

    /// Damage anywhere, or a write cut short, is a record that isn't there. A
    /// body that no longer parses would otherwise fail every install that
    /// needs the package until someone deleted the file.
    #[test]
    fn test_a_record_damaged_anywhere_or_cut_short_reads_as_absent() {
        let directory = tempfile::tempdir().unwrap();
        let cache = PackumentCache::new(directory.path());
        let (base, name) = ("https://registry.example", "left-pad");
        cache.put(
            base,
            name,
            &record("{\"name\":\"left-pad\",\"versions\":{}}"),
        );
        let path = cache.record_path(base, name);
        let whole = std::fs::read(&path).unwrap();
        assert!(cache.get(base, name).is_some());

        for length in 0..whole.len() {
            std::fs::write(&path, &whole[..length]).unwrap();
            assert!(cache.get(base, name).is_none(), "cut to {length} bytes");
        }
        let body = whole.len() - 10;
        let mut flipped = whole.clone();
        flipped[body] ^= 1;
        std::fs::write(&path, &flipped).unwrap();
        assert!(cache.get(base, name).is_none());
        std::fs::write(&path, vec![0; whole.len()]).unwrap();
        assert!(cache.get(base, name).is_none());

        std::fs::write(&path, &whole).unwrap();
        assert!(cache.get(base, name).is_some());
    }

    /// What a warm install reads has to be what a resolve would have read.
    #[test]
    fn test_the_index_answers_as_the_document_does() {
        let entry = |deprecated: serde_json::Value| {
            serde_json::json!({
                "dist": { "tarball": "https://registry.example/x.tgz", "integrity": "sha512-Zm9vYmFy" },
                "dependencies": { "deprecated": "^1.0.0" },
                "deprecated": deprecated,
            })
        };
        let body = serde_json::json!({
            "dist-tags": { "latest": "1.0.1", "next": "2.0.0-rc.1" },
            "versions": {
                "2.0.0-rc.1": entry("not \"ready\"\nyet".into()),
                "1.0.0": entry("use 1.0.1".into()),
                "1.0.1": entry("".into()),
                "1.0.2": entry(true.into()),
                "10.0.0": { "version": "10.0.0" },
                "nonsense": entry("x".into()),
            }
        });
        let directory = tempfile::tempdir().unwrap();
        let cache = PackumentCache::new(directory.path());
        let (base, name) = ("https://registry.example", "x");
        cache.put(base, name, &record(&body.to_string()));

        let fresh = Packument::parse(name, body.to_string().as_bytes());
        let read = cache.load(base, name).unwrap().packument;
        assert_eq!(read.dist_tags, fresh.dist_tags);
        assert!(read.versions().eq(fresh.versions()));
        assert_eq!(read.published(), 5);
        for version in fresh.versions() {
            let (read, fresh) = (read.version(version), fresh.version(version));
            assert_eq!(format!("{read:?}"), format!("{fresh:?}"));
            let message = fresh.and_then(|fresh| fresh.deprecated);
            assert_eq!(cache.deprecation(base, name, version), message);
        }
        assert_eq!(
            cache
                .deprecation(base, name, &Version::new(1, 0, 0))
                .as_deref(),
            Some("use 1.0.1")
        );
        assert_eq!(cache.deprecation(base, name, &Version::new(9, 9, 9)), None);
        assert_eq!(cache.deprecation(base, "y", &Version::new(1, 0, 0)), None);
    }

    #[test]
    fn test_another_registry_never_answers_for_this_one() {
        let directory = tempfile::tempdir().unwrap();
        let cache = PackumentCache::new(directory.path());
        cache.put("https://one.example", "left-pad", &record("{}"));
        assert!(cache.get("https://two.example", "left-pad").is_none());
    }

    #[test]
    fn test_a_body_containing_a_blank_line_survives() {
        let directory = tempfile::tempdir().unwrap();
        let cache = PackumentCache::new(directory.path());
        let body = "{\n\n  \"name\": \"x\"\n}";
        cache.put("https://registry.example", "x", &record(body));
        let read = cache.get("https://registry.example", "x").unwrap();
        assert_eq!(read.body, body.as_bytes());
    }

    #[test]
    fn test_freshness_is_read_from_the_record_not_the_file() {
        let stored = record("{}");
        let fresh = stored.fetched + Duration::from_secs(299);
        let stale = stored.fetched + Duration::from_secs(301);
        assert!(stored.is_fresh(fresh));
        assert!(!stored.is_fresh(stale));
        // A clock that went backwards is not freshness.
        assert!(!stored.is_fresh(stored.fetched - Duration::from_secs(1)));
    }

    #[test]
    fn test_pruning_drops_old_records_and_keeps_recent_ones() {
        let directory = tempfile::tempdir().unwrap();
        let cache = PackumentCache::new(directory.path());
        let now = UNIX_EPOCH + Duration::from_secs(2_000_000_000);

        let mut old = record("{}");
        old.fetched = now - Duration::from_secs(60 * 60 * 24 * 30);
        cache.put("https://registry.example", "ancient", &old);

        let mut recent = record("{}");
        recent.fetched = now - Duration::from_secs(60);
        cache.put("https://registry.example", "recent", &recent);

        let keep = Duration::from_secs(60 * 60 * 24 * 7);
        assert_eq!(cache.prune(keep, now, true), 1, "dry run counts, keeps");
        assert!(cache.get("https://registry.example", "ancient").is_some());

        assert_eq!(cache.prune(keep, now, false), 1);
        assert!(cache.get("https://registry.example", "ancient").is_none());
        assert!(cache.get("https://registry.example", "recent").is_some());
    }

    #[test]
    fn test_pruning_drops_a_record_it_cannot_read() {
        let directory = tempfile::tempdir().unwrap();
        let cache = PackumentCache::new(directory.path());
        let path = cache.record_path("https://registry.example", "x");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"not a record").unwrap();

        assert_eq!(cache.prune(Duration::MAX, SystemTime::now(), false), 1);
        assert!(!path.exists());
    }

    #[test]
    fn test_a_damaged_record_reads_as_absent() {
        let directory = tempfile::tempdir().unwrap();
        let cache = PackumentCache::new(directory.path());
        let path = cache.record_path("https://registry.example", "x");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();

        for damaged in [
            &b"not a record at all"[..],
            b"opal-packument 2\netag -\nfetched 1\nmax-age 1\nbody 00\n\n{}",
            b"opalpkmt\x63\0\0\0",
            b"opalpkmt\x03\0\0\0",
        ] {
            std::fs::write(&path, damaged).unwrap();
            assert!(cache.get("https://registry.example", "x").is_none());
        }
    }
}
