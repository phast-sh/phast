//! The packages PubGrub solves for.

use crate::solve::ConflictRule;

use std::fmt::{Display, Formatter, Result as FmtResult};

use phast_core::package::PackageName;

/// The package type used by PubGrub internally.
///
/// `Root` is a synthetic entry point that carries the project's requirements
/// as its dependencies. It never appears in the resolution output.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PubGrubPackage {
    /// Synthetic root package carrying the project's direct requirements.
    Root,
    /// A real package, whatever source serves it.
    Package(PackageName),
    /// A rule that keeps two packages from being installed together.
    Conflict(ConflictRule),
}

impl Display for PubGrubPackage {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        match self {
            PubGrubPackage::Root => write!(f, "<root>"),
            PubGrubPackage::Package(name) => write!(f, "{}", name),
            PubGrubPackage::Conflict(rule) => write!(f, "{}", rule),
        }
    }
}
