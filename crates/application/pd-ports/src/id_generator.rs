//! Identifier generation port.

use pd_core::Id;

/// Produces new unique identifiers. Infrastructure uses a CSPRNG; tests use a
/// deterministic sequence.
pub trait IdGenerator: Send + Sync {
    /// A new, unique raw 128-bit value.
    fn next_raw(&self) -> u128;
}

/// Typed convenience over any [`IdGenerator`], including `dyn IdGenerator`.
pub trait IdGeneratorExt: IdGenerator {
    /// A new typed identifier for entity `T`.
    fn next_id<T>(&self) -> Id<T> {
        Id::from_u128(self.next_raw())
    }
}

impl<G: IdGenerator + ?Sized> IdGeneratorExt for G {}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    struct Sequential(AtomicU64);

    impl IdGenerator for Sequential {
        fn next_raw(&self) -> u128 {
            u128::from(self.0.fetch_add(1, Ordering::Relaxed))
        }
    }

    #[derive(Debug)]
    struct Project;

    #[test]
    fn typed_ids_from_dyn_port() {
        let generator = Sequential(AtomicU64::new(7));
        let port: &dyn IdGenerator = &generator;
        let a: Id<Project> = port.next_id();
        let b: Id<Project> = port.next_id();
        assert_ne!(a, b);
        assert_eq!(a.as_u128(), 7);
    }
}
