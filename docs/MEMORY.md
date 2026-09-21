# Project Memory

Durable facts about neusym that are not obvious from a single file. For fast-changing status
see [HANDOFF](HANDOFF.md); for the backlog see [TODO](TODO.md).

## What it is

An MCP server + CLI bridging Jira and Linear for bidirectional issue sync. Binary is `neusym`
(from `neusym-mcp`). Sync results are `Crux<T>` envelopes (value + execution trace) from the
crux runtime model.

## Non-obvious facts

- **crux is a sibling path dependency.** `crux-types` resolves to `../crux/crates/crux-types`.
  The [crux](https://github.com/89jobrien/crux) repo must be cloned at `~/dev/crux` next to
  `~/dev/neusym` or nothing builds. This is a hard filesystem coupling, not a published crate.
- **Errors are dual-channel by design.** A recoverable step failure (e.g. a provider fetch)
  returns `Ok(Crux { value: Err(CruxErr), steps: [.. StepStatus::Err] })` — *not*
  `Err(NeusymError)`. `.await` yields `Ok`; the failure is inside `crux.value()`. Only fatal
  failures (mapping not found, missing credential, store I/O) return `Err`.
- **Demo mode is detected by trace string.** `neusym sync preview/push --demo` runs entirely
  offline against synthetic issues and inserts a `demo_mode` step. The CLI decides whether to
  print `[demo]` by scanning `steps` for `name == "demo_mode"` (`crux_is_demo`). Stringly
  typed and cross-crate — see TODO.
- **The port surface is protocol-tracked.** `crates/neusym-core/src/ports.rs` is a registered
  surface in `taskit.toml`; `check-protocol-drift` gates changes to it. Editing a port trait
  is a workspace-wide breaking change.
- **`SyncEngine` (`engine.rs`) is legacy.** Its `push` is a hardcoded stub always reporting
  `UpdatedTarget`. The real path is `NeusymService`. Kept for backward compat.
- **Adapters carry no tests.** `neusym-linear` and `neusym-jira` have 0 tests; their mapping
  logic is unverified in CI. The conformance suite exists but isn't wired to them yet.

## Configuration surface

Credentials (via `EnvCredentialResolver`, or per-call on MCP tools which override the env):

| Provider | Env vars                                        |
| -------- | ----------------------------------------------- |
| Linear   | `LINEAR_API_KEY`                                |
| Jira     | `JIRA_BASE_URL`, `JIRA_EMAIL`, `JIRA_API_TOKEN` |

State under `~/.ctx/neusym/` (paths from `JsonMappingStore::default_path` /
`FileOutputStore::default_path`, derived from `$HOME`):

| File            | Format | Writer            |
| --------------- | ------ | ----------------- |
| `mappings.json` | JSON   | `JsonMappingStore`|
| `sync.log`      | JSONL  | `FileOutputStore` |
| `health.json`   | JSON   | `FileOutputStore` |

## Invariants to preserve

- `neusym-core` depends on no adapter crate and performs no I/O.
- `Credential` never appears in `Debug`, logs, or output uncredacted; all process output is
  scrubbed through `obfsck` (`FileOutputStore` writes, MCP `scrub_result`).
- Every serializable public type derives `Serialize + Deserialize + JsonSchema` and has a
  round-trip test — the JSON shape is the contract for CLI `--json` and MCP payloads.

## Ecosystem

neusym is consumed as a **CLI tool** (not a library dependency) by ~35 downstream projects
listed in `CLAUDE.md` (disyn, taskit, coursers, checkup, braid, devloop, ...). Its JSON output
is an integration surface: changing it — as the crux-first migration did (`SyncEvent`/
`HealthReport` → `Crux<T>`) — can break those consumers even when `cargo check` passes.

## Tooling

- Build/test gate: `cargo xtask pre-commit` → `taskit`, declared in `Cruxfile` + `taskit.toml`.
- CI steps: self-check (gate) → fmt → lint → compile-tests → test → check-deps (cargo-deny) →
  check-protocol-drift.
- Branch flow: `main` (stable) → `staging` (work) → `release` (publish).
- Edition 2024; dual licensed MIT OR Apache-2.0; attribution Joseph O'Brien.
