//! The package graph built up during a solve.
//!
//! The graph records what the solve learns. Picking versions and judging the result
//! belong to the solve.

use super::conflicts::{Conflicts, Declarer};
use super::virtuals::Virtuals;
use crate::provider::PackageMetadata;
use crate::pubgrub::PubGrubPackage;

use std::collections::HashMap;

use phast_core::package::PackageName;
use phast_version::{Constraint, Version, VersionSpec};
use pubgrub::{DependencyConstraints, Ranges};

/// What a package version requires, as PubGrub reads it.
pub(super) type Edges = DependencyConstraints<PubGrubPackage, Ranges<Version>>;

/// Packages read so far, and the edges between them.
pub(super) struct Graph {
    /// What the root requires.
    root_requires: Vec<(PackageName, Constraint)>,
    /// Versions of each real package.
    versions: HashMap<PackageName, Vec<Version>>,
    /// Virtual names, and who provides each of them.
    virtuals: Virtuals,
    /// Metadata of each package version read so far.
    metadata: HashMap<(PackageName, Version), PackageMetadata>,
    /// Which packages can't be installed together.
    conflicts: Conflicts,
}

impl Graph {
    /// Start a graph that knows only the root: what it requires, what it provides and
    /// replaces, and what it conflicts with.
    ///
    /// `root_version` is the root's own version. The root's `provide` and `replace` specs
    /// are read against it.
    pub(super) fn new(
        root_version: &Version,
        root_requires: Vec<(PackageName, Constraint)>,
        root_provides: &[(PackageName, VersionSpec)],
        root_conflicts: &[(PackageName, Constraint)],
    ) -> Self {
        let mut graph = Self {
            root_requires,
            versions: HashMap::new(),
            virtuals: Virtuals::default(),
            metadata: HashMap::new(),
            conflicts: Conflicts::default(),
        };

        for (name, spec) in root_provides {
            graph.virtuals.add_root_provider(name, spec, root_version);
        }

        for (excluded, constraint) in root_conflicts {
            graph.conflicts.add(Declarer::Root, excluded, constraint);
        }

        graph
    }

    /// The names the root requires.
    pub(super) fn root_names(&self) -> impl Iterator<Item = &PackageName> {
        self.root_requires.iter().map(|(name, _)| name)
    }

    /// The versions of `name`, or `None` if the graph hasn't seen it yet.
    ///
    /// A virtual package's versions are built again on each call, since its providers
    /// keep arriving as the solve reads more packages.
    pub(super) fn versions(&self, name: &PackageName) -> Option<Vec<Version>> {
        if self.is_virtual(name) {
            return Some(self.virtuals.versions(name));
        }

        self.versions.get(name).cloned()
    }

    /// How many versions the real package `name` has, or `None` if it hasn't been fetched.
    pub(super) fn version_count(&self, name: &PackageName) -> Option<usize> {
        self.versions.get(name).map(Vec::len)
    }

    /// Whether the graph has seen `name`: a real package fetched, or a virtual one.
    #[expect(dead_code, reason = "its caller in prioritize is commented out")]
    pub(super) fn is_known(&self, name: &PackageName) -> bool {
        self.versions.contains_key(name) || self.is_virtual(name)
    }

    /// Add the versions a registry serves for `name`. An empty list means no registry
    /// serves it, so `name` is a virtual package.
    pub(super) fn add_versions(&mut self, name: &PackageName, versions: Vec<Version>) {
        if versions.is_empty() {
            self.virtuals.mark(name);
            return;
        }

        self.versions.insert(name.clone(), versions);
    }

    /// Whether `name` is a virtual package.
    pub(super) fn is_virtual(&self, name: &PackageName) -> bool {
        self.virtuals.contains(name)
    }

    /// Whether the root provides or replaces `name`.
    pub(super) fn is_root_provided(&self, name: &PackageName) -> bool {
        self.virtuals.is_root_provided(name)
    }

    /// What `package` at `version` requires, or `None` if that version hasn't been read yet.
    ///
    /// A virtual package requires one of its providers, and a conflict rule requires
    /// nothing, so both always answer. The root and each real version also require one
    /// side of every conflict rule they take part in.
    #[rustfmt::skip]
    pub(super) fn dependencies(&self, package: &PubGrubPackage, version: &Version) -> Option<Edges> {
        let edges = match package {
            PubGrubPackage::Root => {
                let declared = self.conflicts.declared(&Declarer::Root);

                edges(required(&self.virtuals, &self.root_requires)
                    .chain(declared),
                )
            },
            PubGrubPackage::Package(name) if self.is_virtual(name) => {
                let requirements = self.virtuals.requirements(name, version);

                edges(required(&self.virtuals, &requirements))
            },
            PubGrubPackage::Package(name) => {
                let declarer = Declarer::Package(name.clone(), version.clone());
                let metadata = self.metadata.get(&(name.clone(), version.clone()))?;
                let declared = self.conflicts.declared(&declarer);
                let excluded = self.conflicts.excluding(name, version);

                edges(required(&self.virtuals, &metadata.require)
                    .chain(declared)
                    .chain(excluded),
                )
            },
            PubGrubPackage::Conflict(_) => Edges::default(),
        };

        Some(edges)
    }

    /// Metadata of `packages`, each at its version.
    ///
    /// Packages never read are skipped, such as platform and virtual ones.
    #[rustfmt::skip]
    pub(super) fn metadata(&self, packages: &HashMap<PackageName, Version>) -> Vec<&PackageMetadata> {
        packages
            .iter()
            .filter_map(|(name, version)| self.metadata.get(&(name.clone(), version.clone())))
            .collect()
    }

    /// Add a package version's metadata, and record what it provides, replaces and
    /// conflicts with.
    #[rustfmt::skip]
    pub(super) fn add_metadata(&mut self, mut metadata: PackageMetadata) {
        // A package already has its own name, so it adds nothing listing itself under
        // `replace` or `provide`. It would count as replaced by itself and be dropped
        // from the result. Under `conflict`, it could never be installed at all.
        let own = metadata.name.clone();
        metadata.replace.retain(|(replaced, _)|  *replaced != own);
        metadata.provide.retain(|(provided, _)|  *provided != own);
        metadata.conflict.retain(|(excluded, _)| *excluded != own);

        for (name, spec) in metadata.replace.iter().chain(&metadata.provide) {
            self.virtuals.add_provider(name, spec, &metadata.version, &metadata.name);
        }

        let declarer = Declarer::Package(metadata.name.clone(), metadata.version.clone());
        for (excluded, constraint) in &metadata.conflict {
            self.conflicts.add(declarer.clone(), excluded, constraint);
        }

        let key = (metadata.name.clone(), metadata.version.clone());
        self.metadata.insert(key, metadata);
    }
}

/// `requirements` as edges to the packages they name, with each range as `virtuals`
/// widens it.
///
/// Each one points at the package by its name, even a virtual one. The graph finds out
/// a name is virtual when PubGrub first asks for its versions.
#[rustfmt::skip]
fn required<'a>(
    virtuals: &'a Virtuals,
    requirements: &'a [(PackageName, Constraint)],
) -> impl Iterator<Item = (PubGrubPackage, Ranges<Version>)> + 'a {
    requirements
        .iter()
        .map(|(name, constraint)| (PubGrubPackage::Package(name.clone()), virtuals.range(name, constraint)))
}

/// `edges` in package order, with two edges to one package merged into one.
///
/// The solver breaks ties between equally ranked packages by the order it first saw them.
/// Dependency lists don't arrive in a fixed order, so without sorting, the same project
/// could resolve differently from one run to the next. Two edges to one package, such as
/// a requirement and a locked pin, have to both hold, so their ranges are intersected.
fn edges(edges: impl IntoIterator<Item = (PubGrubPackage, Ranges<Version>)>) -> Edges {
    let mut edges: Vec<_> = edges.into_iter().collect();
    edges.sort_by(|(a, _), (b, _)| a.cmp(b));

    let mut merged: pubgrub::Map<PubGrubPackage, Ranges<Version>> = pubgrub::Map::default();
    for (package, range) in edges {
        merged
            .entry(package)
            .and_modify(|existing| *existing = existing.intersection(&range))
            .or_insert(range);
    }

    merged.into_iter().collect()
}
