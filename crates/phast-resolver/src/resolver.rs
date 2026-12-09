//! The top-level `resolve` function.
//!
//! Entry point for `phast install` and `phast update`. Takes a root set of
//! (package, constraint) requirements, a provider, and optional locked versions,
//! and returns a `Resolution`.
//!
//! ## What a lock contributes
//!
//! Every mode runs the same solve; a lock never bypasses one. Without a lock there is
//! nothing to steady the result. With one, its versions arrive as `preferences` and are
//! taken wherever they still fit. `phast update` goes further and turns the packages it
//! was not asked to update into exact `locked_pins`, leaving only the named ones free
//! to move.

use crate::bridge::build_channel;
use crate::bridge::dispatcher::Dispatcher;
use crate::bridge::virtual_registry::VirtualRegistry;
use crate::hints;
use crate::provider::Provider;
use crate::provider::pubgrub::{PubGrubAdapter, PubGrubPackage};
use crate::ranges::constraint_to_range;
use crate::reporter;
use crate::resolution::Resolution;
use crate::solve::{Aliases, Relations};

use std::collections::{HashMap, HashSet};

use phast_core::package::PackageName;
use phast_version::{Constraint, NumericVersion, RequireSpec, Stability, Version, VersionSpec};

use pubgrub::{PubGrubError, Ranges, resolve as pb_resolve};
use thiserror::Error;

/// Why a resolution produced no `Resolution`.
#[derive(Debug, Error)]
pub enum ResolveError {
    /// No set of versions satisfies every constraint; carries the rendered conflict tree.
    #[error("[dependency conflict] {0}")]
    Conflict(String),

    /// The solve asked for a package and no source could answer.
    #[error("[package not found] {0}")]
    NotFound(String),

    /// Requirements that ended up with nothing behind them. Carries the names rather
    /// than the message so callers can report them their own way.
    #[error("{}", hints::unresolved_requirements(.0))]
    Unresolved(Vec<String>),

    /// A provider failed to answer, so the solve could not continue.
    #[error("[provider error] {0}")]
    Provider(#[from] anyhow::Error),

    /// The solver itself misbehaved, a panicked task for instance, rather than the
    /// requirements being unsatisfiable.
    #[error("[internal error] {0}")]
    Internal(String),
}

/// Per-call configuration for [`resolve`].
#[derive(Debug, Default)]
pub struct ResolveOptions {
    /// The root manifest's declared version, if any. Root `[provide]`/`[replace]`
    /// specs resolve against it: `self.version` and `*` become this version (the
    /// monorepo-root case). `None` falls back to the synthetic root version.
    pub root_version: Option<Version>,
    /// Packages pinned to an exact version (used by `phast update` to hold non-targeted packages steady).
    pub locked_pins: HashMap<PackageName, Version>,
    /// Preferred versions from an existing lock file (used to minimize churn on stale re-resolution).
    pub preferences: HashMap<PackageName, Version>,
    /// Virtual packages this project declares it provides in `[provide]`, as
    /// version specs (`self.version`, `*`, or an exact version).
    pub provide: HashMap<PackageName, VersionSpec>,
    /// Packages this project declares it replaces in `[replace]`, as
    /// version specs (`self.version`, `*`, or an exact version).
    pub replace: HashMap<PackageName, VersionSpec>,
    /// Packages declared incompatible with this project in `[conflict]`, as
    /// specs resolved against the root version (so `self.version` is honored).
    ///
    /// Versions of these packages that fall within the resolved constraint are
    /// excluded from `choose_version` so the solver never selects them.
    /// If a transitive dep strictly requires a conflicting version, resolution fails.
    pub conflict: HashMap<PackageName, RequireSpec>,
    /// Package names known to be dev-only in the previous lock file.
    ///
    /// Used to filter `locked_pins` in no-dev solves: dev packages must not be
    /// injected as root-level requirements into a prod-only resolution.
    pub dev_package_names: HashSet<PackageName>,
}

/// A direct dependency requirement passed to the resolver.
pub struct Requirement {
    /// The package name, e.g. `psr/log`.
    pub name: PackageName,
    /// The manifest value, e.g. `^3.0` or `self.version`. Resolved against the
    /// root version inside `resolve`.
    pub spec: RequireSpec,
    /// Whether this requirement originates from `require-dev`.
    ///
    /// The resolver uses this to populate `Resolution::dev_package_names`:
    /// packages that are only reachable via dev requirements are tagged as dev.
    pub is_dev: bool,
}

/// Resolve a set of requirements against a provider.
///
/// Pass `ResolveOptions::default()` for a fresh install.
///
/// ## Dev/prod split
///
/// Requirements with `is_dev = true` trigger a two-pass resolution:
/// 1. Full pass (prod + dev): produces the actual lock content and warms the metadata cache.
/// 2. Prod-only pass: re-solves without dev requirements against the now-warm cache (no network I/O).
///
/// Packages present only in the full set are tagged as dev in `Resolution::dev_package_names`.
/// A package reachable via both prod and dev graphs stays in prod.
#[rustfmt::skip]
pub async fn resolve(
    requirements: Vec<Requirement>,
    provider: impl Provider + Clone + 'static,
    platform: HashMap<PackageName, Version>,
    options: ResolveOptions,
) -> Result<Resolution, ResolveError> {
    let ResolveOptions {
        root_version,
        locked_pins,
        preferences,
        provide,
        replace,
        conflict,
        dev_package_names,
    } = options;

    // The root's [provide] and [replace] both make the named package virtual,
    // satisfied by the root at the declared version: provide for a virtual
    // interface, replace to shadow a real package. Specs resolve against the root's
    // own version (self.version and * become it, the monorepo-root case), falling
    // back to the synthetic root version when the manifest declares none.
    // Mechanically identical for suppression, so they seed one list.
    let version = root_version
        .unwrap_or_else(synthetic_root_version);
    let root_provides: Vec<(PackageName, Version)> = provide
        .into_iter()
        .chain(replace)
        .map(|(name, spec)| (name, spec.resolve(&version)))
        .collect();

    // The root's inline aliases, taken before the requirements split into prod and dev.
    let aliases = Aliases::new(&requirements);
    let (prod_reqs, dev_reqs): (
        Vec<Requirement>,
        Vec<Requirement>,
    ) = requirements
        .into_iter()
        .partition(|r| !r.is_dev);

    // require/require-dev/conflict resolve their specs against the same root
    // version as replace/provide above, so `self.version` in the root binds to it.
    let prod_pairs: Vec<(PackageName, Constraint)> = prod_reqs
        .into_iter()
        .map(|r| (r.name, r.spec.resolve(&version)))
        .collect();
    let dev_pairs: Vec<(PackageName, Constraint)> = dev_reqs
        .into_iter()
        .map(|r| (r.name, r.spec.resolve(&version)))
        .collect();
    let conflicts: HashMap<PackageName, Ranges<Version>> = conflict
        .into_iter()
        .map(|(name, spec)| (name, constraint_to_range(&spec.resolve(&version))))
        .collect();

    // TODO: group `conflicts`, `root_provides` and `aliases` into a `Root` type,
    //       built from the root manifest in one place instead of one by one above.
    let relations = Relations::new(&root_provides);
    let resolver = Resolver {
        provider,
        platform,
        preferences,
        conflicts,
        root_provides,
        aliases,
        relations,
    };

    if dev_pairs.is_empty() {
        // No dev requirements: single pass, dev_package_names is always empty.
        // Filter locked_pins to exclude dev packages from the previous lock so they
        // are not injected as root-level requirements into this prod-only solve.
        let prod_pins: HashMap<PackageName, Version> = locked_pins
            .into_iter()
            .filter(|(name, _)| !dev_package_names.contains(name))
            .collect();
        let prod_packages = resolver.run(prod_pairs, &prod_pins).await?;

        return Ok(Resolution {
            packages: prod_packages,
            dev_package_names: HashSet::new(),
        });
    }

    // Two-pass resolution:
    //
    // Pass 1: full (prod + dev) with locked_pins. This is the authoritative
    // solve that produces the actual lock content. Running it first warms the
    // provider's in-memory metadata cache for all packages.
    //
    // Pass 2: prod-only, no locked_pins. Locked pins are omitted because they
    // may reference dev-only packages; injecting them would pull those packages
    // into the prod solver and corrupt the dev/prod split. Because pass 1 already
    // fetched metadata for every package, this pass incurs zero additional network I/O,
    // it is a pure CPU re-solve against the warm cache.
    let all_pairs: Vec<(PackageName, Constraint)> = prod_pairs
        .iter()
        .cloned()
        .chain(dev_pairs)
        .collect();

    let all_packages  = resolver.run(all_pairs, &locked_pins).await?;
    let prod_packages = resolver.run(prod_pairs, &HashMap::new()).await?;

    let dev_package_names: HashSet<PackageName> = all_packages
        .keys()
        .filter(|name| !prod_packages.contains_key(*name))
        .cloned()
        .collect();

    Ok(Resolution {
        packages: all_packages,
        dev_package_names,
    })
}

/// Build a PubGrub root dependency map from a list of `(name, constraint)` pairs.
///
/// When the same package appears more than once, the ranges are intersected so
/// the solver must satisfy all of them.
fn build_root_dependencies(
    requirements: Vec<(PackageName, Constraint)>,
) -> pubgrub::Map<PubGrubPackage, Ranges<Version>> {
    let mut root_dependencies: pubgrub::Map<PubGrubPackage, Ranges<Version>> =
        pubgrub::Map::default();

    for (name, constraint) in requirements {
        let range = constraint_to_range(&constraint);
        root_dependencies
            .entry(PubGrubPackage::Package(name))
            .and_modify(|existing| *existing = existing.intersection(&range))
            .or_insert(range);
    }
    root_dependencies
}

/// The invariants of one resolution: everything that stays constant across the
/// dev/prod passes. Built once by [`resolve`], then run with each pass's root deps.
struct Resolver<P> {
    /// The package metadata provider (registry / path / vcs chain).
    provider: P,
    /// Platform packages (php, ext-*): environment constraints, not installs.
    platform: HashMap<PackageName, Version>,
    /// Preferred versions from an existing lock, to minimize churn.
    preferences: HashMap<PackageName, Version>,
    /// Forbidden version ranges per package, from the root `[conflict]`.
    conflicts: HashMap<PackageName, Ranges<Version>>,
    /// Packages the root provides/replaces, resolved to concrete versions.
    root_provides: Vec<(PackageName, Version)>,
    /// The root's inline aliases.
    aliases: Aliases,
    /// What each package conflicts with, replaces, provides and requires.
    relations: Relations,
}

impl<P: Provider + Clone + 'static> Resolver<P> {
    /// Run the PubGrub solver once for `requirements`, with `pins` holding packages
    /// at their locked versions, and return the filtered resolved package map.
    ///
    /// Wires the bridge, dependency provider, and dispatcher together, runs the solve,
    /// then filters the raw output down to the packages to install.
    #[rustfmt::skip]
    async fn run(
        &self,
        requirements: Vec<(PackageName, Constraint)>,
        pins: &HashMap<PackageName, Version>,
    ) -> Result<HashMap<PackageName, Version>, ResolveError> {
        // A locked pin is one more requirement, on exactly the locked version.
        let pins = pins
            .iter()
            .map(|(name, version)| (name.clone(), Constraint::Exact(version.clone())));
        let requirements = requirements
            .into_iter()
            .chain(pins)
            .collect();
        let requirements = self.aliases.apply(requirements);

        let root_dependencies = build_root_dependencies(requirements);
        let root_version = synthetic_root_version();
        let (bridge_tx, bridge_rx) = build_channel();

        // The names this solve must account for, taken before the map moves into the
        // adapter below. Platform packages are left out: they constrain the environment
        // and are never selected, so their absence from the result means nothing.
        let declared: Vec<PackageName> = root_dependencies
            .keys()
            .filter_map(package_name)
            .filter(|name| !self.platform.contains_key(*name))
            .cloned()
            .collect();

        // Seed the registry with the root's [provide]/[replace] before the solve;
        // the dispatcher fills the rest lazily from real metadata.
        let registry = VirtualRegistry::new(
            &self.root_provides,
            self.relations.clone(),
        );

        let dispatcher = Dispatcher::new(
            self.provider.clone(),
            registry,
            self.aliases.clone(),
            self.relations.clone(),
        );
        let task = tokio::spawn(dispatcher.run(bridge_rx));

        let adapter = PubGrubAdapter::new(
            bridge_tx,
            self.platform.clone(),
            root_version.clone(),
            root_dependencies.into_iter().collect(),
            self.relations.clone(),
            self.preferences.clone(),
            self.conflicts.clone(),
        );
        let picked = run_pubgrub(adapter, root_version)
            .await?;

        // PubGrub has finished; the dispatcher is no longer needed.
        task.abort();

        // Platform packages describe the environment, so nothing installs them.
        let picked = picked
            .into_iter()
            .filter(|(name, _)| !self.platform.contains_key(name))
            .collect();
        let packages = self.relations.select(picked, &declared)?;

        // The lock records the branch an alias stands for, not the alias version.
        Ok(self.aliases.restore(packages))
    }
}

/// Run PubGrub on a blocking thread (it must not stall the async executor) and
/// translate its errors into [`ResolveError`]. Returns the packages it picked,
/// platform and virtual ones included.
#[rustfmt::skip]
async fn run_pubgrub(
    adapter: PubGrubAdapter,
    root_version: Version,
) -> Result<HashMap<PackageName, Version>, ResolveError> {
    let selected = tokio::task::spawn_blocking(move || {
        pb_resolve(&adapter, PubGrubPackage::Root, root_version).map_err(|e| match e {
            // No version selection satisfies all constraints: render the conflict tree.
            PubGrubError::NoSolution(mut e) =>
                ResolveError::Conflict(reporter::report(&mut e)),

            // Our `should_cancel` hook returned an error; pass it through unchanged.
            PubGrubError::ErrorInShouldCancel(e) => e,

            // Our `choose_version` returned an error; pass it through unchanged.
            PubGrubError::ErrorChoosingVersion { source, .. } => source,

            // Fetching a package's dependencies failed (network or provider error).
            PubGrubError::ErrorRetrievingDependencies { package, version, source } =>
                ResolveError::Provider(anyhow::anyhow!(
                    "failed to get dependencies for {package}@{version}: {source}"
                )),
        })
    })
    .await
    .map_err(|e| ResolveError::Internal(format!("solver task panicked: {e}")))??;

    let packages = selected
        .into_iter()
        .filter_map(|(package, version)| match package {
            PubGrubPackage::Package(name) => Some((name, version)),
            PubGrubPackage::Root | PubGrubPackage::Conflict(_) => None,
        })
        .collect();

    Ok(packages)
}

/// The synthetic version of the root package. Never appears in the output.
///
/// Used as the PubGrub root's version, and as the fallback the root's
/// `[provide]`/`[replace]` specs resolve against when the manifest declares
/// no version of its own.
fn synthetic_root_version() -> Version {
    Version::Numeric(NumericVersion {
        segments: [0, 0, 0, 0],
        stability: Stability::Stable,
        stability_seq: 0,
        precision: 0,
    })
}

/// The real package name of a PubGrub package, or `None` for the root and
/// conflict rules.
fn package_name(package: &PubGrubPackage) -> Option<&PackageName> {
    match package {
        PubGrubPackage::Package(name) => Some(name),
        PubGrubPackage::Root | PubGrubPackage::Conflict(_) => None,
    }
}
