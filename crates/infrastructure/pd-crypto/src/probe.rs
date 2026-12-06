//! Self-check probes offered to the application (see `pd_ports::HealthProbe`).

use std::time::Instant;

use pd_ports::{BoxFuture, HealthProbe, ProbeCost, ProbeReport};

use crate::kdf::{self, KdfParams, Salt};
use crate::secret::SecretBytes;
use crate::selftest;

/// Light: re-runs every known-answer test (well under a millisecond on a
/// desktop, a few milliseconds on a phone).
#[derive(Debug, Default, Clone, Copy)]
pub struct KnownAnswerProbe;

impl HealthProbe for KnownAnswerProbe {
    fn name(&self) -> &'static str {
        "Cryptography self-test"
    }

    fn run(&self) -> BoxFuture<'_, ProbeReport> {
        Box::pin(async { known_answer_report() })
    }
}

fn known_answer_report() -> ProbeReport {
    // Also primes the cached startup verdict used by keyed operations.
    let startup = selftest::startup_self_test();
    match selftest::run_known_answer_tests().and(startup) {
        Ok(()) => ProbeReport {
            passed: true,
            detail: format!(
                "{} match their published test vectors",
                selftest::ALGORITHMS.join(", ")
            ),
        },
        Err(f) => ProbeReport {
            passed: false,
            detail: format!("{f}; encryption and signing are disabled"),
        },
    }
}

/// Heavy: times one real Argon2id derivation with this device's profile, so
/// the cost can be measured on real phones (milestone 0.6 gate). Not for the
/// web build: there it would block the only (UI) thread.
#[derive(Debug, Clone, Copy)]
pub struct KdfTimingProbe {
    pub params: KdfParams,
    pub profile: &'static str,
}

/// Above this a derivation feels slow at unlock; below it the profile could
/// afford more memory or passes.
pub const KDF_SLOW_MS: u128 = 2_000;

impl HealthProbe for KdfTimingProbe {
    fn name(&self) -> &'static str {
        "Key derivation speed"
    }

    fn cost(&self) -> ProbeCost {
        ProbeCost::Heavy
    }

    fn run(&self) -> BoxFuture<'_, ProbeReport> {
        Box::pin(async move { self.measure() })
    }
}

impl KdfTimingProbe {
    fn measure(&self) -> ProbeReport {
        let password = SecretBytes::from_slice(b"pocketdev-kdf-timing-probe");
        let salt = Salt::from_bytes([0x5a; kdf::SALT_LEN]);
        let started = Instant::now();
        let result = kdf::derive_key(&password, &salt, &self.params);
        let ms = started.elapsed().as_millis();
        let p = &self.params;
        let shape = format!(
            "Argon2id {} profile ({} MiB × {} passes)",
            self.profile,
            p.memory_kib / 1024,
            p.iterations
        );
        match result {
            Ok(_) => ProbeReport {
                passed: ms <= KDF_SLOW_MS,
                detail: format!("{shape}: {ms} ms"),
            },
            Err(e) => ProbeReport {
                passed: false,
                detail: format!("{shape}: {e}"),
            },
        }
    }
}
