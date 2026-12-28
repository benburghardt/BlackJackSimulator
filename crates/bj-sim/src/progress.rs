//! How far a run has got, for whoever shows it. [FR-RUN-020]

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

/// Rounds played so far, which another thread can read while the run goes on.
/// Each worker writes to a counter of its own, so that counting costs a plain
/// store per round.
#[derive(Default)]
pub struct Progress {
    workers: OnceLock<Box<[Worker]>>,
}

/// On a cache line of its own.
#[derive(Default)]
#[repr(align(64))]
struct Worker(AtomicU64);

impl Progress {
    /// Rounds of the configured number that are done. A session that ends early
    /// counts in full, because its remaining rounds are never played. [FR-BET-006]
    pub fn rounds(&self) -> u64 {
        self.workers.get().map_or(0, |w| w.iter().map(|w| w.0.load(Ordering::Relaxed)).sum())
    }

    pub(crate) fn start(&self, workers: usize) {
        self.workers.get_or_init(|| (0..workers).map(|_| Worker::default()).collect());
    }

    /// For the chunk that `worker` starts now.
    pub(crate) fn chunk(&self, worker: usize) -> ChunkProgress<'_> {
        let counter = &self.workers.get().expect("started")[worker].0;
        ChunkProgress { counter, before: counter.load(Ordering::Relaxed) }
    }
}

/// The counter of the worker playing a chunk, and what it held before.
#[derive(Clone, Copy)]
pub(crate) struct ChunkProgress<'a> {
    counter: &'a AtomicU64,
    before: u64,
}

impl ChunkProgress<'_> {
    #[inline]
    pub(crate) fn set(self, rounds_of_chunk: u64) {
        self.counter.store(self.before + rounds_of_chunk, Ordering::Relaxed);
    }
}
