//! Running independent work on several threads, and nothing more.
//!
//! Every parallel path in this crate has the same shape: a slice of items
//! that do not depend on each other, a closure that may fail, and a per-thread
//! accumulator merged at the end. This is that, in `std`, rather than a
//! scheduler dependency for a loop.
//!
//! Ordering is *not* preserved and must not be relied on. The linker's
//! ordering requirement is handled by its caller, which runs one depth level
//! at a time — a rule that lives there because it is about `node_modules`, not
//! about threads.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

/// How many threads to use for filesystem work.
///
/// Filesystem work is syscall-bound, so this is not a CPU count question — the
/// useful number is "how many requests the kernel will overlap". Capped
/// because past a point the queue depth stops helping and context switching
/// starts costing.
pub fn workers() -> usize {
    std::thread::available_parallelism()
        .map(|count| count.get().clamp(1, 16))
        .unwrap_or(4)
}

/// How many registry requests to have in flight at once.
///
/// Waiting on a round trip is not CPU work, so this deliberately ignores the
/// core count: a two-core CI runner gains as much from overlapping requests as
/// a workstation does. It is also what bounds a cold install on a slow round
/// trip: most packages are small enough that asking for one takes longer than
/// receiving it. 64 is what bun and pnpm use at most, so it is a load the
/// registry already sees from one client.
///
/// These are connections, and not packages being unpacked: see [`Gate`].
pub const REQUESTS: usize = 64;

/// Lets a set number of threads through at a time.
///
/// For the part of a fetch that is work and not waiting. Unpacking and hashing
/// a package on every one of [`REQUESTS`] threads at once would only have them
/// take turns on the cores, each holding its buffers.
#[derive(Debug)]
pub struct Gate {
    free: Mutex<usize>,
    freed: Condvar,
}

/// A place inside a [`Gate`], given up when dropped.
pub struct Pass<'a>(&'a Gate);

impl Gate {
    pub fn new(places: usize) -> Self {
        Self {
            free: Mutex::new(places.max(1)),
            freed: Condvar::new(),
        }
    }

    /// Waits for a place.
    pub fn enter(&self) -> Pass<'_> {
        let mut free = self.free.lock().unwrap_or_else(PoisonError::into_inner);
        while *free == 0 {
            free = self
                .freed
                .wait(free)
                .unwrap_or_else(PoisonError::into_inner);
        }
        *free -= 1;
        Pass(self)
    }
}

impl Drop for Pass<'_> {
    fn drop(&mut self) {
        *self.0.free.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        self.0.freed.notify_one();
    }
}

/// The queue for a set number of requests, in which some go first.
///
/// An install asks the registry for metadata and for packages at once, and
/// what one can use up the other waits for. Metadata goes first: it is small,
/// and it is what says which packages to ask for next.
#[derive(Debug)]
pub struct Line {
    places: Mutex<Places>,
    freed_first: Condvar,
    freed: Condvar,
}

#[derive(Debug)]
struct Places {
    free: usize,
    /// How many are waiting that go first.
    first: usize,
}

/// A place in a [`Line`], given up when dropped.
pub struct Place<'a>(&'a Line);

impl Line {
    pub fn new(places: usize) -> Self {
        Self {
            places: Mutex::new(Places {
                free: places.max(1),
                first: 0,
            }),
            freed_first: Condvar::new(),
            freed: Condvar::new(),
        }
    }

    fn places(&self) -> MutexGuard<'_, Places> {
        self.places.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits for a place, ahead of everyone in [`Self::enter`].
    pub fn enter_first(&self) -> Place<'_> {
        let mut places = self.places();
        places.first += 1;
        let mut places = self
            .freed_first
            .wait_while(places, |places| places.free == 0)
            .unwrap_or_else(PoisonError::into_inner);
        places.first -= 1;
        places.free -= 1;
        self.pass_on(&places);
        Place(self)
    }

    /// Waits for a place nobody in [`Self::enter_first`] is waiting for.
    pub fn enter(&self) -> Place<'_> {
        let mut places = self
            .freed
            .wait_while(self.places(), |places| places.free <= places.first)
            .unwrap_or_else(PoisonError::into_inner);
        places.free -= 1;
        self.pass_on(&places);
        Place(self)
    }

    /// Wakes whoever a free place is for. One at a time: each passes the rest
    /// on, so a place freed while another was being taken isn't forgotten.
    fn pass_on(&self, places: &Places) {
        if places.free == 0 {
            return;
        }
        if places.first > 0 {
            self.freed_first.notify_one();
        }
        if places.free > places.first {
            self.freed.notify_one();
        }
    }
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        let mut places = self.0.places();
        places.free += 1;
        self.0.pass_on(&places);
    }
}

/// Applies `work` to every item, on `threads` threads, folding into `T`.
///
/// The first error wins and the rest of the work is abandoned; a partially
/// applied batch is safe here because every operation underneath is
/// idempotent, which is the same property that lets a killed install converge
/// by re-running.
pub fn each<Item, T, E, W, F>(items: &[Item], threads: usize, seed: F, work: W) -> Result<Vec<T>, E>
where
    Item: Sync,
    T: Send,
    E: Send,
    W: Fn(&Item, &mut T) -> Result<(), E> + Sync,
    F: Fn() -> T + Sync,
{
    let next = AtomicUsize::new(0);
    let failure: Mutex<Option<E>> = Mutex::new(None);
    let mut folded = Vec::new();

    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads.max(1))
            .map(|_| {
                scope.spawn(|| {
                    let mut accumulator = seed();
                    loop {
                        if failure.lock().is_ok_and(|held| held.is_some()) {
                            break;
                        }
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(item) = items.get(index) else { break };
                        if let Err(error) = work(item, &mut accumulator) {
                            if let Ok(mut held) = failure.lock() {
                                held.get_or_insert(error);
                            }
                            break;
                        }
                    }
                    accumulator
                })
            })
            .collect();

        for handle in handles {
            // A worker panicking is a bug in the closure, not a condition to
            // model: let it propagate rather than inventing an error for it.
            folded.push(handle.join().expect("a worker panicked"));
        }
    });

    match failure.into_inner().ok().flatten() {
        Some(error) => Err(error),
        None => Ok(folded),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_every_item_is_visited_exactly_once() {
        let items: Vec<usize> = (0..1000).collect();
        let counts = each(&items, 8, Vec::new, |item, seen: &mut Vec<usize>| {
            seen.push(*item);
            Ok::<(), ()>(())
        })
        .unwrap();

        let mut all: Vec<usize> = counts.into_iter().flatten().collect();
        all.sort_unstable();
        assert_eq!(all, items);
    }

    #[test]
    fn test_the_first_error_is_returned_and_the_rest_abandoned() {
        let items: Vec<usize> = (0..1000).collect();
        let outcome = each(
            &items,
            8,
            || (),
            |item, ()| {
                if *item == 500 { Err("boom") } else { Ok(()) }
            },
        );
        assert_eq!(outcome.err(), Some("boom"));
    }

    #[test]
    fn test_a_gate_holds_back_all_but_its_places() {
        let gate = Gate::new(3);
        let (inside, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let items: Vec<usize> = (0..200).collect();
        each(
            &items,
            32,
            || (),
            |_, ()| {
                let _pass = gate.enter();
                most.fetch_max(inside.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                std::thread::yield_now();
                inside.fetch_sub(1, Ordering::SeqCst);
                Ok::<(), ()>(())
            },
        )
        .unwrap();
        assert!((1..=3).contains(&most.into_inner()));
        assert_eq!(inside.into_inner(), 0);
    }

    /// Every place is used, none twice, and everyone gets one: a wake-up lost
    /// between the two kinds would hang this.
    #[test]
    fn test_a_line_has_only_its_places_and_forgets_nobody() {
        let line = Line::new(3);
        let (inside, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let items: Vec<usize> = (0..2000).collect();
        each(
            &items,
            32,
            || (),
            |item, ()| {
                let _place = if item % 3 == 0 {
                    line.enter_first()
                } else {
                    line.enter()
                };
                most.fetch_max(inside.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                std::thread::yield_now();
                inside.fetch_sub(1, Ordering::SeqCst);
                Ok::<(), ()>(())
            },
        )
        .unwrap();
        assert!((1..=3).contains(&most.into_inner()));
    }

    #[test]
    fn test_who_goes_first_in_a_line_goes_first() {
        let line = Line::new(1);
        let order = Mutex::new(Vec::new());
        let held = line.enter();
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    let _place = line.enter();
                    order.lock().unwrap().push("rest");
                });
            }
            for _ in 0..4 {
                scope.spawn(|| {
                    let _place = line.enter_first();
                    order.lock().unwrap().push("first");
                });
            }
            while line.places().first < 4 {
                std::thread::yield_now();
            }
            drop(held);
        });
        let order = order.into_inner().unwrap();
        assert_eq!(order[..4], ["first"; 4]);
        assert_eq!(order[4..], ["rest"; 4]);
    }

    #[test]
    fn test_one_thread_is_a_plain_loop() {
        let items: Vec<usize> = (0..10).collect();
        let folded = each(
            &items,
            1,
            || 0usize,
            |item, sum: &mut usize| {
                *sum += item;
                Ok::<(), ()>(())
            },
        )
        .unwrap();
        assert_eq!(folded, vec![45]);
    }

    #[test]
    fn test_an_empty_batch_does_no_work() {
        let items: Vec<usize> = Vec::new();
        let folded = each(&items, 8, || 0usize, |_, _| Ok::<(), ()>(())).unwrap();
        assert_eq!(folded.len(), 8);
        assert!(folded.iter().all(|count| *count == 0));
    }
}
