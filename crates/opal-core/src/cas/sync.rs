//! Getting a batch's files to the disk with as few waits as the platform allows.
//!
//! On Linux that is `syncfs`, one call for everything written to the
//! filesystem so far. Callers that arrive while one is running share the next:
//! it starts after they asked, so it covers what they wrote. However many
//! packages an install stores at once, there is one sync running and at most
//! one waiting to.
//!
//! macOS has no such call. Its `fsync` hands a file to the drive without
//! asking the drive to write it out, and `F_FULLFSYNC` asks for everything
//! handed over so far; so each file gets the first as it is written, and a
//! batch gets one of the second.

use std::fs::File;
use std::io;
use std::path::Path;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

#[derive(Debug)]
pub struct Syncer {
    /// The store's `tmp/`, opened before anything is written there. A write
    /// the disk refuses is reported to each handle that was open by then; one
    /// opened afterwards can find another process has been told, and is not.
    dir: File,
    state: Mutex<State>,
    finished: Condvar,
}

#[derive(Debug, Default)]
struct State {
    /// Syncs begun and completed, counted from one. One runs at a time.
    begun: u64,
    completed: u64,
    running: bool,
    /// The first failure, kept for good: the kernel reports a lost write once,
    /// so a later sync succeeding says nothing about the bytes it lost.
    failed: Option<(io::ErrorKind, String)>,
}

impl Syncer {
    pub fn open(dir: &Path) -> io::Result<Self> {
        Ok(Self {
            dir: File::open(dir)?,
            state: Mutex::default(),
            finished: Condvar::new(),
        })
    }

    /// Returns once `files`, all written since the store was opened, are on
    /// the disk.
    pub fn sync<'a>(&self, files: impl Iterator<Item = &'a Path>) -> io::Result<()> {
        match files.last() {
            Some(last) => self.shared(|| flush(&self.dir, last)),
            None => Ok(()),
        }
    }

    /// Runs `sync`, or waits for a run of it that began after this call.
    fn shared(&self, sync: impl Fn() -> io::Result<()>) -> io::Result<()> {
        let mut state = self.lock();
        let wanted = state.begun + 1;
        while state.completed < wanted {
            if let Some((kind, message)) = &state.failed {
                return Err(io::Error::new(*kind, message.clone()));
            }
            if state.running {
                state = self
                    .finished
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
                continue;
            }
            state.running = true;
            state.begun += 1;
            let this = state.begun;
            drop(state);
            let outcome = sync();
            state = self.lock();
            state.running = false;
            match outcome {
                Ok(()) => state.completed = this,
                Err(error) => state.failed = Some((error.kind(), error.to_string())),
            }
            self.finished.notify_all();
        }
        Ok(())
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Called on each file when its bytes are in, before it is closed.
#[cfg(target_os = "macos")]
pub fn written(file: &File) -> io::Result<()> {
    use std::os::fd::AsRawFd as _;
    // SAFETY: the descriptor is open for as long as `file` is borrowed.
    check(unsafe { libc::fsync(file.as_raw_fd()) })
}

#[cfg(not(target_os = "macos"))]
pub fn written(_file: &File) -> io::Result<()> {
    Ok(())
}

#[cfg(target_os = "linux")]
fn flush(dir: &File, _last: &Path) -> io::Result<()> {
    use std::os::fd::AsRawFd as _;
    // SAFETY: the descriptor is open for as long as `dir` is borrowed.
    check(unsafe { libc::syncfs(dir.as_raw_fd()) })
}

/// `sync_all` is `F_FULLFSYNC` on macOS.
#[cfg(not(target_os = "linux"))]
fn flush(_dir: &File, last: &Path) -> io::Result<()> {
    File::open(last)?.sync_all()
}

#[cfg(unix)]
fn check(status: libc::c_int) -> io::Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    fn syncer() -> (tempfile::TempDir, Syncer) {
        let dir = tempfile::tempdir().unwrap();
        let syncer = Syncer::open(dir.path()).unwrap();
        (dir, syncer)
    }

    /// The whole point: what a caller wrote before asking is covered by a sync
    /// that began after it asked, never by one already under way.
    #[test]
    fn test_a_caller_waits_for_a_sync_that_began_after_it_asked() {
        let (_dir, syncer) = syncer();
        let written = AtomicUsize::new(0);
        let durable = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    for _ in 0..50 {
                        let mine = written.fetch_add(1, Ordering::SeqCst) + 1;
                        syncer
                            .shared(|| {
                                let upto = written.load(Ordering::SeqCst);
                                std::thread::sleep(Duration::from_micros(200));
                                durable.fetch_max(upto, Ordering::SeqCst);
                                Ok(())
                            })
                            .unwrap();
                        assert!(durable.load(Ordering::SeqCst) >= mine);
                    }
                });
            }
        });
    }

    #[test]
    fn test_callers_arriving_during_a_sync_share_the_next_one() {
        let (_dir, syncer) = syncer();
        let runs = AtomicUsize::new(0);
        let everyone = Barrier::new(17);
        std::thread::scope(|scope| {
            for _ in 0..16 {
                scope.spawn(|| {
                    everyone.wait();
                    syncer
                        .shared(|| {
                            runs.fetch_add(1, Ordering::SeqCst);
                            std::thread::sleep(Duration::from_millis(100));
                            Ok(())
                        })
                        .unwrap();
                });
            }
            everyone.wait();
        });
        let runs = runs.into_inner();
        assert!((1..=3).contains(&runs), "{runs} syncs for 16 callers");
    }

    #[test]
    fn test_a_failed_sync_fails_every_later_one() {
        let (_dir, syncer) = syncer();
        let lost = || Err(io::Error::new(io::ErrorKind::StorageFull, "disk full"));
        assert_eq!(
            syncer.shared(lost).unwrap_err().kind(),
            io::ErrorKind::StorageFull
        );
        let error = syncer.shared(|| Ok(())).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::StorageFull);
        assert!(error.to_string().contains("disk full"));
    }

    #[test]
    fn test_a_real_sync_succeeds_and_no_files_need_none() {
        let (dir, syncer) = syncer();
        let file = dir.path().join("f");
        std::fs::write(&file, b"bytes").unwrap();
        syncer.sync([file.as_path()].into_iter()).unwrap();
        syncer.sync(std::iter::empty()).unwrap();
    }
}
