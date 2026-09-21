# Plan: Crux-First `neusym-core`

## Goal

Refactor `neusym-core` so sync execution results, preview plans, and health outputs are carried
through `crux_types::Crux<T>` with `miette` diagnostics, while keeping provider normalization
and mapping persistence as `neusym`-owned domain types.

## Architecture

- Crates affected: `neusym-core`, `neusym-sync`, `neusym-mcp`
- New traits/types:
  - `neusym-core/src/types.rs`: `SyncField`, `FieldChange`, `SyncPlan`,
    `SyncDisposition`, `SyncOutcome`, `ProviderHealthSummary`
  - `neusym-core/src/ports.rs`: `SyncOperations::preview()`, `Crux<T>`-wrapped `push()`
    and `health()`
- Data flow:
  - source: `IssueProvider` adapters fetch `NormalizedIssue` values from Linear and Jira
  - transform: `neusym-sync` builds a `SyncPlan`, records steps in `Crux<SyncPlan>`,
    then optionally applies the plan into `Crux<SyncOutcome>`
  - sink: CLI and MCP serialize the `Crux<T>` value and trace, while `miette` formats
    failures

## Tech Stack

- Rust 2024
- Existing crates: `miette`, `thiserror`, `serde`, `schemars`, `chrono`, `clap`, `rmcp`
- Existing dependency used more deeply: `crux-types`
- No new external dependencies

## SOLID Constraints

- `neusym-core` remains the domain crate for provider and mapping records
- `crux-types` is the execution envelope, not the owner of Jira/Linear semantics
- `neusym-sync` owns orchestration and planning logic
- `neusym-mcp` is delivery only; no planning logic should move there
- Keep interfaces narrow:
  - `IssueProvider` remains provider I/O
  - `SyncOperations` remains sync orchestration
  - no adapter-specific branching in `neusym-core`

## Tasks

### Task 1: Replace result-shape types in `neusym-core`

**Crate**: `neusym-core`  
**File(s)**: `crates/neusym-core/src/types.rs`  
**Run**: `cargo nextest run -p neusym-core`

1. Write failing tests for the new serde surface:

   ```rust
   #[test]
   fn sync_plan_round_trips_through_json() {
       let plan = SyncPlan {
           mapping_id: "lin-1:jira-1".to_string(),
           source: IssueRef {
               provider: Provider::Linear,
               project: "ENG".to_string(),
               issue_id: "lin-1".to_string(),
               identifier: "ENG-1".to_string(),
           },
           target: IssueRef {
               provider: Provider::Jira,
               project: "ENG".to_string(),
               issue_id: "jira-1".to_string(),
               identifier: "ENG-2".to_string(),
           },
           direction: SyncDirection::Bidirectional,
           strategy: ConflictStrategy::SourceWins,
           changes: vec![FieldChange {
               field: SyncField::Title,
               source_value: Some(serde_json::json!("source")),
               target_value: Some(serde_json::json!("target")),
               resolution: FieldStrategy::SourceWins,
               will_update_target: true,
           }],
       };

       let json = serde_json::to_string(&plan).unwrap();
       let back: SyncPlan = serde_json::from_str(&json).unwrap();
       assert_eq!(back.mapping_id, "lin-1:jira-1");
       assert_eq!(back.changes.len(), 1);
   }

   #[test]
   fn sync_outcome_round_trips_through_json() {
       let outcome = SyncOutcome {
           mapping_id: "lin-1:jira-1".to_string(),
           disposition: SyncDisposition::UpdatedTarget,
           applied_changes: vec![SyncField::Title, SyncField::Status],
       };

       let json = serde_json::to_string(&outcome).unwrap();
       let back: SyncOutcome = serde_json::from_str(&json).unwrap();
       assert_eq!(back.applied_changes.len(), 2);
   }
   ```

   Run: `cargo nextest run -p neusym-core -- sync_plan_round_trips_through_json`  
   Expected: FAIL

2. Implement:
   - remove `SyncEvent`, `SyncAction`, and `HealthReport`
   - keep `Provider`, `NormalizedIssue`, `IssueRef`, `Mapping`, `SyncDirection`
   - add:

   ```rust
   #[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
   #[serde(rename_all = "snake_case")]
   pub enum SyncField {
       Title,
       Description,
       Status,
       Priority,
       Labels,
       Assignee,
       ParentId,
   }
   ```

   ```rust
   #[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
   pub struct FieldChange {
       pub field: SyncField,
       pub source_value: Option<serde_json::Value>,
       pub target_value: Option<serde_json::Value>,
       pub resolution: FieldStrategy,
       pub will_update_target: bool,
   }
   ```

   ```rust
   #[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
   pub struct SyncPlan {
       pub mapping_id: String,
       pub source: IssueRef,
       pub target: IssueRef,
       pub direction: SyncDirection,
       pub strategy: ConflictStrategy,
       pub changes: Vec<FieldChange>,
   }
   ```

   ```rust
   #[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
   #[serde(rename_all = "snake_case")]
   pub enum SyncDisposition {
       InSync,
       UpdatedTarget,
       UpdatedSource,
       ConflictDetected,
       Noop,
   }
   ```

   ```rust
   #[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
   pub struct SyncOutcome {
       pub mapping_id: String,
       pub disposition: SyncDisposition,
       pub applied_changes: Vec<SyncField>,
   }
   ```

   ```rust
   #[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
   pub struct ProviderHealthSummary {
       pub provider: Provider,
       pub reachable: bool,
       pub latency_ms: Option<u64>,
       pub detail: Option<String>,
   }
   ```

3. Verify:
   - `cargo nextest run -p neusym-core`
   - `cargo clippy -p neusym-core -- -D warnings`

4. Run: `git branch --show-current`  
   Commit: `git commit -m "feat(neusym-core): add crux-first sync result types"`

### Task 2: Update ports and `miette`/`CruxErr` layering

**Crate**: `neusym-core`  
**File(s)**: `crates/neusym-core/src/ports.rs`, `crates/neusym-core/src/error.rs`,
`crates/neusym-core/src/lib.rs`  
**Run**: `cargo nextest run -p neusym-core`

1. Write failing tests:

   ```rust
   #[test]
   fn sync_error_wraps_crux_err() {
       let err = NeusymError::Sync {
           source: crux_types::error::CruxErr::step_failed("preview", "boom"),
       };
       assert!(err.to_string().contains("sync operation failed"));
   }
   ```

   Run: `cargo nextest run -p neusym-core -- sync_error_wraps_crux_err`  
   Expected: FAIL

2. Implement port signatures:

   ```rust
   #[async_trait]
   pub trait SyncOperations: Send + Sync {
       async fn link(
           &self,
           source_provider: Provider,
           source: &str,
           target_provider: Provider,
           target: &str,
           direction: SyncDirection,
       ) -> Result<Mapping>;

       async fn preview(
           &self,
           mapping_id: &str,
           strategy: ConflictStrategy,
       ) -> Result<crux_types::crux_value::Crux<SyncPlan>>;

       async fn push(
           &self,
           mapping_id: &str,
           strategy: ConflictStrategy,
       ) -> Result<crux_types::crux_value::Crux<SyncOutcome>>;

       async fn status(&self) -> Result<Vec<Mapping>>;
   }
   ```

   ```rust
   #[async_trait]
   pub trait HealthCheck: Send + Sync {
       async fn health(
           &self,
       ) -> Result<crux_types::crux_value::Crux<Vec<ProviderHealthSummary>>>;
   }
   ```

3. Implement error reshaping in `error.rs`:

   ```rust
   #[derive(Debug, Error, Diagnostic)]
   pub enum NeusymError {
       #[error("sync operation failed")]
       #[diagnostic(code(neusym::sync_failed))]
       Sync {
           #[source]
           source: crux_types::error::CruxErr,
       },

       #[error("provider error: {message}")]
       #[diagnostic(code(neusym::provider))]
       Provider { message: String },

       #[error("mapping not found: {mapping_id}")]
       #[diagnostic(code(neusym::mapping_not_found))]
       MappingNotFound { mapping_id: String },

       #[error("serialization error: {0}")]
       #[diagnostic(code(neusym::serde))]
       Serde(#[from] serde_json::Error),

       #[error("io error: {0}")]
       #[diagnostic(code(neusym::io))]
       Io(#[from] std::io::Error),

       #[error("http error: {message}")]
       #[diagnostic(code(neusym::http))]
       Http { message: String },

       #[error("missing credential: {field}")]
       #[diagnostic(
           code(neusym::missing_credential),
           help("set {field} via environment variable or pass per-call")
       )]
       MissingCredential { field: String },
   }
   ```

4. Re-export the new types from `lib.rs`.

5. Verify:
   - `cargo nextest run -p neusym-core`
   - `cargo clippy -p neusym-core -- -D warnings`

6. Run: `git branch --show-current`  
   Commit: `git commit -m "feat(neusym-core): wrap sync contracts in crux types"`

### Task 3: Extract a planner in `neusym-sync`

**Crate**: `neusym-sync`  
**File(s)**: `crates/neusym-sync/src/service.rs`, `crates/neusym-sync/src/lib.rs`  
**Run**: `cargo nextest run -p neusym-sync`

1. Write failing unit tests in `service.rs`:

   ```rust
   #[test]
   fn diff_fields_reports_title_and_status_changes() {
       let a = NormalizedIssue {
           provider: Provider::Linear,
           id: "1".into(),
           identifier: "ENG-1".into(),
           title: "source".into(),
           description: None,
           status: "Todo".into(),
           priority: None,
           labels: vec![],
           assignee: None,
           parent_id: None,
           url: None,
       };
       let mut b = a.clone();
       b.title = "target".into();
       b.status = "Done".into();

       let changes = diff_fields(&a, &b);
       assert_eq!(changes, vec![SyncField::Title, SyncField::Status]);
   }
   ```

   ```rust
   #[test]
   fn build_sync_plan_marks_source_wins_updates() {
       // construct mapping + issues and assert one FieldChange with will_update_target = true
   }
   ```

   Run: `cargo nextest run -p neusym-sync -- diff_fields_reports_title_and_status_changes`  
   Expected: FAIL

2. Implement:
   - change `diff_fields()` to return `Vec<SyncField>`
   - add:

   ```rust
   fn build_sync_plan(
       mapping: &Mapping,
       source_issue: &NormalizedIssue,
       target_issue: &NormalizedIssue,
       strategy: &ConflictStrategy,
   ) -> SyncPlan
   ```

   - keep the planner pure: no I/O, no logging, no adapter calls
   - add a small helper that converts `SyncField` into concrete field mutations on
     `NormalizedIssue`

3. Verify:
   - `cargo nextest run -p neusym-sync`
   - `cargo clippy -p neusym-sync -- -D warnings`

4. Run: `git branch --show-current`  
   Commit: `git commit -m "refactor(neusym-sync): extract pure sync planner"`

### Task 4: Return `Crux<T>` from sync and health operations

**Crate**: `neusym-sync`  
**File(s)**: `crates/neusym-sync/src/service.rs`  
**Run**: `cargo nextest run -p neusym-sync`

1. Write failing async tests:

   ```rust
   #[tokio::test]
   async fn service_preview_returns_crux_plan() {
       let svc = NeusymService::new(
           Box::new(FakeResolver),
           Box::new(FakeMappingStoreWithMapping),
           Box::new(FakeOutputStore),
       );

       let preview = SyncOperations::preview(&svc, "JOB-1", ConflictStrategy::SourceWins)
           .await
           .unwrap();

       assert!(preview.value().is_ok());
   }
   ```

   ```rust
   #[tokio::test]
   async fn service_health_returns_crux_summary() {
       let svc = NeusymService::new(
           Box::new(FakeResolver),
           Box::new(FakeMappingStore),
           Box::new(FakeOutputStore),
       );

       let health = HealthCheck::health(&svc).await.unwrap();
       assert!(health.value().is_ok());
   }
   ```

   Run: `cargo nextest run -p neusym-sync -- service_preview_returns_crux_plan`  
   Expected: FAIL

2. Implement:
   - `SyncOperations::preview() -> Result<Crux<SyncPlan>>`
   - `SyncOperations::push() -> Result<Crux<SyncOutcome>>`
   - `HealthCheck::health() -> Result<Crux<Vec<ProviderHealthSummary>>>`
   - construct `Crux<T>` values with:
     - `agent: "neusym-sync".to_string()`
     - one or more `Step` entries such as `resolve_mapping`, `fetch_source`, `fetch_target`,
       `build_plan`, `apply_plan`, `summarize_health`
   - on execution failure, wrap the inner failure as
     `NeusymError::Sync { source: CruxErr::step_failed(...) }`

3. Keep `FileOutputStore` usage in `service.rs`; do not move logging into `neusym-core`.

4. Verify:
   - `cargo nextest run -p neusym-sync`
   - `cargo clippy -p neusym-sync -- -D warnings`

5. Run: `git branch --show-current`  
   Commit: `git commit -m "feat(neusym-sync): return crux-wrapped sync results"`

### Task 5: Add CLI preview and print `Crux<T>` values cleanly

**Crate**: `neusym-mcp`  
**File(s)**: `crates/neusym-mcp/src/cli.rs`, `crates/neusym-mcp/src/main.rs`  
**Run**: `cargo nextest run -p neusym-mcp`

1. Write a failing parse test in `cli.rs`:

   ```rust
   #[test]
   fn parses_sync_preview_subcommand() {
       let cli = Cli::try_parse_from([
           "neusym",
           "sync",
           "preview",
           "JOB-1",
           "--strategy",
           "source-wins",
       ]).unwrap();

       match cli.command {
           Command::Sync { action: SyncCommand::Preview { mapping_id, .. } } => {
               assert_eq!(mapping_id, "JOB-1");
           }
           _ => panic!("expected preview command"),
       }
   }
   ```

   Run: `cargo nextest run -p neusym-mcp -- parses_sync_preview_subcommand`  
   Expected: FAIL

2. Implement in `cli.rs`:

   ```rust
   Preview {
       mapping_id: String,
       #[arg(long, default_value = "source-wins")]
       strategy: CliStrategy,
   },
   ```

3. Implement in `main.rs`:
   - route `SyncCommand::Preview` to `svc.preview(...)`
   - for `--json`, print the full `Crux<T>` via `serde_json::to_string_pretty`
   - for text mode:
     - `preview`: print mapping id and one line per `FieldChange`
     - `push`: print `SyncOutcome.disposition`
     - `health`: print provider summaries from the inner `Vec<ProviderHealthSummary>`

4. Verify:
   - `cargo nextest run -p neusym-mcp`
   - `cargo clippy -p neusym-mcp -- -D warnings`

5. Run: `git branch --show-current`  
   Commit: `git commit -m "feat(neusym-mcp): add sync preview command"`

### Task 6: Add MCP `sync_preview` and align existing tools with `Crux<T>`

**Crate**: `neusym-mcp`  
**File(s)**: `crates/neusym-mcp/src/tools.rs`  
**Run**: `cargo nextest run -p neusym-mcp`

1. Write failing serialization-focused test coverage around the new tool arg type:

   ```rust
   #[test]
   fn preview_args_default_strategy_is_source_wins() {
       let args: PreviewArgs = serde_json::from_value(serde_json::json!({
           "mapping_id": "JOB-1"
       })).unwrap();

       assert!(matches!(args.strategy, ConflictStrategy::SourceWins));
   }
   ```

   Run: `cargo nextest run -p neusym-mcp -- preview_args_default_strategy_is_source_wins`  
   Expected: FAIL

2. Implement:

   ```rust
   #[derive(Debug, Deserialize, JsonSchema)]
   pub struct PreviewArgs {
       pub mapping_id: String,
       #[serde(default = "default_strategy")]
       pub strategy: ConflictStrategy,
   }
   ```

   ```rust
   #[tool(description = "Preview sync changes without mutating either provider")]
   async fn sync_preview(
       &self,
       #[tool(aggr)] args: PreviewArgs,
   ) -> Result<CallToolResult, rmcp::Error> {
       let result = match self.service.preview(&args.mapping_id, args.strategy).await {
           Ok(plan) => CallToolResult::success(vec![Content::text(
               serde_json::to_string_pretty(&plan).unwrap_or_default(),
           )]),
           Err(e) => CallToolResult::error(vec![Content::text(e.to_string())]),
       };
       Ok(scrub_result(result))
   }
   ```

3. Update `sync_push` and `sync_health` to serialize the `Crux<T>` wrapper instead of the
   old bare `SyncEvent` / `HealthReport` values.

4. Verify:
   - `cargo nextest run -p neusym-mcp`
   - `cargo clippy -p neusym-mcp -- -D warnings`

5. Run: `git branch --show-current`  
   Commit: `git commit -m "feat(neusym-mcp): expose crux-wrapped preview and health tools"`

## Risk

- `SyncOperations` is a public trait; all implementors must be updated in one pass.
- Output JSON shape changes for `push`, `health`, and the new `preview`; callers that
  expect bare payloads will need to consume `Crux<T>`.
- `crux-types` does not model sync direction or provider identity; those must remain in
  `neusym-core`.
- `crates/neusym-sync/src/engine.rs` will drift if left untouched. Decide whether to align it
  in a follow-up or treat it as legacy.

## Validation Sequence

Run these after the full stack lands:

1. `cargo nextest run -p neusym-core`
2. `cargo nextest run -p neusym-sync`
3. `cargo nextest run -p neusym-mcp`
4. `cargo clippy -p neusym-core -- -D warnings`
5. `cargo clippy -p neusym-sync -- -D warnings`
6. `cargo clippy -p neusym-mcp -- -D warnings`
7. `cargo test --workspace`
