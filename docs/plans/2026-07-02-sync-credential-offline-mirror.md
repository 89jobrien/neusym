# Plan: Sync Credential Boundary and Offline Mirror

## Goal

Add explicit-credential enforcement for mutating MCP sync calls and a durable local offline
mirror for read-only sync operations, with stale warnings instead of silent cache hits.

## Architecture

- Crates affected: `neusym-core`, `neusym-sync`, `neusym-mcp`
- New traits/types:
  - `crates/neusym-core/src/ports.rs`: `SyncMirrorStore`, `SyncReadModel`
  - `crates/neusym-core/src/types.rs`: `LinkCredentials`, `PushCredentials`,
    `CachedIssueSnapshot`, `CachedSyncArtifact`, `CacheWarning`, `SyncPlanResult`,
    `SyncOutcomeResult`, `SyncStatusEntry`, `ProviderHealthReport`
  - `crates/neusym-sync/src/store.rs`: `JsonMirrorStore`
  - `crates/neusym-sync/src/read_model.rs`: `CachedSyncReadModel`
- Data flow:
  - source: MCP tools accept per-provider credential fields in transport-local argument types
  - transform: `neusym-mcp` validates the explicit-credential policy for mutating calls and maps
    request DTOs into domain credential types
  - transform: `NeusymService` performs live write operations and explicit live provider reads
  - transform: `CachedSyncReadModel` orchestrates cache refresh, stale fallback, and warning
    shaping for preview, status, and health
  - sink: `JsonMirrorStore` persists issue snapshots and sync artifacts under `~/.ctx/neusym/`,
    while `neusym-mcp` returns scrubbed JSON responses

## Tech Stack

- Rust edition 2024
- Existing crates: `serde`, `schemars`, `chrono`, `tokio`, `async-trait`, `rmcp`,
  `crux-types`, `obfsck`
- New dev-dependency likely required in `neusym-sync`: `proptest = "1"` for write-policy and
  cache-invariant property tests
- No new runtime dependencies

## SOLID Boundaries

- `neusym-core` owns domain contracts and transport-agnostic data types only
- `NeusymService` remains the live orchestration service for provider writes and direct reads
- `CachedSyncReadModel` owns cache-aware read behavior and must not absorb write behavior
- `JsonMirrorStore` is an adapter for a storage port, not a business-logic component
- `neusym-mcp` owns request-shape parsing and explicit write-credential policy, then hands off
  domain-shaped inputs to `neusym-sync`
- `main.rs` remains the composition root that wires resolver, stores, service, and read model

## Testing Strategy

- Unit: required in every touched Rust file before implementation steps
- Property: required in `neusym-sync` for non-trivial credential-policy and stale-fallback
  invariants
- Conformance: required for the new `SyncMirrorStore` port; one contract suite, reusable across
  implementations
- Integration: required once `neusym-mcp` wiring is complete to verify service plus read-model
  composition
- Regression: permanent tests for the two bugs this change is meant to prevent:
  missing explicit write credentials and silent cached reads without stale warning
- Fuzz and model checking are explicitly out of scope for this task because the new code does not
  parse raw bytes, use `unsafe`, or introduce arithmetic-heavy invariants

## Tasks

### Task 1: Extend core with segregated ports and domain credential types

**Crate**: `neusym-core`  
**File(s)**: `crates/neusym-core/src/types.rs`, `crates/neusym-core/src/ports.rs`  
**Run**: `cargo nextest run -p neusym-core`

1. Write failing unit tests for the new serde surface:

   ```rust
   #[test]
   fn link_credentials_round_trip() {
       let creds = LinkCredentials {
           source: Credential::Linear {
               api_key: "lin-key".to_string(),
           },
           target: Credential::Jira {
               base_url: "https://example.atlassian.net".to_string(),
               email: "jira@example.com".to_string(),
               api_token: "jira-token".to_string(),
           },
       };

       let json = serde_json::to_string(&creds).expect("link credentials serialize");
       let back: LinkCredentials =
           serde_json::from_str(&json).expect("link credentials deserialize");
       assert!(matches!(back.source, Credential::Linear { .. }));
       assert!(matches!(back.target, Credential::Jira { .. }));
   }

   #[test]
   fn sync_plan_result_round_trips_warning() {
       let result = SyncPlanResult {
           plan: SyncPlan {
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
               changes: vec![],
           },
           warning: Some(CacheWarning {
               stale: true,
               message: "using cached preview".to_string(),
               failed_step: Some("fetch_target".to_string()),
           }),
       };

       let json = serde_json::to_string(&result).expect("plan result serialize");
       let back: SyncPlanResult =
           serde_json::from_str(&json).expect("plan result deserialize");
       assert!(back.warning.expect("warning present").stale);
   }
   ```

   Run: `cargo nextest run -p neusym-core -- link_credentials_round_trip`  
   Expected: FAIL

2. Implement the new domain types in `crates/neusym-core/src/types.rs`:

   ```rust
   #[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
   pub struct LinkCredentials {
       pub source: Credential,
       pub target: Credential,
   }

   #[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
   pub struct PushCredentials {
       pub source: Option<Credential>,
       pub target: Option<Credential>,
   }

   #[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
   pub struct CachedIssueSnapshot {
       pub provider: Provider,
       pub identifier: String,
       pub issue: NormalizedIssue,
       pub fetched_at: DateTime<Utc>,
   }

   #[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
   pub struct CachedSyncArtifact {
       pub mapping_id: String,
       pub preview: Option<SyncPlan>,
       pub outcome: Option<SyncOutcome>,
       pub stale_reason: Option<String>,
       pub refreshed_at: DateTime<Utc>,
   }

   #[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
   pub struct CacheWarning {
       pub stale: bool,
       pub message: String,
       pub failed_step: Option<String>,
   }

   #[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
   pub struct SyncPlanResult {
       pub plan: SyncPlan,
       pub warning: Option<CacheWarning>,
   }

   #[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
   pub struct SyncOutcomeResult {
       pub outcome: SyncOutcome,
       pub warning: Option<CacheWarning>,
   }

   #[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
   pub struct SyncStatusEntry {
       pub mapping: Mapping,
       pub cached_preview_at: Option<DateTime<Utc>>,
       pub cached_outcome_at: Option<DateTime<Utc>>,
       pub warning: Option<CacheWarning>,
   }

   #[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
   pub struct ProviderHealthReport {
       pub summary: ProviderHealthSummary,
       pub warning: Option<CacheWarning>,
   }
   ```

3. Add segregated ports to `crates/neusym-core/src/ports.rs`:

   ```rust
   #[async_trait]
   pub trait SyncMirrorStore: Send + Sync {
       async fn load_issue(
           &self,
           provider: Provider,
           identifier: &str,
       ) -> Result<Option<CachedIssueSnapshot>>;

       async fn save_issue(&self, snapshot: CachedIssueSnapshot) -> Result<()>;

       async fn load_artifact(&self, mapping_id: &str) -> Result<Option<CachedSyncArtifact>>;

       async fn save_artifact(&self, artifact: CachedSyncArtifact) -> Result<()>;
   }
   ```

   ```rust
   #[async_trait]
   pub trait SyncReadModel: Send + Sync {
       async fn preview(
           &self,
           mapping_id: &str,
           strategy: ConflictStrategy,
       ) -> Result<Crux<SyncPlanResult>>;

       async fn status(&self) -> Result<Vec<SyncStatusEntry>>;

       async fn health(&self, live: bool) -> Result<Crux<Vec<ProviderHealthReport>>>;
   }
   ```

   Keep `SyncOperations` focused on live sync operations, and add:

   ```rust
   async fn link_with_credentials(
       &self,
       source_provider: Provider,
       source: &str,
       target_provider: Provider,
       target: &str,
       creds: LinkCredentials,
       direction: SyncDirection,
   ) -> Result<Mapping>;

   async fn push_with_credentials(
       &self,
       mapping_id: &str,
       strategy: ConflictStrategy,
       creds: PushCredentials,
   ) -> Result<Crux<SyncOutcomeResult>>;
   ```

4. Verify:
   - `cargo nextest run -p neusym-core`
   - `cargo clippy -p neusym-core -- -D warnings`

5. Run: `git branch --show-current`  
   Commit: `git commit -m "feat(neusym-core): add segregated sync cache ports"`

### Task 2: Add the offline mirror store and its conformance contract

**Crate**: `neusym-sync`  
**File(s)**: `crates/neusym-sync/src/store.rs`, `crates/neusym-sync/src/lib.rs`  
**Run**: `cargo nextest run -p neusym-sync`

1. Write failing unit tests for file-backed mirror persistence:

   ```rust
   #[tokio::test]
   async fn json_mirror_store_saves_and_loads_issue_snapshot() {
       let dir = tempfile::tempdir().expect("temp dir");
       let path = dir.path().join("mirror.json");
       let store = JsonMirrorStore::new(&path);

       store
           .save_issue(CachedIssueSnapshot {
               provider: Provider::Linear,
               identifier: "ENG-1".to_string(),
               issue: NormalizedIssue {
                   provider: Provider::Linear,
                   id: "lin-1".to_string(),
                   identifier: "ENG-1".to_string(),
                   title: "Example".to_string(),
                   description: None,
                   status: "Todo".to_string(),
                   priority: None,
                   labels: vec![],
                   assignee: None,
                   parent_id: None,
                   url: None,
               },
               fetched_at: Utc::now(),
           })
           .await
           .expect("save issue snapshot");

       let cached = store
           .load_issue(Provider::Linear, "ENG-1")
           .await
           .expect("load issue snapshot");
       assert!(cached.is_some());
   }
   ```

   Run: `cargo nextest run -p neusym-sync -- json_mirror_store_saves_and_loads_issue_snapshot`  
   Expected: FAIL

2. Add a conformance helper for the new port:

   ```rust
   async fn assert_sync_mirror_store_contract<T: SyncMirrorStore>(store: &T) {
       // save issue, load issue, save artifact, load artifact, and verify round-trip behavior
   }
   ```

   Reuse that helper in the `JsonMirrorStore` test module so future implementations can satisfy
   the same contract without duplicating the assertions.

3. Implement `JsonMirrorStore` in `crates/neusym-sync/src/store.rs` beside the existing
   `JsonMappingStore`, using a single JSON file under `~/.ctx/neusym/mirror.json`:

   ```rust
   #[derive(Debug, Clone, Serialize, Deserialize, Default)]
   struct MirrorState {
       issues: BTreeMap<String, CachedIssueSnapshot>,
       artifacts: BTreeMap<String, CachedSyncArtifact>,
   }
   ```

   ```rust
   pub struct JsonMirrorStore {
       path: PathBuf,
   }

   impl JsonMirrorStore {
       pub fn new(path: impl Into<PathBuf>) -> Self {
           Self { path: path.into() }
       }

       pub fn default_path() -> PathBuf {
           let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
           Path::new(&home)
               .join(".ctx")
               .join("neusym")
               .join("mirror.json")
       }
   }
   ```

4. Export the new store from `crates/neusym-sync/src/lib.rs`:

   ```rust
   pub use store::{JsonMappingStore, JsonMirrorStore};
   ```

5. Verify:
   - `cargo nextest run -p neusym-sync`
   - `cargo clippy -p neusym-sync -- -D warnings`

6. Run: `git branch --show-current`  
   Commit: `git commit -m "feat(neusym-sync): add offline mirror store"`

### Task 3: Split cache-aware reads into a dedicated read model

**Crate**: `neusym-sync`  
**File(s)**: `crates/neusym-sync/src/service.rs`, `crates/neusym-sync/src/read_model.rs`,
`crates/neusym-sync/src/lib.rs`, `crates/neusym-sync/Cargo.toml`  
**Run**: `cargo nextest run -p neusym-sync`

1. Write failing unit and regression tests:

   ```rust
   #[tokio::test]
   async fn preview_returns_cached_result_with_stale_warning_when_live_fetch_fails() {
       // seed mirror with a cached plan, force fetch_target to fail, assert warning.stale
   }

   #[tokio::test]
   async fn push_requires_explicit_write_credentials() {
       // assert push_with_credentials returns MissingCredential when write-side creds are absent
   }
   ```

2. Add a property test for the non-trivial write-policy invariant:

   ```rust
   proptest! {
       #[test]
       fn required_write_side_never_accepts_missing_write_credentials(
           strategy in any::<ConflictStrategyCase>(),
           direction in any::<SyncDirectionCase>(),
           has_source in any::<bool>(),
           has_target in any::<bool>(),
       ) {
           // prove the write-policy resolver never reports success when the actual
           // write side lacks credentials
       }
   }
   ```

   Add `proptest = "1"` to `crates/neusym-sync/Cargo.toml` `[dev-dependencies]` only.

3. Keep `NeusymService` focused on live operations:
   - `link_with_credentials(...)` always uses explicit `LinkCredentials`
   - `push_with_credentials(...)` accepts `PushCredentials`, resolves the actual write target,
     and fails before any remote call if required credentials are absent
   - existing env-backed wrappers can remain for CLI compatibility

4. Add `crates/neusym-sync/src/read_model.rs` with:

   ```rust
   pub struct CachedSyncReadModel {
       resolver: Box<dyn CredentialResolver>,
       mapping_store: Box<dyn MappingStore>,
       mirror_store: Box<dyn SyncMirrorStore>,
       provider_factory: Arc<ProviderFactory>,
   }
   ```

   Implement `SyncReadModel` on `CachedSyncReadModel` so:
   - `preview()` refreshes cache on live success
   - `preview()` returns cached plan plus `CacheWarning` on live failure
   - `status()` joins mappings with mirror timestamps and warnings
   - `health(live)` uses cached warnings only when operating in non-live mode or fallback mode

5. Export the read model from `crates/neusym-sync/src/lib.rs`:

   ```rust
   pub use read_model::CachedSyncReadModel;
   ```

6. Verify:
   - `cargo nextest run -p neusym-sync`
   - `cargo clippy -p neusym-sync -- -D warnings`

7. Run: `git branch --show-current`  
   Commit: `git commit -m "feat(neusym-sync): split cache-aware read model"`

### Task 4: Enforce MCP credential policy and wire the read model

**Crate**: `neusym-mcp`  
**File(s)**: `crates/neusym-mcp/src/tools.rs`, `crates/neusym-mcp/src/main.rs`  
**Run**: `cargo nextest run -p neusym-mcp`

1. Write failing unit tests for MCP transport DTO mapping:

   ```rust
   #[test]
   fn sync_tool_args_build_link_credentials() {
       let args: SyncToolArgs = serde_json::from_value(serde_json::json!({
           "linear_api_key": "lin-key",
           "jira_base_url": "https://example.atlassian.net",
           "jira_email": "jira@example.com",
           "jira_api_token": "jira-token"
       }))
       .expect("sync tool args deserialize");

       let creds = args.link_credentials().expect("link credentials present");
       assert!(matches!(creds.source, Credential::Linear { .. }));
       assert!(matches!(creds.target, Credential::Jira { .. }));
   }
   ```

2. Keep transport DTOs local to `tools.rs`:

   ```rust
   #[derive(Debug, Deserialize, JsonSchema, Default)]
   pub struct SyncToolArgs {
       pub linear_api_key: Option<String>,
       pub jira_base_url: Option<String>,
       pub jira_email: Option<String>,
       pub jira_api_token: Option<String>,
   }
   ```

   Add exact mapping helpers:

   ```rust
   impl SyncToolArgs {
       pub fn link_credentials(&self) -> Option<LinkCredentials> { /* ... */ }
       pub fn push_credentials(&self) -> PushCredentials { /* ... */ }
   }
   ```

3. Update `NeusymMcp` so it composes a live service plus read model:
   - `sync_link` requires explicit request credentials and calls `link_with_credentials(...)`
   - `sync_push` requires explicit request credentials for the resolved write side and calls
     `push_with_credentials(...)`
   - `sync_preview`, `sync_status`, and `sync_health` use `CachedSyncReadModel`
   - `search` and `get` keep their current env-fallback behavior

4. Update `crates/neusym-mcp/src/main.rs` so the composition root wires:

   ```rust
   Box::new(JsonMirrorStore::new(JsonMirrorStore::default_path()))
   ```

   into the read model and keeps `EnvCredentialResolver`, `JsonMappingStore`, and
   `FileOutputStore` in the live service.

5. Add one integration test under `crates/neusym-mcp/tests/` or `tests/` that exercises the
   composed MCP layer with fake providers and verifies that a cached preview result includes a
   stale warning after live fetch failure.

6. Verify:
   - `cargo nextest run -p neusym-mcp`
   - `cargo clippy -p neusym-mcp -- -D warnings`

7. Run: `git branch --show-current`  
   Commit: `git commit -m "feat(neusym-mcp): enforce sync credential policy"`

### Task 5: Validate the changed crates and preserve regressions

**Crate**: workspace  
**File(s)**: `crates/neusym-core/src/types.rs`, `crates/neusym-core/src/ports.rs`,
`crates/neusym-sync/src/lib.rs`, `crates/neusym-sync/src/service.rs`,
`crates/neusym-sync/src/read_model.rs`, `crates/neusym-sync/src/store.rs`,
`crates/neusym-mcp/src/main.rs`, `crates/neusym-mcp/src/tools.rs`,
`crates/neusym-mcp/tests/*`  
**Run**: `cargo test --workspace`

1. Run targeted validations:

   ```text
   cargo nextest run -p neusym-core
   cargo nextest run -p neusym-sync
   cargo nextest run -p neusym-mcp
   cargo clippy -p neusym-core -- -D warnings
   cargo clippy -p neusym-sync -- -D warnings
   cargo clippy -p neusym-mcp -- -D warnings
   ```

2. Run broader validation:

   ```text
   cargo test --workspace
   cargo clippy --workspace -- -D warnings
   ```

3. Confirm the two regression tests remain in place:
   - cached preview fallback must emit `warning.stale = true`
   - mutating sync calls must fail without explicit write credentials

4. Run: `git branch --show-current`  
   Commit: `git commit -m "test: validate sync credential boundary and offline mirror"`
