//! The package graph built up during a solve.
//!
//! The graph records what the solve learns. Picking versions and judging the result
//! belong to the solve.

use crate::provider::PackageMetadata;

use std::collections::{HashMap, HashSet};

use phast_core::package::PackageName;
use phast_version::{Constraint, NumericVersion, Version};

/// Packages read so far, and the edges between them.
pub(super) struct Graph {
    /// Versions of each real package.
    versions: HashMap<PackageName, Vec<Version>>,
    /// Names no registry serves, and names the root provides.
    virtuals: HashSet<PackageName>,
    /// Who provides or replaces each name, the root included, at the version it provides.
    providers: HashMap<PackageName, Vec<(Provider, Version)>>,
    /// Metadata of each package version read so far.
    metadata: HashMap<(PackageName, Version), PackageMetadata>,
}

/// A package that provides or replaces a name, or the root.
///
/// The root has nothing to install, so a name it provides needs nothing extra.
enum Provider {
    Package(PackageName),
    Root,
}

impl Graph {
    /// Start a graph that knows only what the root provides and replaces.
    pub(super) fn new(root_provides: &[(PackageName, Version)]) -> Self {
        let mut graph = Self {
            versions: HashMap::new(),
            virtuals: HashSet::new(),
            providers: HashMap::new(),
            metadata: HashMap::new(),
        };

        // No registry is asked about a name the root provides, so it's virtual from the start.
        for (name, version) in root_provides {
            graph.add_provider(name, Provider::Root, version);
            graph.mark_virtual(name);
        }

        graph
    }

    /// The versions of `name`, or `None` if the graph hasn't seen it yet.
    ///
    /// A virtual package's versions are built again on each call, since its providers
    /// keep arriving as the solve reads more packages.
    pub(super) fn versions(&self, name: &PackageName) -> Option<Vec<Version>> {
        if self.is_virtual(name) {
            return Some(self.virtual_versions(name));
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
            self.mark_virtual(name);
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
        self.providers.get(name).is_some_and(|providers| {
            providers
                .iter()
                .any(|(provider, _)| matches!(provider, Provider::Root))
        })
    }

    /// What `name` at `version` requires, or `None` if that version hasn't been read yet.
    ///
    /// A virtual package requires one of its providers, so it always answers.
    #[rustfmt::skip]
    pub(super) fn dependencies(&self, name: &PackageName, version: &Version) -> Option<Vec<(PackageName, Constraint)>> {
        if self.is_virtual(name) {
            return Some(self.requirements(name, version));
        }

        self.metadata
            .get(&(name.clone(), version.clone()))
            .map(|metadata| metadata.require.clone())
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

    /// Add a package version's metadata, and record what it provides and replaces.
    pub(super) fn add_metadata(&mut self, mut metadata: PackageMetadata) {
        // A package already has its own name, so it adds nothing listing itself under
        // `replace` or `provide`. It would count as replaced by itself and be dropped
        // from the result.
        let own = metadata.name.clone();
        metadata.replace.retain(|(replaced, _)| *replaced != own);
        metadata.provide.retain(|(provided, _)| *provided != own);

        for (name, version) in metadata.replace.iter().chain(&metadata.provide) {
            self.add_provider(name, Provider::Package(metadata.name.clone()), version);
        }

        let key = (metadata.name.clone(), metadata.version.clone());
        self.metadata.insert(key, metadata);
    }
}

/// Virtual packages.
///
/// PubGrub can't say "any one of these packages". So a provided name gets one synthetic
/// version per provider, and each synthetic version requires its provider. Picking a
/// version of the name then means picking one of its providers.
impl Graph {
    /// Mark `name` as a virtual package.
    fn mark_virtual(&mut self, name: &PackageName) {
        self.virtuals.insert(name.clone());
    }

    /// One synthetic version per package that provides `name`, newest first.
    #[rustfmt::skip]
    fn virtual_versions(&self, name: &PackageName) -> Vec<Version> {
        let mut versions: Vec<Version> = self
            .synthetic(name)
            .map(|(version, _)| version)
            .collect();

        versions.sort_unstable_by(|a, b| b.cmp(a));
        versions
    }

    /// What the virtual package `name` at a synthetic `version` requires: its provider,
    /// or nothing for the root.
    #[rustfmt::skip]
    fn requirements(&self, name: &PackageName, version: &Version) -> Vec<(PackageName, Constraint)> {
        let provider = self
            .synthetic(name)
            .find(|(synthetic, _)| synthetic == version)
            .map(|(_, provider)| provider);

        match provider {
            Some(Provider::Package(provider)) => vec![(provider.clone(), Constraint::Any)],
            Some(Provider::Root) | None       => vec![],
        }
    }

    /// Each provider of `name`, with the synthetic version it is offered under.
    fn synthetic(&self, name: &PackageName) -> impl Iterator<Item = (Version, &Provider)> {
        self.providers
            .get(name)
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(index, (provider, version))| (synthetic_version(version, index), provider))
    }

    /// Add `provider` as providing `name` at `version`.
    fn add_provider(&mut self, name: &PackageName, provider: Provider, version: &Version) {
        self.providers
            .entry(name.clone())
            .or_default()
            .push((provider, version.clone()));
    }
}

/// The version offered for the `index`-th provider of a name.
///
/// The fourth segment carries the index, which tells apart several providers at one
/// provided version: two providers at `1.0.0` come back as `1.0` and `1.0.0.1`. That
/// keeps every synthetic version inside any `^1.0` or `>=1.0` range.
///
/// The segment is overwritten rather than appended, so a provided `1.2.3.4` at index 2
/// becomes `1.2.3.2`. A range doesn't tell versions that precise apart anyway. A branch
/// has no segment to carry the index, so two providers at one branch share a version,
/// and the first of them answers for it.
fn synthetic_version(version: &Version, index: usize) -> Version {
    match version {
        Version::Numeric(v) => {
            let mut segments = v.segments;
            segments[3] = index as u64;
            Version::Numeric(NumericVersion {
                segments,
                stability: v.stability,
                stability_seq: v.stability_seq,
                precision: 0,
            })
        }
        Version::Branch(_) => version.clone(),
    }
}
