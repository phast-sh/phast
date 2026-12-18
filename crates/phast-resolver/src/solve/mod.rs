//! The package graph PubGrub solves.
//!
//! [`Solve`] implements PubGrub's `DependencyProvider`, answering its synchronous questions
//! from the async [`Provider`](crate::provider::Provider) on the other side of the channel
//! bridge. It is the inverse direction from the `Provider` implementations themselves: those
//! say where a package comes from, this one hands what they say to the solver.
//!
//! ## Virtual package support
//!
//! When no registry serves a package, or the root provides it, the graph marks it virtual
//! and answers it from what other packages provide. It gives it the lowest possible priority
//! so that real packages (and their `provide` declarations) are processed first. Each package
//! is asked about as soon as it shows up, so a virtual one is ranked last from the start. Its
//! versions aren't cached: they're rebuilt from the providers read so far, which by then includes
//! every provider the real packages declared. If there are none, a placeholder version derived
//! from the constraint range is returned so PubGrub never gets stuck on a virtual package.

pub mod aliases;
pub mod conflicts;

mod graph;

pub use aliases::Aliases;
pub use conflicts::ConflictRule;

use graph::Graph;

use crate::bridge::BridgeSender;
use crate::pubgrub::PubGrubPackage;
use crate::pubgrub::ranges::{constraint_to_range, range_to_version};
use crate::resolver::ResolveError;

use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap, HashSet};

use phast_core::package::{PackageName, is_platform};
use phast_version::{Constraint, Version};

use pubgrub::{Dependencies, DependencyConstraints, PackageResolutionStatistics, Ranges, resolve};

/// PubGrub's `DependencyProvider`, answered over the channel bridge by the async
/// [`Provider`](crate::provider::Provider) the caller supplied.
pub struct Solve {
    /// Solver-side bridge handle used to send requests and receive responses.
    bridge: BridgeSender,
    /// Platform packages (php, ext-*) are pre-seeded with a fixed single version.
    platform: HashMap<PackageName, Version>,
    /// The version the synthetic root resolves at: the manifest's own where it
    /// declares one, and a synthetic `0.0.0.0` where it does not.
    root_version: Version,
    /// The root package's dependencies: the project requirements as resolved ranges.
    root_deps: DependencyConstraints<PubGrubPackage, Ranges<Version>>,
    /// What the solve has learned so far.
    ///
    /// PubGrub asks through `&self`, and only the solver's thread asks, so one `RefCell`
    /// is enough. Each question borrows it once.
    graph: RefCell<Graph>,
    /// Preferred versions from the existing lock file.
    ///
    /// When a preferred version satisfies the requested range, it is returned
    /// immediately without fetching the full version list, which keeps the lock
    /// stable and saves a round-trip.
    preferences: HashMap<PackageName, Version>,
    /// Versions excluded by `[conflict]` declarations in the manifest.
    ///
    /// Maps each conflicted package to the range of versions that must not be selected.
    /// Applied in `choose_version` before returning a candidate to PubGrub.
    conflicts: HashMap<PackageName, Ranges<Version>>,
}

impl Solve {
    /// A solve that answers PubGrub over `bridge`.
    ///
    /// `root_provides` holds the root's own `[provide]` and `[replace]`. Every other
    /// argument becomes the field of the same name.
    pub fn new(
        bridge: BridgeSender,
        platform: HashMap<PackageName, Version>,
        root_version: Version,
        root_deps: DependencyConstraints<PubGrubPackage, Ranges<Version>>,
        root_provides: &[(PackageName, Version)],
        preferences: HashMap<PackageName, Version>,
        conflicts: HashMap<PackageName, Ranges<Version>>,
    ) -> Self {
        let graph = RefCell::new(Graph::new(root_provides));
        Self {
            bridge,
            platform,
            root_version,
            root_deps,
            graph,
            preferences,
            conflicts,
        }
    }

    /// Run PubGrub, and settle what it picked into the packages to install.
    ///
    /// PubGrub blocks until it finishes, so call this on a blocking thread.
    pub fn run(&self) -> Result<HashMap<PackageName, Version>, ResolveError> {
        let selected = resolve(self, PubGrubPackage::Root, self.root_version.clone())?;

        // The root and conflict rules exist only inside the solve.
        let picked = selected
            .into_iter()
            .filter_map(|(package, version)| match package {
                PubGrubPackage::Package(name) => Some((name, version)),
                PubGrubPackage::Root | PubGrubPackage::Conflict(_) => None,
            })
            .collect();

        self.settle(picked)
    }

    /// The packages to install from what PubGrub picked, or the names still missing.
    ///
    /// Platform, virtual and replaced packages are left out. Every name the root requires,
    /// and every name a kept package requires, then has to be kept or provided. Only what
    /// the picked versions declare counts, not what other versions of them do.
    #[rustfmt::skip]
    fn settle(&self, picked: HashMap<PackageName, Version>) -> Result<HashMap<PackageName, Version>, ResolveError> {
        let graph = self.graph.borrow();

        // A package that was also picked replaces this one, so install that one instead.
        let replaced: HashSet<&PackageName> = graph
            .metadata(&picked)
            .into_iter()
            .flat_map(|metadata| &metadata.replace)
            .map(|(name, _)| name)
            .collect();

        // Platform packages describe the environment, and virtual ones have nothing to install.
        let kept: HashMap<PackageName, Version> = picked
            .into_iter()
            .filter(|(name, _)| !self.platform.contains_key(name))
            .filter(|(name, _)| !graph.is_virtual(name))
            .filter(|(name, _)| !replaced.contains(name))
            .collect();

        let provided: HashSet<&PackageName> = graph
            .metadata(&kept)
            .into_iter()
            .flat_map(|metadata| metadata.provide.iter().chain(&metadata.replace))
            .map(|(name, _)| name)
            .collect();

        // A kept package's platform requirements (php, ext-*, lib-*, composer-*) are
        // checked against the environment, not here.
        let required = graph
            .metadata(&kept)
            .into_iter()
            .flat_map(|metadata| &metadata.require)
            .map(|(name, _)| name)
            .filter(|name| !is_platform(name.as_str()));

        let unresolved: BTreeSet<String> = self
            .root_names()
            .chain(required)
            .filter(|name| !kept.contains_key(*name))
            .filter(|name| !provided.contains(*name))
            .filter(|name| !graph.is_root_provided(name))
            .map(|name| name.as_str().to_owned())
            .collect();

        match unresolved.is_empty() {
            true  => Ok(kept),
            false => Err(ResolveError::Unresolved(unresolved.into_iter().collect())),
        }
    }

    /// The real packages the root requires. Platform packages are left out: they
    /// constrain the environment, and nothing installs them.
    fn root_names(&self) -> impl Iterator<Item = &PackageName> {
        self.root_deps
            .iter()
            .filter_map(|(package, _)| match package {
                PubGrubPackage::Package(name) => Some(name),
                PubGrubPackage::Root | PubGrubPackage::Conflict(_) => None,
            })
            .filter(|name| !self.platform.contains_key(*name))
    }

    /// The versions of `name`: fetched from the dispatcher and cached for a real package,
    /// synthesized from its providers for a virtual one.
    #[rustfmt::skip]
    fn fetch_versions(&self, name: &PackageName) -> Result<Vec<Version>, ResolveError> {
        let mut graph = self.graph.borrow_mut();

        // The graph answers for a name it has seen,
        // so each registry is asked once per name.
        if let Some(versions) = graph.versions(name) {
            return Ok(versions);
        }

        // Ask the registries, and tell the graph what they said.
        // An empty answer makes the name virtual.
        let versions = self.bridge.versions(name)?;
        graph.add_versions(name, versions);

        Ok(graph.versions(name).expect("the graph knows every name it was just told about"))
    }

    /// What `name` at `version` requires: read from the dispatcher for a real package,
    /// its provider for a virtual one.
    #[rustfmt::skip]
    fn fetch_dependencies(&self, name: &PackageName, version: &Version) -> Result<Vec<(PackageName, Constraint)>, ResolveError> {
        let mut graph = self.graph.borrow_mut();

        // The graph answers for a version it has read,
        // so each registry is asked once per version.
        if let Some(dependencies) = graph.dependencies(name, version) {
            return Ok(dependencies);
        }

        // Ask the registries what this version declares, and tell the graph.
        let metadata = self.bridge.metadata(name, version)?;
        graph.add_metadata(metadata);

        Ok(graph.dependencies(name, version).expect("the graph knows every version it was just told about"))
    }
}

/// Priority bands for PubGrub package resolution (all wrapped in `Reverse`).
/// Smaller value = higher priority.
const PRIORITY_ROOT: usize = 0;
const PRIORITY_PLATFORM: usize = 1;

/// Not-yet-queried real packages: below any known count but well above virtual.
const PRIORITY_UNKNOWN_REAL: usize = usize::MAX >> 1;
const PRIORITY_VIRTUAL: usize = usize::MAX;

#[rustfmt::skip]
impl pubgrub::DependencyProvider for Solve {
    type P        = PubGrubPackage;
    type V        = Version;
    type VS       = Ranges<Version>;
    type Priority = Reverse<usize>;
    type M        = String;
    type Err      = ResolveError;

    /// Assign a resolution priority using the `PRIORITY_*` bands:
    /// root first, then platform packages, then real packages ordered by fewest
    /// known versions (most constrained first), then virtual packages last.
    fn prioritize(
        &self,
        package: &PubGrubPackage,
        _range: &Ranges<Version>,
        _stats: &PackageResolutionStatistics,
    ) -> Self::Priority {
        match package {
            PubGrubPackage::Root => {
                Reverse(PRIORITY_ROOT)
            },
            PubGrubPackage::Package(name) if self.platform.contains_key(name) => {
                Reverse(PRIORITY_PLATFORM)
            },
            PubGrubPackage::Package(name) => {
                // TODO: asking about each new package here is what ranks a virtual one last
                //       before the solver reaches it, but it blocks on one round trip per package,
                //       one after another, which made a cold resolve about five times slower. Off
                //       until the packages of a dependency list can be asked about together.
                //
                // if !self.graph.borrow().is_known(name) {
                //     let _ = self.fetch_versions(name);
                // }

                let graph = self.graph.borrow();

                // Virtual packages have the lowest priority so all real packages
                // (and their `provide` declarations) are processed before we try to satisfy them.
                if graph.is_virtual(name) {
                    return Reverse(PRIORITY_VIRTUAL);
                }

                // Fewer known versions = more constrained = higher priority.
                // +2 keeps the result above ROOT (0) and PLATFORM (1).
                //
                // Not-yet-queried packages fall back to PRIORITY_UNKNOWN_REAL,
                // which is distinct from PRIORITY_VIRTUAL and not fed through
                // saturating_add to avoid the sentinel collision.
                let priority = match graph
                    .version_count(name)
                {
                    Some(count) => count.saturating_add(2),
                    None => PRIORITY_UNKNOWN_REAL,
                };

                Reverse(priority)
            },
            PubGrubPackage::Conflict(_) => {
                unreachable!("conflict rules aren't part of the solve yet")
            },
        }
    }

    /// Select a version of `package` within `range`, fetching from the dispatcher
    /// on first access.
    ///
    /// A locked preference wins outright when it fits the range, which is what holds
    /// a lock steady across re-resolutions. Otherwise, the first version in range is
    /// taken, once anything `[conflict]` excludes has been dropped, so the provider's
    /// newest-first ordering is what makes that the newest fit. A virtual package
    /// gets a placeholder derived from the range, so PubGrub can keep solving.
    fn choose_version(
        &self,
        package: &PubGrubPackage,
        range: &Ranges<Version>,
    ) -> Result<Option<Version>, ResolveError> {
        match package {
            PubGrubPackage::Root => {
                let version = &self.root_version;
                Ok(range.contains(version).then(|| version.clone()))
            },
            PubGrubPackage::Package(name) => {
                if let Some(v) = self.platform.get(name) {
                    return Ok(range.contains(v).then(|| v.clone()));
                }

                // Prefer the locked version when it satisfies the range. This keeps
                // the lock stable across re-resolutions (e.g. after `phast add`).
                if let Some(preferred) = self.preferences.get(name)
                    && range.contains(preferred)
                {
                    return Ok(Some(preferred.clone()));
                }

                let versions = self.fetch_versions(name)?;
                if !versions.is_empty() {
                    let allowed: Vec<Version> = match self.conflicts.get(name) {
                        Some(conflict_range) => versions
                            .into_iter()
                            .filter(|v| !conflict_range.contains(v))
                            .collect(),
                        None => versions,
                    };
                    return Ok(allowed.into_iter().find(|v| range.contains(v)));
                }

                // No provider serves the package. If it is now a known virtual,
                // synthesize a placeholder version from the range so PubGrub can
                // continue. The placeholder is filtered from the final resolution.
                let graph = self.graph.borrow();
                if graph.is_virtual(name) {
                    return Ok(Some(range_to_version(range)));
                }

                Ok(None)
            },
            PubGrubPackage::Conflict(_) => {
                unreachable!("conflict rules aren't part of the solve yet")
            },
        }
    }

    /// Fetch the dependency map for `package` at `version` from the dispatcher.
    /// Returns platform packages as dependency-free and the root package with
    /// its pre-computed requirement ranges.
    fn get_dependencies(
        &self,
        package: &PubGrubPackage,
        version: &Version,
    ) -> Result<Dependencies<PubGrubPackage, Ranges<Version>, String>, ResolveError> {
        match package {
            PubGrubPackage::Root if version == &self.root_version => {
                Ok(Dependencies::Available(by_name(self.root_deps.clone())))
            },
            PubGrubPackage::Root => {
                Ok(Dependencies::Unavailable("unknown root version".into()))
            },
            PubGrubPackage::Package(name) if self.platform.contains_key(name) => {
                Ok(Dependencies::Available(DependencyConstraints::default()))
            },
            PubGrubPackage::Package(name) => {
                let dependencies = self.fetch_dependencies(name, version)?;
                Ok(available(&dependencies))
            },
            PubGrubPackage::Conflict(_) => {
                unreachable!("conflict rules aren't part of the solve yet")
            },
        }
    }
}

/// `requirements` as PubGrub dependencies.
///
/// Each one points at the package by its name, even a virtual one. Nothing here knows
/// a name is virtual: the graph finds that out when PubGrub first asks for its versions.
fn available(
    requirements: &[(PackageName, Constraint)],
) -> Dependencies<PubGrubPackage, Ranges<Version>, String> {
    let dependencies = requirements.iter().map(|(name, constraint)| {
        (
            PubGrubPackage::Package(name.clone()),
            constraint_to_range(constraint),
        )
    });

    Dependencies::Available(by_name(dependencies))
}

/// `dependencies` in package-name order.
///
/// The solver breaks ties between equally ranked packages by the order it first saw them.
/// Dependency lists don't arrive in a fixed order, so without sorting, the same project
/// could resolve differently from one run to the next.
fn by_name(
    dependencies: impl IntoIterator<Item = (PubGrubPackage, Ranges<Version>)>,
) -> DependencyConstraints<PubGrubPackage, Ranges<Version>> {
    let mut dependencies: Vec<_> = dependencies.into_iter().collect();

    dependencies.sort_by(|(a, _), (b, _)| a.cmp(b));
    dependencies.into_iter().collect()
}
