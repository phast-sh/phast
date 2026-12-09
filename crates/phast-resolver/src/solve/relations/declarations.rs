//! The `conflict`, `replace`, `provide` and `require` lists from package metadata.

use crate::provider::PackageMetadata;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use phast_core::package::PackageName;
use phast_version::{Constraint, Version};

/// The `conflict`, `replace`, `provide` and `require` lists of each package, looked up by name.
///
/// Entries use the name and version the solver asked for. The metadata can carry a
/// different version: a path package always answers with the one in its manifest.
#[derive(Clone, Default)]
pub struct Declarations {
    /// Behind one lock, so every clone sees the same entries.
    entries: Arc<Mutex<Entries>>,
}

/// The declarations, indexed by name.
#[derive(Default)]
struct Entries {
    /// Excluded name -> the package versions that exclude it, and the versions they rule out.
    excluded_by: HashMap<PackageName, Vec<(PackageName, Version, Constraint)>>,
    /// Replaced name -> the packages that replace it.
    replaced_by: HashMap<PackageName, Vec<PackageName>>,
    /// Provided name -> the packages that provide it.
    provided_by: HashMap<PackageName, Vec<PackageName>>,
    /// Required name -> the package versions that require it.
    required_by: HashMap<PackageName, Vec<(PackageName, Version)>>,
    /// Names the root provides or replaces.
    root_provides: HashSet<PackageName>,
}

impl Declarations {
    /// Start with the root's own `[provide]` and `[replace]`.
    pub fn new(root_provides: &[(PackageName, Version)]) -> Self {
        let declarations = Self::default();
        declarations
            .entries
            .lock()
            .unwrap()
            .root_provides
            .extend(root_provides.iter().map(|(name, _)| name.clone()));
        declarations
    }

    /// Record what `name` at `version` excludes, replaces, provides and requires.
    pub fn add(&self, name: &PackageName, version: &Version, meta: &PackageMetadata) {
        let mut entries = self.entries.lock().unwrap();

        for (excluded, constraint) in &meta.conflict {
            entries
                .excluded_by
                .entry(excluded.clone())
                .or_default()
                .push((name.clone(), version.clone(), constraint.clone()));
        }

        for (replaced, _) in &meta.replace {
            entries
                .replaced_by
                .entry(replaced.clone())
                .or_default()
                .push(name.clone());
        }

        for (provided, _) in &meta.provide {
            entries
                .provided_by
                .entry(provided.clone())
                .or_default()
                .push(name.clone());
        }

        for (required, _) in &meta.require {
            entries
                .required_by
                .entry(required.clone())
                .or_default()
                .push((name.clone(), version.clone()));
        }
    }

    /// The packages that replace `name`.
    pub(crate) fn replacers(&self, name: &PackageName) -> Vec<PackageName> {
        let entries = self.entries.lock().unwrap();
        entries.replaced_by.get(name).cloned().unwrap_or_default()
    }

    /// Whether one of `packages` replaces `name`.
    pub(crate) fn is_replaced(&self, name: &PackageName, packages: &HashSet<&PackageName>) -> bool {
        self.replacers(name)
            .iter()
            .any(|replacer| packages.contains(replacer))
    }

    /// Whether the root, or one of `packages`, provides or replaces `name`.
    #[rustfmt::skip]
    pub(crate) fn is_provided(&self, name: &PackageName, packages: &HashMap<PackageName, Version>) -> bool {
        let entries = self.entries.lock().unwrap();
        // The root is always part of the result;
        // what it provides or replaces always counts.
        if entries.root_provides.contains(name) {
            return true;
        }

        entries
            .provided_by
            .get(name)
            .into_iter()
            .chain(entries.replaced_by.get(name))
            .flatten()
            .any(|carrier| packages.contains_key(carrier))
    }

    /// The names that `packages` require, each package at its version in `packages`.
    ///
    /// A version the solve read but didn't keep can require something that is missing.
    /// That is not an error, so only the kept version counts.
    pub(crate) fn required(&self, packages: &HashMap<PackageName, Version>) -> Vec<PackageName> {
        let entries = self.entries.lock().unwrap();
        entries
            .required_by
            .iter()
            .filter(|(_, requirers)| {
                requirers
                    .iter()
                    .any(|(name, version)| packages.get(name) == Some(version))
            })
            .map(|(required, _)| required.clone())
            .collect()
    }
}
