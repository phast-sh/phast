//! Conversions between Phast's types and PubGrub's.
//!
//! PubGrub works with its own types: a package, a range of versions, and a tree that
//! explains why a solve failed.

pub mod ranges;
pub mod reporter;

mod error;
mod package;

pub use package::PubGrubPackage;
