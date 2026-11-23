//! Low-level mapping creation and one-way issue push operations.

use chrono::Utc;
use crux_schema::crux_value::Crux;
use crux_types::id::CruxId;
use crux_types::step::{Step, StepKind, StepOrigin, StepStatus};
use neusym_core::ports::{IssueProvider, MappingStore};
use neusym_core::{
    IssueRef, Mapping, NormalizedIssue, Result, SyncDirection, SyncDisposition, SyncField,
    SyncOutcome,
};

pub struct SyncEngine {
    store: Box<dyn MappingStore>,
}

impl SyncEngine {
    /// Creates an engine backed by the supplied mapping store.
    pub fn new(store: Box<dyn MappingStore>) -> Self {
        Self { store }
    }

    /// Creates and persists a mapping between two normalized issues.
    pub async fn link(
        &self,
        source: &NormalizedIssue,
        target: &NormalizedIssue,
        direction: SyncDirection,
    ) -> Result<Mapping> {
        let mapping = Mapping {
            id: format!("{}:{}", source.identifier, target.identifier),
            source: IssueRef {
                provider: source.provider,
                project: String::new(),
                issue_id: source.id.clone(),
                identifier: source.identifier.clone(),
            },
            target: IssueRef {
                provider: target.provider,
                project: String::new(),
                issue_id: target.id.clone(),
                identifier: target.identifier.clone(),
            },
            direction,
            created_at: Utc::now(),
            last_synced: None,
        };
        self.store.add(mapping.clone()).await?;
        Ok(mapping)
    }

    /// Copies source fields to the mapped target and records a successful trace.
    pub async fn push(
        &self,
        mapping: &Mapping,
        source_provider: &dyn IssueProvider,
        target_provider: &dyn IssueProvider,
    ) -> Result<Crux<SyncOutcome>> {
        let source_issue = source_provider.get(&mapping.source.identifier).await?;
        let _updated = target_provider
            .update(&mapping.target.identifier, &source_issue)
            .await?;

        Ok(Crux {
            id: CruxId::new(),
            agent: "neusym-sync-engine".to_string(),
            pipeline_version: None,
            value: Ok(SyncOutcome {
                mapping_id: mapping.id.clone(),
                disposition: SyncDisposition::UpdatedTarget,
                applied_changes: vec![SyncField::Title, SyncField::Description, SyncField::Status],
            }),
            steps: vec![Step {
                stable_id: None,
                name: "push".to_string(),
                kind: StepKind::Plain,
                status: StepStatus::Ok,
                origin: StepOrigin::Live,
                confidence: 1.0,
                started_at: Utc::now(),
                duration_ms: 0,
                input_hash: 0,
                content_hash: None,
                output: None,
                error: None,
                cited_reason: None,
                attempt: 1,
                events: vec![],
                event_subscribers: Default::default(),
                metadata: std::collections::HashMap::new(),
                findings: vec![],
            }],
            children: vec![],
            started_at: Utc::now(),
            finished_at: Some(Utc::now()),
        })
    }

    /// Loads all mappings from the configured store.
    pub async fn status(&self) -> Result<Vec<Mapping>> {
        self.store.load().await
    }
}
