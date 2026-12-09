//! Virtual packages, the package names not offered by any registry.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use phast_core::package::PackageName;

/// Package names not offered by any registry, collected during the solve.
///
/// The set holds virtual packages, like `psr/log-implementation`, and misspelled names.
/// The checks after the solve tell them apart, because they know what each selected
/// package provides.
///
/// Add a name before the solver knows it has no real versions. The solver ranks the
/// package as soon as it reads that answer. If the name isn't in the set yet, the solver
/// ranks it as a real package.
#[derive(Clone, Default)]
pub struct Virtuals {
    /// Behind one lock, so every clone sees the same names.
    names: Arc<Mutex<HashSet<PackageName>>>,
}

impl Virtuals {
    /// Record that `name` isn't offered by any registry.
    pub fn add(&self, name: &PackageName) {
        self.names.lock().unwrap().insert(name.clone());
    }

    /// Whether `name` isn't offered by any registry.
    pub fn has(&self, name: &PackageName) -> bool {
        self.names.lock().unwrap().contains(name)
    }
}
