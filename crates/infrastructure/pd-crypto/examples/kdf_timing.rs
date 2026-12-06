//! Times Argon2id with the mobile and desktop profiles (milestone 0.6 gate).
//!
//! `cargo run --release -p pd-crypto --example kdf_timing [runs]`
//!
//! On a phone the same measurement is the "Key derivation speed" row of
//! Diagnostics › Run self-check again.
#![allow(clippy::print_stdout)]

use std::time::{Duration, Instant};

use pd_crypto::{KdfParams, Salt, SecretBytes, derive_key};

fn main() -> Result<(), pd_crypto::CryptoError> {
    let runs: usize = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(5)
        .max(1);
    let password = SecretBytes::from_slice(b"correct horse battery staple");
    let salt = Salt::generate()?;
    println!("Argon2id timing, {runs} runs per profile (release build)");
    for (name, params) in [
        ("mobile", KdfParams::MOBILE),
        ("desktop", KdfParams::DESKTOP),
    ] {
        let mut times: Vec<Duration> = Vec::with_capacity(runs);
        for _ in 0..runs {
            let t = Instant::now();
            let _key = derive_key(&password, &salt, &params)?;
            times.push(t.elapsed());
        }
        times.sort();
        println!(
            "{name:>8}: {} MiB x {} passes x {} lane  min {:>4} ms  median {:>4} ms  max {:>4} ms",
            params.memory_kib / 1024,
            params.iterations,
            params.lanes,
            times[0].as_millis(),
            times[times.len() / 2].as_millis(),
            times[times.len() - 1].as_millis(),
        );
    }
    Ok(())
}
