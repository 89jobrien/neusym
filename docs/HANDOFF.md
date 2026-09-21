# Handoff

Snapshot of in-flight state. Update on session close. For the durable, slowly-changing facts
see [MEMORY](MEMORY.md); for the backlog see [TODO](TODO.md).

## Current state (2026-07-03)

- **Branch:** `main`, with ~32 uncommitted working-tree changes (15 tracked source files plus
  new untracked infra: `.cargo/`, `.githooks/`, `xtask/`, `Cruxfile`, `deny.toml`, `taskit.toml`,
  `docs/`). Last commit `bcdf68a` ("ci: remove global RUSTFLAGS ...").
- **Build:** `cargo check --workspace` passes. No compile errors; the only warning is upstream
  `obfsck` dead code, unrelated to this work.
- **Tests:** 24 total (core 11, sync 11, mcp 2; adapters 0). All passing.

## What is in flight

The **crux-first core migration** (`docs/plans/2026-06-30-crux-first-neusym-core.md`):

- **Task 1 — done.** Core types replaced `SyncEvent`/`SyncAction`/`HealthReport` with
  `SyncPlan`, `SyncOutcome`, `SyncField`, `SyncDisposition`, `FieldChange`, and
  `ProviderHealthSummary` (renamed from `ProviderHealth`, field `error` → `detail`). Ports now
  return `Crux<T>`; `NeusymError::Sync { source: CruxErr }` bridges the two error models.
- **Task 2 — in progress.** `NeusymService` reworked (+~1150 lines in `service.rs`): live and
  demo paths for `preview`/`push`, the pure `build_sync_plan` planner, `diff_fields`,
  per-strategy apply logic, and `Crux` step tracing. `sync.log` / `health.json` output wired.
- **Task 3 — in progress.** CLI gained `--demo` on `sync preview`/`push`; MCP tools carry
  demo/strategy defaults; `print_preview`/`print_push`/`print_health` render `Crux<T>`.

## Review outcome

A MoA review ran against the working tree (artifacts in `.ctx/review/`: `00-synthesis.md` plus
five lens reports). No compile errors, no security findings. All callers of changed symbols are
in-workspace and already updated. Findings were folded into [TODO](TODO.md): 6 HIGH, 7 MED,
5 LOW. Phase 3 (auto-fix agents) was **not** run — the tree is on `main`, and fixes must land
on a feature branch.

## Recommended next steps

1. Create a feature branch off the current tree (do not commit fixes to `main`).
2. Land the HIGH items: `#[non_exhaustive]` on `NeusymError`, the version-bump decision, and
   the four test gaps (adapter conformance, `fetch_target` error, `SyncEngine::push`,
   `push_live` strategy matrix).
3. Commit this working tree — it currently mixes the crux-first migration with new CI/tooling
   infra; consider splitting into `feat(core): crux-first migration` and
   `chore: add xtask/taskit/CI gate` commits for a readable history.
4. Then decide on the MED architecture items (composition root, `Crux`-on-ports).

## Open questions

- Is the `Crux<T>` return type on core ports intentional, or should the wrap move to the sync
  layer? This drives whether several MED items are "fix" or "won't fix".
- Confirm which of the 35 downstream CLI consumers parse neusym's JSON output — the wire format
  changed from `SyncEvent`/`HealthReport` to `Crux<T>`.
