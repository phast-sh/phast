//! Facts about packages, collected during the solve.

pub mod aliases;
pub mod conflicts;
pub mod relations;

pub use aliases::Aliases;
pub use conflicts::ConflictRule;
pub use relations::Relations;
