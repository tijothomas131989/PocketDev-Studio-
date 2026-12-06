//! # pd-ports — Application layer ports
//!
//! Traits that the application layer needs and the infrastructure layer
//! implements (Ports & Adapters). Use cases depend on these traits only, so
//! they run unchanged on native platforms and the web, and in tests with fakes.
//!
//! Milestone 0.1 defines the two most basic ports. `Executor` (0.3),
//! `VaultPort` (0.7) and `KeyValueStore` (0.7) arrive with their milestones.
#![forbid(unsafe_code)]

pub mod clock;
pub mod id_generator;

pub use clock::Clock;
pub use id_generator::IdGenerator;
