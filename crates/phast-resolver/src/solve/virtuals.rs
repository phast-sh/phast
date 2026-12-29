//! Virtual packages: names no registry serves, answered from what other packages provide.

use crate::pubgrub::ranges::constraint_to_range;

use std::collections::{HashMap, HashSet};

use phast_core::package::PackageName;
use phast_version::{Constraint, NumericVersion, Version, VersionSpec};

use pubgrub::Ranges;

/// Virtual names, and who provides each of them.
///
/// PubGrub can't say "any one of these packages". So a provided name gets one synthetic
/// version per provider, and each synthetic version requires its provider. Picking a
/// version of the name then means picking one of its providers.
#[derive(Default)]
pub(super) struct Virtuals {
    /// Package names not served by any registry, and names the root provides.
    names: HashSet<PackageName>,
    /// Who provides or replaces each name, the root included.
    providers: HashMap<PackageName, Vec<Offer>>,
}

/// A package that provides or replaces a name, or the root.
///
/// The root has nothing to install, so a name it provides needs nothing extra.
enum Provider {
    Package(PackageName),
    Root,
}

/// One provider of a name: who it is, what it declared, and its own version.
#[rustfmt::skip]
struct Offer {
    provider: Provider,
    spec:     VersionSpec,
    declared: Version,
}

impl Offer {
    /// The version the name is provided at.
    ///
    /// `self.version` is the provider's own version. A `*` provider is offered at its
    /// own version too, and [`Virtuals::range`] lets it fit every requirement.
    #[rustfmt::skip]
    fn version(&self) -> Version {
        match &self.spec {
            VersionSpec::SelfVersion | VersionSpec::Any => self.declared.clone(),
            VersionSpec::Exact(version)                 => version.clone(),
        }
    }
}

#[rustfmt::skip]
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
    pub(super) fn add_root_provider(
        &mut self,
        name: &PackageName,
        spec: &VersionSpec,
        root: &Version,
    ) {
        self.add(name, spec, root, Provider::Root);
        self.mark(name);
    }

    /// Add `provider` at `version` as providing `name` at `spec`.
    pub(super) fn add_provider(
        &mut self,
        name:     &PackageName,
        spec:     &VersionSpec,
        version:  &Version,
        provider: &PackageName,
    ) {
        self.add(name, spec, version, Provider::Package(provider.clone()));
    }

    /// Whether the root provides or replaces `name`.
    pub(super) fn is_root_provided(&self, name: &PackageName) -> bool {
        self.providers.get(name).is_some_and(|providers| {
            providers
                .iter()
                .any(|offer| matches!(offer.provider, Provider::Root))
        })
    }

    /// One synthetic version per package that provides `name`, newest first.
    pub(super) fn versions(&self, name: &PackageName) -> Vec<Version> {
        let mut versions: Vec<Version> = self
            .offers(name)
            .map(|(version, _)| version)
            .collect();

        versions.sort_unstable_by(|a, b| b.cmp(a));
        versions
    }

    /// What the virtual package `name` at a synthetic `version` requires: its provider,
    /// or nothing for the root.
    pub(super) fn requirements(&self, name: &PackageName, version: &Version) -> Vec<(PackageName, Constraint)> {
        let provider = self
            .offers(name)
            .find(|(synthetic, _)| synthetic == version)
            .map(|(_, offer)| &offer.provider);

        match provider {
            Some(Provider::Package(provider)) => vec![(provider.clone(), Constraint::Any)],
            Some(Provider::Root) | None       => vec![],
        }
    }

    /// The versions of `name` that `constraint` accepts: its own range, plus the version
    /// of every provider at `*`.
    pub(super) fn range(&self, name: &PackageName, constraint: &Constraint) -> Ranges<Version> {
        self.offers(name)
            .filter(|(_, offer)| offer.spec == VersionSpec::Any)
            .fold(constraint_to_range(constraint), |range, (version, _)| {
                range.union(&Ranges::singleton(version))
            })
    }

    /// Each offer of `name`, with the synthetic version it is offered under.
    fn offers(&self, name: &PackageName) -> impl Iterator<Item = (Version, &Offer)> {
        self.providers
            .get(name)
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(index, offer)| {
                (synthetic_version(&offer.version(), index), offer)
            })
    }

    /// Add `provider`, at its own version `declared`, as providing `name` at `spec`.
    fn add(
        &mut self,
        name:     &PackageName,
        spec:     &VersionSpec,
        declared: &Version,
        provider: Provider,
    ) {
        let offer = Offer {
            provider,
            spec:     spec.clone(),
            declared: declared.clone(),
        };

        self.providers
            .entry(name.clone())
            .or_default()
            .push(offer);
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
