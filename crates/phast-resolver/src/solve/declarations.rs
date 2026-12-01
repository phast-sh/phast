//! Package declarations: what replaces and provides each name.

use crate::provider::PackageMetadata;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use phast_core::package::PackageName;
use phast_version::Version;

/// Which packages replace or provide each name.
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
    /// Provided name -> the packages that provide it.
    provided_by: HashMap<PackageName, Vec<PackageName>>,
    /// Replaced name -> the packages that replace it.
    replaced_by: HashMap<PackageName, Vec<PackageName>>,
}

impl Declarations {
    /// Record what `name` at `version` replaces and provides.
    pub fn add(&self, name: &PackageName, _version: &Version, meta: &PackageMetadata) {
        let mut entries = self.entries.lock().unwrap();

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
    }

    /// The packages that provide `name`.
    pub(crate) fn providers(&self, name: &PackageName) -> Vec<PackageName> {
        let entries = self.entries.lock().unwrap();
        entries.provided_by.get(name).cloned().unwrap_or_default()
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
}
