//! Human-readable conflict reporter for the PubGrub solver.
//!
//! Walks the PubGrub derivation tree and extracts a single structured
//! [`Conflict`] value, then formats it in the agreed output style:
//!
//! ```text
//! Phast could not find compatible versions for your requirements
//!  ╰─▶ symfony/polyfill-mbstring has incompatible constraints:
//!        · your project requires symfony/polyfill-mbstring[>=99.0, <100.0]
//!        · symfony/http-foundation[>=7.0, <8.0] requires symfony/polyfill-mbstring[>=1.1, <2.0]
//! ```
//!
//! Tokens that mean nothing to a PHP developer are sanitized on the way out:
//! `<root>` becomes the project, and the `-dev` suffix and the synthetic
//! `0.0.0.0` root version are dropped.

use super::PubGrubPackage;
use crate::solve::ConflictRule;

use std::fmt::{Display, Formatter, Result};

use phast_version::Version;

use pubgrub::{DefaultStringReporter, DerivationTree, External, Ranges, Reporter};

const ROOT_PKG_LABEL: &str = "your project";

/// Walk the derivation tree and return a formatted conflict report string.
///
/// The tree is collapsed first, which folds away the no-version nodes that would
/// otherwise obscure the requirement that actually clashed.
pub fn report(tree: &mut DerivationTree<PubGrubPackage, Ranges<Version>, String>) -> String {
    tree.collapse_no_versions();
    let conflict = extract_conflict(tree);
    format!("{}", NoSolutionReport { conflict })
}

/// The complete no-solution report: a header and one conflict block.
#[derive(Debug)]
pub struct NoSolutionReport {
    /// The single conflict the walk settled on. A failed solve can involve many,
    /// and reporting the first recognizable one beats listing all of them.
    pub conflict: Conflict,
}

/// One extracted conflict pattern.
#[derive(Debug)]
pub enum Conflict {
    /// Two or more parties require incompatible version ranges of the same package.
    Version(VersionConflict),
    /// A conflict rule rules out every version of a package that its requirers allow.
    Rule(RuleConflict),
    /// A required package no source offers at all.
    NotFound { package: String },
    /// The package exists but no version satisfies the combined constraints.
    NoMatch { package: String, range: String },
    /// A message passed through rather than shaped: PubGrub's own output when the
    /// tree matches no pattern here, or a provider's custom unavailability reason.
    Unknown(String),
}

/// The conflicting package and every party that constrains it.
#[derive(Debug)]
pub struct VersionConflict {
    /// The name of the package whose required versions are incompatible.
    pub package: String,
    /// Every party that places a constraint on `package`, one entry per requirer.
    pub sources: Vec<ConstraintSource>,
}

/// The package a conflict rule excludes, what requires it, and the rule itself.
#[derive(Debug)]
pub struct RuleConflict {
    /// The name of the package the rule excludes.
    pub package: String,
    /// Every party that requires `package`, one entry per requirer.
    pub sources: Vec<ConstraintSource>,
    /// The rule, written as a sentence: `vendor/a 1.0.0 conflicts with vendor/b >=2.0`.
    pub rule: String,
}

/// One party that requires the conflicting package at a specific range.
#[derive(Debug, Clone, PartialEq)]
pub struct ConstraintSource {
    /// `"your project"` for root, or `"vendor/pkg[>=x, <y]"` for a dependency.
    pub requirer: String,
    /// The range demanded, e.g. `">=99.0, <100.0"`.
    pub range: String,
}

impl Display for NoSolutionReport {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        writeln!(
            f,
            "Phast could not find compatible versions for your requirements"
        )?;
        write_conflict(f, &self.conflict)
    }
}

fn write_conflict(f: &mut Formatter<'_>, conflict: &Conflict) -> Result {
    match conflict {
        Conflict::Version(conflict) => {
            write_sources(f, &conflict.package, &conflict.sources)?;
        }
        Conflict::Rule(conflict) => {
            write_sources(f, &conflict.package, &conflict.sources)?;
            writeln!(f, "       · {}", conflict.rule)?;
        }
        Conflict::NotFound { package } => {
            writeln!(f, " ╰─▶ {package} is not available on Packagist")?;
        }
        Conflict::NoMatch { package, range } => {
            writeln!(f, " ╰─▶ no version of {package} satisfies [{range}]")?;
        }
        Conflict::Unknown(message) => {
            writeln!(f, " ╰─▶ {message}")?;
        }
    }
    Ok(())
}

/// Write the line naming `package`, then one line for each party that requires it.
fn write_sources(f: &mut Formatter<'_>, package: &str, sources: &[ConstraintSource]) -> Result {
    writeln!(f, " ╰─▶ {package} has incompatible constraints:")?;
    for src in sources {
        writeln!(
            f,
            "       · {} requires {}[{}]",
            src.requirer, package, src.range
        )?;
    }
    Ok(())
}

/// Walk the derivation tree and extract the first recognizable conflict.
fn extract_conflict(tree: &DerivationTree<PubGrubPackage, Ranges<Version>, String>) -> Conflict {
    if let Some(conflict) = find_conflict(tree, tree) {
        return conflict;
    }

    // Nothing recognized: fall back to PubGrub's default reporter.
    // Sanitize internal tokens that mean nothing to a PHP developer.
    let message = DefaultStringReporter::report(tree)
        .replace("<root>", ROOT_PKG_LABEL)
        .replace("0.0.0.0", "")
        .replace("-dev", "");
    Conflict::Unknown(message)
}

/// Find the first recognizable conflict in `tree`, a subtree of `whole`.
///
/// `whole` is the full tree. A rule clash needs it, because the requirement that
/// holds the excluded package in place usually sits in another branch.
#[rustfmt::skip]
fn find_conflict(
    tree: &DerivationTree<PubGrubPackage, Ranges<Version>, String>,
    whole: &DerivationTree<PubGrubPackage, Ranges<Version>, String>,
) -> Option<Conflict> {
    match tree {
        DerivationTree::External(external) => {
            conflict_from_external(external)
        },
        DerivationTree::Derived(derived) => {
            // Try to detect a clash at this node first.
            if let Some(conflict) = try_shared_dependency(
                &derived.cause1,
                &derived.cause2,
                whole,
            ) {
                return Some(conflict);
            }
            // Otherwise recurse into both subtrees, left first.
            find_conflict(&derived.cause1, whole).or_else(|| find_conflict(&derived.cause2, whole))
        }
    }
}

/// Try to extract a conflict from two child trees that require the same package.
///
/// When the shared package is a real one, two parties demand incompatible ranges of
/// it. When it's a conflict rule, the rule excludes every version its requirers allow.
#[rustfmt::skip]
fn try_shared_dependency(
    left: &DerivationTree<PubGrubPackage, Ranges<Version>, String>,
    right: &DerivationTree<PubGrubPackage, Ranges<Version>, String>,
    whole: &DerivationTree<PubGrubPackage, Ranges<Version>, String>,
) -> Option<Conflict> {
    let mut left_named = Vec::new();
    let mut right_named = Vec::new();

    collect_named_dep_sources(left, &mut left_named);
    collect_named_dep_sources(right, &mut right_named);

    // Find the first package that appears in both sides.
    let (shared, left_src, right_src) = left_named.iter().find_map(|(left_dep, left_src)| {
        right_named
            .iter()
            .find(|(right_dep, _)| right_dep == left_dep)
            .map(|(_, right_src)| (*left_dep, left_src, right_src))
    })?;

    match shared {
        PubGrubPackage::Conflict(rule) => {
            Some(Conflict::Rule(rule_conflict(rule, whole)))
        },
        _ => {
            Some(Conflict::Version(version_conflict(shared, left_src, right_src)))
        },
    }
}

/// The report for `package`: the two parties that require incompatible ranges of it.
fn version_conflict(
    package: &PubGrubPackage,
    left: &ConstraintSource,
    right: &ConstraintSource,
) -> VersionConflict {
    VersionConflict {
        package: package_label(package),
        sources: vec![left.clone(), right.clone()],
    }
}

/// The report for `rule`: every party in `whole` that requires the package it excludes.
fn rule_conflict(
    rule: &ConflictRule,
    whole: &DerivationTree<PubGrubPackage, Ranges<Version>, String>,
) -> RuleConflict {
    let mut named = Vec::new();
    collect_named_dep_sources(whole, &mut named);

    let mut sources: Vec<ConstraintSource> = Vec::new();
    for (dep, src) in named {
        let requires_excluded =
            matches!(dep, PubGrubPackage::Package(name) if name == rule.excluded());
        if requires_excluded && !sources.contains(&src) {
            sources.push(src);
        }
    }

    RuleConflict {
        package: rule.excluded().to_string(),
        sources,
        rule: rule.to_string(),
    }
}

/// Collect `(dependency, ConstraintSource)` pairs from `FromDependencyOf` leaves.
fn collect_named_dep_sources<'a>(
    tree: &'a DerivationTree<PubGrubPackage, Ranges<Version>, String>,
    output: &mut Vec<(&'a PubGrubPackage, ConstraintSource)>,
) {
    match tree {
        DerivationTree::External(External::FromDependencyOf(pkg, pkg_range, dep, dep_range)) => {
            let requirer = format_requirer(pkg, pkg_range);
            let range = format_range(dep_range);
            output.push((dep, ConstraintSource { requirer, range }));
        }
        DerivationTree::Derived(derived) => {
            collect_named_dep_sources(&derived.cause1, output);
            collect_named_dep_sources(&derived.cause2, output);
        }
        _ => {}
    }
}

/// Convert a single `External` node to a `Conflict`, if applicable.
#[rustfmt::skip]
fn conflict_from_external(
    ext: &External<PubGrubPackage, Ranges<Version>, String>,
) -> Option<Conflict> {
    match ext {
        External::NoVersions(package, range) => {
            let label = package_label(package);
            if *range == Ranges::full() {
                Some(Conflict::NotFound {
                    package: label,
                })
            } else {
                Some(Conflict::NoMatch {
                    package: label,
                    range: format_range(range),
                })
            }
        }
        // NotRoot is an internal solver marker, not a user-visible conflict.
        External::NotRoot(_, _) => None,
        // Custom unavailability messages are surfaced via Unknown.
        External::Custom(package, _, message) => Some(Conflict::Unknown(format!(
            "{} is unavailable: {}",
            package_label(package),
            message,
        ))),
        // FromDependencyOf is only actionable when the requirer is root.
        // Two sub-cases:
        //   empty range     : root had two incompatible constraints for the same dep,
        //                      pre-intersected to the empty set before PubGrub saw them.
        //   non-empty range : root requires the dep at this range but no published
        //                      version satisfies it (NoVersions collapsed by collapse_no_versions).
        // For non-root requirers one node is not a conflict.
        External::FromDependencyOf(package, _package_range, dependency, dependency_range) => {
            if !matches!(package, PubGrubPackage::Root) {
                return None;
            }

            let label = package_label(dependency);
            if *dependency_range == Ranges::empty() {
                Some(Conflict::NoMatch {
                    package: label,
                    range: "your project's requirements".to_string(),
                })
            } else {
                Some(Conflict::NoMatch {
                    package: label,
                    range: format_range(dependency_range),
                })
            }
        }
    }
}

/// Display a package as `"your project"` (root), its name, or the conflict rule it stands for.
fn package_label(package: &PubGrubPackage) -> String {
    match package {
        PubGrubPackage::Root => ROOT_PKG_LABEL.to_string(),
        PubGrubPackage::Package(name) => name.to_string(),
        PubGrubPackage::Conflict(rule) => rule.to_string(),
    }
}

/// Format the requirer side of a `FromDependencyOf` edge.
///
/// Root is shown as `"your project"` with no version.
/// Other packages are shown as `"vendor/pkg[range]"` when constrained,
/// or `"vendor/pkg"` when unconstrained.
fn format_requirer(package: &PubGrubPackage, range: &Ranges<Version>) -> String {
    match package {
        PubGrubPackage::Root => ROOT_PKG_LABEL.to_string(),
        PubGrubPackage::Conflict(rule) => rule.to_string(),
        PubGrubPackage::Package(name) => {
            if *range == Ranges::full() {
                name.as_str().to_string()
            } else {
                format!("{}[{}]", name.as_str(), format_range(range))
            }
        }
    }
}

/// Format a version range in bracket notation with `-dev` suffixes stripped.
///
/// `>=1.1, <2.0-dev` becomes `>=1.1, <2.0`.
fn format_range(range: &Ranges<Version>) -> String {
    range.to_string().replace("-dev", "")
}
