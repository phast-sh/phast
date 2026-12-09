//! Facts about packages, collected during the solve.

pub mod aliases;
pub mod conflicts;
pub mod declarations;
pub mod selection;
pub mod virtuals;

pub use aliases::Aliases;
pub use conflicts::ConflictRule;
pub use declarations::Declarations;
pub use selection::Selection;
pub use virtuals::Virtuals;
