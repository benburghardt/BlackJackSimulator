//! Reading trained models, of plays and of bets, from their files. [FR-STRAT-028] [FR-STRAT-030]

use std::path::Path;
use std::sync::Arc;

use bj_strategy::trained::{ModelError, ModelHeader};
use bj_strategy::trained_bettor;
use bj_strategy::{trained, BetModel, TrainedModel};
use serde::de::DeserializeOwned;

use crate::error::SimError;

/// Whether a strategy name is the path of a model file.
pub(crate) fn is_model_path(strategy: &str) -> bool {
    strategy.ends_with(".json")
}

/// Read and check a model file.
pub fn load_model(file: &str) -> Result<Arc<TrainedModel>, SimError> {
    load(file, trained::FORMAT, TrainedModel::new)
}

/// The same for a bettor's model. [FR-BET-013]
pub fn load_bet_model(file: &str) -> Result<Arc<BetModel>, SimError> {
    load(file, trained_bettor::FORMAT, BetModel::new)
}

fn load<F: DeserializeOwned, M>(
    file: &str,
    format: &str,
    check: fn(F, String, String) -> Result<M, ModelError>,
) -> Result<Arc<M>, SimError> {
    let fail = |why: String| SimError::Model { file: file.into(), why };
    let bytes = read(file)?;
    let header: ModelHeader =
        serde_json::from_slice(&bytes).map_err(|e| fail(format!("not a trained model: {e}")))?;
    header.check(format).map_err(|e| fail(e.to_string()))?;
    let model: F = serde_json::from_slice(&bytes).map_err(|e| fail(e.to_string()))?;
    let model = check(model, file.into(), sha256(&bytes)).map_err(|e| fail(e.to_string()))?;
    Ok(Arc::new(model))
}

/// Refuse a model file that is not the one a run played. [FR-STRAT-030]
pub(crate) fn check_unchanged(file: &str, recorded: &str) -> Result<(), SimError> {
    let now = sha256(&read(file)?);
    if now == recorded {
        return Ok(());
    }
    Err(SimError::Model {
        file: file.into(),
        why: format!(
            "the run played another version of this file, so its rounds cannot be dealt again: \
             its SHA-256 was {recorded} and is now {now}"
        ),
    })
}

fn read(file: &str) -> Result<Vec<u8>, SimError> {
    std::fs::read(Path::new(file))
        .map_err(|e| SimError::Model { file: file.into(), why: format!("cannot read it: {e}") })
}

/// SHA-256 (FIPS 180-4) in hexadecimal.
fn sha256(data: &[u8]) -> String {
    // The first 64 primes give the constants: the first 32 bits of the fractional
    // parts of their cube roots, and of the first eight's square roots.
    let mut primes = [0u128; 64];
    let mut found = 0;
    for n in 2u128.. {
        if primes[..found].iter().all(|p| n % p != 0) {
            primes[found] = n;
            found += 1;
            if found == primes.len() {
                break;
            }
        }
    }
    // The root of n × 2^(32 × power), whose low 32 bits are that fraction.
    let root = |n: u128, power: u32| {
        let target = n << (32 * power);
        let (mut low, mut high) = (0u128, 1u128 << 40);
        while high - low > 1 {
            let middle = (low + high) / 2;
            if middle.pow(power) <= target { low = middle } else { high = middle }
        }
        low as u32
    };
    let k = primes.map(|p| root(p, 3));
    let mut hash: [u32; 8] = std::array::from_fn(|i| root(primes[i], 2));

    let mut padded = data.to_vec();
    padded.push(0x80);
    padded.resize(padded.len().next_multiple_of(64), 0);
    if data.len() % 64 >= 56 {
        padded.resize(padded.len() + 64, 0);
    }
    let end = padded.len();
    padded[end - 8..].copy_from_slice(&(data.len() as u64 * 8).to_be_bytes());

    for block in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (w, bytes) in w.iter_mut().zip(block.as_chunks::<4>().0) {
            *w = u32::from_be_bytes(*bytes);
        }
        for i in 16..64 {
            let (a, b) = (w[i - 15], w[i - 2]);
            let s0 = a.rotate_right(7) ^ a.rotate_right(18) ^ (a >> 3);
            let s1 = b.rotate_right(17) ^ b.rotate_right(19) ^ (b >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = hash;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let choice = (e & f) ^ (!e & g);
            let t1 = h.wrapping_add(s1).wrapping_add(choice).wrapping_add(k[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let majority = (a & b) ^ (a & c) ^ (b & c);
            (h, g, f, e, d, c, b, a) =
                (g, f, e, d.wrapping_add(t1), c, b, a, t1.wrapping_add(s0).wrapping_add(majority));
        }
        for (sum, x) in hash.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *sum = sum.wrapping_add(x);
        }
    }
    hash.iter().map(|word| format!("{word:08x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The examples NIST publishes for FIPS 180-4, and lengths around a block.
    #[test]
    fn sha256_matches_published_examples() {
        assert_eq!(sha256(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(
            sha256(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        assert_eq!(
            sha256(&vec![b'a'; 1_000_000]),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }
}
