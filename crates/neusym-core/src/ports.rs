//! Provider, persistence, and service boundaries for synchronization workflows.

use async_trait::async_trait;
use crux_schema::crux_value::Crux;

use crate::{
    ConflictStrategy, Credential, Mapping, NormalizedIssue, Provider, ProviderHealthSummary,
    Result, SyncDirection, SyncOutcome, SyncPlan,
};

#[async_trait]
pub trait IssueProvider: Send + Sync {
    /// Searches this provider for issues matching `query`.
    async fn search(&self, query: &str) -> Result<Vec<NormalizedIssue>>;
    /// Fetches one issue by its provider-specific identifier.
    async fn get(&self, identifier: &str) -> Result<NormalizedIssue>;
    /// Creates an issue from the normalized representation.
    async fn create(&self, issue: &NormalizedIssue) -> Result<NormalizedIssue>;
    /// Replaces the syncable fields of an identified issue.
    async fn update(&self, identifier: &str, issue: &NormalizedIssue) -> Result<NormalizedIssue>;

    /// Lightweight connectivity check. Defaults to a minimal search.
    async fn ping(&self) -> Result<()> {
        self.search("__ping__").await.map(|_| ())
    }
}

#[async_trait]
pub trait ProviderQuery: Send + Sync {
    /// Searches a selected provider, optionally using per-call credentials.
    async fn search(
        &self,
        provider: Provider,
        query: &str,
        creds: Option<Credential>,
    ) -> Result<Vec<NormalizedIssue>>;
    /// Fetches one issue from a selected provider.
    async fn get(
        &self,
        provider: Provider,
        identifier: &str,
        creds: Option<Credential>,
    ) -> Result<NormalizedIssue>;
}

#[async_trait]
pub trait SyncOperations: Send + Sync {
    /// Persists a sync mapping between two provider issues.
    async fn link(
        &self,
        source_provider: Provider,
        source: &str,
        target_provider: Provider,
        target: &str,
        direction: SyncDirection,
    ) -> Result<Mapping>;
    /// Builds a traced sync plan without applying provider changes.
    async fn preview(&self, mapping_id: &str, strategy: ConflictStrategy)
    -> Result<Crux<SyncPlan>>;
    /// Applies a sync plan and returns its traced outcome.
    async fn push(&self, mapping_id: &str, strategy: ConflictStrategy)
    -> Result<Crux<SyncOutcome>>;
    /// Lists all persisted sync mappings.
    async fn status(&self) -> Result<Vec<Mapping>>;
}

#[async_trait]
pub trait HealthCheck: Send + Sync {
    /// Checks configured providers and returns a traced health report.
    async fn health(&self) -> Result<Crux<Vec<ProviderHealthSummary>>>;
}

#[async_trait]
pub trait CredentialResolver: Send + Sync {
    /// Resolves credentials for the selected provider.
    async fn resolve(&self, provider: Provider) -> Result<Credential>;
}

#[async_trait]
pub trait MappingStore: Send + Sync {
    /// Loads all persisted mappings.
    async fn load(&self) -> Result<Vec<Mapping>>;
    /// Replaces the persisted mapping collection.
    async fn save(&self, mappings: &[Mapping]) -> Result<()>;
    /// Adds one mapping to the persisted collection.
    async fn add(&self, mapping: Mapping) -> Result<()>;
    /// Finds a mapping containing the source or target issue identifier.
    async fn find_by_identifier(&self, identifier: &str) -> Result<Option<Mapping>>;
}

#[async_trait]
pub trait OutputStore: Send + Sync {
    /// Appends a JSON entry to a named output channel.
    async fn append(&self, channel: &str, entry: &serde_json::Value) -> Result<()>;
    /// Replaces a named output channel with JSON data.
    async fn overwrite(&self, channel: &str, data: &serde_json::Value) -> Result<()>;
}
