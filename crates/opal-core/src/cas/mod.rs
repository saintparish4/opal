//! Content-addressed store: every object is named by the BLAKE3 hash of its own
//! bytes.
//!
//! On-disk layout:
//!
//! ```text
//! <root>/CAS_VERSION            layout version, so a future change is loud
//! <root>/objects/ab/abcd...     object, sharded by the first two hex chars
//! <root>/tmp/obj-<pid>-...tmp   in-flight writes, and orphans left by kills
//! ```
//!
//! 256 shards hold a million objects at 4,000 to a directory, which every
//! filesystem opal runs on indexes. The filename is the full hex digest rather
//! than the usual git-style remainder, so an object carries its own key:
//! [`Cas::audit`] needs no side table to check content against key.
//!
//! Up to 0.5.0 there was a second level, `objects/ab/cd/abcd...`, and storing
//! the 18,700 files of a Next.js app made 16,500 directories for them, which
//! was about as much work as the files. Objects are still found there
//! ([`Cas::find`]), and nothing is stored there any more. The layout version
//! is the same because either build can use what the other left: an older one
//! doesn't see what is stored the new way, and downloads it again.
//!
//! # What the store promises
//!
//! **An object under its key is whole, whatever happened to the machine.** Its
//! bytes were on the disk before it was given its name, so neither a killed
//! process nor a power cut can leave one that is torn or empty.
//!
//! **What was stored in the last moments before a power cut may be gone.** The
//! names themselves are not forced to disk. A lost one is found missing by
//! whoever looks for it, and its package is downloaded again.
//!
//! The first is not optional: [`Cas::check`] passes an object on its mode and
//! time alone, so a torn one would be linked into projects unnoticed. The
//! second is what the first costs nothing without: a cache that forgets its
//! newest entries is slower, not wrong.
//!
//! So writes go to `tmp/`, are sealed, and are synced; and only then are they
//! renamed into `objects/`. The sync is one for a whole [`Batch`], not one per
//! file: a Next.js app is 18,500 files, and syncing each of them, and its
//! directory after it, was most of its first install.
//!
//! The bytes are not read back. They are hashed on their way from memory to
//! the file, and what a read would return straight after is the page cache's
//! copy of them, which says nothing about the disk. A write the disk refused
//! is what the sync reports.
//!
//! Objects are hardlinked into projects, so an object's inode is also a file
//! under some `node_modules`, and a write there (as root, or after a `chmod`)
//! is a write here. Every object is therefore *sealed* when it is stored:
//! mode `0444` and a fixed modification time. Any write moves the time, and a
//! `chmod` the mode, so [`Cas::check`] can tell an untouched object from a
//! touched one with one `lstat`, and re-hashes only the second kind.

pub mod gc;
mod sync;

use std::fs::{self, File};
use std::io::{self, Read, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use crate::atomic::{TempFile, write_atomic};
use crate::fault::{self, FaultPoint};
use crate::hash::{ContentHash, ContentHasher, HASH_HEX_LEN};
use sync::Syncer;

/// Bytes are on disk, the hash is not yet known.
pub const FAULT_MID_WRITE: FaultPoint = FaultPoint::new("cas-mid-write");
/// The modification time every object is sealed with: 1985-10-26T08:15:00Z,
/// the date npm gives every file in the tarballs it packs, so a file under
/// `node_modules` carries the date it would have under npm.
pub const SEALED_MTIME_SECS: u64 = 499_162_500;

fn sealed_mtime() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(SEALED_MTIME_SECS)
}

/// Temp files written, sealed and synced; no rename has run.
pub const FAULT_BEFORE_RENAME: FaultPoint = FaultPoint::new("cas-before-rename");

/// Bumped when the on-disk layout changes in a way older builds misread.
pub const LAYOUT_VERSION: u32 = 1;

const VERSION_FILE: &str = "CAS_VERSION";
const OBJECTS_DIR: &str = "objects";
const TMP_DIR: &str = "tmp";
/// Prefixes of names in `tmp/`. A batch's files are told apart because an
/// install that finds itself alone removes the ones a killed install left
/// ([`Cas::sweep_batches`]), and must not take another tool's.
const TMP_OBJECT: &str = "obj";
const TMP_BATCH: &str = "batch";
const COPY_BUFFER_BYTES: usize = 64 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum CasError {
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },

    #[error("object {hash} is not in the store")]
    Missing { hash: ContentHash },

    /// The store contains an object whose content does not hash to its key.
    /// Atomic writes are designed to make this unreachable; if it ever fires,
    /// something outside Opal has written into the store.
    #[error("object {hash} contains content hashing to {actual}")]
    Corrupt {
        hash: ContentHash,
        actual: ContentHash,
    },

    #[error("cache at {path} has layout version {found}, this build understands {LAYOUT_VERSION}")]
    LayoutVersion { path: PathBuf, found: String },
}

impl CasError {
    fn io(path: impl Into<PathBuf>, source: io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}

type Result<T> = std::result::Result<T, CasError>;

/// A content-addressed store rooted at a directory.
///
/// Cloning is cheap and every method takes `&self`: several tools share one
/// store concurrently, and correctness comes from atomic renames rather than
/// from exclusive access.
#[derive(Clone, Debug)]
pub struct Cas {
    root: PathBuf,
    objects: PathBuf,
    tmp: PathBuf,
    /// Shared by every clone, so packages stored at once share their syncs.
    syncer: Arc<Syncer>,
}

/// An object written to `tmp/` and sealed, and not yet synced or named.
struct Staged {
    temp: TempFile,
    hash: ContentHash,
}

/// Objects stored together: written as they come, and all made durable by one
/// sync in [`Batch::commit`], which is what puts them in the store. Until then
/// nothing can find them, and dropping the batch removes them.
///
/// Every method takes `&self`, so several threads can fill one batch.
pub struct Batch<'a> {
    cas: &'a Cas,
    staged: Mutex<Vec<Staged>>,
}

impl Batch<'_> {
    /// Adds bytes. Ones already in the store cost a hash and a `stat`.
    pub fn put(&self, bytes: &[u8]) -> Result<ContentHash> {
        let hash = ContentHash::of(bytes);
        if !self.cas.contains(&hash) {
            self.add(self.cas.stage_bytes(TMP_BATCH, bytes, hash)?);
        }
        Ok(hash)
    }

    /// Adds a stream without holding it in memory.
    pub fn put_reader(&self, reader: impl Read) -> Result<ContentHash> {
        let staged = self.cas.stage(TMP_BATCH, reader)?;
        let hash = staged.hash;
        self.add(staged);
        Ok(hash)
    }

    fn add(&self, staged: Staged) {
        self.staged
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(staged);
    }

    /// Syncs everything added, then gives each object its name.
    pub fn commit(self) -> Result<()> {
        let staged = self
            .staged
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner);
        self.cas.publish(staged)
    }
}

impl Cas {
    /// Opens (creating if needed) a store at `root`.
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        let root = root.as_ref().to_path_buf();
        let (objects, tmp) = (root.join(OBJECTS_DIR), root.join(TMP_DIR));
        for dir in [&root, &objects, &tmp] {
            fs::create_dir_all(dir).map_err(|source| CasError::io(dir, source))?;
        }
        let store = Self {
            syncer: Arc::new(Syncer::open(&tmp).map_err(|source| CasError::io(&tmp, source))?),
            objects,
            tmp,
            root,
        };
        store.check_layout_version()?;
        Ok(store)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn temp_dir(&self) -> &Path {
        &self.tmp
    }

    /// Where an object is stored, whether or not it exists.
    pub fn object_path(&self, hash: &ContentHash) -> PathBuf {
        let hex = hash.to_hex();
        self.objects.join(&hex[0..2]).join(&hex)
    }

    /// Where 0.5.0 and earlier stored it.
    fn old_object_path(&self, hash: &ContentHash) -> PathBuf {
        let hex = hash.to_hex();
        self.objects.join(&hex[0..2]).join(&hex[2..4]).join(&hex)
    }

    /// Does `action` with the file an object is in, wherever that is: where
    /// objects are stored now, and if there is none there, where they were.
    pub fn find<T>(
        &self,
        hash: &ContentHash,
        action: impl Fn(&Path) -> io::Result<T>,
    ) -> Result<T> {
        let path = self.object_path(hash);
        let absent = |source: &io::Error| source.kind() == io::ErrorKind::NotFound;
        match action(&path) {
            Err(source) if absent(&source) => {
                action(&self.old_object_path(hash)).map_err(|source| {
                    if absent(&source) {
                        CasError::Missing { hash: *hash }
                    } else {
                        CasError::io(path, source)
                    }
                })
            }
            outcome => outcome.map_err(|source| CasError::io(path, source)),
        }
    }

    pub fn contains(&self, hash: &ContentHash) -> bool {
        self.object_path(hash).is_file() || self.old_object_path(hash).is_file()
    }

    /// Removes an object, from wherever it is. One already gone is no error.
    pub fn remove(&self, hash: &ContentHash) -> Result<()> {
        for path in [self.object_path(hash), self.old_object_path(hash)] {
            match fs::remove_file(&path) {
                Err(source) if source.kind() != io::ErrorKind::NotFound => {
                    return Err(CasError::io(path, source));
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Stores bytes, returning their hash.
    ///
    /// Hashes before writing, so bytes already in the store cost one hash and a
    /// `stat` rather than a temp file, a sync and a rename. For more than one
    /// object, [`Self::batch`] shares the sync between them.
    pub fn put(&self, bytes: &[u8]) -> Result<ContentHash> {
        let hash = ContentHash::of(bytes);
        if self.contains(&hash) {
            return Ok(hash);
        }
        self.publish(vec![self.stage_bytes(TMP_OBJECT, bytes, hash)?])?;
        Ok(hash)
    }

    /// Stores a file's contents without loading the whole file into memory.
    pub fn put_file(&self, path: &Path) -> Result<ContentHash> {
        let file = File::open(path).map_err(|source| CasError::io(path, source))?;
        self.put_reader(file)
    }

    /// Stores a stream, whose hash is known only once it has been written.
    pub fn put_reader(&self, reader: impl Read) -> Result<ContentHash> {
        let staged = self.stage(TMP_OBJECT, reader)?;
        let hash = staged.hash;
        self.publish(vec![staged])?;
        Ok(hash)
    }

    /// Starts a group of objects that one sync makes durable.
    pub fn batch(&self) -> Batch<'_> {
        Batch {
            cas: self,
            staged: Mutex::default(),
        }
    }

    /// Writes a stream to `tmp/`, hashing it on the way, and seals the file.
    /// Sealed here and not after the sync, so the sync covers the seal.
    fn stage(&self, prefix: &str, mut reader: impl Read) -> Result<Staged> {
        let mut temp =
            TempFile::create(&self.tmp, prefix).map_err(|e| CasError::io(&self.tmp, e))?;
        let mut hasher = ContentHasher::new();
        let mut buffer = vec![0u8; COPY_BUFFER_BYTES];
        let mut wrote_a_chunk = false;

        loop {
            let read = reader
                .read(&mut buffer)
                .map_err(|source| CasError::io(temp.path(), source))?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
            temp.file_mut()
                .write_all(&buffer[..read])
                .map_err(|source| CasError::io(temp.path(), source))?;
            if !wrote_a_chunk {
                wrote_a_chunk = true;
                fault::checkpoint(FAULT_MID_WRITE);
            }
        }

        finish(temp, hasher.finish())
    }

    /// [`Self::stage`], for bytes in memory whose hash is `hash`.
    fn stage_bytes(&self, prefix: &str, bytes: &[u8], hash: ContentHash) -> Result<Staged> {
        let mut temp =
            TempFile::create(&self.tmp, prefix).map_err(|e| CasError::io(&self.tmp, e))?;
        temp.file_mut()
            .write_all(bytes)
            .map_err(|source| CasError::io(temp.path(), source))?;
        fault::checkpoint(FAULT_MID_WRITE);
        finish(temp, hash)
    }

    /// Makes staged objects durable, then renames each to its key.
    fn publish(&self, staged: Vec<Staged>) -> Result<()> {
        // Identical content may have been stored since; its temp file drops
        // away, and there may be nothing left to sync.
        let staged = shared_out(staged, |object| {
            Ok((!self.contains(&object.hash)).then_some(object))
        })?;
        if staged.is_empty() {
            return Ok(());
        }
        self.syncer
            .sync(staged.iter().map(|object| object.temp.path()))
            .map_err(|source| CasError::io(&self.tmp, source))?;
        fault::checkpoint(FAULT_BEFORE_RENAME);
        shared_out(staged, |Staged { temp, hash }| {
            let target = self.object_path(&hash);
            temp.persist_unsynced(&target)
                .map_err(|source| CasError::io(&target, source))?;
            Ok(None::<()>)
        })?;
        Ok(())
    }

    /// Removes what killed installs left in `tmp/`, and says how many files.
    ///
    /// A kill loses the packages in flight, which can be hundreds of
    /// megabytes, and nothing would reuse them. The caller must know that no
    /// other install is running against this store.
    pub fn sweep_batches(&self) -> Result<usize> {
        let mut removed = 0;
        for path in self.temp_files()? {
            let ours = path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(TMP_BATCH));
            if ours {
                fs::remove_file(&path).map_err(|source| CasError::io(&path, source))?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// Reads an object.
    ///
    /// Does not re-hash: objects are verified on the way in and immutable
    /// afterwards. Use [`Cas::verify`] or [`Cas::audit`] to check the store.
    pub fn read(&self, hash: &ContentHash) -> Result<Vec<u8>> {
        self.find(hash, |path| fs::read(path))
    }

    pub fn open_object(&self, hash: &ContentHash) -> Result<File> {
        self.find(hash, |path| File::open(path))
    }

    pub fn size_of(&self, hash: &ContentHash) -> Result<u64> {
        Ok(self.find(hash, |path| fs::metadata(path))?.len())
    }

    /// Re-hashes one object and checks it against its key.
    pub fn verify(&self, hash: &ContentHash) -> Result<()> {
        let actual = self.find(hash, ContentHash::of_file)?;
        if actual == *hash {
            Ok(())
        } else {
            Err(CasError::Corrupt {
                hash: *hash,
                actual,
            })
        }
    }

    /// Checks an object before it is used, and removes it if it has changed.
    ///
    /// An object still sealed (see the module comment) passes on one `lstat`.
    /// Any other is re-hashed: if its bytes still match its key it is sealed
    /// again (an object stored before sealing existed takes this path once),
    /// and if not it is removed, so the next store of those bytes writes a
    /// good copy, and [`CasError::Corrupt`] is returned. Removing it leaves
    /// alone every project that hardlinks it; they keep the changed inode.
    pub fn check(&self, hash: &ContentHash) -> Result<()> {
        let metadata = self.find(hash, |path| fs::symlink_metadata(path))?;
        if is_sealed(&metadata) {
            return Ok(());
        }
        match self.verify(hash) {
            Ok(()) => self.find(hash, |path| seal(&File::open(path)?)),
            Err(error @ CasError::Corrupt { .. }) => {
                // Another thread may have found it first.
                self.remove(hash)?;
                Err(error)
            }
            Err(error) => Err(error),
        }
    }

    /// Every object key in the store, sorted.
    pub fn object_hashes(&self) -> Result<Vec<ContentHash>> {
        Ok(self.scan()?.hashes)
    }

    /// Temp files currently in the store, including orphans from killed runs.
    pub fn temp_files(&self) -> Result<Vec<PathBuf>> {
        let mut paths = Vec::new();
        for entry in read_dir(&self.tmp)? {
            let entry = entry?;
            if entry.path().is_file() {
                paths.push(entry.path());
            }
        }
        paths.sort();
        Ok(paths)
    }

    /// Re-hashes the whole store.
    ///
    /// This is the Phase 0 exit check: after any number of interrupted writes,
    /// every entry's content must still match its hash key.
    pub fn audit(&self) -> Result<AuditReport> {
        let scan = self.scan()?;
        let mut report = AuditReport {
            objects: scan.hashes.len(),
            temp_files: self.temp_files()?.len(),
            stray_files: scan.strays,
            ..AuditReport::default()
        };

        for hash in scan.hashes {
            match self.size_of(&hash) {
                Ok(size) => report.bytes += size,
                Err(error) => {
                    report.unreadable.push((hash, error.to_string()));
                    continue;
                }
            }
            match self.verify(&hash) {
                Ok(()) => {}
                Err(CasError::Corrupt { hash, .. }) => report.corrupt.push(hash),
                Err(error) => report.unreadable.push((hash, error.to_string())),
            }
        }
        Ok(report)
    }

    fn scan(&self) -> Result<Scan> {
        let mut scan = Scan::default();
        for outer in read_dir(&self.objects)? {
            let outer = outer?;
            if !outer.path().is_dir() {
                scan.strays.push(outer.path());
                continue;
            }
            for inner in read_dir(&outer.path())? {
                let inner = inner?;
                let path = inner.path();
                // Up to 0.5.0, a second level.
                if path.is_dir() {
                    for object in read_dir(&path)? {
                        scan.add(object?.path(), &self.objects);
                    }
                } else {
                    scan.add(path, &self.objects);
                }
            }
        }
        scan.hashes.sort();
        // One that two versions of opal both stored is one object.
        scan.hashes.dedup();
        scan.strays.sort();
        Ok(scan)
    }

    fn check_layout_version(&self) -> Result<()> {
        let path = self.root.join(VERSION_FILE);
        match fs::read_to_string(&path) {
            Ok(found) => {
                if found.trim().parse::<u32>() == Ok(LAYOUT_VERSION) {
                    Ok(())
                } else {
                    Err(CasError::LayoutVersion {
                        path,
                        found: found.trim().to_string(),
                    })
                }
            }
            Err(source) if source.kind() == io::ErrorKind::NotFound => {
                write_atomic(&path, format!("{LAYOUT_VERSION}\n").as_bytes(), None)
                    .map_err(|source| CasError::io(path, source))
            }
            Err(source) => Err(CasError::io(path, source)),
        }
    }
}

#[derive(Default)]
struct Scan {
    hashes: Vec<ContentHash>,
    strays: Vec<PathBuf>,
}

impl Scan {
    fn add(&mut self, path: PathBuf, objects: &Path) {
        match classify_object(&path, objects) {
            Some(hash) => self.hashes.push(hash),
            None => self.strays.push(path),
        }
    }
}

/// What [`Cas::audit`] found.
#[derive(Debug, Default)]
pub struct AuditReport {
    pub objects: usize,
    pub bytes: u64,
    /// Objects whose content does not hash to their key.
    pub corrupt: Vec<ContentHash>,
    pub unreadable: Vec<(ContentHash, String)>,
    /// Files under `objects/` that are not validly named objects.
    pub stray_files: Vec<PathBuf>,
    /// Orphaned in-flight writes. Expected after a kill; swept by `gc`.
    pub temp_files: usize,
}

impl AuditReport {
    /// Whether the store is trustworthy. Orphaned temp files do not count
    /// against it — they are the designed outcome of an interrupted write.
    pub fn is_clean(&self) -> bool {
        self.corrupt.is_empty() && self.unreadable.is_empty() && self.stray_files.is_empty()
    }
}

/// Returns the hash if `path` is a validly named object where one belongs.
fn classify_object(path: &Path, objects: &Path) -> Option<ContentHash> {
    if !path.is_file() {
        return None;
    }
    let name = path.file_name()?.to_str()?;
    if name.len() != HASH_HEX_LEN {
        return None;
    }
    let hash = ContentHash::parse_hex(name).ok()?;
    // An object filed under the wrong shard would be invisible to lookups, so
    // it counts as a stray rather than a member of the store.
    let shard = objects.join(&name[0..2]);
    let parent = path.parent()?;
    (parent == shard || parent == shard.join(&name[2..4])).then_some(hash)
}

fn read_dir(path: &Path) -> Result<impl Iterator<Item = Result<fs::DirEntry>> + use<>> {
    let entries = fs::read_dir(path).map_err(|source| CasError::io(path, source))?;
    let path = path.to_path_buf();
    Ok(entries.map(move |entry| entry.map_err(|source| CasError::io(&path, source))))
}

/// How many objects are worth a thread of their own to name. All but a few
/// packages have fewer files than this, and `next` has 9,700.
const OBJECTS_PER_THREAD: usize = 512;

/// `work` on each item, on several threads when there are many, and what it
/// returned that was something.
fn shared_out<T: Send, U: Send>(
    mut items: Vec<T>,
    work: impl Fn(T) -> Result<Option<U>> + Sync,
) -> Result<Vec<U>> {
    let work = |items: Vec<T>| -> Result<Vec<U>> {
        items
            .into_iter()
            .filter_map(|item| work(item).transpose())
            .collect()
    };
    if items.len() <= OBJECTS_PER_THREAD {
        return work(items);
    }
    let threads = std::thread::available_parallelism().map_or(4, |count| count.get().min(8));
    let share = items.len().div_ceil(threads).max(OBJECTS_PER_THREAD);
    std::thread::scope(|scope| {
        let mut running = Vec::new();
        while !items.is_empty() {
            let rest = items.split_off(share.min(items.len()));
            let these = std::mem::replace(&mut items, rest);
            running.push(scope.spawn(|| work(these)));
        }
        let mut done = Vec::new();
        for thread in running {
            done.extend(thread.join().expect("a worker panicked")?);
        }
        Ok(done)
    })
}

/// Seals a file whose bytes are all written, and closes it.
fn finish(mut temp: TempFile, hash: ContentHash) -> Result<Staged> {
    seal(temp.file_mut())
        .and_then(|()| sync::written(temp.file_mut()))
        .map_err(|source| CasError::io(temp.path(), source))?;
    // A package can have more files than a process may have open.
    temp.close();
    Ok(Staged { temp, hash })
}

/// Read-only, with the sealed modification time. Both are set through the open
/// file, and the owner of a file may do either through any handle to it.
fn seal(file: &File) -> io::Result<()> {
    file.set_modified(sealed_mtime())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        // Objects are immutable by construction; making them read-only means an
        // accidental in-place write fails instead of silently invalidating the
        // key. It also protects the hardlinks Phase 1 fans out into
        // node_modules, which share these inodes.
        file.set_permissions(fs::Permissions::from_mode(0o444))?;
    }
    Ok(())
}

fn is_sealed(metadata: &fs::Metadata) -> bool {
    if !metadata.file_type().is_file() || metadata.modified().ok() != Some(sealed_mtime()) {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        metadata.permissions().mode() & 0o7777 == 0o444
    }
    #[cfg(not(unix))]
    {
        metadata.permissions().readonly()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, Cas) {
        let dir = tempfile::tempdir().unwrap();
        let cas = Cas::open(dir.path()).unwrap();
        (dir, cas)
    }

    #[test]
    fn test_put_then_read_round_trips() {
        let (_dir, cas) = store();
        let hash = cas.put(b"export default 1;").unwrap();
        assert_eq!(hash, ContentHash::of(b"export default 1;"));
        assert!(cas.contains(&hash));
        assert_eq!(cas.read(&hash).unwrap(), b"export default 1;");
        cas.verify(&hash).unwrap();
    }

    #[test]
    fn test_identical_content_is_stored_once() {
        let (_dir, cas) = store();
        let first = cas.put(b"same").unwrap();
        let second = cas.put(b"same").unwrap();
        assert_eq!(first, second);
        assert_eq!(cas.object_hashes().unwrap().len(), 1);
        assert!(cas.temp_files().unwrap().is_empty());
    }

    /// More than one thread's share, some of it stored already and some of it
    /// twice in the batch.
    #[test]
    fn test_a_large_batch_is_stored_whole() {
        let (_dir, cas) = store();
        let contents = |index: usize| format!("object {}", index % 1500).into_bytes();
        for index in (0..1500).step_by(7) {
            cas.put(&contents(index)).unwrap();
        }
        let batch = cas.batch();
        let hashes: Vec<ContentHash> = (0..2000)
            .map(|index| batch.put(&contents(index)).unwrap())
            .collect();
        batch.commit().unwrap();

        for (index, hash) in hashes.iter().enumerate() {
            assert_eq!(cas.read(hash).unwrap(), contents(index));
            cas.check(hash).unwrap();
        }
        assert_eq!(cas.object_hashes().unwrap().len(), 1500);
        assert!(cas.temp_files().unwrap().is_empty());
    }

    #[test]
    fn test_object_is_sharded_by_key_prefix() {
        let (_dir, cas) = store();
        let hash = cas.put(b"shard me").unwrap();
        let hex = hash.to_hex();
        let path = cas.object_path(&hash);
        assert!(path.ends_with(format!("{}/{hex}", &hex[0..2])));
        assert!(path.is_file());
    }

    /// A store 0.5.0 left has its objects a directory further down. They are
    /// as good as any, and everything that can be asked of one still can.
    #[test]
    fn test_an_object_where_0_5_0_stored_it_is_still_in_the_store() {
        let (_dir, cas) = store();
        let old = |bytes: &[u8]| {
            let hash = cas.put(bytes).unwrap();
            let path = cas.old_object_path(&hash);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::rename(cas.object_path(&hash), &path).unwrap();
            (hash, path)
        };
        let (hash, path) = old(b"stored by 0.5.0");

        assert!(cas.contains(&hash));
        assert_eq!(cas.read(&hash).unwrap(), b"stored by 0.5.0");
        assert_eq!(cas.size_of(&hash).unwrap(), 15);
        cas.check(&hash).unwrap();
        assert_eq!(cas.put(b"stored by 0.5.0").unwrap(), hash);
        assert!(!cas.object_path(&hash).exists(), "it is not stored twice");
        let report = cas.audit().unwrap();
        assert!(report.is_clean(), "{report:?}");
        assert_eq!(report.objects, 1);

        // Changed, it is found out and removed, and stored the new way.
        fs::remove_file(&path).unwrap();
        fs::write(&path, b"changed").unwrap();
        assert!(matches!(cas.check(&hash), Err(CasError::Corrupt { .. })));
        assert!(!cas.contains(&hash));
        cas.put(b"stored by 0.5.0").unwrap();
        assert!(cas.object_path(&hash).is_file());

        // And one nothing uses is collected.
        let (unused, _) = old(b"unused");
        let live = std::collections::BTreeSet::from([hash]);
        gc::collect(&cas, &live, &gc::GcOptions::default()).unwrap();
        assert!(cas.contains(&hash) && !cas.contains(&unused));
    }

    #[test]
    fn test_missing_object_reports_missing() {
        let (_dir, cas) = store();
        let absent = ContentHash::of(b"never stored");
        assert!(matches!(cas.read(&absent), Err(CasError::Missing { .. })));
        assert!(matches!(cas.verify(&absent), Err(CasError::Missing { .. })));
    }

    #[test]
    fn test_put_file_streams_large_input() {
        let (dir, cas) = store();
        let source = dir.path().join("big.bin");
        let payload = vec![3u8; COPY_BUFFER_BYTES * 3 + 17];
        fs::write(&source, &payload).unwrap();

        let hash = cas.put_file(&source).unwrap();
        assert_eq!(hash, ContentHash::of(&payload));
        assert_eq!(cas.size_of(&hash).unwrap(), payload.len() as u64);
    }

    #[test]
    fn test_a_batch_is_in_the_store_only_once_committed() {
        let (_dir, cas) = store();
        let batch = cas.batch();
        let small = batch.put(b"small").unwrap();
        let again = batch.put(b"small").unwrap();
        let streamed = batch.put_reader(&b"streamed"[..]).unwrap();
        assert_eq!(small, again);
        assert!(!cas.contains(&small) && !cas.contains(&streamed));
        assert_eq!(cas.temp_files().unwrap().len(), 3);

        batch.commit().unwrap();

        assert_eq!(cas.read(&small).unwrap(), b"small");
        assert_eq!(cas.read(&streamed).unwrap(), b"streamed");
        cas.check(&small).unwrap();
        cas.check(&streamed).unwrap();
        assert!(cas.temp_files().unwrap().is_empty());
        assert!(cas.audit().unwrap().is_clean());
    }

    #[test]
    fn test_a_dropped_batch_leaves_nothing() {
        let (_dir, cas) = store();
        let batch = cas.batch();
        batch.put(b"never committed").unwrap();
        drop(batch);
        assert!(cas.temp_files().unwrap().is_empty());
        assert!(cas.object_hashes().unwrap().is_empty());
    }

    #[test]
    fn test_batches_filled_and_committed_at_once_all_arrive() {
        let (_dir, cas) = store();
        std::thread::scope(|scope| {
            for thread in 0..16 {
                let cas = cas.clone();
                scope.spawn(move || {
                    for round in 0..4 {
                        let batch = cas.batch();
                        // Some content shared between batches in flight.
                        for file in 0..8 {
                            batch.put(format!("{round}-{file}").as_bytes()).unwrap();
                            batch
                                .put(format!("{thread}-{round}-{file}").as_bytes())
                                .unwrap();
                        }
                        batch.commit().unwrap();
                    }
                });
            }
        });
        assert_eq!(cas.object_hashes().unwrap().len(), 16 * 4 * 8 + 4 * 8);
        assert!(cas.temp_files().unwrap().is_empty());
        assert!(cas.audit().unwrap().is_clean());
    }

    #[test]
    fn test_a_sweep_takes_a_killed_batch_and_nothing_else() {
        let (_dir, cas) = store();
        for prefix in [TMP_BATCH, TMP_OBJECT] {
            // Forgotten, as by a killed process: no Drop cleanup.
            std::mem::forget(TempFile::create(&cas.tmp, prefix).unwrap());
        }
        assert_eq!(cas.sweep_batches().unwrap(), 1);
        let left = cas.temp_files().unwrap();
        assert_eq!(left.len(), 1);
        let name = left[0].file_name().unwrap().to_str().unwrap();
        assert!(name.starts_with(TMP_OBJECT), "{name}");
    }

    #[test]
    fn test_empty_input_is_a_valid_object() {
        let (_dir, cas) = store();
        let hash = cas.put(b"").unwrap();
        assert_eq!(cas.read(&hash).unwrap(), Vec::<u8>::new());
        assert!(cas.audit().unwrap().is_clean());
    }

    /// What a write through a hardlink under `node_modules` does to an object.
    #[cfg(unix)]
    fn write_through_a_link(path: &Path, bytes: &[u8]) {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(path, fs::Permissions::from_mode(0o644)).unwrap();
        fs::write(path, bytes).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o444)).unwrap();
    }

    #[test]
    fn test_an_object_is_stored_sealed_and_passes_its_check() {
        let (_dir, cas) = store();
        let hash = cas.put(b"sealed").unwrap();
        let metadata = fs::symlink_metadata(cas.object_path(&hash)).unwrap();
        assert!(is_sealed(&metadata));
        assert_eq!(metadata.modified().unwrap(), sealed_mtime());
        cas.check(&hash).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn test_a_changed_object_fails_its_check_and_is_removed() {
        let (_dir, cas) = store();
        let hash = cas.put(b"honest content").unwrap();
        let path = cas.object_path(&hash);
        let linked = _dir.path().join("linked");
        fs::hard_link(&path, &linked).unwrap();

        write_through_a_link(&linked, b"tampered");

        assert!(matches!(cas.check(&hash), Err(CasError::Corrupt { .. })));
        assert!(!path.exists(), "a corrupt object is removed");
        // The project's file is its own business; the store's copy comes back
        // whole the next time those bytes are stored.
        assert_eq!(fs::read(&linked).unwrap(), b"tampered");
        assert_eq!(cas.put(b"honest content").unwrap(), hash);
        cas.check(&hash).unwrap();
        assert!(matches!(
            cas.check(&ContentHash::of(b"never stored")),
            Err(CasError::Missing { .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn test_a_change_that_restores_the_time_is_still_caught_by_its_mode() {
        use std::os::unix::fs::PermissionsExt as _;
        let (_dir, cas) = store();
        let hash = cas.put(b"honest content").unwrap();
        let path = cas.object_path(&hash);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        fs::write(&path, b"tampered").unwrap();
        File::open(&path)
            .unwrap()
            .set_modified(sealed_mtime())
            .unwrap();

        assert!(matches!(cas.check(&hash), Err(CasError::Corrupt { .. })));
    }

    #[cfg(unix)]
    #[test]
    fn test_an_unsealed_object_with_its_own_bytes_is_sealed_by_its_check() {
        let (_dir, cas) = store();
        let hash = cas.put(b"stored before sealing").unwrap();
        let path = cas.object_path(&hash);
        // An older opal left the time of the write.
        File::open(&path)
            .unwrap()
            .set_modified(SystemTime::now())
            .unwrap();
        assert!(!is_sealed(&fs::symlink_metadata(&path).unwrap()));

        cas.check(&hash).unwrap();

        assert!(is_sealed(&fs::symlink_metadata(&path).unwrap()));
    }

    #[test]
    fn test_audit_flags_tampered_object() {
        let (_dir, cas) = store();
        let hash = cas.put(b"honest content").unwrap();
        let path = cas.object_path(&hash);

        // Simulate outside tampering: objects are read-only, so widen first.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        }
        fs::write(&path, b"tampered").unwrap();

        let report = cas.audit().unwrap();
        assert!(!report.is_clean());
        assert_eq!(report.corrupt, vec![hash]);
        assert!(matches!(cas.verify(&hash), Err(CasError::Corrupt { .. })));
    }

    #[test]
    fn test_audit_flags_misfiled_object() {
        let (_dir, cas) = store();
        let hash = cas.put(b"filed wrong").unwrap();
        let hex = hash.to_hex();
        let wrong = cas.root().join(OBJECTS_DIR).join("00").join("00");
        fs::create_dir_all(&wrong).unwrap();
        fs::copy(cas.object_path(&hash), wrong.join(&hex)).unwrap();

        let report = cas.audit().unwrap();
        assert!(!report.is_clean());
        assert_eq!(report.stray_files.len(), 1);
    }

    #[test]
    fn test_layout_version_mismatch_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        Cas::open(dir.path()).unwrap();
        fs::write(dir.path().join(VERSION_FILE), "999\n").unwrap();
        assert!(matches!(
            Cas::open(dir.path()),
            Err(CasError::LayoutVersion { .. })
        ));
    }
}
