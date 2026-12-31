//! Populating `vendor/` from a download plan.
//!
//! Two halves: [`plan_install`] and [`unverified_packages`] decide *what* to fetch and
//! don't touch the disk, while [`Vendor`] checks what is already there and does the fetching.
//! The split keeps the Installer free of download mechanics: it builds a plan and hands it
//! to [`Vendor`].

use crate::hints;
use crate::installer::path_linker::PathLinker;
use crate::output::Printer;

use std::path::PathBuf;
use std::time::Instant;

use phast_autoload::installed;
use phast_core::lock::phast::{PackageDef, PhastLock};
use phast_registry::http::downloader::Downloader;
use phast_workspace::graph;

use anyhow::{Context, Result};

/// Distinguishes a fresh install from a re-download so progress wording matches.
enum Action {
    /// Fresh package installation.
    Install,
    /// Re-download of an existing package at a newer version.
    Update,
}

#[rustfmt::skip]
impl Action {
    fn present(&self) -> &str {
        match self {
            Self::Install => "Installing",
            Self::Update  => "Updating",
        }
    }

    fn past(&self) -> &str {
        match self {
            Self::Install => "Installed",
            Self::Update  => "Updated",
        }
    }
}

/// Populates a `vendor/` directory from a set of locked packages.
///
/// Orchestrates two materialization strategies: the [`Downloader`] (shared
/// connection pool) fetches and extracts archive packages, and the [`PathLinker`]
/// symlinks local `path` packages. Callers only supply the packages.
pub struct Vendor {
    /// Coordinates fetching and extracting package archives.
    downloader: Downloader,
    /// Symlinks local `path` packages into `vendor/`.
    path_linker: PathLinker,
    /// Absolute path to the `vendor/` directory packages are placed into.
    vendor_dir: PathBuf,
    /// Progress and status output sink.
    printer: Printer,
}

impl Vendor {
    pub fn new(downloader: Downloader, vendor_dir: PathBuf, printer: Printer) -> Self {
        let path_linker = PathLinker::new(&vendor_dir);
        Self {
            downloader,
            path_linker,
            vendor_dir,
            printer,
        }
    }

    /// Download install-set packages not already present in `vendor/`.
    pub async fn install(&self, packages: Vec<PackageDef>) -> Result<()> {
        let to_install = self.missing(packages);

        if to_install.is_empty() {
            self.printer
                .info("Nothing to install, all packages already up to date.");
            return Ok(());
        }

        self.download(to_install, Action::Install).await
    }

    /// After an update, download the packages that `vendor/` doesn't hold at
    /// their locked version.
    pub async fn update(&self, packages: Vec<PackageDef>) -> Result<()> {
        let to_download = self.missing(packages);

        if to_download.is_empty() {
            self.printer
                .hint("Nothing to update, all packages already up to date.");
            return Ok(());
        }

        self.download(to_download, Action::Update).await
    }

    /// Place `packages` into `vendor/`: symlink local `path` packages to their
    /// source, download and extract the rest.
    ///
    /// Archive downloads delegate to [`Downloader::download`], which runs requests
    /// concurrently and writes each archive to the disk cache before extracting.
    /// Returns an error if any single link, download, or extraction fails.
    #[rustfmt::skip]
    async fn download(&self, packages: Vec<PackageDef>, action: Action) -> Result<()> {
        let start = Instant::now();
        let count = packages.len();

        // Local path packages are symlinked to their source; the rest are downloaded.
        let (paths, archives): (Vec<PackageDef>, Vec<PackageDef>) = packages
            .into_iter()
            .partition(PackageDef::is_path);
        self.path_linker.link(&paths)?;

        // Packagist publishes no checksum for GitHub-hosted packages, which is most of
        // them, so a warning here would show on nearly every install.
        let unverified = unverified_packages(&archives);
        if !unverified.is_empty() {
            self.printer.detail(hints::unverified_packages(unverified.len()));
        }

        let spinner = self.printer.spinner(&format!("{}...", action.present()));
        self.downloader
            .download(&archives, &self.vendor_dir, |name, ver| { spinner.tick(action.present(), name, ver) })
            .await
            .context("failed to download packages")?;
        spinner.finish_and_clear();

        self.printer.phase(action.past(), count, start.elapsed().as_secs_f64());

        Ok(())
    }

    /// The packages in `packages` that `vendor/` doesn't hold at their locked version:
    /// the directory is absent or empty, or the last install recorded another version
    /// or reference. [`install`](Self::install) and [`update`](Self::update) download
    /// these, and a dry run reports them.
    pub fn missing(&self, packages: Vec<PackageDef>) -> Vec<PackageDef> {
        let current = installed::current(&self.vendor_dir, &packages);

        packages
            .into_iter()
            .filter(|p| !current.contains(&p.name) || !self.is_populated(&p.name))
            .collect()
    }

    /// Whether the package's directory exists and holds at least one entry.
    ///
    /// The last install's record can name a package whose directory was deleted since,
    /// so the record alone doesn't decide.
    #[rustfmt::skip]
    fn is_populated(&self, name: &str) -> bool {
        let dir = self.vendor_dir.join(name);

        dir.is_dir() &&
        dir.read_dir().is_ok_and(|mut d| d.next().is_some())
    }
}

/// The external packages an install targets.
///
/// Without `member` this is every external (non-member) package in the lock,
/// including dev unless `no_dev`. With `member` it is that member's transitive
/// closure. Either way workspace members are excluded: they live in their
/// source trees and are never downloaded.
#[rustfmt::skip]
pub fn plan_install(lock: &PhastLock, member: Option<&str>, no_dev: bool) -> Vec<PackageDef> {
    if let Some(member) = member {
        return graph::closure(lock, member, !no_dev);
    }

    let mut packages = lock
        .packages
        .iter()
        .collect::<Vec<_>>();

    if !no_dev {
        packages.extend(lock.packages_dev.iter());
    }

    packages
        .into_iter()
        .filter(|p| !p.is_member())
        .cloned()
        .collect()
}

/// Names of packages that will be fetched without integrity verification:
/// they carry a `dist` to download but no (or an empty) `dist.shasum`.
///
/// A registry that omits the checksum disables verification for that package, see
/// `verify_checksum` in the downloader.
pub fn unverified_packages(packages: &[PackageDef]) -> Vec<&str> {
    packages
        .iter()
        .filter(|p| {
            p.dist
                .as_ref()
                .is_some_and(|d| d.shasum.as_deref().is_none_or(str::is_empty))
        })
        .map(|p| p.name.as_str())
        .collect()
}
