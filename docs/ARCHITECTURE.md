# Architecture

neusym is a hexagonal (ports-and-adapters) Rust workspace. The domain core defines port
traits and owns no I/O; adapters implement those ports; the application layer orchestrates;
the interface layer (CLI + MCP) drives it. Every sync operation returns a `Crux<T>` — a value
plus an execution trace — from the [crux](https://github.com/89jobrien/crux) runtime model.

## Crate graph

```text
                 neusym-core          (domain: types, ports, errors — no internal deps)
                /     |      \
   neusym-linear  neusym-jira  \      (adapters: implement IssueProvider)
                \     |         |
                 neusym-sync ---+      (application: NeusymService, planner, stores, engine)
                      |
                 neusym-mcp           (interface: binary `neusym` — CLI + MCP server)
```

Dependency direction points inward: adapters and application depend on `neusym-core`; core
depends on none of them. `neusym-sync` currently also depends on both adapter crates to build
its default provider factory (see Composition, below).

`taskit.toml` encodes these edges as `[[workspace.propagation]]` rules so CI re-runs only the
crates affected by a change.

## Layers

### Domain — `neusym-core`

**Types** (`src/types.rs`), all re-exported at the crate root via `pub use types::*`:

- `NormalizedIssue` — the cross-provider issue shape (title, description, status, priority,
  labels, assignee, parent_id, url). Both adapters map their native payloads to/from this.
- `Provider` (`Jira` | `Linear`), `SyncDirection` (`JiraToLinear` | `LinearToJira` |
  `Bidirectional`).
- `Mapping` / `IssueRef` — a persisted link between a source and target issue.
- `Credential` — `Linear { api_key }` or `Jira { base_url, email, api_token }`. Its `Debug`
  impl is hand-written to redact secrets (see [CODE_STYLE](CODE_STYLE.md)).
- `ConflictStrategy` — `SourceWins`, `TargetWins`, `ReportOnly`, `FieldLevel(Vec<FieldResolution>)`.
- `SyncField` — the seven syncable fields (Title, Description, Status, Priority, Labels,
  Assignee, ParentId).
- `SyncPlan` / `FieldChange` — the output of a preview: which fields differ and how each
  resolves.
- `SyncOutcome` / `SyncDisposition` (`InSync`, `UpdatedTarget`, `UpdatedSource`,
  `ConflictDetected`, `Noop`) — the result of a push.
- `ProviderHealthSummary` — per-provider reachability, latency, detail.

**Ports** (`src/ports.rs`):

| Trait               | Responsibility                                                    |
| ------------------- | ---------------------------------------------------------------- |
| `IssueProvider`     | Adapter boundary: `search`, `get`, `create`, `update`, `ping`    |
| `ProviderQuery`     | Provider-agnostic read façade with optional per-call credentials |
| `SyncOperations`    | `link`, `preview`, `push`, `status`                              |
| `HealthCheck`       | `health` → `Crux<Vec<ProviderHealthSummary>>`                    |
| `CredentialResolver`| Resolve a `Credential` for a `Provider`                          |
| `MappingStore`      | Load / save / add / find mappings                                |
| `OutputStore`       | Append (JSONL) or overwrite (JSON) named channels                |

`IssueProvider` has a default `ping` that issues a minimal search; adapters override it.
`SyncOperations::preview`/`push` and `HealthCheck::health` return `Crux<T>` (see crux, below).

**Errors** (`src/error.rs`): `NeusymError` with `thiserror` + `miette::Diagnostic`. Variants:
`Sync { source: CruxErr }`, `Provider`, `MappingNotFound`, `Conflict`, `Serde` (`#[from]`),
`Io` (`#[from]`), `Http`, `MissingCredential`. `Result<T>` aliases
`std::result::Result<T, NeusymError>`. `into_crux_err()` bridges into the crux pipeline.

### Adapters — `neusym-linear`, `neusym-jira`

Each exposes one client implementing `IssueProvider`:

- `LinearClient` — GraphQL against the Linear API; maps priority ints to labels, overrides
  `ping` with a `viewer { id }` query.
- `JiraClient` — REST (`/rest/api/3/...`); `parse_issue` extracts the normalized fields,
  `ping` hits `/myself` and calls `error_for_status`.

Adapters know nothing about sync, mappings, or crux. They speak `NormalizedIssue` and
`NeusymError` only.

### Application — `neusym-sync`

`NeusymService` (`src/service.rs`) is the orchestrator. It composes three injected ports —
`CredentialResolver`, `MappingStore`, `OutputStore` — plus a `provider_factory` closure, and
implements `ProviderQuery`, `SyncOperations`, and `HealthCheck`.

Adapters (application-side, implement core ports):

- `EnvCredentialResolver` (`credentials.rs`) — reads `LINEAR_API_KEY` /
  `JIRA_BASE_URL`+`JIRA_EMAIL`+`JIRA_API_TOKEN`; returns `MissingCredential` when unset.
- `JsonMappingStore` (`store.rs`) — `~/.ctx/neusym/mappings.json`.
- `FileOutputStore` (`output.rs`) — writes channels under `~/.ctx/neusym/`, scrubbing text
  through `obfsck` on the way out.

Pure helpers (no I/O, unit-testable in isolation):

- `diff_fields` — field-by-field comparison of two `NormalizedIssue`s.
- `build_sync_plan` — turns a mapping + two issues + strategy into a `SyncPlan`.
- `apply_field` — mutate a target issue for one field.
- `crux_ok` / `crux_err` / `sync_step` / `failed_sync_step` — construct `Crux` envelopes.

`SyncEngine` (`engine.rs`) is a **legacy low-level engine** kept for backward compatibility.
Its `push` is a hardcoded stub (always reports `UpdatedTarget` with three fields); the primary
path is `NeusymService`. See [TODO](TODO.md).

### Interface — `neusym-mcp`

Binary `neusym`. `main.rs` wires the production service in `build_service()`
(`EnvCredentialResolver` + `JsonMappingStore` + `FileOutputStore` + default factory) and
dispatches CLI subcommands; `cli.rs` defines the clap surface; `tools.rs` exposes the MCP
tool set via `#[tool]`. Human output uses `print_preview` / `print_push` / `print_health`;
`--json` emits the raw `Crux`. All MCP tool text is passed through `scrub_result` (obfsck).

## Composition root and the DIP note

`NeusymService::new` uses `default_provider_factory`, which constructs `LinearClient` /
`JiraClient` — this is why `neusym-sync` depends on both adapter crates. Tests and alternative
wirings inject their own factory via `with_provider_factory`. Moving the default factory (and
the adapter dependencies) up into `neusym-mcp` would make `neusym-sync` adapter-agnostic; this
is a known architectural item in [TODO](TODO.md), alongside the observation that the ports
return `Crux<T>` (coupling the innermost ring to the crux framework).

## Sync flow

`neusym sync preview <mapping_id> [--strategy S] [--demo]`:

1. `preview_with_mode` routes to `preview_demo` (no network) or `preview_live`.
2. Resolve the mapping from `MappingStore` (step `resolve_mapping`).
3. Live: resolve credentials, build a provider, `get` source (`fetch_source`) and target
   (`fetch_target`). Any fetch failure returns `Ok(crux_err(...))` — the error is captured in
   the trace, not propagated as `Err`.
4. `build_sync_plan` diffs the issues under the strategy (`build_plan`).
5. Append a `sync.log` entry (live only) and return `Crux<SyncPlan>`.

`push` follows the same shape, then applies the plan per strategy in `push_live`:

| Strategy      | Applies                              | Disposition on changes  |
| ------------- | ------------------------------------ | ----------------------- |
| `SourceWins`  | `update(target, source_issue)`       | `UpdatedTarget`         |
| `TargetWins`  | `update(source, target_issue)`       | `UpdatedSource`         |
| `ReportOnly`  | nothing                              | `ConflictDetected`      |
| `FieldLevel`  | per-field merge where `SourceWins`   | `UpdatedTarget`/`Noop`  |

Empty plans yield `InSync`. An apply failure returns `crux_err` with a failed `apply_plan`
step. Successful pushes append a `sync.log` entry.

`health` pings both providers concurrently-in-sequence, builds `Vec<ProviderHealthSummary>`,
overwrites `health.json` with the serialized `Crux`, and returns it.

## The crux model

`Crux<T>` (from `crux-types`) wraps every sync result:

```text
Crux<T> {
    id, agent,                 // identity of the run
    value: Result<T, CruxErr>, // Ok(plan/outcome) or Err(step failure)
    steps: Vec<Step>,          // ordered trace: resolve_mapping, fetch_*, build_plan, apply_plan
    children, started_at, finished_at,
}
```

Two consequences worth knowing:

- **Errors are dual-channel.** A provider fetch failure produces `Ok(Crux { value: Err(..) })`,
  not `Err(NeusymError)`. Callers inspect `crux.value()` and the last step's `StepStatus`.
- **Demo mode is trace-detectable.** Demo runs include a `demo_mode` step; the CLI's
  `crux_is_demo` checks `steps.iter().any(|s| s.name == "demo_mode")` to print the `[demo]`
  banner. This is a stringly-typed cross-crate contract — noted in [TODO](TODO.md).

## Storage summary

| Path                          | Writer            | Format |
| ----------------------------- | ----------------- | ------ |
| `~/.ctx/neusym/mappings.json` | `JsonMappingStore`| JSON   |
| `~/.ctx/neusym/sync.log`      | `FileOutputStore` | JSONL  |
| `~/.ctx/neusym/health.json`   | `FileOutputStore` | JSON   |

Paths derive from `$HOME`; `JsonMappingStore::default_path()` and
`FileOutputStore::default_path()` are the single sources of truth.
