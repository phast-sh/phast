//! Facts about packages, collected during the solve.

pub mod aliases;
pub mod conflicts;
pub mod graph;
pub mod relations;

pub use aliases::Aliases;
pub use conflicts::ConflictRule;
pub use graph::{Graph, PubGrubPackage};
pub use relations::Relations;
