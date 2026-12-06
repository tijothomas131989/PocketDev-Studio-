//! Milestone 0.6 gate: no secret type implements `Debug` or `Display` (or
//! `Clone`, `Copy`, `serde::Serialize`), so a secret cannot reach a log line,
//! an error message, a crash report or a file through formatting or
//! serialisation. Public types are checked the other way round, so the
//! detector itself is known to work.
//!
//! Detection is at compile time: an inherent associated constant exists only
//! when the trait bound holds, and otherwise a blanket trait constant is used.

use pd_crypto::{
    AeadKey, Digest32, KdfParams, Salt, SecretBytes, Signature, SigningKey, VerifyingKey,
};

macro_rules! implements {
    ($ty:ty: $($bound:tt)+) => {{
        #[allow(dead_code)]
        trait Fallback {
            const IMPLEMENTS: bool = false;
        }
        impl<T: ?Sized> Fallback for T {}
        #[allow(dead_code)]
        struct Probe<T: ?Sized>(std::marker::PhantomData<T>);
        #[allow(dead_code)]
        impl<T: ?Sized + $($bound)+> Probe<T> {
            const IMPLEMENTS: bool = true;
        }
        <Probe<$ty>>::IMPLEMENTS
    }};
}

macro_rules! traits_of {
    ($ty:ty) => {
        [
            ("Debug", implements!($ty: std::fmt::Debug)),
            ("Display", implements!($ty: std::fmt::Display)),
            ("Clone", implements!($ty: Clone)),
            ("Copy", implements!($ty: Copy)),
            ("Serialize", implements!($ty: serde::Serialize)),
        ]
    };
}

#[test]
fn secret_types_cannot_be_printed_copied_or_serialised() {
    let secrets = [
        ("AeadKey", traits_of!(AeadKey)),
        ("SecretBytes", traits_of!(SecretBytes)),
        ("SigningKey", traits_of!(SigningKey)),
    ];
    for (name, traits) in secrets {
        for (t, implemented) in traits {
            assert!(!implemented, "secret type {name} implements {t}");
        }
    }
}

#[test]
fn the_detector_sees_traits_on_public_types() {
    // Public values are meant to be printable and copyable; if the detector
    // were broken (always false), these would fail.
    assert!(implements!(Digest32: std::fmt::Debug));
    assert!(implements!(Digest32: std::fmt::Display));
    assert!(implements!(VerifyingKey: std::fmt::Debug));
    assert!(implements!(Signature: Copy));
    assert!(implements!(Salt: serde::Serialize));
    assert!(implements!(KdfParams: serde::Serialize));
}
