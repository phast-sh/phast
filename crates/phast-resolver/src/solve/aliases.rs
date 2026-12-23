//! Inline aliases: a branch installed under the version it counts as while solving.

use crate::resolver::Requirement;

use std::collections::HashMap;

use phast_core::package::PackageName;
use phast_version::{Constraint, RequireSpec, Version};

/// The root's inline aliases: install `base`, and count it as `alias` while solving.
#[derive(Clone, Default)]
pub struct Aliases {
    /// Package -> (base, alias), e.g. `vendor/module` -> (`dev-develop`, `5.0.0`).
    packages: HashMap<PackageName, (Version, Version)>,
}

#[rustfmt::skip]
impl Aliases {
    /// The aliases among `requirements`.
    pub fn new(requirements: &[Requirement]) -> Self {
        let packages = requirements
            .iter()
            .filter_map(|requirement| match &requirement.spec {
                RequireSpec::Aliased { base, alias, .. } => {
                    Some((requirement.name.clone(), (base.clone(), alias.clone())))
                }
                _ => None,
            })
            .collect();

        Self { packages }
    }

    /// The root's `requirements`, with each aliased package requiring its alias.
    ///
    /// Only the root can present a branch as a version, so the alias replaces
    /// whatever else the root asks for on that package, a locked branch included.
    pub fn apply(&self, requirements: Vec<(PackageName, Constraint)>) -> Vec<(PackageName, Constraint)> {
        requirements
            .into_iter()
            .map(|(name, constraint)| match self.packages.get(&name) {
                Some((_, alias)) => (name, Constraint::Exact(alias.clone())),
                None             => (name, constraint),
            })
            .collect()
    }

    /// `packages` with each alias version put back to its base, after the solve,
    /// ready to lock.
    pub fn restore(&self, packages: HashMap<PackageName, Version>) -> HashMap<PackageName, Version> {
        packages
            .into_iter()
            .map(|(name, version)| {
                let version = match self.packages.get(&name) {
                    Some((base, alias)) if *alias == version => base.clone(),
                    _ => version,
                };
                (name, version)
            })
            .collect()
    }

    /// `versions` of `name`, with its alias first when the base is among them.
    ///
    /// A release at the alias version is always dropped, so the alias can only
    /// mean the base. A misspelled base then fails the solve, instead of picking
    /// that release.
    pub(crate) fn offer(&self, name: &PackageName, mut versions: Vec<Version>) -> Vec<Version> {
        let Some((base, alias)) = self.packages.get(name) else {
            return versions;
        };

        // `dev-main as 3.9.0` must not pick the 3.9.0 release, so we drop it.
        // If `dev-main` doesn't exist, offer no alias, and the solve fails.
        versions.retain(|version| version != alias);
        if !versions.contains(base) {
            return versions;
        }

        versions.insert(0, alias.clone());
        versions
    }

    /// The version to fetch for `name` at `version`: its base when `version` is the alias.
    pub(crate) fn source<'a>(&'a self, name: &PackageName, version: &'a Version) -> &'a Version {
        match self.packages.get(name) {
            Some((base, alias)) if alias == version => base,
            _ => version,
        }
    }
}
