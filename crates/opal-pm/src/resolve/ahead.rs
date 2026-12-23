//! Fetching the packuments a resolve is going to ask for, before it asks.
//!
//! The resolver answers one request at a time, in an order that is part of
//! the result. Waiting is most of what it would do: a request's packument
//! names the next requests, so a tree ten levels deep is ten round trips end
//! to end, each as slow as the slowest answer in its level.
//!
//! So a second walk of the tree runs beside it, in no particular order. When
//! a packument arrives, it picks the version each request for that package
//! will most likely get, and asks for that version's dependencies at once.
//! Nothing it picks is kept: the resolver makes every decision itself, over
//! packuments that are by then already here.
//!
//! It is right nearly always, and wrong when an order it does not follow
//! decides: two requests one version could answer, met the other way round.
//! Then a packument is fetched that nobody reads, or one is not and the
//! resolver waits for it. An error is passed on only to a request that
//! asks for that package, so a wrong guess fails nothing.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::Scope;

use super::{Kept, Need, PackageId, Request, known_libc, pick, range_of};
use crate::manifest::Spec;
use crate::parallel::Line;
use crate::registry::{Packument, Registry, RegistryError};
use crate::semver::Version;

pub(super) struct Ahead<'a> {
    registry: &'a dyn Registry,
    kept: &'a Kept<'a>,
    /// Shared with whatever else is making requests.
    line: &'a Line,
    /// The most threads that walk at once.
    limit: usize,
    walk: Mutex<Walk>,
    /// Something was queued, or the walk is over.
    queued: Condvar,
    /// A packument arrived, or was refused.
    arrived: Condvar,
}

#[derive(Default)]
struct Walk {
    queue: VecDeque<Errand>,
    packages: HashMap<String, Lookup>,
    /// The versions picked so far, as the resolver's `selected` will hold them.
    chosen: HashMap<String, BTreeSet<Version>>,
    expanded: HashSet<PackageId>,
    /// How many of `packages` are awaited.
    awaited: usize,
    /// How many threads are walking, and how many of them have nothing to do.
    threads: usize,
    idle: usize,
    over: bool,
}

/// Something to ask the registry for.
enum Errand {
    Packument(String, Need),
    /// What a version was built for, which its packument doesn't say. The
    /// registry keeps the answer for whoever wants it.
    Libc(PackageId),
}

struct Lookup {
    need: Need,
    arrival: Arrival,
    /// Requests to answer when it arrives.
    asking: Vec<Request>,
}

enum Arrival {
    Awaited,
    Here(Arc<Packument>),
    /// The error, until the resolver has taken it.
    Refused(Option<RegistryError>),
}

/// Ends the walk when dropped, however its scope is left.
pub(super) struct Walking<'a, 'b>(&'b Ahead<'a>);

impl Drop for Walking<'_, '_> {
    fn drop(&mut self) {
        self.0.end();
    }
}

/// Without this, a panic on a thread that was fetching would leave the
/// resolver waiting for good for what it was to bring.
struct EndOnPanic<'a, 'b>(&'b Ahead<'a>);

impl Drop for EndOnPanic<'_, '_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.end();
        }
    }
}

impl<'a> Ahead<'a> {
    pub fn new(
        registry: &'a dyn Registry,
        kept: &'a Kept<'a>,
        line: &'a Line,
        limit: usize,
    ) -> Self {
        Self {
            registry,
            kept,
            line,
            limit,
            walk: Mutex::default(),
            queued: Condvar::new(),
            arrived: Condvar::new(),
        }
    }

    fn walk(&self) -> MutexGuard<'_, Walk> {
        self.walk.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The walk lasts as long as what this returns. Its threads finish the
    /// request they are on and stop.
    pub fn walking(&self) -> Walking<'a, '_> {
        Walking(self)
    }

    fn end(&self) {
        self.walk().over = true;
        self.queued.notify_all();
        self.arrived.notify_all();
    }

    /// Tells the walk about requests the resolver has come to. Ones it has
    /// already been through cost a lookup.
    pub fn ask(&self, requests: &[Request]) {
        let mut walk = self.walk();
        for request in requests {
            self.admit(&mut walk, request.clone());
        }
    }

    /// How many packages it has found, picked or still waited for.
    pub fn found(&self) -> usize {
        let walk = self.walk();
        walk.expanded.len() + walk.awaited
    }

    /// Waits for a packument that was asked for, or asks for it.
    pub fn packument(&self, package: &str, need: Need) -> Result<Arc<Packument>, RegistryError> {
        let awaited = |walk: &mut Walk| {
            let lookup = walk.packages.get(package);
            !walk.over && lookup.is_some_and(|lookup| matches!(lookup.arrival, Arrival::Awaited))
        };
        let mut walk = self
            .arrived
            .wait_while(self.walk(), awaited)
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(lookup) = walk.packages.get_mut(package)
            && let Arrival::Refused(error) = &mut lookup.arrival
            && let Some(error) = error.take()
        {
            return Err(error);
        }
        drop(walk);
        // Kept by the registry when it arrived, unless this needs a more
        // current copy than the walk did.
        need.of(self.registry, package)
    }

    /// Starts walking, on one thread until there is work for more.
    pub fn start<'scope>(&'scope self, scope: &'scope Scope<'scope, '_>) {
        self.walk().threads += 1;
        scope.spawn(move || self.work(scope));
    }

    /// One thread's share of the walk: fetches until it is over.
    fn work<'scope>(&'scope self, scope: &'scope Scope<'scope, '_>) {
        let _over = EndOnPanic(self);
        let mut walk = self.walk();
        loop {
            if walk.over {
                return;
            }
            let Some(errand) = walk.queue.pop_front() else {
                walk.idle += 1;
                walk = self
                    .queued
                    .wait(walk)
                    .unwrap_or_else(PoisonError::into_inner);
                walk.idle -= 1;
                continue;
            };
            // Most resolves ask for a handful of packuments, and a thread
            // costs more to start than one of those takes to read.
            let another = walk.queue.len() > walk.idle && walk.threads < self.limit;
            if another {
                walk.threads += 1;
            }
            drop(walk);
            if another {
                scope.spawn(move || self.work(scope));
            }
            let place = self.line.enter_first();
            let (package, need) = match errand {
                Errand::Packument(package, need) => (package, need),
                Errand::Libc(id) => {
                    // Asked again by the resolver if this fails.
                    let _ = self.registry.libc(&id.name, &id.version);
                    drop(place);
                    walk = self.walk();
                    continue;
                }
            };
            let fetched = need.of(self.registry, &package);
            drop(place);
            walk = self.walk();
            self.arrive(&mut walk, package, need, fetched);
            self.arrived.notify_all();
        }
    }

    fn arrive(
        &self,
        walk: &mut Walk,
        package: String,
        need: Need,
        fetched: Result<Arc<Packument>, RegistryError>,
    ) {
        let Some(lookup) = walk.packages.get_mut(&package) else {
            return;
        };
        match fetched {
            // Something has asked for a more current copy meanwhile.
            Ok(_) if lookup.need > need => {
                let need = lookup.need;
                walk.queue.push_back(Errand::Packument(package, need));
                self.queued.notify_one();
            }
            Ok(packument) => {
                lookup.arrival = Arrival::Here(packument);
                walk.awaited -= 1;
                for request in std::mem::take(&mut lookup.asking) {
                    self.admit(walk, request);
                }
            }
            Err(error) => {
                lookup.arrival = Arrival::Refused(Some(error));
                walk.awaited -= 1;
                lookup.asking.clear();
            }
        }
    }

    /// Follows `request`, and everything that can be followed from it now.
    fn admit(&self, walk: &mut Walk, request: Request) {
        let mut requests = vec![request];
        while let Some(request) = requests.pop() {
            if let Some((id, packument)) = self.pick(walk, request)
                && walk.expanded.insert(id.clone())
                && let Some(metadata) = packument.version(&id.version)
            {
                let locked = self.kept.package(&id);
                if known_libc(&metadata.manifest).is_none()
                    && locked.is_none_or(|locked| locked.libc.is_none())
                {
                    walk.queue.push_back(Errand::Libc(id.clone()));
                    self.queued.notify_one();
                }
                // A name that isn't one is the resolver's to refuse.
                requests.extend(
                    metadata
                        .manifest
                        .installable(false)
                        .filter_map(|requirement| Request::of(Some(&id), requirement).ok()),
                );
            }
        }
    }

    /// The version `request` will most likely get, or `None` when nothing is
    /// to be learned from it now: it is answered by a version already picked,
    /// or its packument is still on its way.
    fn pick(&self, walk: &mut Walk, request: Request) -> Option<(PackageId, Arc<Packument>)> {
        if matches!(request.spec, Spec::Unsupported(_)) {
            return None;
        }
        let range = range_of(&request.spec);
        let answered = self.kept.answered(&request, range);
        let chosen = walk.chosen.get(&request.package);
        let need = match &answered {
            Some(version) if chosen.is_some_and(|chosen| chosen.contains(version)) => return None,
            Some(_) => Need::Settled,
            None => {
                // A version that is or will be selected anyway is reused, and
                // asks the registry nothing. Asking here would revalidate a
                // package the lockfile had settled.
                let reused = range.is_some_and(|range| {
                    chosen
                        .into_iter()
                        .flatten()
                        .chain(self.kept.versions_of(&request.package))
                        .any(|version| range.satisfies(version))
                });
                if reused {
                    return None;
                }
                Need::Current
            }
        };

        let Some(lookup) = walk.packages.get_mut(&request.package) else {
            let package = request.package.clone();
            walk.awaited += 1;
            walk.queue
                .push_back(Errand::Packument(package.clone(), need));
            walk.packages.insert(
                package,
                Lookup {
                    need,
                    arrival: Arrival::Awaited,
                    asking: vec![request],
                },
            );
            self.queued.notify_one();
            return None;
        };
        let packument = match &lookup.arrival {
            Arrival::Refused(_) => return None,
            Arrival::Awaited => {
                lookup.need = lookup.need.max(need);
                lookup.asking.push(request);
                return None;
            }
            Arrival::Here(_) if lookup.need < need => {
                lookup.need = need;
                lookup.arrival = Arrival::Awaited;
                walk.awaited += 1;
                walk.queue
                    .push_back(Errand::Packument(request.package.clone(), need));
                lookup.asking.push(request);
                self.queued.notify_one();
                return None;
            }
            Arrival::Here(packument) => Arc::clone(packument),
        };
        let version = match (answered, range, &request.spec) {
            (Some(version), _, _) => version,
            (None, Some(range), _) => pick(&packument, range)?.version,
            (None, None, Spec::Tag(tag)) => packument.dist_tags.get(tag)?.clone(),
            (None, None, _) => return None,
        };
        walk.chosen
            .entry(request.package.clone())
            .or_default()
            .insert(version.clone());
        Some((PackageId::new(request.package, version), packument))
    }
}
