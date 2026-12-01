//! Filtering the solve's result down to the packages to install.

use crate::provider::pubgrub::PubGrubPackage;
use crate::resolver::ResolveError;
use crate::solve::{Declarations, Virtuals};

use std::collections::{HashMap, HashSet};

use phast_core::package::PackageName;
use phast_version::Version;

/// The solve's result, without the root, platform, virtual and replaced packages.
pub struct Selection {
    /// The packages to install.
    packages: HashMap<PackageName, Version>,
    /// Which packages replace or provide each name, for the names not in `packages`.
    declarations: Declarations,
}

impl Selection {
    /// Drop the root, platform, virtual and replaced packages from `picked`.
    #[rustfmt::skip]
    pub fn new(
        picked: Vec<(PubGrubPackage, Version)>,
        platform: &HashMap<PackageName, Version>,
        virtuals: &Virtuals,
        declarations: &Declarations,
    ) -> Self {
        let picked_names: HashSet<&PackageName> = picked
            .iter()
            .filter_map(|(package, _)| match package {
                PubGrubPackage::Package(name) => Some(name),
                PubGrubPackage::Root          => None,
            })
            .collect();

        let mut packages = HashMap::new();
        for (package, version) in &picked {
            let name = match package {
                // The synthetic root is never installed.
                PubGrubPackage::Root => continue,

                // Platform packages (php, ext-*) describe the environment. Nothing installs them.
                PubGrubPackage::Package(name) if platform.contains_key(name) => continue,

                // Virtual packages have nothing to install. A real package provides them.
                PubGrubPackage::Package(name) if virtuals.has(name) => continue,

                // A package that was also picked replaces this one, so install that one instead.
                PubGrubPackage::Package(name) if declarations.is_replaced(name, &picked_names) => continue,

                // Everything else is a real package to install.
                PubGrubPackage::Package(name) => name.clone(),
            };
            packages.insert(name, version.clone());
        }

        Self {
            packages,
            declarations: declarations.clone(),
        }
    }

    /// The packages to install, once every root requirement is found.
    ///
    /// The solve drops a name no registry offers from the result. That name is either a
    /// virtual package, like `psr/log-implementation`, or a misspelled one. A selected
    /// package that provides or replaces it means a virtual package. Without one, the
    /// requirement is unresolved, and `verify` fails with its name.
    #[rustfmt::skip]
    pub fn verify(self, root: &[PackageName]) -> Result<HashMap<PackageName, Version>, ResolveError> {
        let unresolved: Vec<String> = root
            .iter()
            .filter(|name| !self.packages.contains_key(*name))
            .filter(|name| !self.is_provided(name))
            .map(|name| name.as_str().to_owned())
            .collect();

        match unresolved.is_empty() {
            true  => Ok(self.packages),
            false => Err(ResolveError::Unresolved(unresolved)),
        }
    }

    /// Whether a selected package provides or replaces `name`.
    fn is_provided(&self, name: &PackageName) -> bool {
        self.declarations
            .providers(name)
            .into_iter()
            .chain(self.declarations.replacers(name))
            .any(|carrier| self.packages.contains_key(&carrier))
    }
}
