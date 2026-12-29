//! The solve: PubGrub's questions, answered from the package graph.
//!
//! [`Solve`] implements PubGrub's `DependencyProvider`. PubGrub asks synchronously, so
//! `Solve` fetches what it's missing over the channel bridge from the async
//! [`Provider`](crate::provider::Provider), and hands it to the graph. The graph turns
//! packages and their relations into the edges PubGrub reads.
//!
//! The graph keeps learning as the solve reads packages, so a fact can arrive after
//! PubGrub was given an answer it changes. The solve then runs PubGrub again.

pub mod aliases;
pub mod conflicts;

mod graph;
mod virtuals;

pub use aliases::Aliases;
pub use conflicts::ConflictRule;

use graph::{Edges, Graph};

use crate::bridge::BridgeSender;
use crate::pubgrub::PubGrubPackage;
use crate::pubgrub::ranges::range_to_version;
use crate::resolver::ResolveError;

use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap, HashSet};

use phast_core::package::{PackageName, is_platform};
use phast_version::{Constraint, NumericVersion, Stability, Version, VersionSpec};

use pubgrub::{Dependencies, PackageResolutionStatistics, Ranges, resolve};

/// PubGrub's `DependencyProvider` for one resolution: it runs the solve and settles what
/// PubGrub picks.
pub struct Solve {
    /// Solver-side bridge handle used to send requests and receive responses.
    bridge: BridgeSender,
    /// Platform packages (php, ext-*), each at the one version the environment has.
    platform: HashMap<PackageName, Version>,
    /// What the solve has learned so far.
    ///
    /// PubGrub asks through `&self`, and only the solver's thread asks, so one `RefCell`
    /// is enough. Each question borrows it once.
    graph: RefCell<Graph>,
    /// What the current run told PubGrub.
    ///
    /// The graph keeps learning as the solve reads packages. If it would now answer one
    /// of these questions differently, the run worked from an old answer and has to solve
    /// again.
    answers: RefCell<Answers>,
    /// Preferred versions from the existing lock file.
    ///
    /// When a preferred version satisfies the requested range, it is returned
    /// immediately without fetching the full version list, which keeps the lock
    /// stable and saves a round-trip.
    preferences: HashMap<PackageName, Version>,
}

/// What the current run told PubGrub.
#[derive(Default)]
struct Answers {
    /// The versions given for each name.
    versions: HashMap<PackageName, Vec<Version>>,
    /// What the root and each package version were said to require.
    dependencies: HashMap<(PubGrubPackage, Version), Edges>,
}

impl Solve {
    /// A solve that answers PubGrub over `bridge`.
    ///
    /// The `root_*` arguments describe the root: what it requires, its own version,
    /// what it provides and replaces, and what it conflicts with. Every other argument
    /// becomes the field of the same name.
    #[rustfmt::skip]
    pub fn new(
        bridge: BridgeSender,
        platform: HashMap<PackageName, Version>,
        root_version: &Version,
        root_requires: Vec<(PackageName, Constraint)>,
        root_provides: &[(PackageName, VersionSpec)],
        root_conflicts: &[(PackageName, Constraint)],
        preferences: HashMap<PackageName, Version>,
    ) -> Self {
        let graph = RefCell::new(Graph::new(
            root_version,
            root_requires,
            root_provides,
            root_conflicts,
        ));
        let answers = RefCell::new(Answers::default());

        Self {
            bridge,
            platform,
            graph,
            answers,
            preferences,
        }
    }

    /// Run PubGrub, and settle what it picked into the packages to install.
    ///
    /// PubGrub blocks until it finishes, so call this on a blocking thread.
    ///
    /// When the graph learns a fact after PubGrub was given an answer that fact changes,
    /// such as a provider for a virtual name or a rule against a package, PubGrub runs
    /// again, whether that run succeeded or failed. Every extra run needs a fact the graph
    /// hadn't seen, so the loop ends, and it fetches nothing new.
    pub fn run(&self) -> Result<HashMap<PackageName, Version>, ResolveError> {
        loop {
            self.answers.replace(Answers::default());
            let solved = resolve(self, PubGrubPackage::Root, synthetic_root_version());

            // The graph knows the late facts from the start now.
            if self.answers_changed() {
                continue;
            }

            // The root and conflict rules exist only inside the solve.
            let picked = solved?
                .into_iter()
                .filter_map(|(package, version)| match package {
                    PubGrubPackage::Package(name) => Some((name, version)),
                    PubGrubPackage::Root | PubGrubPackage::Conflict(_) => None,
                })
                .collect();

            return self.settle(picked);
        }
    }

    /// Whether the graph would now answer one of the current run's questions differently.
    #[rustfmt::skip]
    fn answers_changed(&self) -> bool {
        let graph   = self.graph.borrow();
        let answers = self.answers.borrow();

        // A virtual name gains a version for each provider that arrives late.
        // A real package's list never changes once it's fetched.
        let versions = answers.versions.iter().any(|(name, given)| {
            graph.versions(name).as_ref() != Some(given)
        });

        // A version gains an edge for each conflict rule against it that arrives
        // after its dependencies were given. A requirement, the root's included,
        // widens for each provider at `*` that arrives late.
        let dependencies = answers.dependencies.iter().any(|((package, version), given)| {
            graph.dependencies(package, version).as_ref() != Some(given)
        });

        versions || dependencies
    }

    /// The packages to install from what PubGrub picked, or the names still missing.
    ///
    /// Platform, virtual and replaced packages are left out. Every name the root requires,
    /// and every name a kept package requires, then has to be kept or provided. Only what
    /// the picked versions declare counts, not what other versions of them do.
    #[rustfmt::skip]
    fn settle(
        &self,
        picked: HashMap<PackageName, Version>,
    ) -> Result<HashMap<PackageName, Version>, ResolveError> {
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

        // The root's platform requirements constrain the environment, and nothing installs them.
        let root = graph
            .root_names()
            .filter(|name| !self.platform.contains_key(*name));

        let unresolved: BTreeSet<String> = root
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

    /// The versions of `name`: fetched from the dispatcher and cached for a real package,
    /// synthesized from its providers for a virtual one.
    #[rustfmt::skip]
    fn fetch_versions(
        &self,
        name: &PackageName,
    ) -> Result<Vec<Version>, ResolveError> {
        let mut graph = self.graph.borrow_mut();

        // The graph answers for a name it has seen,
        // so each registry is asked once per name.
        let versions = match graph.versions(name) {
            Some(versions) => versions,
            None => {
                let fetched = self.bridge.versions(name)?;
                graph.add_versions(name, fetched);
                graph.versions(name).expect("the graph knows every name it was just told about")
            },
        };

        self.answers.borrow_mut()
            .versions
            .insert(name.clone(), versions.clone());

        Ok(versions)
    }

    /// What `name` at `version` requires: read from the dispatcher for a real package,
    /// its provider for a virtual one.
    #[rustfmt::skip]
    fn fetch_dependencies(
        &self, name: &PackageName,
        version: &Version,
    ) -> Result<Edges, ResolveError> {
        let mut graph = self.graph.borrow_mut();

        let package = PubGrubPackage::Package(name.clone());
        // The graph answers for a version it has read,
        // so each registry is asked once per version.
        let dependencies = match graph.dependencies(&package, version) {
            Some(dependencies) => dependencies,
            None => {
                let metadata = self.bridge.metadata(name, version)?;
                graph.add_metadata(metadata);
                graph.dependencies(&package, version).expect("the graph knows every version it was just told about")
            },
        };

        self.answers.borrow_mut()
            .dependencies
            .insert((package, version.clone()), dependencies.clone());

        Ok(dependencies)
    }
}

/// The synthetic version of the root package. It never appears in the output.
///
/// PubGrub knows the root by this version. It is also the root's own version when the
/// manifest declares none.
pub(crate) fn synthetic_root_version() -> Version {
    Version::Numeric(NumericVersion {
        segments: [0, 0, 0, 0],
        stability: Stability::Stable,
        stability_seq: 0,
        precision: 0,
    })
}

/// Priority bands for PubGrub package resolution (all wrapped in `Reverse`).
/// Smaller values come first.
const PRIORITY_ROOT: usize = 0;
const PRIORITY_PLATFORM: usize = 1;

/// Conflict rules go early, since nothing is fetched for them.
const PRIORITY_RULE: usize = 1;

/// Real packages not fetched yet go after fetched ones, since their version count is unknown.
const PRIORITY_UNKNOWN_REAL: usize = usize::MAX >> 1;

/// Virtual packages go last, so their providers are read first.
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
    /// root first, then platform packages and conflict rules, then real packages ordered
    /// by fewest known versions (most constrained first), then virtual packages last.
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
                Reverse(PRIORITY_RULE)
            },
        }
    }

    /// Select a version of `package` within `range`, fetching from the dispatcher
    /// on first access.
    ///
    /// A locked preference wins outright when it fits the range, which is what holds
    /// a lock steady across re-resolutions. Otherwise, the first version in range is
    /// taken, so the provider's newest-first ordering is what makes that the newest fit.
    /// A virtual package gets a placeholder derived from the range, so PubGrub can keep
    /// solving. A conflict rule picks its own version.
    fn choose_version(
        &self,
        package: &PubGrubPackage,
        range: &Ranges<Version>,
    ) -> Result<Option<Version>, ResolveError> {
        match package {
            PubGrubPackage::Root => {
                let root_version = synthetic_root_version();
                Ok(range.contains(&root_version).then_some(root_version))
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

                // Versions come newest first, so the first one in range is the newest
                // that fits. A virtual name gets one version per provider.
                let versions = self.fetch_versions(name)?;
                if !versions.is_empty() {
                    return Ok(versions.into_iter().find(|v| range.contains(v)));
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
                Ok(ConflictRule::choose_version(range))
            },
        }
    }

    /// What `package` at `version` requires. A platform package requires nothing, and
    /// a real version is read from the dispatcher the first time it's asked about.
    #[expect(clippy::let_and_return, reason = "every arm names its edges, so the arms read alike")]
    fn get_dependencies(
        &self,
        package: &PubGrubPackage,
        version: &Version,
    ) -> Result<Dependencies<PubGrubPackage, Ranges<Version>, String>, ResolveError> {
        let edges = match package {
            PubGrubPackage::Root if *version != synthetic_root_version() => {
                return Ok(Dependencies::Unavailable("unknown root version".into()));
            },
            PubGrubPackage::Package(name) if self.platform.contains_key(name) => {
                let edges = Edges::default();
                edges
            },
            PubGrubPackage::Package(name) => {
                let edges = self.fetch_dependencies(name, version)?;
                edges
            },
            PubGrubPackage::Root => {
                let graph = self.graph.borrow();
                let edges = graph
                    .dependencies(package, version)
                    .expect("the graph always knows the root");

                // PubGrub reads the root first, before any provider is known. A provider
                // at `*` read later widens the root's requirements, so the root's edges
                // are recorded too, and a run that used the narrow ones solves again.
                self.answers.borrow_mut()
                    .dependencies
                    .insert((package.clone(), version.clone()), edges.clone());
                edges
            },
            PubGrubPackage::Conflict(_) => {
                let graph = self.graph.borrow();
                let edges = graph
                    .dependencies(package, version)
                    .expect("the graph always knows its rules");
                edges
            },
        };

        Ok(Dependencies::Available(edges))
    }
}
