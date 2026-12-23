//! PubGrub's errors as Phast's.

use super::reporter;

use crate::resolver::ResolveError;
use crate::solve::Solve;

use pubgrub::PubGrubError;

#[rustfmt::skip]
impl From<PubGrubError<Solve>> for ResolveError {
    fn from(error: PubGrubError<Solve>) -> Self {
        match error {
            // No version selection satisfies all constraints: render the conflict tree.
            PubGrubError::NoSolution(mut tree) =>
                ResolveError::Conflict(reporter::report(&mut tree)),

            // Our `should_cancel` hook returned an error; pass it through unchanged.
            PubGrubError::ErrorInShouldCancel(e) => e,

            // Our `choose_version` returned an error; pass it through unchanged.
            PubGrubError::ErrorChoosingVersion { source, .. } => source,

            // Fetching a package's dependencies failed (network or provider error).
            PubGrubError::ErrorRetrievingDependencies { package, version, source } =>
                ResolveError::Provider(anyhow::anyhow!(
                    "failed to get dependencies for {package}@{version}: {source}"
                )),
        }
    }
}
