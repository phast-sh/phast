//! Facts about packages, collected during the solve.

pub mod aliases;
pub mod conflicts;
pub mod relations;
pub mod selection;

pub use aliases::Aliases;
pub use conflicts::ConflictRule;
pub use relations::Relations;
pub use selection::Selection;
