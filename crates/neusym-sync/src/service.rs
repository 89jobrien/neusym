//! Application service coordinating providers, mappings, traces, and output logs.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use chrono::Utc;
use crux_schema::crux_value::Crux;
use crux_types::error::CruxErr;
use crux_types::id::CruxId;
use crux_types::step::{Step, StepKind, StepOrigin, StepStatus};
use neusym_core::ports::{
    CredentialResolver, HealthCheck, IssueProvider, MappingStore, OutputStore, ProviderQuery,
    SyncOperations,
};
use neusym_core::{
    ConflictStrategy, Credential, FieldChange, FieldStrategy, IssueRef, Mapping, NeusymError,
    NormalizedIssue, Provider, ProviderHealthSummary, Result, SyncDirection, SyncDisposition,
    SyncField, SyncOutcome, SyncPlan,
};
use neusym_jira::JiraClient;
use neusym_linear::LinearClient;
use serde_json::json;

type ProviderFactory = dyn Fn(&Credential) -> Box<dyn IssueProvider> + Send + Sync;

pub struct NeusymService {
    resolver: Box<dyn CredentialResolver>,
    mapping_store: Box<dyn MappingStore>,
    output_store: Box<dyn OutputStore>,
    provider_factory: Arc<ProviderFactory>,
}

impl NeusymService {
    /// Creates a service using the built-in Linear and Jira client factory.
    pub fn new(
        resolver: Box<dyn CredentialResolver>,
        mapping_store: Box<dyn MappingStore>,
        output_store: Box<dyn OutputStore>,
    ) -> Self {
        Self::with_provider_factory(
            resolver,
            mapping_store,
            output_store,
            Arc::new(default_provider_factory),
        )
    }

    /// Creates a service with an injectable provider factory for testing or extension.
    pub fn with_provider_factory(
        resolver: Box<dyn CredentialResolver>,
        mapping_store: Box<dyn MappingStore>,
        output_store: Box<dyn OutputStore>,
        provider_factory: Arc<ProviderFactory>,
    ) -> Self {
        Self {
            resolver,
            mapping_store,
            output_store,
            provider_factory,
        }
    }

    async fn resolve_creds(
        &self,
        provider: Provider,
        override_creds: Option<Credential>,
    ) -> Result<Credential> {
        if let Some(creds) = override_creds {
            return Ok(creds);
        }
        self.resolver.resolve(provider).await
    }

    fn make_provider(&self, creds: &Credential) -> Box<dyn IssueProvider> {
        (self.provider_factory)(creds)
    }

    /// Builds a live or simulated sync plan for a stored mapping.
    pub async fn preview_with_mode(
        &self,
        mapping_id: &str,
        strategy: ConflictStrategy,
        demo: bool,
    ) -> Result<Crux<SyncPlan>> {
        if demo {
            return self.preview_demo(mapping_id, strategy).await;
        }
        self.preview_live(mapping_id, strategy).await
    }

    /// Applies or simulates a sync strategy for a stored mapping.
    pub async fn push_with_mode(
        &self,
        mapping_id: &str,
        strategy: ConflictStrategy,
        demo: bool,
    ) -> Result<Crux<SyncOutcome>> {
        if demo {
            return self.push_demo(mapping_id, strategy).await;
        }
        self.push_live(mapping_id, strategy).await
    }

    async fn preview_demo(
        &self,
        mapping_id: &str,
        strategy: ConflictStrategy,
    ) -> Result<Crux<SyncPlan>> {
        let started_at = Utc::now();
        let mapping = self
            .mapping_store
            .find_by_identifier(mapping_id)
            .await?
            .ok_or_else(|| NeusymError::MappingNotFound {
                mapping_id: mapping_id.to_string(),
            })?;

        let source_issue = demo_source_issue(&mapping);
        let target_issue = demo_target_issue(&mapping);
        let plan = build_sync_plan(&mapping, &source_issue, &target_issue, &strategy);
        let steps = vec![
            sync_step("resolve_mapping", StepStatus::Ok, Some(json!(mapping.id))),
            sync_step(
                "demo_mode",
                StepStatus::Ok,
                Some(json!({"simulated": true, "provider_calls": false})),
            ),
            sync_step(
                "build_plan",
                StepStatus::Ok,
                Some(json!({ "changes": plan.changes.len() })),
            ),
        ];

        Ok(crux_ok(plan, steps, started_at))
    }

    async fn push_demo(
        &self,
        mapping_id: &str,
        strategy: ConflictStrategy,
    ) -> Result<Crux<SyncOutcome>> {
        let started_at = Utc::now();
        let mapping = self
            .mapping_store
            .find_by_identifier(mapping_id)
            .await?
            .ok_or_else(|| NeusymError::MappingNotFound {
                mapping_id: mapping_id.to_string(),
            })?;

        let source_issue = demo_source_issue(&mapping);
        let target_issue = demo_target_issue(&mapping);
        let plan = build_sync_plan(&mapping, &source_issue, &target_issue, &strategy);
        let disposition = match strategy {
            ConflictStrategy::ReportOnly => {
                if plan.changes.is_empty() {
                    SyncDisposition::InSync
                } else {
                    SyncDisposition::ConflictDetected
                }
            }
            ConflictStrategy::TargetWins => {
                if plan.changes.is_empty() {
                    SyncDisposition::InSync
                } else {
                    SyncDisposition::UpdatedSource
                }
            }
            ConflictStrategy::SourceWins | ConflictStrategy::FieldLevel(_) => {
                if plan.changes.is_empty() {
                    SyncDisposition::InSync
                } else {
                    SyncDisposition::UpdatedTarget
                }
            }
        };
        let outcome = SyncOutcome {
            mapping_id: mapping.id.clone(),
            disposition,
            applied_changes: plan.changes.iter().map(|change| change.field).collect(),
        };
        let steps = vec![
            sync_step("resolve_mapping", StepStatus::Ok, Some(json!(mapping.id))),
            sync_step(
                "demo_mode",
                StepStatus::Ok,
                Some(json!({"simulated": true, "provider_calls": false})),
            ),
            sync_step(
                "build_plan",
                StepStatus::Ok,
                Some(json!({ "changes": plan.changes.len() })),
            ),
            sync_step(
                "apply_plan",
                StepStatus::Ok,
                Some(
                    json!({"simulated": true, "disposition": format!("{:?}", outcome.disposition)}),
                ),
            ),
        ];

        Ok(crux_ok(outcome, steps, started_at))
    }

    async fn preview_live(
        &self,
        mapping_id: &str,
        strategy: ConflictStrategy,
    ) -> Result<Crux<SyncPlan>> {
        let started_at = Utc::now();
        let mapping = self
            .mapping_store
            .find_by_identifier(mapping_id)
            .await?
            .ok_or_else(|| NeusymError::MappingNotFound {
                mapping_id: mapping_id.to_string(),
            })?;

        let mut steps = vec![sync_step(
            "resolve_mapping",
            StepStatus::Ok,
            Some(json!(mapping.id)),
        )];

        let source_creds = self.resolver.resolve(mapping.source.provider).await?;
        let source_client = self.make_provider(&source_creds);
        let source_issue = match source_client.get(&mapping.source.identifier).await {
            Ok(issue) => {
                steps.push(sync_step(
                    "fetch_source",
                    StepStatus::Ok,
                    Some(json!(issue.identifier)),
                ));
                issue
            }
            Err(e) => {
                let error = CruxErr::step_failed("fetch_source", e.to_string());
                steps.push(failed_sync_step("fetch_source", &error.to_string()));
                return Ok(crux_err(error, steps, started_at));
            }
        };

        let target_creds = self.resolver.resolve(mapping.target.provider).await?;
        let target_client = self.make_provider(&target_creds);
        let target_issue = match target_client.get(&mapping.target.identifier).await {
            Ok(issue) => {
                steps.push(sync_step(
                    "fetch_target",
                    StepStatus::Ok,
                    Some(json!(issue.identifier)),
                ));
                issue
            }
            Err(e) => {
                let error = CruxErr::step_failed("fetch_target", e.to_string());
                steps.push(failed_sync_step("fetch_target", &error.to_string()));
                return Ok(crux_err(error, steps, started_at));
            }
        };

        let plan = build_sync_plan(&mapping, &source_issue, &target_issue, &strategy);
        steps.push(sync_step(
            "build_plan",
            StepStatus::Ok,
            Some(json!({ "changes": plan.changes.len() })),
        ));

        self.output_store
            .append(
                "sync.log",
                &json!({
                    "action": "preview",
                    "mapping_id": plan.mapping_id,
                    "strategy": format!("{:?}", strategy),
                    "changes": plan.changes.len(),
                    "timestamp": Utc::now(),
                }),
            )
            .await?;

        Ok(crux_ok(plan, steps, started_at))
    }

    async fn push_live(
        &self,
        mapping_id: &str,
        strategy: ConflictStrategy,
    ) -> Result<Crux<SyncOutcome>> {
        let started_at = Utc::now();
        let mapping = self
            .mapping_store
            .find_by_identifier(mapping_id)
            .await?
            .ok_or_else(|| NeusymError::MappingNotFound {
                mapping_id: mapping_id.to_string(),
            })?;

        let mut steps = vec![sync_step(
            "resolve_mapping",
            StepStatus::Ok,
            Some(json!(mapping.id)),
        )];

        let source_creds = self.resolver.resolve(mapping.source.provider).await?;
        let source_client = self.make_provider(&source_creds);
        let source_issue = match source_client.get(&mapping.source.identifier).await {
            Ok(issue) => {
                steps.push(sync_step(
                    "fetch_source",
                    StepStatus::Ok,
                    Some(json!(issue.identifier)),
                ));
                issue
            }
            Err(e) => {
                let error = CruxErr::step_failed("fetch_source", e.to_string());
                steps.push(failed_sync_step("fetch_source", &error.to_string()));
                return Ok(crux_err(error, steps, started_at));
            }
        };

        let target_creds = self.resolver.resolve(mapping.target.provider).await?;
        let target_client = self.make_provider(&target_creds);
        let target_issue = match target_client.get(&mapping.target.identifier).await {
            Ok(issue) => {
                steps.push(sync_step(
                    "fetch_target",
                    StepStatus::Ok,
                    Some(json!(issue.identifier)),
                ));
                issue
            }
            Err(e) => {
                let error = CruxErr::step_failed("fetch_target", e.to_string());
                steps.push(failed_sync_step("fetch_target", &error.to_string()));
                return Ok(crux_err(error, steps, started_at));
            }
        };

        let plan = build_sync_plan(&mapping, &source_issue, &target_issue, &strategy);
        steps.push(sync_step(
            "build_plan",
            StepStatus::Ok,
            Some(json!({ "changes": plan.changes.len() })),
        ));

        let outcome = match strategy {
            ConflictStrategy::ReportOnly => SyncOutcome {
                mapping_id: plan.mapping_id.clone(),
                disposition: if plan.changes.is_empty() {
                    SyncDisposition::InSync
                } else {
                    SyncDisposition::ConflictDetected
                },
                applied_changes: vec![],
            },
            ConflictStrategy::SourceWins => {
                if plan.changes.is_empty() {
                    SyncOutcome {
                        mapping_id: plan.mapping_id.clone(),
                        disposition: SyncDisposition::InSync,
                        applied_changes: vec![],
                    }
                } else {
                    if let Err(e) = target_client
                        .update(&mapping.target.identifier, &source_issue)
                        .await
                    {
                        let error = CruxErr::step_failed("apply_plan", e.to_string());
                        steps.push(failed_sync_step("apply_plan", &error.to_string()));
                        return Ok(crux_err(error, steps, started_at));
                    }
                    let changed = plan.changes.iter().map(|change| change.field).collect();
                    steps.push(sync_step(
                        "apply_plan",
                        StepStatus::Ok,
                        Some(json!("target")),
                    ));
                    SyncOutcome {
                        mapping_id: plan.mapping_id.clone(),
                        disposition: SyncDisposition::UpdatedTarget,
                        applied_changes: changed,
                    }
                }
            }
            ConflictStrategy::TargetWins => {
                if plan.changes.is_empty() {
                    SyncOutcome {
                        mapping_id: plan.mapping_id.clone(),
                        disposition: SyncDisposition::InSync,
                        applied_changes: vec![],
                    }
                } else {
                    if let Err(e) = source_client
                        .update(&mapping.source.identifier, &target_issue)
                        .await
                    {
                        let error = CruxErr::step_failed("apply_plan", e.to_string());
                        steps.push(failed_sync_step("apply_plan", &error.to_string()));
                        return Ok(crux_err(error, steps, started_at));
                    }
                    let changed = plan.changes.iter().map(|change| change.field).collect();
                    steps.push(sync_step(
                        "apply_plan",
                        StepStatus::Ok,
                        Some(json!("source")),
                    ));
                    SyncOutcome {
                        mapping_id: plan.mapping_id.clone(),
                        disposition: SyncDisposition::UpdatedSource,
                        applied_changes: changed,
                    }
                }
            }
            ConflictStrategy::FieldLevel(_) => {
                let mut merged = target_issue.clone();
                let mut applied_changes = vec![];
                for change in &plan.changes {
                    if matches!(change.resolution, FieldStrategy::SourceWins) {
                        apply_field(&mut merged, change.field, &source_issue);
                        applied_changes.push(change.field);
                    }
                }
                if applied_changes.is_empty() {
                    SyncOutcome {
                        mapping_id: plan.mapping_id.clone(),
                        disposition: if plan.changes.is_empty() {
                            SyncDisposition::InSync
                        } else {
                            SyncDisposition::Noop
                        },
                        applied_changes,
                    }
                } else {
                    if let Err(e) = target_client
                        .update(&mapping.target.identifier, &merged)
                        .await
                    {
                        let error = CruxErr::step_failed("apply_plan", e.to_string());
                        steps.push(failed_sync_step("apply_plan", &error.to_string()));
                        return Ok(crux_err(error, steps, started_at));
                    }
                    steps.push(sync_step(
                        "apply_plan",
                        StepStatus::Ok,
                        Some(json!("target")),
                    ));
                    SyncOutcome {
                        mapping_id: plan.mapping_id.clone(),
                        disposition: SyncDisposition::UpdatedTarget,
                        applied_changes,
                    }
                }
            }
        };

        self.output_store
            .append(
                "sync.log",
                &json!({
                    "action": "push",
                    "mapping_id": plan.mapping_id,
                    "strategy": format!("{:?}", strategy),
                    "disposition": format!("{:?}", outcome.disposition),
                    "timestamp": Utc::now(),
                }),
            )
            .await?;

        Ok(crux_ok(outcome, steps, started_at))
    }

    async fn ping_provider(&self, provider: Provider) -> ProviderHealthSummary {
        let start = Instant::now();
        match self.resolver.resolve(provider).await {
            Err(e) => ProviderHealthSummary {
                provider,
                reachable: false,
                latency_ms: None,
                detail: Some(e.to_string()),
            },
            Ok(creds) => {
                let client = self.make_provider(&creds);
                match client.ping().await {
                    Ok(()) => ProviderHealthSummary {
                        provider,
                        reachable: true,
                        latency_ms: Some(start.elapsed().as_millis() as u64),
                        detail: None,
                    },
                    Err(e) => ProviderHealthSummary {
                        provider,
                        reachable: false,
                        latency_ms: Some(start.elapsed().as_millis() as u64),
                        detail: Some(e.to_string()),
                    },
                }
            }
        }
    }
}

/// Build a synthetic issue for demo mode from one side of a mapping.
fn demo_issue(iref: &IssueRef, role: &str, status: &str, priority: &str) -> NormalizedIssue {
    let display_role = format!("{}{}", role[..1].to_uppercase(), &role[1..]);
    NormalizedIssue {
        provider: iref.provider,
        id: iref.issue_id.clone(),
        identifier: iref.identifier.clone(),
        title: format!("{} {role} title", iref.identifier),
        description: Some(format!("Simulated {role} description")),
        status: status.to_string(),
        priority: Some(priority.to_string()),
        labels: vec!["demo".to_string(), role.to_string()],
        assignee: Some(format!("Demo {display_role}")),
        parent_id: None,
        url: Some(format!("https://demo.invalid/{}", iref.identifier)),
    }
}

fn demo_source_issue(mapping: &Mapping) -> NormalizedIssue {
    demo_issue(&mapping.source, "source", "Todo", "High")
}

fn demo_target_issue(mapping: &Mapping) -> NormalizedIssue {
    demo_issue(&mapping.target, "target", "In Progress", "Medium")
}

fn default_provider_factory(creds: &Credential) -> Box<dyn IssueProvider> {
    match creds {
        Credential::Linear { api_key } => Box::new(LinearClient::new(api_key.clone())),
        Credential::Jira {
            base_url,
            email,
            api_token,
        } => Box::new(JiraClient::new(
            base_url.clone(),
            email.clone(),
            api_token.clone(),
        )),
    }
}

fn sync_step(name: &str, status: StepStatus, output: Option<serde_json::Value>) -> Step {
    Step {
        stable_id: None,
        name: name.to_string(),
        kind: StepKind::Plain,
        status,
        origin: StepOrigin::Live,
        confidence: 1.0,
        started_at: Utc::now(),
        duration_ms: 0,
        input_hash: 0,
        content_hash: None,
        output,
        error: None,
        cited_reason: None,
        attempt: 1,
        events: vec![],
        event_subscribers: Default::default(),
        metadata: BTreeMap::new().into_iter().collect(),
        findings: vec![],
    }
}

fn failed_sync_step(name: &str, error: &str) -> Step {
    let mut step = sync_step(name, StepStatus::Err, None);
    step.error = Some(error.to_string());
    step
}

fn crux_ok<T>(value: T, steps: Vec<Step>, started_at: chrono::DateTime<Utc>) -> Crux<T> {
    Crux {
        id: CruxId::new(),
        agent: "neusym-sync".to_string(),
        pipeline_version: None,
        value: Ok(value),
        steps,
        children: vec![],
        started_at,
        finished_at: Some(Utc::now()),
    }
}

fn crux_err<T>(error: CruxErr, steps: Vec<Step>, started_at: chrono::DateTime<Utc>) -> Crux<T> {
    Crux {
        id: CruxId::new(),
        agent: "neusym-sync".to_string(),
        pipeline_version: None,
        value: Err(error),
        steps,
        children: vec![],
        started_at,
        finished_at: Some(Utc::now()),
    }
}

fn field_value(issue: &NormalizedIssue, field: SyncField) -> Option<serde_json::Value> {
    match field {
        SyncField::Title => Some(json!(issue.title)),
        SyncField::Description => issue.description.clone().map(Into::into),
        SyncField::Status => Some(json!(issue.status)),
        SyncField::Priority => issue.priority.clone().map(Into::into),
        SyncField::Labels => Some(json!(issue.labels)),
        SyncField::Assignee => issue.assignee.clone().map(Into::into),
        SyncField::ParentId => issue.parent_id.clone().map(Into::into),
    }
}

fn field_from_name(name: &str) -> Option<SyncField> {
    match name {
        "title" => Some(SyncField::Title),
        "description" => Some(SyncField::Description),
        "status" => Some(SyncField::Status),
        "priority" => Some(SyncField::Priority),
        "labels" => Some(SyncField::Labels),
        "assignee" => Some(SyncField::Assignee),
        "parent_id" => Some(SyncField::ParentId),
        _ => None,
    }
}

fn diff_fields(a: &NormalizedIssue, b: &NormalizedIssue) -> Vec<SyncField> {
    let mut changed = vec![];
    if a.title != b.title {
        changed.push(SyncField::Title);
    }
    if a.description != b.description {
        changed.push(SyncField::Description);
    }
    if a.status != b.status {
        changed.push(SyncField::Status);
    }
    if a.priority != b.priority {
        changed.push(SyncField::Priority);
    }
    if a.labels != b.labels {
        changed.push(SyncField::Labels);
    }
    if a.assignee != b.assignee {
        changed.push(SyncField::Assignee);
    }
    if a.parent_id != b.parent_id {
        changed.push(SyncField::ParentId);
    }
    changed
}

fn build_sync_plan(
    mapping: &Mapping,
    source_issue: &NormalizedIssue,
    target_issue: &NormalizedIssue,
    strategy: &ConflictStrategy,
) -> SyncPlan {
    let changes = match strategy {
        ConflictStrategy::SourceWins => diff_fields(source_issue, target_issue)
            .into_iter()
            .map(|field| FieldChange {
                field,
                source_value: field_value(source_issue, field),
                target_value: field_value(target_issue, field),
                resolution: FieldStrategy::SourceWins,
                will_update_target: true,
            })
            .collect(),
        ConflictStrategy::TargetWins => diff_fields(target_issue, source_issue)
            .into_iter()
            .map(|field| FieldChange {
                field,
                source_value: field_value(source_issue, field),
                target_value: field_value(target_issue, field),
                resolution: FieldStrategy::TargetWins,
                will_update_target: false,
            })
            .collect(),
        ConflictStrategy::ReportOnly => diff_fields(source_issue, target_issue)
            .into_iter()
            .map(|field| FieldChange {
                field,
                source_value: field_value(source_issue, field),
                target_value: field_value(target_issue, field),
                resolution: FieldStrategy::Skip,
                will_update_target: false,
            })
            .collect(),
        ConflictStrategy::FieldLevel(resolutions) => resolutions
            .iter()
            .filter_map(|resolution| {
                let field = field_from_name(&resolution.field)?;
                let source_value = field_value(source_issue, field);
                let target_value = field_value(target_issue, field);
                if source_value == target_value {
                    return None;
                }
                Some(FieldChange {
                    field,
                    source_value,
                    target_value,
                    resolution: resolution.strategy.clone(),
                    will_update_target: matches!(resolution.strategy, FieldStrategy::SourceWins),
                })
            })
            .collect(),
    };

    SyncPlan {
        mapping_id: mapping.id.clone(),
        source: mapping.source.clone(),
        target: mapping.target.clone(),
        direction: mapping.direction,
        strategy: strategy.clone(),
        changes,
    }
}

fn apply_field(target: &mut NormalizedIssue, field: SyncField, source: &NormalizedIssue) {
    match field {
        SyncField::Title => target.title = source.title.clone(),
        SyncField::Description => target.description = source.description.clone(),
        SyncField::Status => target.status = source.status.clone(),
        SyncField::Priority => target.priority = source.priority.clone(),
        SyncField::Labels => target.labels = source.labels.clone(),
        SyncField::Assignee => target.assignee = source.assignee.clone(),
        SyncField::ParentId => target.parent_id = source.parent_id.clone(),
    }
}

#[async_trait]
impl ProviderQuery for NeusymService {
    async fn search(
        &self,
        provider: Provider,
        query: &str,
        creds: Option<Credential>,
    ) -> Result<Vec<NormalizedIssue>> {
        let resolved = self.resolve_creds(provider, creds).await?;
        let client = self.make_provider(&resolved);
        let results = client.search(query).await?;
        self.output_store
            .append(
                "sync.log",
                &json!({
                    "action": "search",
                    "provider": format!("{:?}", provider),
                    "query": query,
                    "results": results.len(),
                    "timestamp": Utc::now(),
                }),
            )
            .await?;
        Ok(results)
    }

    async fn get(
        &self,
        provider: Provider,
        identifier: &str,
        creds: Option<Credential>,
    ) -> Result<NormalizedIssue> {
        let resolved = self.resolve_creds(provider, creds).await?;
        let client = self.make_provider(&resolved);
        client.get(identifier).await
    }
}

#[async_trait]
impl SyncOperations for NeusymService {
    async fn link(
        &self,
        source_provider: Provider,
        source: &str,
        target_provider: Provider,
        target: &str,
        direction: SyncDirection,
    ) -> Result<Mapping> {
        let source_creds = self.resolver.resolve(source_provider).await?;
        let source_client = self.make_provider(&source_creds);
        let source_issue = source_client.get(source).await?;

        let target_creds = self.resolver.resolve(target_provider).await?;
        let target_client = self.make_provider(&target_creds);
        let target_issue = target_client.get(target).await?;

        let mapping = Mapping {
            id: format!("{}:{}", source_issue.identifier, target_issue.identifier),
            source: IssueRef {
                provider: source_issue.provider,
                project: String::new(),
                issue_id: source_issue.id.clone(),
                identifier: source_issue.identifier.clone(),
            },
            target: IssueRef {
                provider: target_issue.provider,
                project: String::new(),
                issue_id: target_issue.id.clone(),
                identifier: target_issue.identifier.clone(),
            },
            direction,
            created_at: Utc::now(),
            last_synced: None,
        };
        self.mapping_store.add(mapping.clone()).await?;
        self.output_store
            .append(
                "sync.log",
                &json!({
                    "action": "link",
                    "mapping_id": mapping.id,
                    "timestamp": Utc::now(),
                }),
            )
            .await?;
        Ok(mapping)
    }

    async fn preview(
        &self,
        mapping_id: &str,
        strategy: ConflictStrategy,
    ) -> Result<Crux<SyncPlan>> {
        self.preview_live(mapping_id, strategy).await
    }

    async fn push(
        &self,
        mapping_id: &str,
        strategy: ConflictStrategy,
    ) -> Result<Crux<SyncOutcome>> {
        self.push_live(mapping_id, strategy).await
    }

    async fn status(&self) -> Result<Vec<Mapping>> {
        self.mapping_store.load().await
    }
}

#[async_trait]
impl HealthCheck for NeusymService {
    async fn health(&self) -> Result<Crux<Vec<ProviderHealthSummary>>> {
        let started_at = Utc::now();
        let linear = self.ping_provider(Provider::Linear).await;
        let jira = self.ping_provider(Provider::Jira).await;
        let report = vec![linear, jira];
        let steps = vec![
            sync_step("ping_linear", StepStatus::Ok, Some(json!("linear"))),
            sync_step("ping_jira", StepStatus::Ok, Some(json!("jira"))),
            sync_step(
                "summarize_health",
                StepStatus::Ok,
                Some(json!({ "providers": report.len() })),
            ),
        ];
        let crux = crux_ok(report, steps, started_at);
        self.output_store
            .overwrite("health.json", &serde_json::to_value(&crux)?)
            .await?;
        Ok(crux)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use neusym_core::ports::{CredentialResolver, MappingStore, OutputStore};
    use std::sync::Mutex;

    #[derive(Clone)]
    struct FakeIssueProvider {
        issue: Arc<Mutex<NormalizedIssue>>,
        fail_get: bool,
        fail_update: bool,
    }

    impl FakeIssueProvider {
        fn new(issue: NormalizedIssue) -> Self {
            Self {
                issue: Arc::new(Mutex::new(issue)),
                fail_get: false,
                fail_update: false,
            }
        }

        fn fail_get(issue: NormalizedIssue) -> Self {
            Self {
                issue: Arc::new(Mutex::new(issue)),
                fail_get: true,
                fail_update: false,
            }
        }

        fn fail_update(issue: NormalizedIssue) -> Self {
            Self {
                issue: Arc::new(Mutex::new(issue)),
                fail_get: false,
                fail_update: true,
            }
        }
    }

    #[async_trait]
    impl IssueProvider for FakeIssueProvider {
        async fn search(&self, _query: &str) -> Result<Vec<NormalizedIssue>> {
            Ok(vec![self.issue.lock().unwrap().clone()])
        }

        async fn get(&self, _identifier: &str) -> Result<NormalizedIssue> {
            if self.fail_get {
                return Err(NeusymError::Http {
                    message: "fetch failed".to_string(),
                });
            }
            Ok(self.issue.lock().unwrap().clone())
        }

        async fn create(&self, issue: &NormalizedIssue) -> Result<NormalizedIssue> {
            *self.issue.lock().unwrap() = issue.clone();
            Ok(issue.clone())
        }

        async fn update(
            &self,
            _identifier: &str,
            issue: &NormalizedIssue,
        ) -> Result<NormalizedIssue> {
            if self.fail_update {
                return Err(NeusymError::Http {
                    message: "update failed".to_string(),
                });
            }
            *self.issue.lock().unwrap() = issue.clone();
            Ok(issue.clone())
        }
    }

    struct FakeResolver;

    #[async_trait]
    impl CredentialResolver for FakeResolver {
        async fn resolve(&self, provider: Provider) -> Result<Credential> {
            match provider {
                Provider::Linear => Ok(Credential::Linear {
                    api_key: "fake".to_string(),
                }),
                Provider::Jira => Ok(Credential::Jira {
                    base_url: "https://fake".to_string(),
                    email: "a@b.com".to_string(),
                    api_token: "tok".to_string(),
                }),
            }
        }
    }

    struct FakeMappingStore;

    #[async_trait]
    impl MappingStore for FakeMappingStore {
        async fn load(&self) -> Result<Vec<Mapping>> {
            Ok(vec![])
        }

        async fn save(&self, _mappings: &[Mapping]) -> Result<()> {
            Ok(())
        }

        async fn add(&self, _mapping: Mapping) -> Result<()> {
            Ok(())
        }

        async fn find_by_identifier(&self, _id: &str) -> Result<Option<Mapping>> {
            Ok(None)
        }
    }

    struct FakeMappingStoreWithMapping;

    #[async_trait]
    impl MappingStore for FakeMappingStoreWithMapping {
        async fn load(&self) -> Result<Vec<Mapping>> {
            Ok(vec![test_mapping()])
        }

        async fn save(&self, _mappings: &[Mapping]) -> Result<()> {
            Ok(())
        }

        async fn add(&self, _mapping: Mapping) -> Result<()> {
            Ok(())
        }

        async fn find_by_identifier(&self, _id: &str) -> Result<Option<Mapping>> {
            Ok(Some(test_mapping()))
        }
    }

    struct FakeOutputStore;

    #[async_trait]
    impl OutputStore for FakeOutputStore {
        async fn append(&self, _channel: &str, _entry: &serde_json::Value) -> Result<()> {
            Ok(())
        }

        async fn overwrite(&self, _channel: &str, _data: &serde_json::Value) -> Result<()> {
            Ok(())
        }
    }

    fn test_mapping() -> Mapping {
        Mapping {
            id: "JOB-1:PROJ-1".to_string(),
            source: IssueRef {
                provider: Provider::Linear,
                project: "ENG".to_string(),
                issue_id: "lin-1".to_string(),
                identifier: "JOB-1".to_string(),
            },
            target: IssueRef {
                provider: Provider::Jira,
                project: "ENG".to_string(),
                issue_id: "jira-1".to_string(),
                identifier: "PROJ-1".to_string(),
            },
            direction: SyncDirection::Bidirectional,
            created_at: Utc::now(),
            last_synced: None,
        }
    }

    fn source_issue() -> NormalizedIssue {
        NormalizedIssue {
            provider: Provider::Linear,
            id: "lin-1".into(),
            identifier: "JOB-1".into(),
            title: "source".into(),
            description: None,
            status: "Todo".into(),
            priority: None,
            labels: vec![],
            assignee: None,
            parent_id: None,
            url: None,
        }
    }

    fn target_issue() -> NormalizedIssue {
        NormalizedIssue {
            provider: Provider::Jira,
            id: "jira-1".into(),
            identifier: "PROJ-1".into(),
            title: "target".into(),
            description: None,
            status: "Done".into(),
            priority: None,
            labels: vec![],
            assignee: None,
            parent_id: None,
            url: None,
        }
    }

    fn fake_provider_factory(
        source: FakeIssueProvider,
        target: FakeIssueProvider,
    ) -> Arc<ProviderFactory> {
        Arc::new(move |creds| match creds {
            Credential::Linear { .. } => Box::new(source.clone()),
            Credential::Jira { .. } => Box::new(target.clone()),
        })
    }

    #[test]
    fn diff_fields_reports_title_and_status_changes() {
        let a = source_issue();
        let b = target_issue();
        let changes = diff_fields(&a, &b);
        assert_eq!(changes, vec![SyncField::Title, SyncField::Status]);
    }

    #[test]
    fn build_sync_plan_marks_source_wins_updates() {
        let mapping = test_mapping();
        let plan = build_sync_plan(
            &mapping,
            &source_issue(),
            &target_issue(),
            &ConflictStrategy::SourceWins,
        );
        assert_eq!(plan.changes.len(), 2);
        assert!(plan.changes[0].will_update_target);
    }

    #[tokio::test]
    async fn service_preview_returns_crux_plan() {
        let source = FakeIssueProvider::new(source_issue());
        let target = FakeIssueProvider::new(target_issue());
        let svc = NeusymService::with_provider_factory(
            Box::new(FakeResolver),
            Box::new(FakeMappingStoreWithMapping),
            Box::new(FakeOutputStore),
            fake_provider_factory(source, target),
        );

        let preview = SyncOperations::preview(&svc, "JOB-1", ConflictStrategy::SourceWins)
            .await
            .unwrap();

        assert!(preview.value().is_ok());
        assert_eq!(preview.value().unwrap().changes.len(), 2);
    }

    #[tokio::test]
    async fn service_health_returns_crux_summary() {
        let source = FakeIssueProvider::new(source_issue());
        let target = FakeIssueProvider::new(target_issue());
        let svc = NeusymService::with_provider_factory(
            Box::new(FakeResolver),
            Box::new(FakeMappingStore),
            Box::new(FakeOutputStore),
            fake_provider_factory(source, target),
        );

        let health = HealthCheck::health(&svc).await.unwrap();
        assert!(health.value().is_ok());
        assert_eq!(health.value().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn service_preview_returns_crux_error_on_fetch_failure() {
        let source = FakeIssueProvider::fail_get(source_issue());
        let target = FakeIssueProvider::new(target_issue());
        let svc = NeusymService::with_provider_factory(
            Box::new(FakeResolver),
            Box::new(FakeMappingStoreWithMapping),
            Box::new(FakeOutputStore),
            fake_provider_factory(source, target),
        );

        let preview = SyncOperations::preview(&svc, "JOB-1", ConflictStrategy::SourceWins)
            .await
            .unwrap();

        assert!(preview.value().is_err());
        assert_eq!(preview.steps.last().unwrap().status, StepStatus::Err);
    }

    #[tokio::test]
    async fn service_push_returns_crux_error_on_apply_failure() {
        let source = FakeIssueProvider::new(source_issue());
        let target = FakeIssueProvider::fail_update(target_issue());
        let svc = NeusymService::with_provider_factory(
            Box::new(FakeResolver),
            Box::new(FakeMappingStoreWithMapping),
            Box::new(FakeOutputStore),
            fake_provider_factory(source, target),
        );

        let push = SyncOperations::push(&svc, "JOB-1", ConflictStrategy::SourceWins)
            .await
            .unwrap();

        assert!(push.value().is_err());
        assert_eq!(push.steps.last().unwrap().status, StepStatus::Err);
    }

    #[tokio::test]
    async fn service_preview_demo_returns_plan_without_provider_calls() {
        let source = FakeIssueProvider::fail_get(source_issue());
        let target = FakeIssueProvider::fail_get(target_issue());
        let svc = NeusymService::with_provider_factory(
            Box::new(FakeResolver),
            Box::new(FakeMappingStoreWithMapping),
            Box::new(FakeOutputStore),
            fake_provider_factory(source, target),
        );

        let preview = svc
            .preview_with_mode("JOB-1", ConflictStrategy::SourceWins, true)
            .await
            .unwrap();

        assert!(preview.value().is_ok());
        assert!(preview.steps.iter().any(|step| step.name == "demo_mode"));
    }

    #[tokio::test]
    async fn service_push_demo_returns_outcome_without_provider_calls() {
        let source = FakeIssueProvider::fail_update(source_issue());
        let target = FakeIssueProvider::fail_update(target_issue());
        let svc = NeusymService::with_provider_factory(
            Box::new(FakeResolver),
            Box::new(FakeMappingStoreWithMapping),
            Box::new(FakeOutputStore),
            fake_provider_factory(source, target),
        );

        let push = svc
            .push_with_mode("JOB-1", ConflictStrategy::SourceWins, true)
            .await
            .unwrap();

        assert!(push.value().is_ok());
        assert!(push.steps.iter().any(|step| step.name == "demo_mode"));
    }

    #[tokio::test]
    async fn service_status_returns_empty() {
        let svc = NeusymService::new(
            Box::new(FakeResolver),
            Box::new(FakeMappingStore),
            Box::new(FakeOutputStore),
        );
        let result = SyncOperations::status(&svc).await.unwrap();
        assert!(result.is_empty());
    }
}
