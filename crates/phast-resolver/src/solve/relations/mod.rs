//! Package relations.
//!
//! A package can require, provide, replace or conflict with another.
//! Everything Phast knows about those relations during a resolution lives here.

mod declarations;
mod virtuals;

use declarations::Declarations;
use virtuals::Virtuals;

use crate::provider::PackageMetadata;

use std::collections::{HashMap, HashSet};

use phast_core::package::PackageName;
use phast_version::Version;

/// The relations added so far.
///
/// A fact added once stays for the whole resolution, so every solve sees it.
#[derive(Clone, Default)]
pub struct Relations {
    /// What each package version conflicts with, replaces, provides and requires.
    declarations: Declarations,
    /// Package names not served by any registry.
    virtuals: Virtuals,
}

#[rustfmt::skip]
impl Relations {
    /// Start with the root's own `[provide]` and `[replace]`.
    pub fn new(root_provides: &[(PackageName, Version)]) -> Self {
        Self {
            declarations: Declarations::new(root_provides),
            virtuals: Virtuals::default(),
        }
    }

    /// Add what `name` at `version` declares.
    pub fn add(&self, name: &PackageName, version: &Version, metadata: &PackageMetadata) {
        self.declarations.add(name, version, metadata);
    }

    /// Mark `name` as virtual.
    pub fn add_virtual(&self, name: &PackageName) {
        self.virtuals.add(name);
    }

    /// Whether no registry serves `name`.
    pub fn is_virtual(&self, name: &PackageName) -> bool {
        self.virtuals.has(name)
    }

    /// Whether one of `packages` replaces `name`.
    pub fn is_replaced(&self, name: &PackageName, packages: &HashSet<&PackageName>) -> bool {
        self.declarations.is_replaced(name, packages)
    }

    /// Whether the root, or one of `packages`, provides or replaces `name`.
    pub fn is_provided(&self, name: &PackageName, packages: &HashMap<PackageName, Version>) -> bool {
        self.declarations.is_provided(name, packages)
    }

    /// The names that `packages` require, each package at its version in `packages`.
    pub fn required(&self, packages: &HashMap<PackageName, Version>) -> Vec<PackageName> {
        self.declarations.required(packages)
    }
}
