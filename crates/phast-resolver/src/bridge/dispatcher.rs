//! Async dispatcher: drives the bridge between PubGrub and the async provider.
//!
//! A [`Dispatcher`] owns the async side of the bridge for one solve. It receives
//! requests from the PubGrub thread, delegates to the provider or the
//! `VirtualRegistry`, and sends responses back.
//!
//! After each `Metadata` response the dispatcher fires a background prefetch for
//! the package's declared dependencies so they are warm in the provider cache
//! before PubGrub asks for them.

use crate::bridge::virtual_registry::VirtualRegistry;
use crate::bridge::{BridgeReceiver, ProviderRequest, ProviderResponse};
use crate::provider::Provider;
use crate::solve::Declarations;

use phast_core::package::PackageName;
use phast_version::{Constraint, Version};

/// The async side of one solve: turns [`ProviderRequest`]s into [`ProviderResponse`]s,
/// backed by the real provider and the per-solve `VirtualRegistry`, recording what each
/// package declares for the checks after the solve.
pub struct Dispatcher<P> {
    /// The provider that actually serves packages, whatever kind of source backs it.
    provider: P,
    /// Virtual packages discovered during this solve and their provide index.
    registry: VirtualRegistry,
    /// The `replace`, `provide` and `require` lists of each package.
    declarations: Declarations,
}

#[rustfmt::skip]
impl<P: Provider + Clone + 'static> Dispatcher<P> {
    /// A dispatcher for one solve, over `provider` and `registry`.
    ///
    /// `registry` arrives already seeded, with the root's `[provide]` and `[replace]`
    /// for instance, and the dispatcher fills the rest lazily as real metadata flows
    /// through.
    pub fn new(provider: P, registry: VirtualRegistry, declarations: Declarations) -> Self {
        Self {
            provider,
            registry,
            declarations,
        }
    }

    /// Drive the loop until the solver thread drops its sender, answering each
    /// request and sending the response back.
    pub async fn run(mut self, mut receiver: BridgeReceiver) {
        while let Some(request) = receiver.request_rx.recv().await {
            let response = match request {
                ProviderRequest::Versions { name } => {
                    self.versions(&name).await
                },
                ProviderRequest::Metadata { name, version } => {
                    self.metadata(&name, &version).await
                },
            };

            let _ = receiver.response_tx.send(response);
        }
    }

    /// Synthetic versions for a known virtual package, otherwise the provider's
    /// real versions (marking it virtual if it has none).
    async fn versions(&mut self, name: &PackageName) -> ProviderResponse {
        if self.registry.is_virtual(name) {
            return ProviderResponse::VirtualVersions(self.registry.synthetic_versions(name));
        }

        match self.provider.versions(name).await {
            Ok(versions) if !versions.is_empty() => {
                ProviderResponse::Versions(versions)
            },
            Ok(_) => {
                // No provider serves it:
                // mark absent so it is filtered from the resolution.
                self.registry.mark_absent(name.clone());
                ProviderResponse::VirtualVersions(self.registry.synthetic_versions(name))
            }
            Err(e) => {
                // `{:#}` keeps the whole chain: the outer context names the repository
                // and the inner one says why it failed, which `to_string` would drop.
                ProviderResponse::Err(format!("{e:#}"))
            },
        }
    }

    /// Synthetic metadata for a known virtual package, otherwise the provider's
    /// metadata: indexes its provide and replace, records both for the resolver,
    /// and prefetches its dependencies.
    async fn metadata(&mut self, name: &PackageName, version: &Version) -> ProviderResponse {
        if self.registry.is_virtual(name) {
            return ProviderResponse::Metadata(self.registry.synthetic_metadata(name, version));
        }

        let mut meta = match self.provider.metadata(name, version).await {
            Ok(m)  => m,
            Err(e) => return ProviderResponse::Err(format!("{e:#}")),
        };

        // A package already has its own name, so it adds nothing listing itself under
        // `replace` or `provide`. It would count as replaced by itself and be dropped
        // from the result.
        meta.replace.retain(|(replaced, _)| replaced != name);
        meta.provide.retain(|(provided, _)| provided != name);

        self.registry.record_provides(name, &meta.replace);
        self.registry.record_provides(name, &meta.provide);
        self.declarations.add(name, version, &meta);

        if !meta.require.is_empty() { self.prefetch_dependencies(&meta.require); }

        ProviderResponse::Metadata(meta)
    }

    /// Spawn a background task that prefetches metadata for `dependencies`.
    ///
    /// The task is not awaited; it populates the provider's in-memory cache
    /// concurrently while PubGrub keeps solving, so the data is likely already
    /// cached by the time the solver asks for it.
    fn prefetch_dependencies(&self, dependencies: &[(PackageName, Constraint)]) {
        let names: Vec<PackageName> = dependencies
            .iter()
            .map(|(name, _)| name.clone())
            .collect();
        let provider = self.provider.clone();

        tokio::spawn(async move {
            provider.prefetch(&names).await;
        });
    }
}
