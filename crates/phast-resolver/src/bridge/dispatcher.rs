//! Async dispatcher: drives the bridge between PubGrub and the async provider.
//!
//! A [`Dispatcher`] owns the async side of the bridge for one solve. It receives
//! requests from the PubGrub thread, delegates to the provider or the
//! `VirtualRegistry`, adds the root's inline aliases, and sends responses back.
//!
//! After each `Metadata` response the dispatcher fires a background prefetch for
//! the package's declared dependencies so they are warm in the provider cache
//! before PubGrub asks for them.

use crate::bridge::virtual_registry::VirtualRegistry;
use crate::bridge::{BridgeReceiver, ProviderRequest, ProviderResponse};
use crate::provider::Provider;
use crate::solve::{Aliases, Relations};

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
    /// The root's inline aliases, offered as versions backed by their base.
    aliases: Aliases,
    /// What each package conflicts with, replaces, provides and requires.
    relations: Relations,
}

#[rustfmt::skip]
impl<P: Provider + Clone + 'static> Dispatcher<P> {
    /// A dispatcher for one solve, over `provider` and `registry`.
    ///
    /// `registry` arrives already seeded, with the root's `[provide]` and `[replace]`
    /// for instance, and the dispatcher fills the rest lazily as real metadata flows
    /// through.
    pub fn new(
        provider: P,
        registry: VirtualRegistry,
        aliases: Aliases,
        relations: Relations,
    ) -> Self {
        Self {
            provider,
            registry,
            aliases,
            relations,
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
                ProviderResponse::Versions(self.aliases.offer(name, versions))
            },
            Ok(_) => {
                // No provider serves it, so it is a virtual package.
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

        // For an alias, ask for the base it stands for.
        let source  = self.aliases.source(name, version);
        let fetched = self.provider.metadata(name, source).await;

        let mut metadata = match fetched {
            Ok(m)  => m,
            Err(e) => return ProviderResponse::Err(format!("{e:#}")),
        };

        // The answer is about the version the solver asked for, even when an alias
        // or a path package fetched it under another one.
        metadata.name    = name.clone();
        metadata.version = version.clone();

        // A package already has its own name, so it adds nothing listing itself under
        // `replace` or `provide`. It would count as replaced by itself and be dropped
        // from the result.
        metadata.replace.retain(|(replaced, _)| replaced != name);
        metadata.provide.retain(|(provided, _)| provided != name);

        self.registry.record_provides(name, &metadata.replace);
        self.registry.record_provides(name, &metadata.provide);
        self.relations.add(&metadata);

        if !metadata.require.is_empty() { self.prefetch_dependencies(&metadata.require); }

        ProviderResponse::Metadata(metadata)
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
