//! Getting packages into the store, on two pools of threads.
//!
//! One downloads and the other stores, so a connection is never idle while a
//! package is unpacked, and the cores are never idle while one arrives. A
//! queue between them holds what has arrived, up to a limit.
//!
//! A large package doesn't wait in it: it is unpacked while it arrives
//! ([`Stream`]). A tree has two or three of those, native binaries mostly,
//! and an install used to end with one core unpacking the last of them.
//!
//! A package can be asked for before the resolve that chose it is over
//! ([`Fetcher::want`]): what is downloaded by then is not waited for later.
//! Which packages the install needs is decided by [`Fetcher::finish`], from
//! the finished plan. A package asked for early and not in it is an entry in
//! the store that nothing links, and its failure is nobody's.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::io::{self, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread::Scope;

use opal_core::hash::ContentHash;

use crate::install::InstallError;
use crate::integrity::Integrity;
use crate::link::{Fetched, FetchedPackage};
use crate::package::{PackageError, PackageIndex, PackageStore};
use crate::parallel::{self, Line};
use crate::platform::Platform;
use crate::progress::Progress;
use crate::registry::{BodyObserver, Registry};
use crate::resolve::{PackageId, ResolvedPackage};

/// The most bytes of downloaded packages waiting to be stored. When a disk
/// can't keep up with the network, this is what keeps the difference out of
/// memory. One package more than this can always be held, however large.
const WAITING_BYTES: usize = 128 * 1024 * 1024;

/// How large a download is that is unpacked while it arrives.
const STREAMED_BYTES: u64 = 2 * 1024 * 1024;

/// The most of them at once. Each has a thread of its own.
const STREAMS: usize = 4;

/// What fetching got done.
#[derive(Default)]
pub(crate) struct Outcome {
    pub fetched: Fetched,
    pub downloaded: usize,
    pub already_stored: usize,
    /// Stored packages that had changed since, sorted.
    pub repaired: Vec<PackageId>,
}

pub(crate) struct Fetcher<'a> {
    registry: &'a dyn Registry,
    store: &'a PackageStore,
    platform: &'a Platform,
    /// Shared with the resolver, whose requests go first.
    line: &'a Line,
    progress: Reports<'a>,
    state: Mutex<State>,
    /// Something to download, room to put it, or nothing more to come.
    downloads: Condvar,
    /// Something to store, or nothing more to come.
    stores: Condvar,
    /// A package is stored, or can't be.
    settled: Condvar,
    /// Nobody is waiting for what is still being downloaded.
    abandoned: AtomicBool,
}

#[derive(Clone)]
struct Job {
    id: PackageId,
    tarball: String,
    integrity: Integrity,
    /// What it is built for, or `None` if that isn't known. A package asked
    /// for before the plan was made is asked about, and not downloaded if it
    /// is for another C library.
    libc: Option<Vec<String>>,
}

#[derive(Default)]
struct State {
    /// In the finished plan, and so not to be decided about here.
    planned: BTreeSet<PackageId>,
    asked: BTreeSet<PackageId>,
    downloads: VecDeque<Job>,
    arrived: VecDeque<(Job, Vec<u8>)>,
    arrived_bytes: usize,
    /// Found in the store and no longer whole.
    damaged: BTreeSet<PackageId>,
    stored: BTreeMap<PackageId, Stored>,
    failed: BTreeMap<PackageId, InstallError>,
    downloaders: Pool,
    storers: Pool,
    streams: usize,
    over: bool,
}

#[derive(Default)]
struct Pool {
    threads: usize,
    idle: usize,
}

impl Pool {
    /// Whether `waiting` jobs call for one more thread, which the caller is
    /// then to start.
    fn grows(&mut self, waiting: usize, limit: usize) -> bool {
        let grows = waiting > self.idle && self.threads < limit;
        self.threads += usize::from(grows);
        grows
    }
}

struct Stored {
    package: FetchedPackage,
    downloaded: bool,
    repaired: bool,
}

/// Stops the fetching when dropped, however its scope is left.
pub(crate) struct Fetching<'a, 'b>(&'b Fetcher<'a>);

impl Drop for Fetching<'_, '_> {
    fn drop(&mut self) {
        self.0.abandoned.store(true, Ordering::Relaxed);
        self.0.end();
    }
}

/// Without this, a panic on a fetching thread would leave the install waiting
/// for good for the package it had.
struct EndOnPanic<'a, 'b>(&'b Fetcher<'a>);

impl Drop for EndOnPanic<'_, '_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.end();
        }
    }
}

impl<'a> Fetcher<'a> {
    pub fn new(
        registry: &'a dyn Registry,
        store: &'a PackageStore,
        platform: &'a Platform,
        line: &'a Line,
        progress: &'a dyn Progress,
    ) -> Self {
        Self {
            registry,
            store,
            platform,
            line,
            progress: Reports::holding(progress),
            state: Mutex::default(),
            downloads: Condvar::new(),
            stores: Condvar::new(),
            settled: Condvar::new(),
            abandoned: AtomicBool::new(false),
        }
    }

    /// Fetching lasts as long as what this returns. A download still running
    /// then is cut off, and a package being stored is finished.
    pub fn fetching(&self) -> Fetching<'a, '_> {
        Fetching(self)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn end(&self) {
        self.state().over = true;
        self.downloads.notify_all();
        self.stores.notify_all();
        self.settled.notify_all();
    }

    /// Asks for a package, once however often it is called for one.
    pub fn want<'scope>(&'scope self, scope: &'scope Scope<'scope, '_>, package: &ResolvedPackage) {
        self.ask(scope, package, false);
    }

    fn ask<'scope>(
        &'scope self,
        scope: &'scope Scope<'scope, '_>,
        package: &ResolvedPackage,
        first: bool,
    ) {
        let mut state = self.state();
        if !state.asked.insert(package.id.clone()) {
            return;
        }
        let job = Job {
            id: package.id.clone(),
            tarball: package.tarball.clone(),
            integrity: package.integrity.clone(),
            libc: package.libc.clone(),
        };
        if first {
            state.downloads.push_front(job);
        } else {
            state.downloads.push_back(job);
        }
        let waiting = state.downloads.len();
        let grows = state.downloaders.grows(waiting, parallel::REQUESTS);
        drop(state);
        if grows {
            scope.spawn(move || self.download(scope));
        } else {
            self.downloads.notify_one();
        }
    }

    /// Says what there is to report on, and reports what is done already.
    pub fn report(&self, wanted: &BTreeMap<&PackageId, &ResolvedPackage>) {
        self.progress.release(wanted);
    }

    /// Asks for packages a lockfile lists, the likely large ones first, so
    /// that none is what everything ends up waiting for. Nothing says how
    /// large a package is, but in a tree of hundreds, the native binaries and
    /// what the project itself depends on are nearly all of the bytes.
    pub fn want_listed<'scope, 'p>(
        &'scope self,
        scope: &'scope Scope<'scope, '_>,
        packages: impl Iterator<Item = &'p ResolvedPackage>,
        direct: &BTreeSet<PackageId>,
    ) {
        for package in packages {
            let large =
                !package.os.is_empty() || !package.cpu.is_empty() || direct.contains(&package.id);
            self.ask(scope, package, large);
        }
    }

    /// Waits until every package in `wanted` is in the store, asking for the
    /// ones nobody has.
    pub fn finish<'scope>(
        &'scope self,
        scope: &'scope Scope<'scope, '_>,
        wanted: &BTreeMap<&PackageId, &ResolvedPackage>,
        direct: &BTreeSet<PackageId>,
    ) -> Result<Outcome, InstallError> {
        self.state().planned = wanted.keys().map(|id| (*id).clone()).collect();
        self.want_listed(scope, wanted.values().copied(), direct);
        let mut state = self
            .settled
            .wait_while(self.state(), |state| {
                let failed = state.failed.keys().any(|id| wanted.contains_key(id));
                let missing = wanted.keys().any(|id| !state.stored.contains_key(*id));
                missing && !failed && !state.over
            })
            .unwrap_or_else(PoisonError::into_inner);

        let failed = state
            .failed
            .keys()
            .find(|id| wanted.contains_key(id))
            .cloned();
        if let Some(error) = failed.and_then(|id| state.failed.remove(&id)) {
            return Err(error);
        }
        let mut outcome = Outcome::default();
        for id in wanted.keys() {
            // Absent only when a thread panicked, which the scope these run
            // in passes on once this returns.
            let Some(stored) = state.stored.remove(*id) else {
                continue;
            };
            outcome.downloaded += usize::from(stored.downloaded);
            outcome.already_stored += usize::from(!stored.downloaded);
            if stored.repaired {
                outcome.repaired.push((*id).clone());
            }
            outcome.fetched.insert((*id).clone(), stored.package);
        }
        Ok(outcome)
    }

    fn settle(&self, id: PackageId, result: Result<Stored, InstallError>) {
        if let Ok(stored) = &result {
            self.progress.fetched(&id, !stored.downloaded);
        }
        let mut state = self.state();
        match result {
            Ok(stored) => {
                state.stored.insert(id, stored);
            }
            Err(error) => {
                state.failed.insert(id, error);
            }
        }
        drop(state);
        self.settled.notify_all();
    }

    fn download<'scope>(&'scope self, scope: &'scope Scope<'scope, '_>) {
        let _over = EndOnPanic(self);
        let mut state = self.state();
        loop {
            if state.over {
                return;
            }
            let room = state.arrived_bytes < WAITING_BYTES;
            let Some(job) = room.then(|| state.downloads.pop_front()).flatten() else {
                state.downloaders.idle += 1;
                state = self
                    .downloads
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
                state.downloaders.idle -= 1;
                continue;
            };
            drop(state);
            let tarball = match self.obtain(scope, &job) {
                Ok(Obtained::Tarball(tarball)) => tarball,
                // Declined, it is as if nobody had asked. Streamed, whoever
                // has been unpacking it settles it.
                Ok(Obtained::Declined | Obtained::Streamed) => {
                    state = self.state();
                    continue;
                }
                Ok(Obtained::Stored(stored)) => {
                    self.settle(job.id, Ok(stored));
                    state = self.state();
                    continue;
                }
                Err(error) => {
                    self.settle(job.id, Err(error));
                    state = self.state();
                    continue;
                }
            };
            state = self.state();
            state.arrived_bytes += tarball.len();
            state.arrived.push_back((job, tarball));
            let waiting = state.arrived.len();
            // Twice the cores: half of them can be waiting for the disk while
            // the other half unpack, which the store allows only one per core.
            if state.storers.grows(waiting, 2 * parallel::workers()) {
                scope.spawn(move || self.store());
            } else {
                self.stores.notify_one();
            }
        }
    }

    /// The package from the store, or else its tarball from the registry.
    fn obtain<'scope>(
        &'scope self,
        scope: &'scope Scope<'scope, '_>,
        job: &Job,
    ) -> Result<Obtained, InstallError> {
        // Before the store is asked, so whether a lockfile is accepted never
        // depends on what this machine has downloaded before. The store is
        // keyed by integrity alone, and a hostile line can name the integrity
        // of another package already in it.
        self.registry
            .verify_tarball_url(&job.id.name, &job.id.version, &job.tarball)?;
        // Checked, not trusted: the store is hardlinked into every project
        // that uses it, so a file changed under one `node_modules` is changed
        // here. A package that is no longer what was stored is downloaded
        // again, which puts back what was removed.
        if let Some(index_hash) = self.store.lookup(&job.integrity)? {
            if let Some(index) = self.store.intact(&index_hash)? {
                return Ok(Obtained::Stored(Stored {
                    package: FetchedPackage { index_hash, index },
                    downloaded: false,
                    repaired: false,
                }));
            }
            self.state().damaged.insert(job.id.clone());
        }
        if !self.wanted_here(job) {
            return Ok(Obtained::Declined);
        }
        let download = Download {
            job,
            of: self,
            scope,
            stream: OnceLock::new(),
        };
        let place = self.line.enter();
        let tarball = self.registry.tarball_observed(&job.tarball, &download)?;
        drop(place);
        Ok(match download.stream.get() {
            Some(stream) => {
                stream.finish(tarball);
                Obtained::Streamed
            }
            None => Obtained::Tarball(tarball),
        })
    }

    /// Whether to download a package, which the plan will have decided unless
    /// it isn't made yet. Forgets the package if not.
    fn wanted_here(&self, job: &Job) -> bool {
        if self.state().planned.contains(&job.id) {
            return true;
        }
        // A registry that can't be asked leaves it to the plan, and the plan
        // takes a package nothing is known about.
        let libc = match &job.libc {
            Some(libc) => libc.clone(),
            None => {
                let _place = self.line.enter_first();
                self.registry
                    .libc(&job.id.name, &job.id.version)
                    .unwrap_or_default()
            }
        };
        if self.platform.supports_libc(&libc) {
            return true;
        }
        // The plan may have been made meanwhile.
        let mut state = self.state();
        let planned = state.planned.contains(&job.id);
        if !planned {
            state.asked.remove(&job.id);
        }
        planned
    }

    /// Unpacks a package as it arrives.
    fn store_arriving(&self, job: Job, stream: &Stream) {
        let _over = EndOnPanic(self);
        let result = self.store.ingest_arriving(
            &job.id.name,
            &job.id.version,
            &job.integrity,
            Arriving {
                stream,
                chunk: Vec::new(),
                read: 0,
            },
        );
        // Whatever went wrong, a download that started over among it, has a
        // second chance with all of it here, and a reason that is about the
        // package if there still is one. A download that failed has been
        // reported by who was doing it.
        let result = match result {
            Ok(stored) => Some(Ok(stored)),
            Err(_) => stream.whole().map(|tarball| {
                self.store
                    .ingest_package(&job.id.name, &job.id.version, &job.integrity, &tarball)
            }),
        };
        if let Some(result) = result {
            self.settle_stored(job.id, result);
        }
        self.state().streams -= 1;
    }

    fn settle_stored(
        &self,
        id: PackageId,
        result: Result<(ContentHash, PackageIndex), PackageError>,
    ) {
        let repaired = self.state().damaged.contains(&id);
        let stored = result.map(|(index_hash, index)| Stored {
            package: FetchedPackage { index_hash, index },
            downloaded: true,
            repaired,
        });
        self.settle(id, stored.map_err(InstallError::from));
    }

    fn store(&self) {
        let _over = EndOnPanic(self);
        let mut state = self.state();
        loop {
            if state.over {
                return;
            }
            let Some((job, tarball)) = state.arrived.pop_front() else {
                state.storers.idle += 1;
                state = self
                    .stores
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
                state.storers.idle -= 1;
                continue;
            };
            drop(state);
            let result =
                self.store
                    .ingest_package(&job.id.name, &job.id.version, &job.integrity, &tarball);
            let size = tarball.len();
            drop(tarball);
            self.settle_stored(job.id, result);
            state = self.state();
            let full = state.arrived_bytes >= WAITING_BYTES;
            state.arrived_bytes -= size;
            if full {
                self.downloads.notify_all();
            }
        }
    }
}

enum Obtained {
    Stored(Stored),
    Tarball(Vec<u8>),
    /// It is for another C library.
    Declined,
    /// All of it has gone to whoever is unpacking it.
    Streamed,
}

/// One package's download, as the registry reports it, passed on under the
/// package's name: the registry knows a URL, and progress is about packages.
struct Download<'scope, 'env, 'a, 'b> {
    job: &'b Job,
    of: &'scope Fetcher<'a>,
    scope: &'scope Scope<'scope, 'env>,
    /// Set once the download has turned out to be a large one.
    stream: OnceLock<Arc<Stream>>,
}

impl BodyObserver for Download<'_, '_, '_, '_> {
    fn started(&self, total: Option<u64>) {
        self.of.progress.started(&self.job.id, total);
        if let Some(stream) = self.stream.get() {
            stream.start_over();
        } else if total.is_some_and(|total| total >= STREAMED_BYTES) {
            let mut state = self.of.state();
            if state.streams == STREAMS {
                return;
            }
            state.streams += 1;
            drop(state);
            let stream = Arc::clone(self.stream.get_or_init(Arc::default));
            let (of, job) = (self.of, self.job.clone());
            self.scope.spawn(move || of.store_arriving(job, &stream));
        }
    }

    fn received(&self, bytes: u64) {
        self.of.progress.received(&self.job.id, bytes);
    }

    fn arrived(&self, bytes: &[u8]) {
        self.received(bytes.len() as u64);
        if let Some(stream) = self.stream.get() {
            stream.push(bytes);
        }
    }

    fn abandoned(&self) -> bool {
        self.of.abandoned.load(Ordering::Relaxed)
    }
}

impl Drop for Download<'_, '_, '_, '_> {
    fn drop(&mut self) {
        // However this ended, nobody is to wait for more of it.
        if let Some(stream) = self.stream.get() {
            stream.fail();
        }
    }
}

/// A download on its way from the thread that reads it off the network to the
/// one that unpacks it.
#[derive(Default)]
struct Stream {
    arriving: Mutex<Flow>,
    moved: Condvar,
}

#[derive(Default)]
struct Flow {
    chunks: VecDeque<Vec<u8>>,
    /// The request was retried, so what comes next is not what comes after
    /// what came before. Nothing more is passed on.
    broken: bool,
    end: Option<End>,
}

enum End {
    /// All of it arrived. Here it is again, until someone needs it.
    Whole(Vec<u8>),
    Failed,
}

impl Stream {
    fn flow(&self) -> MutexGuard<'_, Flow> {
        self.arriving.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn push(&self, bytes: &[u8]) {
        let mut flow = self.flow();
        if !flow.broken {
            flow.chunks.push_back(bytes.to_vec());
            self.moved.notify_one();
        }
    }

    fn start_over(&self) {
        let mut flow = self.flow();
        flow.broken = true;
        flow.chunks.clear();
        self.moved.notify_one();
    }

    fn finish(&self, whole: Vec<u8>) {
        self.flow().end = Some(End::Whole(whole));
        self.moved.notify_one();
    }

    /// Does nothing to a download that has finished.
    fn fail(&self) {
        self.flow().end.get_or_insert(End::Failed);
        self.moved.notify_one();
    }

    /// Waits for all of it, or `None` if that isn't coming.
    fn whole(&self) -> Option<Vec<u8>> {
        // Nobody reads the pieces any more.
        self.start_over();
        let mut flow = self
            .moved
            .wait_while(self.flow(), |flow| flow.end.is_none())
            .unwrap_or_else(PoisonError::into_inner);
        match flow.end.take() {
            Some(End::Whole(whole)) => Some(whole),
            _ => None,
        }
    }
}

/// Reads a [`Stream`], waiting where there is nothing to read yet.
struct Arriving<'a> {
    stream: &'a Stream,
    chunk: Vec<u8>,
    read: usize,
}

impl Read for Arriving<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.read == self.chunk.len() {
            let mut flow = self
                .stream
                .moved
                .wait_while(self.stream.flow(), |flow| {
                    flow.chunks.is_empty() && !flow.broken && flow.end.is_none()
                })
                .unwrap_or_else(PoisonError::into_inner);
            if flow.broken {
                return Err(io::Error::other("the download started over"));
            }
            match flow.chunks.pop_front() {
                Some(chunk) => (self.chunk, self.read) = (chunk, 0),
                None if matches!(flow.end, Some(End::Whole(_))) => return Ok(0),
                None => return Err(io::Error::other("the download failed")),
            }
        }
        let read = (&self.chunk[self.read..]).read(buffer)?;
        self.read += read;
        Ok(read)
    }
}

/// Progress, held back until it can be told as the fetching stage.
///
/// Downloads start while the resolve is still being shown, and which of them
/// the install is about is known only after it.
struct Reports<'a> {
    to: &'a dyn Progress,
    held: Mutex<Option<Held>>,
}

#[derive(Default)]
struct Held {
    /// Running: the size when it is known, and how much has arrived.
    downloads: HashMap<PackageId, (Option<u64>, u64)>,
    fetched: Vec<(PackageId, bool)>,
}

impl<'a> Reports<'a> {
    fn holding(to: &'a dyn Progress) -> Self {
        Self {
            to,
            held: Mutex::new(Some(Held::default())),
        }
    }

    fn held(&self) -> MutexGuard<'_, Option<Held>> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn started(&self, id: &PackageId, total: Option<u64>) {
        match self.held().as_mut() {
            Some(held) => {
                held.downloads.insert(id.clone(), (total, 0));
            }
            None => self.to.download_started(id, total),
        }
    }

    fn received(&self, id: &PackageId, bytes: u64) {
        match self.held().as_mut() {
            Some(held) => {
                if let Some((_, received)) = held.downloads.get_mut(id) {
                    *received += bytes;
                }
            }
            None => self.to.downloaded(id, bytes),
        }
    }

    fn fetched(&self, id: &PackageId, from_store: bool) {
        match self.held().as_mut() {
            Some(held) => held.fetched.push((id.clone(), from_store)),
            None => self.to.fetched(id, from_store),
        }
    }

    fn release(&self, wanted: &BTreeMap<&PackageId, &ResolvedPackage>) {
        // Held throughout, so nothing newer is reported ahead of this.
        let mut held = self.held();
        let Some(Held { downloads, fetched }) = held.take() else {
            return;
        };
        for (id, (total, received)) in &downloads {
            if wanted.contains_key(id) {
                self.to.download_started(id, *total);
                self.to.downloaded(id, *received);
            }
        }
        for (id, from_store) in &fetched {
            if wanted.contains_key(id) {
                self.to.fetched(id, *from_store);
            }
        }
    }
}
