//! Virtual packages: names no registry serves, answered from what other packages provide.

use std::collections::{HashMap, HashSet};

use phast_core::package::PackageName;
use phast_version::{Constraint, NumericVersion, Version, VersionSpec};

/// Virtual names, and who provides each of them.
///
/// PubGrub can't say "any one of these packages". So a provided name gets one synthetic
/// version per provider, and each synthetic version requires its provider. Picking a
/// version of the name then means picking one of its providers.
#[derive(Default)]
pub(super) struct Virtuals {
    /// Package names not served by any registry, and names the root provides.
    names: HashSet<PackageName>,
    /// Who provides or replaces each name, the root included, at the version it provides.
    providers: HashMap<PackageName, Vec<(Provider, Version)>>,
}

/// A package that provides or replaces a name, or the root.
///
/// The root has nothing to install, so a name it provides needs nothing extra.
enum Provider {
    Package(PackageName),
    Root,
}

impl Virtuals {
    /// Mark `name` as a virtual package.
    pub(super) fn mark(&mut self, name: &PackageName) {
        self.names.insert(name.clone());
    }

    /// Whether `name` is a virtual package.
    pub(super) fn contains(&self, name: &PackageName) -> bool {
        self.names.contains(name)
    }

    /// Add the root as providing `name` at `spec`, where `root` is the root's own version.
    ///
    /// No registry is asked about a name the root provides, so it's virtual from the start.
    #[rustfmt::skip]
    pub(super) fn add_root_provider(
        &mut self,
        name: &PackageName,
        spec: &VersionSpec,
        root: &Version,
    ) {
        self.add(name, Provider::Root, provided(spec, root));
        self.mark(name);
    }

    /// Add `provider` at `version` as providing `name` at `spec`.
    #[rustfmt::skip]
    pub(super) fn add_provider(
        &mut self,
        name: &PackageName,
        spec: &VersionSpec,
        provider: &PackageName,
        version: &Version,
    ) {
        self.add(name, Provider::Package(provider.clone()), provided(spec, version));
    }

    /// Whether the root provides or replaces `name`.
    pub(super) fn is_root_provided(&self, name: &PackageName) -> bool {
        self.providers.get(name).is_some_and(|providers| {
            providers
                .iter()
                .any(|(provider, _)| matches!(provider, Provider::Root))
        })
    }

    /// One synthetic version per package that provides `name`, newest first.
    #[rustfmt::skip]
    pub(super) fn versions(&self, name: &PackageName) -> Vec<Version> {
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
    pub(super) fn requirements(&self, name: &PackageName, version: &Version) -> Vec<(PackageName, Constraint)> {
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
    fn add(&mut self, name: &PackageName, provider: Provider, version: Version) {
        self.providers
            .entry(name.clone())
            .or_default()
            .push((provider, version));
    }
}

/// The version `spec` provides a name at, for a provider at `declared`.
///
/// `self.version` is the provider's own version. `*` is too, for now, so a `*` provider
/// only fits the ranges that contain its own version.
#[rustfmt::skip]
fn provided(spec: &VersionSpec, declared: &Version) -> Version {
    match spec {
        VersionSpec::SelfVersion | VersionSpec::Any => declared.clone(),
        VersionSpec::Exact(version)                 => version.clone(),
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
