# TODO

Prioritized backlog. HIGH = correctness, breaking-change hygiene, or untested error path.
MED = architecture/coverage. LOW = docs/polish. Sources: the MoA review in `.ctx/review/`,
`docs/plans/`, and direct source reading.

## HIGH

- [ ] **`NeusymError` is not `#[non_exhaustive]`.** The added `Sync` variant breaks any
  downstream exhaustive `match`. Add `#[non_exhaustive]` to the enum
  (`neusym-core/src/error.rs`).
- [ ] **Version bump for the breaking release.** The crux-first surface changes ship at
  `0.0.1`. Decide and apply `0.1.0` at `[workspace.package]` before publishing.
- [ ] **Adapters have zero tests.** Add mock-HTTP conformance tests (`wiremock`) that run
  `assert_issue_provider_contract` for `neusym-linear` and `neusym-jira`. See
  [CONFORMANCE](CONFORMANCE.md).
- [ ] **Test the `fetch_target` error branch** in `preview_live` / `push_live`
  (`neusym-sync/src/service.rs`). Only `fetch_source` failure is currently exercised.
- [ ] **Test `SyncEngine::push`** (`neusym-sync/src/engine.rs`) — publicly re-exported,
  returns `Crux<SyncOutcome>`, no test module.
- [ ] **Cover the `push_live` strategy matrix** — a successful `SourceWins` push, plus
  `TargetWins`, `ReportOnly`, `FieldLevel` (merge and `Noop`), and empty → `InSync`.

## MED

- [ ] **Move the composition root out of `neusym-sync`.** `default_provider_factory` and the
  `neusym-linear`/`neusym-jira` dependencies belong in `neusym-mcp`, leaving sync
  adapter-agnostic (`neusym-sync/src/service.rs`, `Cargo.toml`).
- [ ] **Reconsider `Crux<T>` on core ports.** `SyncOperations`/`HealthCheck` returning `Crux`
  couples the innermost ring to the crux framework. Options: keep ports returning bare domain
  types and wrap at the sync layer, or accept the coupling and document it as intentional.
- [ ] **Replace stringly-typed demo detection.** `crux_is_demo` sniffs `step.name ==
  "demo_mode"` (`neusym-mcp/src/main.rs`); pass mode explicitly instead.
- [ ] **Split `NeusymService` responsibilities.** It owns credentials, provider construction,
  demo simulation, live sync, and health. Consider a `DemoProvider: IssueProvider` so `demo`
  is injection, not a branch in every method.
- [ ] **Test `error.rs` Display + `into_crux_err`** for `Provider`, `MappingNotFound`, `Http`,
  `Conflict`; restore a `ProviderHealthSummary` serialization test.
- [ ] **Document the MCP wire-format change.** `--json` / `health.json` / MCP payloads now emit
  `Crux<T>` instead of `SyncEvent`/`HealthReport`; the old `mappings_total` / `mappings_stale`
  / `conflicts_pending` aggregates are gone. Flag for the downstream tool consumers.
- [ ] **Test MCP output helpers** — `crux_is_demo`, `print_*`, `sync_field_name`.

## LOW

- [ ] Add `///` docs and `# Errors` sections to the crux-first types (`types.rs`), changed
  ports (`ports.rs`), and service `*_with_mode` methods.
- [ ] Note in a doc comment that `SyncEngine::push` is a legacy hardcoded stub.
- [ ] Document `--demo` mode in `docs/plans/2026-06-30-crux-first-neusym-core.md`.
- [ ] Update the stale design doc `docs/designs/2026-06-29-mcp-cli-tools-design.md` (still
  documents `push -> SyncEvent`, `health -> HealthReport`, no `Preview`).
- [ ] Fill the empty mdBook stubs under `docs/src/` (crate pages, architecture overview,
  reference) or point them at these top-level docs.

## Planned features (not started)

From `docs/plans/2026-07-02-sync-credential-offline-mirror.md`:

- [ ] `SyncMirrorStore` trait — offline issue/artifact caching.
- [ ] `SyncReadModel` trait — cache-aware preview/status/health with stale warnings.
- [ ] Explicit `LinkCredentials` / `PushCredentials` structs to segregate write-side
  credential validation from reads.
