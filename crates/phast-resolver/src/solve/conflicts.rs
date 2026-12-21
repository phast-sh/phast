//! Conflict rules, enforced by the solver.

use crate::pubgrub::PubGrubPackage;

use std::cmp::Ordering;
use std::collections::HashMap;
use std::fmt::{Display, Formatter, Result as FmtResult};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use phast_core::package::PackageName;
use phast_version::{Constraint, NumericVersion, Stability, Version};
use pubgrub::Ranges;

/// Every conflict rule the solve knows, by who declares it and by the package it excludes.
#[derive(Default)]
pub(super) struct Conflicts {
    /// Rules, by who declares them.
    declared: HashMap<Declarer, Vec<ConflictRule>>,
    /// Rules, by the package they exclude.
    excluding: HashMap<PackageName, Vec<ConflictRule>>,
}

#[rustfmt::skip]
impl Conflicts {
    /// Add a rule: `declarer` can't be installed with `excluded` at `constraint`.
    pub(super) fn add(
        &mut self,
        declarer: Declarer,
        excluded: &PackageName,
        constraint: &Constraint,
    ) {
        let rule = ConflictRule::new(
            declarer.clone(),
            excluded.clone(),
            constraint.clone(),
        );

        self.declared
            .entry(declarer)
            .or_default()
            .push(rule.clone());
        self.excluding
            .entry(excluded.clone())
            .or_default()
            .push(rule);
    }

    /// The edges `declarer` needs for the rules it declares.
    pub(super) fn declared(
        &self,
        declarer: &Declarer,
    ) -> impl Iterator<Item = (PubGrubPackage, Ranges<Version>)> {
        self.declared
            .get(declarer)
            .into_iter()
            .flatten()
            .map(|rule| (PubGrubPackage::Conflict(rule.clone()), Ranges::singleton(ConflictRule::DECLARER)))
    }

    /// The edges `name` at `version` needs for the rules that exclude it.
    pub(super) fn excluding(
        &self,
        name: &PackageName,
        version: &Version,
    ) -> impl Iterator<Item = (PubGrubPackage, Ranges<Version>)> {
        self.excluding
            .get(name)
            .into_iter()
            .flatten()
            .filter(|rule| rule.excludes(version))
            .map(|rule| (PubGrubPackage::Conflict(rule.clone()), Ranges::singleton(ConflictRule::EXCLUDED)))
    }
}

/// A rule that keeps two packages from being installed together.
///
/// The solver sees each rule as a package with two versions. The declarer requires one,
/// and each excluded version requires the other. A package has only one version in a
/// solve, so the declarer and an excluded version can't both be installed.
#[derive(Debug, Clone)]
pub struct ConflictRule {
    rule: Arc<Rule>,
}

/// Who declares a conflict.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Declarer {
    /// The root project, through its `[conflict]`.
    Root,
    /// A package at one of its versions.
    Package(PackageName, Version),
}

/// `declarer` can't be installed with `excluded` at `constraint`.
#[derive(Debug)]
struct Rule {
    /// Who declares the conflict.
    declarer: Declarer,
    /// The package `declarer` can't be installed with.
    excluded: PackageName,
    /// The versions of `excluded` that are ruled out.
    constraint: Constraint,
}

impl ConflictRule {
    /// The version of a rule that the declarer requires.
    const DECLARER: Version = Version::Numeric(NumericVersion {
        segments: [1, 0, 0, 0],
        stability: Stability::Stable,
        stability_seq: 0,
        precision: 0,
    });

    /// The version of a rule that each excluded package version requires.
    const EXCLUDED: Version = Version::Numeric(NumericVersion {
        segments: [2, 0, 0, 0],
        stability: Stability::Stable,
        stability_seq: 0,
        precision: 0,
    });

    /// The version of a rule that `range` allows, if any.
    pub(super) fn choose_version(range: &Ranges<Version>) -> Option<Version> {
        [Self::DECLARER, Self::EXCLUDED]
            .into_iter()
            .find(|version| range.contains(version))
    }

    /// Build a rule: `declarer` can't be installed with `excluded` at `constraint`.
    fn new(declarer: Declarer, excluded: PackageName, constraint: Constraint) -> Self {
        let rule = Rule {
            declarer,
            excluded,
            constraint,
        };
        Self {
            rule: Arc::new(rule),
        }
    }

    /// The package this rule excludes.
    pub(crate) fn excluded(&self) -> &PackageName {
        &self.rule.excluded
    }

    /// Whether the rule excludes its package at `version`.
    fn excludes(&self, version: &Version) -> bool {
        self.rule.constraint.matches(version)
    }

    /// What tells two rules apart. The constraint is left out, since a declarer
    /// names each package at most once under `conflict`.
    fn key(&self) -> (&Declarer, &PackageName) {
        let Rule {
            declarer, excluded, ..
        } = &*self.rule;

        (declarer, excluded)
    }
}

impl PartialEq for ConflictRule {
    /// Two rules are equal when their keys are, whatever their constraints.
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}

impl Eq for ConflictRule {}

impl Hash for ConflictRule {
    /// Hash the key only, so equal rules hash alike. `Constraint` can't be hashed.
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.key().hash(state);
    }
}

impl PartialOrd for ConflictRule {
    /// Total order: two rules are always comparable, so this always returns `Some`.
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for ConflictRule {
    /// Compare by declarer, then the excluded package.
    fn cmp(&self, other: &Self) -> Ordering {
        self.key().cmp(&other.key())
    }
}

#[rustfmt::skip]
impl Display for ConflictRule {
    /// Write the rule as a failed solve reports it.
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        let Rule {
            declarer,
            excluded,
            constraint,
        } = &*self.rule;

        match declarer {
            Declarer::Root => {
                write!(f, "your project conflicts with {excluded} {constraint}")
            },
            Declarer::Package(name, version) => {
                write!(f, "{name} {version} conflicts with {excluded} {constraint}")
            },
        }
    }
}
