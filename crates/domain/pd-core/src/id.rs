//! Strongly typed identifiers.
//!
//! `Id<Session>` and `Id<Project>` are different types, so an ID can never be
//! passed where another entity's ID is expected. IDs are 128-bit values
//! rendered as 32 lowercase hex digits. The domain does not generate random
//! values itself; generation is an application port (`pd_ports::IdGenerator`).

use std::fmt;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;
use std::str::FromStr;

use crate::error::PdError;

/// A typed 128-bit identifier for entity `T`.
pub struct Id<T> {
    raw: u128,
    _entity: PhantomData<fn() -> T>,
}

impl<T> Id<T> {
    /// Wraps a raw value.
    #[must_use]
    pub const fn from_u128(raw: u128) -> Self {
        Self {
            raw,
            _entity: PhantomData,
        }
    }

    /// The raw value (for storage adapters).
    #[must_use]
    pub const fn as_u128(self) -> u128 {
        self.raw
    }
}

// Manual impls: derives would wrongly require `T: Clone`, `T: Eq`, etc.
impl<T> Clone for Id<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Id<T> {}
impl<T> PartialEq for Id<T> {
    fn eq(&self, other: &Self) -> bool {
        self.raw == other.raw
    }
}
impl<T> Eq for Id<T> {}
impl<T> PartialOrd for Id<T> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl<T> Ord for Id<T> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.raw.cmp(&other.raw)
    }
}
impl<T> Hash for Id<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.raw.hash(state);
    }
}

impl<T> fmt::Display for Id<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:032x}", self.raw)
    }
}

impl<T> fmt::Debug for Id<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let entity = std::any::type_name::<T>()
            .rsplit("::")
            .next()
            .unwrap_or("?");
        write!(f, "Id<{entity}>({self})")
    }
}

impl<T> FromStr for Id<T> {
    type Err = PdError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.len() != 32
            || !s
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(PdError::invalid_input("id must be 32 lowercase hex digits"));
        }
        u128::from_str_radix(s, 16)
            .map(Self::from_u128)
            .map_err(|_| PdError::invalid_input("id is not valid hex"))
    }
}

impl<T> serde::Serialize for Id<T> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de, T> serde::Deserialize<'de> for Id<T> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = <std::borrow::Cow<'de, str>>::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct Session;

    #[test]
    fn display_and_parse_round_trip() -> Result<(), PdError> {
        let id = Id::<Session>::from_u128(0xdead_beef);
        let text = id.to_string();
        assert_eq!(text, "000000000000000000000000deadbeef");
        assert_eq!(text.parse::<Id<Session>>()?, id);
        Ok(())
    }

    #[test]
    fn rejects_malformed_text() {
        for bad in [
            "",
            "xyz",
            "DEADBEEF000000000000000000000000",
            &"0".repeat(33),
        ] {
            assert!(bad.parse::<Id<Session>>().is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn debug_names_the_entity() {
        let id = Id::<Session>::from_u128(1);
        assert_eq!(
            format!("{id:?}"),
            "Id<Session>(00000000000000000000000000000001)"
        );
    }

    #[test]
    fn serde_round_trip() -> Result<(), serde_json::Error> {
        let id = Id::<Session>::from_u128(u128::MAX);
        let json = serde_json::to_string(&id)?;
        assert_eq!(serde_json::from_str::<Id<Session>>(&json)?, id);
        Ok(())
    }
}
