# Testing

## How to run

```bash
cargo test --workspace                 # everything
cargo nextest run --workspace          # faster, filterable
cargo test -p neusym-sync              # one crate
cargo test -p neusym-core credential   # by name filter
```

## Test taxonomy

The suite uses four kinds of test, all inline `#[cfg(test)]` modules (no `tests/` dirs yet):

1. **Serde round-trips** — every serializable domain type is written to JSON and read back
   (`types.rs`: `sync_plan_round_trips_through_json`, `sync_outcome_round_trips_through_json`,
   `credential_*_round_trips`, `conflict_strategy_*`). These guard the wire format the CLI
   `--json` output and MCP payloads depend on.
2. **Redaction** — `credential_debug_redacts_linear_api_key` /
   `credential_debug_redacts_jira_token` assert secrets never appear in `Debug` output.
3. **Contract / conformance** — `assert_issue_provider_contract` run against
   `InMemoryProvider` (`test_support.rs`). See [CONFORMANCE](CONFORMANCE.md).
4. **Service behaviour with fakes** — `service.rs` tests inject `FakeIssueProvider`,
   `FakeResolver`, `FakeMappingStore(WithMapping)`, and `FakeOutputStore` via
   `with_provider_factory`, then assert on the returned `Crux<T>` value and step trace.

## The fakes pattern

`NeusymService::with_provider_factory` takes a `provider_factory` closure, which is the seam
for testing without network. `FakeIssueProvider` has three constructors:

- `new(issue)` — succeeds.
- `fail_get(issue)` — `get` returns `Http { "fetch failed" }`.
- `fail_update(issue)` — `update` returns `Http { "update failed" }`.

`fake_provider_factory(source, target)` maps `Credential::Linear` → source, `Credential::Jira`
→ target. This lets a test drive a failure at a specific step and assert the resulting
`crux_err` and terminal `StepStatus::Err`. Reuse these fakes for new service tests rather than
standing up new mocks.

## Current inventory

| Crate           | Tests | Notes                                                         |
| --------------- | ----- | ------------------------------------------------------------ |
| `neusym-core`   | 11    | Serde round-trips, redaction, conformance-vs-InMemory        |
| `neusym-sync`   | 11    | diff/plan units + service fakes (preview/push/health/demo)   |
| `neusym-mcp`    | 2     | CLI parse (`sync preview`), default-strategy deserialization |
| `neusym-linear` | 0     | **No tests** — adapter mapping unverified                    |
| `neusym-jira`   | 0     | **No tests** — adapter mapping unverified                    |
| **Total**       | 24    |                                                              |

## Known gaps

Ranked; carried in [TODO](TODO.md).

- **Adapters have zero tests.** `parse_issue`, GraphQL field extraction, and `priority_to_int`
  are unverified. Add mock-HTTP conformance tests (`wiremock`) per [CONFORMANCE](CONFORMANCE.md).
- **`push_live` strategy matrix is thin.** Covered: `SourceWins` apply-failure path, demo
  paths, `diff_fields`, `build_sync_plan` (source-wins). Uncovered: a *successful* `SourceWins`
  push outcome, and the `TargetWins`, `ReportOnly`, `FieldLevel` (merge and `Noop`), and empty
  → `InSync` arms.
- **`fetch_target` error branch untested.** Service tests fail `get` on the source
  (`fail_get` maps to Linear/source); the symmetric target-fetch failure in `preview_live` /
  `push_live` is never exercised.
- **`SyncEngine::push` has no tests.** It is publicly re-exported and returns
  `Crux<SyncOutcome>`, but nothing asserts its (stubbed) behaviour.
- **`error.rs` Display coverage.** `MissingCredential` and `Sync` are tested; the retyped
  `Provider`, `MappingNotFound`, `Http`, and `Conflict` Display formats and `into_crux_err`
  are not.
- **MCP output helpers untested.** `crux_is_demo`, `print_preview/push/health`,
  `print_crux_error`, `sync_field_name` — `crux_is_demo` in particular carries the demo-banner
  logic.

## What a good test asserts here

Because sync results are `Crux<T>`, assert on both channels:

```rust
let out = svc.push_with_mode("JOB-1", ConflictStrategy::SourceWins, false).await.unwrap();
assert!(out.value().is_ok());                                   // the value channel
assert_eq!(out.value().unwrap().disposition, SyncDisposition::UpdatedTarget);
assert_eq!(out.steps.last().unwrap().status, StepStatus::Ok);  // the trace channel
```

For failure paths, assert `value().is_err()` and the terminal step is `StepStatus::Err` — the
service returns `Ok(crux_err(...))`, so `.await` still yields `Ok`.
