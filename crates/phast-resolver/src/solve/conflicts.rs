//! Conflict rules, enforced by the solver.

use std::cmp::Ordering;
use std::fmt::{Display, Formatter, Result as FmtResult};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use phast_core::package::PackageName;
use phast_version::{Constraint, Version};

/// A rule that keeps two packages from being installed together.
///
/// The solver sees each rule as a package of its own. Only this module builds one,
/// so the rest of the resolver can name a rule and print it, but never look inside.
#[derive(Debug, Clone)]
pub struct ConflictRule {
    rule: Arc<Rule>,
}

/// `declarer` at `version` can't be installed with `excluded` at `constraint`.
#[derive(Debug)]
struct Rule {
    /// The package that declares the conflict.
    declarer: PackageName,
    /// The version of `declarer` that declares it.
    version: Version,
    /// The package `declarer` can't be installed with.
    excluded: PackageName,
    /// The versions of `excluded` that are ruled out.
    constraint: Constraint,
}

impl ConflictRule {
    /// Build a rule: `declarer` at `version` can't be installed with `excluded` at `constraint`.
    #[expect(dead_code, reason = "the solver builds rules in a later change")]
    fn new(
        declarer: PackageName,
        version: Version,
        excluded: PackageName,
        constraint: Constraint,
    ) -> Self {
        let rule = Rule {
            declarer,
            version,
            excluded,
            constraint,
        };
        Self {
            rule: Arc::new(rule),
        }
    }

    /// What tells two rules apart. The constraint is left out, since a package version
    /// declares at most one conflict per package.
    fn key(&self) -> (&PackageName, &Version, &PackageName) {
        let Rule {
            declarer,
            version,
            excluded,
            ..
        } = &*self.rule;
        (declarer, version, excluded)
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
    /// Compare by declarer, then its version, then the excluded package.
    fn cmp(&self, other: &Self) -> Ordering {
        self.key().cmp(&other.key())
    }
}

impl Display for ConflictRule {
    /// Write the rule as a failed solve reports it.
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        let Rule {
            declarer,
            version,
            excluded,
            constraint,
        } = &*self.rule;
        write!(
            f,
            "{declarer} {version} conflicts with {excluded} {constraint}",
        )
    }
}
