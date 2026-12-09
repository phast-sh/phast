use std::collections::HashMap;

use phast_core::package::PackageName;
use phast_resolver::solve::Relations;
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

/// The packages the solver picked, from `(name, version)` pairs.
fn picked(packages: &[(&str, &str)]) -> HashMap<PackageName, Version> {
    packages
        .iter()
        .map(|(name, at)| (package(name), version(at)))
        .collect()
}

// ---------------------------------------------------------------------------
// Which picked packages are kept
// ---------------------------------------------------------------------------

#[test]
fn a_replaced_package_is_left_out() {
    let mut replacer = metadata("vendor/new", "1.0.0", &[]);
    replacer.replace = vec![(package("vendor/old"), version("1.0.0"))];

    let relations = Relations::default();
    relations.add(&replacer);

    // Both were picked, but vendor/new replaces vendor/old, so only vendor/new is installed.
    let both = picked(&[("vendor/new", "1.0.0"), ("vendor/old", "1.0.0")]);
    let kept = relations.select(both, &[]).unwrap();

    assert_eq!(kept, picked(&[("vendor/new", "1.0.0")]));
}

#[test]
fn a_virtual_package_is_left_out() {
    let relations = Relations::default();
    relations.add_virtual(&package("psr/log-implementation"));

    // A virtual package has nothing to install, whatever version the solver gave it.
    let kept = relations
        .select(picked(&[("psr/log-implementation", "1.0.0")]), &[])
        .unwrap();

    assert!(kept.is_empty());
}

// ---------------------------------------------------------------------------
// Which requirements a kept package has to meet
// ---------------------------------------------------------------------------

#[test]
#[rustfmt::skip]
fn a_selected_package_requiring_a_missing_name_is_unresolved() {
    let dependent = metadata("vendor/a", "1.0.0", &["vendor/ghost"]);

    let relations = Relations::default();
    relations.add(&dependent);

    let result = relations
        .select(picked(&[("vendor/a", "1.0.0")]), &[package("vendor/a")]);

    assert!(matches!(result, Err(ResolveError::Unresolved(names)) if names == ["vendor/ghost"]));
}

#[test]
fn a_version_the_solve_did_not_keep_does_not_count() {
    // The solve read vendor/a 2.0, which requires vendor/ghost, then kept 1.0, which doesn't.
    let kept = metadata("vendor/a", "1.0.0", &[]);
    let dropped = metadata("vendor/a", "2.0.0", &["vendor/ghost"]);

    let relations = Relations::default();
    relations.add(&kept);
    relations.add(&dropped);

    let result = relations
        .select(picked(&[("vendor/a", "1.0.0")]), &[package("vendor/a")])
        .unwrap();

    assert_eq!(result[&package("vendor/a")], version("1.0.0"));
}

#[test]
#[rustfmt::skip]
fn a_platform_requirement_is_not_checked() {
    // No registry offers composer-plugin-api, and many plugins require it.
    let plugin = metadata("vendor/plugin", "1.0.0", &["composer-plugin-api"]);

    let relations = Relations::default();
    relations.add(&plugin);

    let result = relations
        .select(picked(&[("vendor/plugin", "1.0.0")]), &[package("vendor/plugin")]);

    assert!(result.is_ok());
}
