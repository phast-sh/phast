use std::collections::HashMap;

use phast_core::package::PackageName;
use phast_resolver::provider::pubgrub::PubGrubPackage;
use phast_resolver::solve::{Declarations, Selection, Virtuals};
use phast_resolver::{PackageMetadata, ResolveError};
use phast_version::Version;
use phast_version::parser::{parse_constraint, parse_version};

/// The package `name`.
fn package(name: &str) -> PackageName {
    PackageName::new(name)
}

/// The version `version`, e.g. `1.0.0`.
fn version(version: &str) -> Version {
    parse_version(version).unwrap()
}

/// What `name` at `version` declares: it requires each of `requires` at `^1.0`,
/// and replaces and provides nothing.
fn metadata(name: &str, at: &str, requires: &[&str]) -> PackageMetadata {
    PackageMetadata {
        name: package(name),
        version: version(at),
        require: requires
            .iter()
            .map(|required| (package(required), parse_constraint("^1.0").unwrap()))
            .collect(),
        require_dev: vec![],
        conflict: vec![],
        replace: vec![],
        provide: vec![],
    }
}

/// A selection of `picked`, as `(name, version)` pairs, with no platform packages
/// and no virtual ones.
fn selection(picked: &[(&str, &str)], declarations: &Declarations) -> Selection {
    let picked = picked
        .iter()
        .map(|(name, at)| (PubGrubPackage::Package(package(name)), version(at)))
        .collect();

    Selection::new(picked, &HashMap::new(), &Virtuals::default(), declarations)
}

// ---------------------------------------------------------------------------
// Which requirements a selected package has to meet
// ---------------------------------------------------------------------------

#[test]
#[rustfmt::skip]
fn a_selected_package_requiring_a_missing_name_is_unresolved() {
    let dependent = metadata("vendor/a", "1.0.0", &["vendor/ghost"]);

    let declarations = Declarations::default();
    declarations.add(&dependent.name, &dependent.version, &dependent);

    let result = selection(&[("vendor/a", "1.0.0")], &declarations)
        .verify(&[package("vendor/a")]);

    assert!(matches!(result, Err(ResolveError::Unresolved(names)) if names == ["vendor/ghost"]));
}

#[test]
fn a_version_the_solve_did_not_keep_does_not_count() {
    // The solve read vendor/a 2.0, which requires vendor/ghost, then kept 1.0, which doesn't.
    let kept = metadata("vendor/a", "1.0.0", &[]);
    let dropped = metadata("vendor/a", "2.0.0", &["vendor/ghost"]);

    let declarations = Declarations::default();
    declarations.add(&kept.name, &kept.version, &kept);
    declarations.add(&dropped.name, &dropped.version, &dropped);

    let result = selection(&[("vendor/a", "1.0.0")], &declarations)
        .verify(&[package("vendor/a")])
        .unwrap();

    assert_eq!(result[&package("vendor/a")], version("1.0.0"));
}

#[test]
#[rustfmt::skip]
fn a_platform_requirement_is_not_checked() {
    // No registry offers composer-plugin-api, and many plugins require it.
    let plugin = metadata("vendor/plugin", "1.0.0", &["composer-plugin-api"]);

    let declarations = Declarations::default();
    declarations.add(&plugin.name, &plugin.version, &plugin);

    let result = selection(&[("vendor/plugin", "1.0.0")], &declarations)
        .verify(&[package("vendor/plugin")]);

    assert!(result.is_ok());
}
