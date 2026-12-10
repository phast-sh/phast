//! Package relations.
//!
//! A package can require, provide, replace or conflict with another.
//! Everything Phast knows about those relations during a resolution lives here.

mod declarations;
mod virtuals;

use declarations::Declarations;
use virtuals::Virtuals;

use crate::provider::PackageMetadata;
use crate::resolver::ResolveError;

use std::collections::{BTreeSet, HashMap, HashSet};

use phast_core::package::{PackageName, is_platform};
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

    /// Add what a package version declares.
    pub fn add(&self, metadata: &PackageMetadata) {
        self.declarations.add(metadata);
    }

    /// Mark `name` as virtual.
    pub fn add_virtual(&self, name: &PackageName) {
        self.virtuals.add(name);
    }

    /// Whether no registry serves `name`.
    pub fn is_virtual(&self, name: &PackageName) -> bool {
        self.virtuals.has(name)
    }

    /// The packages to install from `picked`, or the names still missing.
    ///
    /// Virtual packages and replaced ones are left out. Every name `root` asks for,
    /// and every name a kept package requires, then has to be kept or provided by
    /// a kept package.
    pub fn select(&self, picked: HashMap<PackageName, Version>, root: &[PackageName]) -> Result<HashMap<PackageName, Version>, ResolveError> {
        let picked_names: HashSet<&PackageName> = picked.keys().collect();

        let packages: HashMap<PackageName, Version> = picked
            .iter()
            // Virtual packages have nothing to install. A real package provides them.
            .filter(|(name, _)| !self.virtuals.has(name))
            // A package that was also picked replaces this one, so install that one instead.
            .filter(|(name, _)| !self.declarations.is_replaced(name, &picked_names))
            .map(|(name, version)| (name.clone(), version.clone()))
            .collect();

        // A package's platform requirements (php, ext-*, lib-*, composer-*)
        // are checked against the environment, not here.
        let required = self
            .declarations
            .required(&packages)
            .into_iter()
            .filter(|name| !is_platform(name.as_str()));

        let unresolved: BTreeSet<String> = root
            .iter()
            .cloned()
            .chain(required)
            .filter(|name| !packages.contains_key(name))
            .filter(|name| !self.declarations.is_provided(name, &packages))
            .map(|name| name.as_str().to_owned())
            .collect();

        match unresolved.is_empty() {
            true  => Ok(packages),
            false => Err(ResolveError::Unresolved(unresolved.into_iter().collect())),
        }
    }
}
