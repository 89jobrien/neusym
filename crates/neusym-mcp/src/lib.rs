//! MCP service construction and human-readable CLI output helpers.

pub mod cli;
pub mod tools;

use std::sync::Arc;

use crux_schema::crux_value::Crux;
use crux_types::error::CruxErr;
use miette::Report;

use neusym_core::{NeusymError, ProviderHealthSummary, SyncField, SyncOutcome, SyncPlan};
use neusym_sync::{EnvCredentialResolver, FileOutputStore, JsonMappingStore, NeusymService};

/// Construct the production service: env-backed credentials, JSON mapping store,
/// and file output store at their default `~/.ctx/neusym/` paths.
pub fn build_service() -> Arc<NeusymService> {
    Arc::new(NeusymService::new(
        Box::new(EnvCredentialResolver),
        Box::new(JsonMappingStore::new(JsonMappingStore::default_path())),
        Box::new(FileOutputStore::new(FileOutputStore::default_path())),
    ))
}

/// The wire name for a syncable field, matching the serde representation.
pub fn sync_field_name(field: SyncField) -> &'static str {
    match field {
        SyncField::Title => "title",
        SyncField::Description => "description",
        SyncField::Status => "status",
        SyncField::Priority => "priority",
        SyncField::Labels => "labels",
        SyncField::Assignee => "assignee",
        SyncField::ParentId => "parent_id",
    }
}

/// True if a Crux trace carries a `demo_mode` step (i.e. it was a simulated run).
pub fn crux_is_demo<T>(value: &Crux<T>) -> bool {
    value.steps.iter().any(|step| step.name == "demo_mode")
}

/// Prints a sync preview or its traced error in human-readable form.
pub fn print_preview(plan: &Crux<SyncPlan>) {
    let demo = crux_is_demo(plan);
    match plan.value() {
        Ok(plan) => {
            if demo {
                println!("[demo] simulated preview");
            }
            println!("Preview {}", plan.mapping_id);
            for change in &plan.changes {
                println!(
                    "{}: {:?} -> {:?}",
                    sync_field_name(change.field),
                    change.target_value,
                    change.source_value
                );
            }
        }
        Err(error) => print_crux_error(error),
    }
}

/// Prints a sync outcome or its traced error in human-readable form.
pub fn print_push(outcome: &Crux<SyncOutcome>) {
    let demo = crux_is_demo(outcome);
    match outcome.value() {
        Ok(outcome) => {
            if demo {
                println!("[demo] simulated push");
            }
            println!("{:?}", outcome.disposition)
        }
        Err(error) => print_crux_error(error),
    }
}

/// Prints provider reachability and latency from a successful health report.
pub fn print_health(report: &Crux<Vec<ProviderHealthSummary>>) {
    if let Ok(report) = report.value() {
        for provider in report {
            println!(
                "{:?}: {} ({}ms)",
                provider.provider,
                if provider.reachable { "OK" } else { "FAIL" },
                provider.latency_ms.unwrap_or(0)
            );
        }
    }
}

/// Renders a pipeline error through neusym's diagnostic reporter.
pub fn print_crux_error(error: &CruxErr) {
    eprintln!(
        "{:?}",
        Report::new(NeusymError::Sync {
            source: error.clone(),
        })
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use crux_types::id::CruxId;
    use crux_types::step::{Step, StepKind, StepOrigin, StepStatus};

    fn step(name: &str) -> Step {
        Step {
            stable_id: None,
            name: name.to_string(),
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
            metadata: Default::default(),
            findings: vec![],
        }
    }

    fn crux_with(steps: Vec<Step>) -> Crux<()> {
        Crux {
            id: CruxId::new(),
            agent: "test".to_string(),
            pipeline_version: None,
            value: Ok(()),
            steps,
            children: vec![],
            started_at: Utc::now(),
            finished_at: None,
        }
    }

    #[test]
    fn sync_field_name_maps_every_variant() {
        assert_eq!(sync_field_name(SyncField::Title), "title");
        assert_eq!(sync_field_name(SyncField::Description), "description");
        assert_eq!(sync_field_name(SyncField::Status), "status");
        assert_eq!(sync_field_name(SyncField::Priority), "priority");
        assert_eq!(sync_field_name(SyncField::Labels), "labels");
        assert_eq!(sync_field_name(SyncField::Assignee), "assignee");
        assert_eq!(sync_field_name(SyncField::ParentId), "parent_id");
    }

    #[test]
    fn crux_is_demo_detects_demo_step() {
        let demo = crux_with(vec![step("resolve_mapping"), step("demo_mode")]);
        assert!(crux_is_demo(&demo));
    }

    #[test]
    fn crux_is_demo_false_without_demo_step() {
        let live = crux_with(vec![step("resolve_mapping"), step("fetch_source")]);
        assert!(!crux_is_demo(&live));
    }
}
