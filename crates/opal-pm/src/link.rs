//! Planning a `node_modules` tree, and reconciling the one on disk with it.
//!
//! **Layout decision** (`build_guide.md` Phase 1.4 asks for this to be explicit):
//! Opal writes a *hoisted* `node_modules` — the npm shape, not pnpm's — built
//! entirely from hardlinks, with symlinks used only for `.bin` shims. Each
//! package is placed as shallowly as it can go; a version conflict nests under
//! the package that needs it.
//!
//! The trade against pnpm's symlinked store layout is deliberate. Hoisting
//! allows phantom dependencies (code can `require` a package it never declared)
//! which pnpm's layout prevents. In exchange, v1 gets a tree that every Node
//! version and every tool understands, with no symlink in the dependency path —
//! which matters because native Windows (v2) needs elevated permissions or
//! Developer Mode for symlinks. Revisit when v2 lands.
//!
//! **Reconciler, not a sequence.** Every package directory carries a
//! `.opal-package` marker naming what it holds, written *last*. A package whose
//! files are present but whose marker is missing is therefore indistinguishable
//! from one that was never installed — which is exactly right, because a killed
//! run leaves precisely that. `reconcile` diffs the plan against the markers and
//! applies only the difference, so re-running converges with no resume logic.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use opal_core::cas::{Cas, CasError};
use opal_core::fault::{self, FaultPoint};
use opal_core::hash::ContentHash;
use opal_core::path::NormalizedPath;

use crate::manifest::Manifest;
use crate::name::is_package_name;
use crate::package::{PackageError, PackageFile, PackageIndex};
use crate::parallel;
use crate::platform::Platform;
use crate::resolve::{PackageId, Resolution};

/// Some of a package's files are linked; its marker is not written.
pub const FAULT_MID_LINK: FaultPoint = FaultPoint::new("pm-mid-link");
/// One nesting depth of packages is fully materialized; the next has not
/// started. Between levels rather than between packages, because packages
/// within a level finish in whatever order the threads do, and a kill point
/// the crash-safety suite relies on has to be reached deterministically.
pub const FAULT_BETWEEN_PACKAGES: FaultPoint = FaultPoint::new("pm-between-packages");

/// Written last in a package directory; its presence means "complete".
pub const MARKER_FILE: &str = ".opal-package";
pub const NODE_MODULES: &str = "node_modules";
pub const BIN_DIR: &str = ".bin";

#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error(transparent)]
    Cas(#[from] CasError),
    #[error(transparent)]
    Package(#[from] PackageError),
    #[error("{id} is in the layout but its contents were never fetched")]
    NotFetched { id: PackageId },
    #[error("{path} is not a package directory under node_modules; nothing was changed")]
    OutsideNodeModules { path: String },
}

impl LinkError {
    fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}

/// Package directories, relative to the project root, and what belongs in each.
pub type Layout = BTreeMap<NormalizedPath, PackageId>;

/// A package's contents, ready to be materialized.
#[derive(Clone, Debug)]
pub struct FetchedPackage {
    pub index_hash: ContentHash,
    pub index: PackageIndex,
}

pub type Fetched = BTreeMap<PackageId, FetchedPackage>;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct LinkReport {
    pub added: usize,
    /// The placements `added` counts, sorted.
    pub added_paths: Vec<NormalizedPath>,
    pub removed: usize,
    pub unchanged: usize,
    pub files_linked: usize,
    pub files_copied: usize,
    pub bins: usize,
    /// Set once, when the filesystem turns out not to support hardlinking the
    /// store into the project at all. Reported rather than printed: `opal-pm`
    /// is a library, and the caller decides whether a terminal hears about it.
    pub hardlink_fallback: Option<String>,
}

impl LinkReport {
    /// Threads accumulate separately and fold at the end, so no counter is
    /// shared and no lock sits in the per-file path.
    fn absorb(&mut self, other: Self) {
        self.added += other.added;
        self.added_paths.extend(other.added_paths);
        self.removed += other.removed;
        self.unchanged += other.unchanged;
        self.files_linked += other.files_linked;
        self.files_copied += other.files_copied;
        self.bins += other.bins;
        // Whichever thread hit it first: the reason is about the filesystem,
        // not about a file, so any one of them is the whole answer.
        self.hardlink_fallback = self.hardlink_fallback.take().or(other.hardlink_fallback);
    }
}

/// What a failed `hard_link` means for the rest of the run.
enum LinkFailure {
    /// Cross-device: the store and the project are on different filesystems,
    /// so no file will ever link. A project under `/mnt/c` on WSL2 — a v1
    /// target — is exactly this, and retrying it 20,000 times is 20,000
    /// syscalls spent proving the same thing.
    Impossible(String),
    /// This file, this time: the inode is at its link limit, or permissions
    /// disagree. The next file is worth attempting.
    ThisFile,
}

fn classify_link_failure(error: &std::io::Error) -> LinkFailure {
    match error.raw_os_error() {
        Some(libc::EXDEV) => LinkFailure::Impossible(
            "the store and this project are on different filesystems, so every file was copied \
             instead of hardlinked"
                .to_string(),
        ),
        // Some filesystems (and some FUSE mounts) refuse hardlinks outright
        // rather than reporting a cross-device link.
        Some(libc::EPERM) | Some(libc::ENOSYS) => LinkFailure::Impossible(
            "this filesystem does not permit hardlinks, so every file was copied instead"
                .to_string(),
        ),
        _ => LinkFailure::ThisFile,
    }
}

#[derive(Clone, Debug)]
pub struct PlanOptions {
    /// The host a tree is being planned for. A value rather than a `cfg!` so
    /// the lockfile stays platform-independent and a test can plan for a host
    /// it is not running on.
    pub platform: Platform,
    /// Whether the project's own `devDependencies` are part of this tree.
    pub include_development: bool,
}

impl Default for PlanOptions {
    fn default() -> Self {
        Self {
            platform: Platform::host(),
            include_development: true,
        }
    }
}

/// A planned tree, and what was left out of it.
#[derive(Debug, Default)]
pub struct Plan {
    pub layout: Layout,
    /// Packages this host cannot run, with the constraint that excluded them.
    /// Reported rather than printed: `opal-pm` is a library and has no
    /// business knowing about a terminal.
    pub platform_skipped: Vec<(PackageId, String)>,
    /// The same, but reached through a dependency that does not tolerate
    /// absence. npm calls this `EBADPLATFORM` and refuses the install, because
    /// skipping it silently produces a tree that cannot run.
    pub platform_rejected: Vec<(PackageId, String)>,
}

/// Places every resolved package this host can run, hoisting as far as each
/// one can go.
pub fn plan(resolution: &Resolution, options: &PlanOptions) -> Plan {
    let root = NormalizedPath::new(".");
    let mut plan = Plan::default();
    let mut visited: BTreeSet<(NormalizedPath, String, PackageId)> = BTreeSet::new();
    // (owner directory, name to place it under, package). The name is not
    // `id.name`: an alias installs `string-width` into `string-width-cjs/`,
    // and the directory is what a `require` actually finds.
    let mut queue: VecDeque<(NormalizedPath, String, PackageId, bool)> = resolution
        .roots_for(options.include_development)
        .into_iter()
        .map(|entry| (root.clone(), entry.name, entry.id, entry.optional))
        .collect();

    while let Some((owner, name, id, optional)) = queue.pop_front() {
        // A package's dependencies are expanded once per placement, which also
        // terminates dependency cycles.
        if !visited.insert((owner.clone(), name.clone(), id.clone())) {
            continue;
        }

        let package = resolution.package(&id);
        // A package that cannot run here is not placed, and neither is
        // anything it alone depends on — that subtree is unreachable now.
        if let Some(package) = package
            && !options
                .platform
                .supports(&package.os, &package.cpu, package.libc.as_deref())
        {
            let reason =
                options
                    .platform
                    .rejection(&package.os, &package.cpu, package.libc.as_deref());
            // Optional means "absent is expected"; required means the tree
            // cannot work without it, and saying so beats linking a tree that
            // fails at run time.
            let into = if optional {
                &mut plan.platform_skipped
            } else {
                &mut plan.platform_rejected
            };
            if !into.iter().any(|(seen, _)| *seen == id) {
                into.push((id.clone(), reason));
            }
            continue;
        }

        let directory = placement(&owner, &name, &id, &plan.layout);
        plan.layout.insert(directory.clone(), id.clone());

        let Some(package) = package else {
            continue;
        };
        for edge in &package.dependencies {
            queue.push_back((
                directory.clone(),
                edge.name.clone(),
                edge.id(),
                edge.optional,
            ));
        }
    }
    plan.platform_skipped.sort();
    plan.platform_rejected.sort();
    plan
}

/// The shallowest directory whose `node_modules` slot for this name is free, or
/// already holds this exact version.
fn placement(
    owner: &NormalizedPath,
    name: &str,
    id: &PackageId,
    layout: &Layout,
) -> NormalizedPath {
    for candidate in owning_directories(owner) {
        let slot = slot_for(&candidate, name);
        match layout.get(&slot) {
            None => return slot,
            Some(existing) if existing == id => return slot,
            // Taken by another version: try one level deeper.
            Some(_) => {}
        }
    }
    slot_for(owner, name)
}

fn slot_for(directory: &NormalizedPath, name: &str) -> NormalizedPath {
    directory.join(NODE_MODULES).join(name)
}

/// Where the project's own dependency `name` is placed.
pub(crate) fn root_slot(name: &str) -> NormalizedPath {
    slot_for(&NormalizedPath::new("."), name)
}

/// Every directory that could host this package, from the project root down to
/// the package that depends on it.
fn owning_directories(owner: &NormalizedPath) -> Vec<NormalizedPath> {
    let mut chain = vec![owner.clone()];
    let mut current = owner.clone();
    // Package directories look like `…/node_modules/<name>`; the owner above one
    // is whatever sits before the last `node_modules` segment.
    while let Some(parent) = strip_last_package(&current) {
        chain.push(parent.clone());
        current = parent;
    }
    chain.reverse();
    chain
}

fn strip_last_package(path: &NormalizedPath) -> Option<NormalizedPath> {
    let text = path.as_str();
    let marker = format!("{NODE_MODULES}/");
    let index = text.rfind(&marker)?;
    Some(NormalizedPath::new(&text[..index]))
}

/// Holds a layout path to the one shape a package directory has:
/// `node_modules/<name>`, repeated once per level of nesting.
///
/// The resolver and the lockfile parser refuse a bad name long before this.
/// This is the check that doesn't depend on them: `reconcile` is where
/// directories are removed, and it should be unable to remove one outside
/// `node_modules` whatever it is handed.
fn ensure_package_directory(path: &NormalizedPath) -> Result<(), LinkError> {
    let outside = || LinkError::OutsideNodeModules {
        path: path.as_str().to_string(),
    };
    if path.is_absolute() {
        return Err(outside());
    }
    let mut segments = path.segments();
    let mut levels = 0;
    while let Some(segment) = segments.next() {
        if segment != NODE_MODULES {
            return Err(outside());
        }
        let first = segments.next().ok_or_else(outside)?;
        let name = if first.starts_with('@') {
            format!("{first}/{}", segments.next().ok_or_else(outside)?)
        } else {
            first.to_string()
        };
        if !is_package_name(&name) {
            return Err(outside());
        }
        levels += 1;
    }
    if levels == 0 {
        return Err(outside());
    }
    Ok(())
}

/// Diffs the planned tree against what is on disk and applies the difference.
pub fn reconcile(
    project_root: &Path,
    layout: &Layout,
    fetched: &Fetched,
    cas: &Cas,
) -> Result<LinkReport, LinkError> {
    // Before the first read of the disk: every path below is deleted,
    // created, or written into, so none of them may lead out of node_modules.
    for path in layout.keys() {
        ensure_package_directory(path)?;
    }
    let mut report = LinkReport::default();
    let actual = scan(project_root)?;

    let mut stale: Vec<NormalizedPath> = Vec::new();
    for (path, marker) in &actual {
        let wanted = layout.get(path).and_then(|id| {
            fetched
                .get(id)
                .map(|package| (id.clone(), package.index_hash))
        });
        match wanted {
            Some((id, index_hash))
                if id.name == marker.name
                    && id.version.to_string() == marker.version
                    && index_hash == marker.index_hash => {}
            _ => stale.push(path.clone()),
        }
    }

    // Shallowest first, so removing a parent takes its nested packages with it
    // and the deeper entries become no-ops.
    stale.sort();
    let mut removed_roots: Vec<NormalizedPath> = Vec::new();
    for path in stale {
        if removed_roots.iter().any(|root| path.starts_with(root)) {
            continue;
        }
        let absolute = project_root.join(path.as_str());
        if absolute.exists() {
            std::fs::remove_dir_all(&absolute)
                .map_err(|source| LinkError::io(&absolute, source))?;
        }
        removed_roots.push(path);
        report.removed += 1;
    }

    let mut by_depth: BTreeMap<usize, Vec<(&NormalizedPath, &PackageId)>> = BTreeMap::new();
    for (path, id) in layout {
        by_depth
            .entry(nesting_depth(path))
            .or_default()
            .push((path, id));
    }

    // Every directory emptied during this run. The scan ran before any of it,
    // so a nested package it found intact is gone once a directory above it is
    // cleared, and has to be rebuilt rather than counted as unchanged.
    let mut cleared: BTreeSet<NormalizedPath> = removed_roots.into_iter().collect();
    let threads = parallel::workers();
    for level in by_depth.into_values() {
        let mut pending: Vec<(&NormalizedPath, &PackageId)> = Vec::new();
        for (path, id) in level {
            let intact = !is_cleared(path, &cleared)
                && actual.get(path).is_some_and(|marker| {
                    marker.name == id.name && marker.version == id.version.to_string()
                });
            if intact {
                report.unchanged += 1;
            } else {
                pending.push((path, id));
            }
        }
        if pending.is_empty() {
            continue;
        }

        for thread_report in materialize(project_root, &pending, fetched, cas, threads)? {
            report.absorb(thread_report);
        }
        cleared.extend(pending.into_iter().map(|(path, _)| path.clone()));
        fault::checkpoint(FAULT_BETWEEN_PACKAGES);
    }

    // Threads report in whichever order they finish.
    report.added_paths.sort();
    write_bin_directories(project_root, layout, fetched, cas, &mut report)?;
    Ok(report)
}

/// How many `node_modules` segments deep a placement sits.
///
/// The linker's one ordering rule: a package must be materialized before
/// anything nested inside it, because materializing a package clears its
/// directory first. Running a whole depth level at a time satisfies that on
/// purpose, which is what makes each level safe to parallelize. Counted by
/// segment rather than substring so a package named `x-node_modules` cannot
/// shift a level.
fn nesting_depth(path: &NormalizedPath) -> usize {
    path.segments()
        .filter(|segment| *segment == NODE_MODULES)
        .count()
}

/// Whether this placement, or any package directory above it, was emptied.
///
/// Walks the owning packages rather than testing every cleared path as a
/// prefix: on a cold install every package is cleared, and a prefix scan would
/// make deciding intactness quadratic in the size of the tree.
fn is_cleared(path: &NormalizedPath, cleared: &BTreeSet<NormalizedPath>) -> bool {
    std::iter::successors(Some(path.clone()), strip_last_package)
        .any(|directory| cleared.contains(&directory))
}

fn is_symlink(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_symlink())
}

/// Removes each symlink between the top-level `node_modules` and the package
/// directory at `relative`, so what is written next lands in this project.
///
/// A symlinked scope (`node_modules/@scope`) or a package's symlinked
/// `node_modules` leads into another tree, and writing a package through it
/// deletes and rewrites a directory there. Removing a symlink never touches
/// what it points at. The package directory itself is left to `materialize`,
/// whose `remove_dir_all` removes a symlink rather than following it.
fn unlink_symlinked_ancestors(
    project_root: &Path,
    relative: &NormalizedPath,
) -> Result<(), LinkError> {
    let segments: Vec<&str> = relative.segments().collect();
    let mut path = project_root.to_path_buf();
    for (index, segment) in segments
        .iter()
        .enumerate()
        .take(segments.len().saturating_sub(1))
    {
        path.push(segment);
        if index == 0 || !is_symlink(&path) {
            continue;
        }
        match std::fs::remove_file(&path) {
            // Another thread placing a package in the same scope got there first.
            Err(source) if source.kind() != std::io::ErrorKind::NotFound => {
                return Err(LinkError::io(&path, source));
            }
            _ => {}
        }
    }
    Ok(())
}

/// One package on its way into `node_modules`.
struct Placement<'a> {
    path: &'a NormalizedPath,
    directory: PathBuf,
    package: &'a FetchedPackage,
    files: Vec<(&'a NormalizedPath, &'a PackageFile)>,
    /// How many of its [`Share`]s are not linked yet. Whoever brings this to
    /// zero writes the marker.
    unlinked: AtomicUsize,
}

/// Some of one package's files, for one thread to link.
struct Share<'a> {
    of: &'a Placement<'a>,
    files: &'a [(&'a NormalizedPath, &'a PackageFile)],
}

/// The most files in a [`Share`]. Packages are wildly uneven: `next` is 9,700
/// of a Next.js app's 21,500 files, and the thread that had all of it was
/// still linking when the rest had nothing left to do.
const SHARE_FILES: usize = 256;

/// Writes each package's files, then its marker.
///
/// `packages` are all at one nesting depth, so none is inside another.
fn materialize(
    project_root: &Path,
    packages: &[(&NormalizedPath, &PackageId)],
    fetched: &Fetched,
    cas: &Cas,
    threads: usize,
) -> Result<Vec<LinkReport>, LinkError> {
    let placements: Vec<Placement<'_>> = parallel::each(
        packages,
        threads.min(packages.len()),
        Vec::new,
        |(path, id), placements| -> Result<(), LinkError> {
            let package = fetched
                .get(*id)
                .ok_or_else(|| LinkError::NotFetched { id: (*id).clone() })?;
            let directory = make_room(project_root, path, package)?;
            let files: Vec<_> = package.index.files.iter().collect();
            placements.push(Placement {
                path,
                directory,
                package,
                // A package with no files still has a marker to write.
                unlinked: AtomicUsize::new(files.len().div_ceil(SHARE_FILES).max(1)),
                files,
            });
            Ok(())
        },
    )?
    .into_iter()
    .flatten()
    .collect();

    let mut shares: Vec<Share<'_>> = placements
        .iter()
        .flat_map(|of| {
            let empty = of.files.is_empty().then_some(&of.files[..]);
            of.files
                .chunks(SHARE_FILES)
                .chain(empty)
                .map(move |files| Share { of, files })
        })
        .collect();
    // The largest first, so what is left at the end is small.
    shares.sort_by_key(|share| std::cmp::Reverse(share.files.len()));

    parallel::each(
        &shares,
        threads.min(shares.len()),
        LinkReport::default,
        |share, report| {
            link_files(share, cas, report)?;
            if share.of.unlinked.fetch_sub(1, Ordering::AcqRel) == 1 {
                write_marker(share.of)?;
                report.added += 1;
                report.added_paths.push(share.of.path.clone());
            }
            Ok(())
        },
    )
}

/// An empty package directory, with every directory its files need.
fn make_room(
    project_root: &Path,
    relative: &NormalizedPath,
    package: &FetchedPackage,
) -> Result<PathBuf, LinkError> {
    unlink_symlinked_ancestors(project_root, relative)?;
    let directory = project_root.join(relative.as_str());
    // Start from nothing: an interrupted previous attempt may have left a
    // partial tree here, and a package is cheap to rebuild.
    if directory.exists() {
        std::fs::remove_dir_all(&directory).map_err(|source| LinkError::io(&directory, source))?;
    }
    std::fs::create_dir_all(&directory).map_err(|source| LinkError::io(&directory, source))?;
    // Nothing is here but what this loop puts here, so each directory is made
    // once, and none is asked about. A package has a few directories and
    // thousands of files, and an install is tens of thousands of syscalls.
    let mut made: BTreeSet<&str> = BTreeSet::new();
    for path in package.index.files.keys() {
        make_directories_of(path.as_str(), &directory, &mut made)?;
    }
    Ok(directory)
}

fn link_files(share: &Share<'_>, cas: &Cas, report: &mut LinkReport) -> Result<(), LinkError> {
    for (position, (path, file)) in share.files.iter().enumerate() {
        let destination = share.of.directory.join(path.as_str());
        let copy = |mode| {
            cas.find(&file.hash, |source| {
                copy_with_mode(source, &destination, mode)
            })
        };

        if file.executable {
            // CAS objects are read-only and shared by inode, so a file that
            // needs its execute bit gets a private copy instead of a hardlink.
            copy(0o555)?;
            report.files_copied += 1;
        } else if report.hardlink_fallback.is_some() {
            // Already established that this filesystem cannot do it. Per
            // thread: each worker pays one failed `hard_link` to find out,
            // which is cheaper than an atomic read on every file to save them.
            copy(0o444)?;
            report.files_copied += 1;
        } else {
            match cas.find(&file.hash, |source| {
                std::fs::hard_link(source, &destination)
            }) {
                Ok(()) => report.files_linked += 1,
                Err(CasError::Io { source: error, .. }) => {
                    if let LinkFailure::Impossible(reason) = classify_link_failure(&error) {
                        report.hardlink_fallback = Some(reason);
                    }
                    copy(0o444)?;
                    report.files_copied += 1;
                }
                Err(error) => return Err(error.into()),
            }
        }

        if position == 0 {
            fault::checkpoint(FAULT_MID_LINK);
        }
    }
    Ok(())
}

/// Says the package at `placement` is complete.
///
/// Written in place and not synced. A marker a kill cut short has no whole
/// hash and one a power cut emptied has nothing, and [`read_marker`] takes
/// either for a package that was never finished, which is what it is.
fn write_marker(placement: &Placement<'_>) -> Result<(), LinkError> {
    let package = placement.package;
    let marker = format!(
        "{} {} {}\n",
        package.index.name, package.index.version, package.index_hash
    );
    let path = placement.directory.join(MARKER_FILE);
    std::fs::write(&path, marker).map_err(|source| LinkError::io(path, source))
}

/// Makes the directories `file` is in, below `package`, that aren't in `made`.
fn make_directories_of<'a>(
    file: &'a str,
    package: &Path,
    made: &mut BTreeSet<&'a str>,
) -> Result<(), LinkError> {
    let Some((parent, _)) = file.rsplit_once('/') else {
        return Ok(());
    };
    if made.contains(parent) {
        return Ok(());
    }
    make_directories_of(parent, package, made)?;
    let directory = package.join(parent);
    std::fs::create_dir(&directory).map_err(|source| LinkError::io(directory, source))?;
    made.insert(parent);
    Ok(())
}

fn copy_with_mode(source: &Path, destination: &Path, mode: u32) -> std::io::Result<()> {
    std::fs::copy(source, destination)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(destination, std::fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    let _ = mode;
    Ok(())
}

fn set_mode(path: &Path, mode: u32) -> Result<(), LinkError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
            .map_err(|source| LinkError::io(path, source))
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
        Ok(())
    }
}

/// The one place a symlink is created.
///
/// Native Windows (v2) needs a junction or a `.cmd` shim here instead, which is
/// why every caller goes through this function rather than reaching for
/// `std::os::unix::fs::symlink`.
fn symlink(target: &Path, link: &Path) -> Result<(), LinkError> {
    if link.exists() || std::fs::symlink_metadata(link).is_ok() {
        std::fs::remove_file(link).map_err(|source| LinkError::io(link, source))?;
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).map_err(|source| LinkError::io(link, source))
    }
    #[cfg(not(unix))]
    {
        let _ = target;
        Ok(())
    }
}

/// Rebuilds every `.bin` directory the layout implies.
///
/// `.bin` is derived state and tiny, so it is rebuilt rather than diffed. The
/// entries must be symlinks: a copied CLI script would resolve its own relative
/// `require`s against `.bin/`, and break.
fn write_bin_directories(
    project_root: &Path,
    layout: &Layout,
    fetched: &Fetched,
    cas: &Cas,
    report: &mut LinkReport,
) -> Result<(), LinkError> {
    let mut by_owner: BTreeMap<NormalizedPath, Vec<(&NormalizedPath, &PackageId)>> =
        BTreeMap::new();
    for (path, id) in layout {
        let Some(owner) = path.parent().and_then(|parent| {
            // `…/node_modules/<name>` and `…/node_modules/@scope/<name>`.
            if parent.file_name() == Some(NODE_MODULES) {
                Some(parent)
            } else {
                parent.parent()
            }
        }) else {
            continue;
        };
        by_owner.entry(owner).or_default().push((path, id));
    }

    // Which packages have commands at all, asked of every package at once:
    // it is a small file each, and nearly every answer is no.
    let ids: BTreeSet<&PackageId> = layout.values().collect();
    let ids: Vec<&PackageId> = ids.into_iter().collect();
    let bins: BTreeMap<&PackageId, BTreeMap<String, String>> = parallel::each(
        &ids,
        parallel::workers().min(ids.len()),
        Vec::new,
        |id, bins| -> Result<(), LinkError> {
            let Some(manifest_file) = fetched
                .get(*id)
                .and_then(|package| package.index.file("package.json"))
            else {
                return Ok(());
            };
            let bytes = cas.read(&manifest_file.hash)?;
            if let Ok(value) = serde_json::from_slice(&bytes) {
                let bin = Manifest::from_value(&value).bin;
                if !bin.is_empty() {
                    bins.push((*id, bin));
                }
            }
            Ok(())
        },
    )?
    .into_iter()
    .flatten()
    .collect();

    for (owner, packages) in by_owner {
        let bin_directory = project_root.join(owner.as_str()).join(BIN_DIR);
        if bin_directory.exists() {
            std::fs::remove_dir_all(&bin_directory)
                .map_err(|source| LinkError::io(&bin_directory, source))?;
        }

        for (path, id) in packages {
            for (command, target) in bins.get(id).into_iter().flatten() {
                // A command name is a filename, never a path.
                if command.is_empty()
                    || command.starts_with('.')
                    || command.contains('/')
                    || command.contains('\\')
                {
                    continue;
                }
                let relative_target = NormalizedPath::new(target);
                // A bin target is a file of its own package. One that climbs
                // out would be made executable and linked from `.bin`, and
                // making a file executable rewrites it.
                if relative_target.is_absolute() || relative_target.segments().next() == Some("..")
                {
                    continue;
                }
                let absolute_target = project_root
                    .join(path.as_str())
                    .join(relative_target.as_str());
                if !absolute_target.is_file() {
                    continue;
                }
                // npm marks bin targets executable regardless of the tarball's
                // mode, and plenty of packages rely on that.
                ensure_executable(&absolute_target, report)?;

                std::fs::create_dir_all(&bin_directory)
                    .map_err(|source| LinkError::io(&bin_directory, source))?;
                let link = bin_directory.join(command);
                let Some(from_bin) = path
                    .join(relative_target.as_str())
                    .relative_to(&owner.join(BIN_DIR))
                else {
                    continue;
                };
                symlink(Path::new(from_bin.as_str()), &link)?;
                report.bins += 1;
            }
        }
    }
    Ok(())
}

/// Makes a file executable, breaking the hardlink first so the CAS object and
/// every other package sharing that inode are unaffected.
fn ensure_executable(path: &Path, report: &mut LinkReport) -> Result<(), LinkError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let metadata = std::fs::metadata(path).map_err(|source| LinkError::io(path, source))?;
        if metadata.permissions().mode() & 0o111 != 0 {
            return Ok(());
        }
        let contents = std::fs::read(path).map_err(|source| LinkError::io(path, source))?;
        std::fs::remove_file(path).map_err(|source| LinkError::io(path, source))?;
        std::fs::write(path, contents).map_err(|source| LinkError::io(path, source))?;
        set_mode(path, 0o555)?;
        report.files_copied += 1;
    }
    #[cfg(not(unix))]
    {
        let _ = (path, report);
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Marker {
    name: String,
    version: String,
    index_hash: ContentHash,
}

/// Reads every `.opal-package` marker under the project's `node_modules`.
fn scan(project_root: &Path) -> Result<BTreeMap<NormalizedPath, Marker>, LinkError> {
    let mut found = BTreeMap::new();
    let mut queue = vec![project_root.join(NODE_MODULES)];

    while let Some(directory) = queue.pop() {
        // A package's own `node_modules` that is a symlink leads somewhere
        // else, as `npm link` makes one lead to another project. Only the
        // project's top-level `node_modules` may be one: that is where the
        // tree is, wherever the user put it.
        if directory != project_root.join(NODE_MODULES) && is_symlink(&directory) {
            continue;
        }
        let entries = match std::fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => continue,
            Err(source) => return Err(LinkError::io(&directory, source)),
        };
        for entry in entries {
            let entry = entry.map_err(|source| LinkError::io(&directory, source))?;
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            // `file_type` does not follow a symlink. A symlinked package or
            // scope is not one opal placed, and read as one, whatever it points
            // at would be this project's to remove.
            let is_directory = entry
                .file_type()
                .map_err(|source| LinkError::io(&path, source))?
                .is_dir();
            if !is_directory || name == BIN_DIR {
                continue;
            }
            // A scope directory holds packages, not a package.
            if name.starts_with('@') {
                queue.push(path);
                continue;
            }

            if let Some(marker) = read_marker(&path)?
                && let Ok(relative) = relative_to_root(project_root, &path)
            {
                found.insert(relative, marker);
            }
            queue.push(path.join(NODE_MODULES));
        }
    }
    Ok(found)
}

fn read_marker(package_directory: &Path) -> Result<Option<Marker>, LinkError> {
    let path = package_directory.join(MARKER_FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        // No marker means "not installed", whatever else is in the directory.
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(source) => return Err(LinkError::io(path, source)),
    };
    let mut fields = text.split_whitespace();
    let (Some(name), Some(version), Some(hash)) = (fields.next(), fields.next(), fields.next())
    else {
        return Ok(None);
    };
    Ok(ContentHash::parse_hex(hash).ok().map(|index_hash| Marker {
        name: name.to_string(),
        version: version.to_string(),
        index_hash,
    }))
}

/// Where a scanned directory sits under the project, as a layout key.
///
/// Every scanned path is built by joining onto `project_root`, so stripping it
/// is exact. Normalizing both and diffing them lexically is not: a root of `.`
/// keeps its one `.` segment while the joined path's normalizes away, so
/// `opal install --root .` keyed every package as `../node_modules/<name>`,
/// read the whole tree as stale, and removed those paths, which are outside
/// the project.
fn relative_to_root(project_root: &Path, path: &Path) -> Result<NormalizedPath, LinkError> {
    let relative = path
        .strip_prefix(project_root)
        .map_err(|_| LinkError::io(path, std::io::Error::other("outside the project root")))?;
    NormalizedPath::from_native(relative)
        .map_err(|error| LinkError::io(path, std::io::Error::other(error)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::integrity::{Algorithm, Integrity};
    use crate::manifest::DependencyClass;
    use crate::resolve::{RequirementRecord, ResolvedEdge, ResolvedPackage};
    use crate::semver::Version;

    fn package(
        name: &str,
        version: (u64, u64, u64),
        deps: &[(&str, (u64, u64, u64))],
    ) -> ResolvedPackage {
        let id = PackageId::new(name, Version::new(version.0, version.1, version.2));
        ResolvedPackage {
            id: id.clone(),
            tarball: format!("file:///fixture/{name}.tgz"),
            integrity: Integrity::of(Algorithm::Sha512, name.as_bytes()),
            dependencies: deps
                .iter()
                .map(|(name, version)| ResolvedEdge {
                    name: (*name).to_string(),
                    package: (*name).to_string(),
                    spec: "*".to_string(),
                    version: Version::new(version.0, version.1, version.2),
                    optional: false,
                })
                .collect(),
            os: Vec::new(),
            cpu: Vec::new(),
            libc: Some(Vec::new()),
        }
    }

    fn only_on(mut package: ResolvedPackage, os: &str) -> ResolvedPackage {
        package.os = vec![os.to_string()];
        package
    }

    fn resolution(roots: &[&str], packages: Vec<ResolvedPackage>) -> Resolution {
        classified_resolution(
            &roots
                .iter()
                .map(|name| (DependencyClass::Runtime, *name))
                .collect::<Vec<_>>(),
            packages,
        )
    }

    /// Roots that publish exactly one version, so there is nothing to choose.
    /// Ambiguity has to be spelled out with [`rooted_resolution`] — deriving it
    /// by version order is the bug these tests exist to catch, and a helper
    /// that does it quietly reintroduces it into every test written after.
    fn classified_resolution(
        roots: &[(DependencyClass, &str)],
        packages: Vec<ResolvedPackage>,
    ) -> Resolution {
        let roots: Vec<(DependencyClass, &str, Version)> = roots
            .iter()
            .map(|(class, name)| {
                let mut versions = packages
                    .iter()
                    .filter(|package| package.id.name == *name)
                    .map(|package| package.id.version.clone());
                let version = versions.next().expect("a root has to be resolved");
                assert!(
                    versions.next().is_none(),
                    "{name} publishes more than one version: name the root's own"
                );
                (*class, *name, version)
            })
            .collect();
        rooted_resolution(&roots, packages)
    }

    fn rooted_resolution(
        roots: &[(DependencyClass, &str, Version)],
        packages: Vec<ResolvedPackage>,
    ) -> Resolution {
        Resolution {
            requirements: roots
                .iter()
                .map(|(class, name, version)| RequirementRecord {
                    class: *class,
                    name: (*name).to_string(),
                    package: (*name).to_string(),
                    spec: "*".to_string(),
                    version: Some(version.clone()),
                })
                .collect(),
            packages: packages
                .into_iter()
                .map(|package| (package.id.clone(), package))
                .collect(),
            skipped: Vec::new(),
        }
    }

    fn linux() -> PlanOptions {
        PlanOptions {
            platform: Platform::new("linux", "x64"),
            include_development: true,
        }
    }

    fn layout_of(resolution: &Resolution) -> Layout {
        plan(resolution, &linux()).layout
    }

    fn paths(layout: &Layout) -> Vec<String> {
        layout
            .iter()
            .map(|(path, id)| format!("{path} = {id}"))
            .collect()
    }

    #[test]
    fn test_hoists_a_simple_tree_flat() {
        let layout = layout_of(&resolution(
            &["a"],
            vec![
                package("a", (1, 0, 0), &[("b", (1, 0, 0))]),
                package("b", (1, 0, 0), &[]),
            ],
        ));
        assert_eq!(
            paths(&layout),
            vec![
                "node_modules/a = a@1.0.0".to_string(),
                "node_modules/b = b@1.0.0".to_string(),
            ]
        );
    }

    #[test]
    fn test_conflicting_versions_nest_under_the_dependent() {
        let layout = layout_of(&resolution(
            &["a", "b"],
            vec![
                package("a", (1, 0, 0), &[("shared", (1, 0, 0))]),
                package("b", (1, 0, 0), &[("shared", (2, 0, 0))]),
                package("shared", (1, 0, 0), &[]),
                package("shared", (2, 0, 0), &[]),
            ],
        ));
        // One of them wins the hoisted slot; the other nests. Which one is
        // decided by sorted order, so it is stable across runs.
        assert!(layout.contains_key(&NormalizedPath::new("node_modules/shared")));
        assert!(
            layout.contains_key(&NormalizedPath::new("node_modules/b/node_modules/shared"))
                || layout.contains_key(&NormalizedPath::new("node_modules/a/node_modules/shared"))
        );
        assert_eq!(layout.len(), 4);
    }

    #[test]
    fn test_dependency_cycles_terminate() {
        let layout = layout_of(&resolution(
            &["a"],
            vec![
                package("a", (1, 0, 0), &[("b", (1, 0, 0))]),
                package("b", (1, 0, 0), &[("a", (1, 0, 0))]),
            ],
        ));
        assert_eq!(layout.len(), 2);
    }

    #[test]
    fn test_plan_is_deterministic() {
        let build = || {
            layout_of(&resolution(
                &["a", "b"],
                vec![
                    package("a", (1, 0, 0), &[("shared", (1, 0, 0)), ("x", (1, 0, 0))]),
                    package("b", (1, 0, 0), &[("shared", (2, 0, 0))]),
                    package("shared", (1, 0, 0), &[]),
                    package("shared", (2, 0, 0), &[]),
                    package("x", (1, 0, 0), &[]),
                ],
            ))
        };
        assert_eq!(paths(&build()), paths(&build()));
    }

    #[test]
    fn test_scoped_packages_keep_their_scope_directory() {
        let layout = layout_of(&resolution(
            &["@scope/a"],
            vec![package("@scope/a", (1, 0, 0), &[])],
        ));
        assert_eq!(
            paths(&layout),
            vec!["node_modules/@scope/a = @scope/a@1.0.0".to_string()]
        );
    }

    #[test]
    fn test_a_root_keeps_its_own_version_when_a_dependency_wants_a_higher_one() {
        // The project asks for shared@1, `b` asks for shared@2. Deriving the
        // root from version order picks 2.0.0 and never places 1.0.0 at all.
        let layout = layout_of(&rooted_resolution(
            &[
                (DependencyClass::Runtime, "shared", Version::new(1, 0, 0)),
                (DependencyClass::Runtime, "b", Version::new(1, 0, 0)),
            ],
            vec![
                package("shared", (1, 0, 0), &[]),
                package("shared", (2, 0, 0), &[]),
                package("b", (1, 0, 0), &[("shared", (2, 0, 0))]),
            ],
        ));
        assert_eq!(
            layout.get(&NormalizedPath::new("node_modules/shared")),
            Some(&PackageId::new("shared", Version::new(1, 0, 0)))
        );
        assert_eq!(
            layout.get(&NormalizedPath::new("node_modules/b/node_modules/shared")),
            Some(&PackageId::new("shared", Version::new(2, 0, 0)))
        );
    }

    #[test]
    fn test_a_required_package_this_host_cannot_run_is_rejected_not_skipped() {
        // npm's EBADPLATFORM: nothing declared this optional, so a tree
        // without it is not a tree that works.
        let plan = plan(
            &resolution(
                &["a", "native"],
                vec![
                    package("a", (1, 0, 0), &[]),
                    only_on(
                        package("native", (1, 0, 0), &[("helper", (1, 0, 0))]),
                        "darwin",
                    ),
                    package("helper", (1, 0, 0), &[]),
                ],
            ),
            &linux(),
        );
        assert_eq!(paths(&plan.layout), vec!["node_modules/a = a@1.0.0"]);
        assert!(plan.platform_skipped.is_empty());
        assert_eq!(plan.platform_rejected.len(), 1);
        assert_eq!(
            plan.platform_rejected[0].1,
            "requires os darwin (host is linux)"
        );
    }

    #[test]
    fn test_an_optional_package_this_host_cannot_run_is_skipped_with_its_subtree() {
        let plan = plan(
            &classified_resolution(
                &[
                    (DependencyClass::Runtime, "a"),
                    (DependencyClass::Optional, "native"),
                ],
                vec![
                    package("a", (1, 0, 0), &[]),
                    only_on(
                        package("native", (1, 0, 0), &[("helper", (1, 0, 0))]),
                        "darwin",
                    ),
                    package("helper", (1, 0, 0), &[]),
                ],
            ),
            &linux(),
        );
        assert_eq!(paths(&plan.layout), vec!["node_modules/a = a@1.0.0"]);
        assert!(plan.platform_rejected.is_empty());
        assert_eq!(plan.platform_skipped.len(), 1);
    }

    #[test]
    fn test_an_alias_is_placed_under_the_name_that_required_it() {
        // `@isaacs/cliui` takes string-width@^5 and string-width-cjs, an alias
        // for string-width@^4, so both majors sit in the tree under different
        // names and neither displaces the other.
        let mut dependent = package("cliui", (1, 0, 0), &[]);
        dependent.dependencies = vec![
            ResolvedEdge {
                name: "string-width".to_string(),
                package: "string-width".to_string(),
                spec: "^5.0.0".to_string(),
                version: Version::new(5, 1, 2),
                optional: false,
            },
            ResolvedEdge {
                name: "string-width-cjs".to_string(),
                package: "string-width".to_string(),
                spec: "npm:string-width@^4.2.0".to_string(),
                version: Version::new(4, 2, 3),
                optional: false,
            },
        ];
        let layout = layout_of(&resolution(
            &["cliui"],
            vec![
                dependent,
                package("string-width", (5, 1, 2), &[]),
                package("string-width", (4, 2, 3), &[]),
            ],
        ));

        assert_eq!(
            layout.get(&NormalizedPath::new("node_modules/string-width")),
            Some(&PackageId::new("string-width", Version::new(5, 1, 2)))
        );
        assert_eq!(
            layout.get(&NormalizedPath::new("node_modules/string-width-cjs")),
            Some(&PackageId::new("string-width", Version::new(4, 2, 3))),
            "the alias is a directory name, not a different package"
        );
    }

    #[test]
    fn test_the_same_package_is_placed_for_a_host_that_can_run_it() {
        let resolution = resolution(
            &["native"],
            vec![only_on(package("native", (1, 0, 0), &[]), "darwin")],
        );
        let plan = plan(
            &resolution,
            &PlanOptions {
                platform: Platform::new("darwin", "arm64"),
                include_development: true,
            },
        );
        assert_eq!(
            paths(&plan.layout),
            vec!["node_modules/native = native@1.0.0"]
        );
        assert!(plan.platform_skipped.is_empty());
    }

    #[test]
    fn test_a_production_plan_drops_dev_roots_but_keeps_shared_packages() {
        let resolution = classified_resolution(
            &[
                (DependencyClass::Runtime, "a"),
                (DependencyClass::Development, "tool"),
            ],
            vec![
                package("a", (1, 0, 0), &[("shared", (1, 0, 0))]),
                package("tool", (1, 0, 0), &[("shared", (1, 0, 0))]),
                package("shared", (1, 0, 0), &[]),
            ],
        );
        let production = plan(
            &resolution,
            &PlanOptions {
                include_development: false,
                ..linux()
            },
        );
        assert_eq!(
            paths(&production.layout),
            vec![
                "node_modules/a = a@1.0.0",
                "node_modules/shared = shared@1.0.0"
            ]
        );
        assert_eq!(plan(&resolution, &linux()).layout.len(), 3);
    }

    #[test]
    fn test_a_cross_device_failure_is_terminal_and_anything_else_is_not() {
        // A cross-device mount cannot be conjured in a test, so the classifier
        // is exercised directly on the errno the kernel would report.
        let exdev = std::io::Error::from_raw_os_error(libc::EXDEV);
        let LinkFailure::Impossible(reason) = classify_link_failure(&exdev) else {
            panic!("a cross-device link can never succeed");
        };
        // Printed as the install's warning, so it has to read as one sentence.
        assert_eq!(
            reason,
            "the store and this project are on different filesystems, so every file was copied \
             instead of hardlinked"
        );
        assert!(!reason.contains("  "));

        let too_many_links = std::io::Error::from_raw_os_error(libc::EMLINK);
        assert!(matches!(
            classify_link_failure(&too_many_links),
            LinkFailure::ThisFile
        ));

        // No errno at all: a synthesized error, not something to give up over.
        let synthetic = std::io::Error::other("no errno");
        assert!(matches!(
            classify_link_failure(&synthetic),
            LinkFailure::ThisFile
        ));
    }

    #[test]
    fn test_nesting_depth_counts_node_modules_segments_not_substrings() {
        let depth = |path: &str| nesting_depth(&NormalizedPath::new(path));
        assert_eq!(depth("node_modules/a"), 1);
        assert_eq!(depth("node_modules/@scope/a"), 1);
        assert_eq!(depth("node_modules/a/node_modules/@scope/b"), 2);
        assert_eq!(depth("node_modules/x-node_modules/node_modules/b"), 2);
    }

    #[test]
    fn test_a_cleared_directory_takes_everything_nested_under_it() {
        let cleared: BTreeSet<NormalizedPath> = [NormalizedPath::new("node_modules/@scope/a")]
            .into_iter()
            .collect();
        let under = |path: &str| is_cleared(&NormalizedPath::new(path), &cleared);

        assert!(under("node_modules/@scope/a"));
        assert!(under("node_modules/@scope/a/node_modules/b"));
        assert!(under("node_modules/@scope/a/node_modules/b/node_modules/c"));
        assert!(!under("node_modules/@scope/ab"));
        assert!(!under("node_modules/b/node_modules/@scope/a"));
    }

    #[test]
    fn test_a_relative_project_root_keys_packages_inside_the_project() {
        for root in [".", "./", "app", "/abs/app"] {
            let root = Path::new(root);
            let scanned = root.join(NODE_MODULES).join("@scope").join("a");
            assert_eq!(
                relative_to_root(root, &scanned).expect("under the root"),
                NormalizedPath::new("node_modules/@scope/a"),
                "root {}",
                root.display()
            );
        }
    }

    #[test]
    fn test_owning_directories_walk_up_through_nesting() {
        let owner = NormalizedPath::new("node_modules/a/node_modules/b");
        let chain: Vec<String> = owning_directories(&owner)
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            chain,
            vec![
                ".".to_string(),
                "node_modules/a".to_string(),
                "node_modules/a/node_modules/b".to_string(),
            ]
        );
    }

    #[test]
    fn test_a_package_directory_is_node_modules_then_a_name_at_every_level() {
        for path in [
            "node_modules/a",
            "./node_modules/a",
            "node_modules/@scope/a",
            "node_modules/a/node_modules/b",
            "node_modules/@scope/a/node_modules/@other/b",
        ] {
            assert!(
                ensure_package_directory(&NormalizedPath::new(path)).is_ok(),
                "{path}"
            );
        }
    }

    #[test]
    fn test_a_path_that_leaves_node_modules_is_not_a_package_directory() {
        for path in [
            ".",
            "node_modules",
            "../victim",
            "node_modules/../../victim",
            "/tmp/victim",
            "node_modules/.bin",
            "node_modules/@scope",
            "node_modules/a/lib",
            "node_modules/a/node_modules",
            "node_modules/a/node_modules/../../../victim",
            "src/node_modules/a",
        ] {
            let error = ensure_package_directory(&NormalizedPath::new(path))
                .expect_err(&format!("{path} must be refused"));
            assert!(
                matches!(error, LinkError::OutsideNodeModules { .. }),
                "{path}: {error}"
            );
        }
    }

    #[test]
    fn test_reconcile_refuses_a_layout_outside_node_modules_before_touching_the_disk() {
        let directory = tempfile::tempdir().expect("temp dir");
        let project = directory.path().join("project");
        let victim = directory.path().join("victim");
        std::fs::create_dir_all(&project).expect("project");
        std::fs::create_dir_all(&victim).expect("victim");
        std::fs::write(victim.join("keep.txt"), "precious").expect("keep");
        let cas = Cas::open(directory.path().join("cas")).expect("cas");

        let mut layout = Layout::new();
        layout.insert(
            NormalizedPath::new("./node_modules/../../victim"),
            PackageId::new("a", Version::new(1, 0, 0)),
        );
        let error = reconcile(&project, &layout, &Fetched::new(), &cas)
            .expect_err("a layout outside node_modules must be refused");

        assert!(
            matches!(error, LinkError::OutsideNodeModules { .. }),
            "{error}"
        );
        assert_eq!(
            std::fs::read_to_string(victim.join("keep.txt")).expect("keep"),
            "precious"
        );
        assert!(!project.join("node_modules").exists());
    }
}
