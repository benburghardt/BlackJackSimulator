use rand::SeedableRng;
use rand_xoshiro::Xoshiro256PlusPlus;

use bj_strategy::SeatRng;

/// SplitMix64 finalizer — deterministic hash for seed derivation. [FR-RUN-003]
#[inline]
pub fn splitmix64(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9e3779b97f4a7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
    z ^ (z >> 31)
}

/// Which way chunk seeds are derived. Every manifest holds it; one that does not
/// is from before ADR-0014, which counts as 1. Raise it when a seed starts to give
/// other cards, so that older runs are refused instead of replayed wrongly.
/// [FR-IO-005]
pub const CHUNK_SEEDING: u32 = 2;

/// Derive a per-chunk seed from the master seed and chunk index. The master seed
/// is hashed before the index is added, so that runs with nearby seeds share no
/// chunks. [FR-RUN-003]
#[inline]
pub fn derive_chunk_seed(master_seed: u64, chunk_idx: u64) -> u64 {
    splitmix64(splitmix64(master_seed).wrapping_add(chunk_idx))
}

/// The random streams of a chunk: one for the shoe, and one per seat for its
/// strategy's own choices. [FR-RUN-003]
pub fn chunk_rngs(chunk_seed: u64, num_seats: usize) -> (Xoshiro256PlusPlus, Vec<SeatRng>) {
    let seat = |i: usize| SeatRng::seed_from_u64(splitmix64(chunk_seed.wrapping_add(i as u64 + 1)));
    (Xoshiro256PlusPlus::seed_from_u64(chunk_seed), (0..num_seats).map(seat).collect())
}

/// Derive the master seed for one sweep point. [FR-RUN-010]
///
/// `config_id` 0 returns `master_seed` unchanged, so a run without a sweep
/// (always point 0) keeps the seed stream it had before sweeps existed.
#[inline]
pub fn derive_point_seed(master_seed: u64, config_id: u32) -> u64 {
    if config_id == 0 {
        master_seed
    } else {
        splitmix64(master_seed ^ splitmix64(0x5EED_0000_0000_0000 | config_id as u64))
    }
}

/// Folds the rows of a run are divided into. [FR-IO-020]
pub const NUM_FOLDS: u8 = 10;

/// The fold of one shoe or, with a bankroll, session of a chunk: `unit` is its
/// number. No cards are in two folds of a run, or in two runs with different
/// seeds. Two runs with one seed can deal the same cards in different folds,
/// because sessions end at different shoes. [FR-IO-020]
pub fn fold(chunk_seed: u64, unit: u32) -> u8 {
    let hash = splitmix64(splitmix64(chunk_seed ^ 0xF01D_0000_0000_0000).wrapping_add(unit as u64));
    (hash % NUM_FOLDS as u64) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::RngCore;

    #[test]
    fn point_seed_zero_is_master() {
        assert_eq!(derive_point_seed(42, 0), 42);
    }

    #[test]
    fn point_seeds_distinct() {
        let s: Vec<u64> = (0..50).map(|id| derive_point_seed(42, id)).collect();
        for i in 0..s.len() {
            for j in (i + 1)..s.len() {
                assert_ne!(s[i], s[j], "points {i} and {j} share a seed");
            }
        }
    }

    #[test]
    fn splitmix64_known_vectors() {
        // Known test vector: splitmix64(0) should produce a deterministic value.
        let v0 = splitmix64(0);
        assert_eq!(v0, 16294208416658607535);

        let v1 = splitmix64(1);
        assert_ne!(v0, v1);

        // Verify determinism: same input → same output.
        assert_eq!(splitmix64(42), splitmix64(42));
    }

    #[test]
    fn derive_chunk_seed_deterministic() {
        let s1 = derive_chunk_seed(42, 0);
        let s2 = derive_chunk_seed(42, 0);
        assert_eq!(s1, s2);
    }

    #[test]
    fn derive_chunk_seed_different_indices() {
        let s0 = derive_chunk_seed(42, 0);
        let s1 = derive_chunk_seed(42, 1);
        let s2 = derive_chunk_seed(42, 2);
        // All different.
        assert_ne!(s0, s1);
        assert_ne!(s1, s2);
        assert_ne!(s0, s2);
    }

    /// Seeds people pick are small and close together, and the points of a sweep
    /// add their own. None may repeat a chunk or a seat's stream. [FR-RUN-003]
    #[test]
    fn nearby_runs_share_no_stream() {
        let mut seen = std::collections::HashSet::new();
        let mut streams = 0;
        for master in (0..60).chain([u64::MAX - 1, u64::MAX, 1 << 32, 20261230]) {
            for config_id in 0..4 {
                for chunk in 0..200 {
                    let seed = derive_chunk_seed(derive_point_seed(master, config_id), chunk);
                    let (mut shoe, seats) = chunk_rngs(seed, 7);
                    streams += 8;
                    seen.insert(shoe.next_u64());
                    seen.extend(seats.into_iter().map(|mut rng| rng.next_u64()));
                }
            }
        }
        assert_eq!(seen.len(), streams);
    }
}
