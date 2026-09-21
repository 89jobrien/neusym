# Code Style

Conventions specific to neusym. General Rust practice (API guidelines, RFC 430 naming) applies
on top of these.

## Edition and layout

- Rust edition 2024. Note the 2024 rules: `std::env::set_var`/`remove_var` are `unsafe`; match
  ergonomics and capture rules differ from 2021.
- Module layout follows the `mod.rs` / directory convention where a module grows sub-files.
  Small crates keep flat files (`service.rs`, `store.rs`, etc.).
- `neusym-core` re-exports its domain at the crate root (`pub use types::*`, `pub use
  error::{NeusymError, Result}`). Refer to types as `neusym_core::SyncPlan`, not the module
  path.

## Ports and dependency direction

- `neusym-core` owns no I/O and depends on no adapter crate. Business logic lives behind the
  port traits in `ports.rs`.
- Adapters depend on core, never the reverse. An adapter speaks `NormalizedIssue` and
  `NeusymError` only — it knows nothing of sync, mappings, or the CLI.
- Inject dependencies as `Box<dyn Trait>` / `Arc<...>` at the composition root
  (`build_service` in `neusym-mcp`). Tests inject fakes via
  `NeusymService::with_provider_factory`.
- Port methods should return domain types. Note the current exception: `SyncOperations` and
  `HealthCheck` return `Crux<T>`, which couples the core to `crux-types` — flagged in
  [TODO](TODO.md), do not extend the pattern to new ports without cause.

## Error handling

- One error type: `NeusymError` (`thiserror::Error` + `miette::Diagnostic`). `Result<T>` is
  `std::result::Result<T, NeusymError>`.
- Every variant carries a `#[diagnostic(code(neusym::...))]`; user-facing ones add `help(...)`.
- Use `#[from]` for mechanical conversions (`Serde`, `Io`). Construct named-field variants
  explicitly (`Http { message }`, `MissingCredential { field }`) — do not stuff context into a
  string when a field will do.
- Bridge to the crux pipeline with `NeusymError::into_crux_err()`.
- Inside sync operations, a recoverable step failure becomes `Ok(crux_err(...))` with a failed
  `Step`, not `Err`. Reserve `Err(NeusymError)` for failures that abort the whole operation
  (mapping not found, credential missing, store I/O).
- No `unwrap`/`expect`/`panic!` in library code paths. `serde_json::to_string_pretty(...)
  .unwrap_or_default()` at the CLI/MCP boundary is the accepted exception.

## Secrets

- Never let a credential reach `Debug`, logs, or output. `Credential` has a hand-written
  `Debug` impl that prints `[REDACTED]` for `api_key` / `api_token`; keep it in sync when
  adding a variant, and add a redaction test (`credential_debug_redacts_*`).
- All text leaving the process is scrubbed through `obfsck::obfuscate_text(_,
  ObfuscationLevel::Standard)` — `FileOutputStore` on write, `scrub_result` on MCP responses.
  New output sinks must scrub too.

## Serde

- Enums use `#[serde(rename_all = "snake_case")]` (or `"lowercase"` for `Provider`). CLI value
  enums accept both dashed and underscored aliases (see `CliStrategy`).
- Every serializable public type derives `Serialize, Deserialize, JsonSchema` (schemars powers
  the MCP tool schemas). Round-trip test any new one (see [TESTING](TESTING.md)).
- `#[serde(default)]` / `#[serde(default = "...")]` on optional MCP input fields keeps tool
  calls backward-compatible; prefer it over making fields required.

## Async

- `async_trait` on all port traits; providers are `Send + Sync`.
- Provider clients hold a `reqwest::Client`; construct once, clone cheaply.
- Stores use `tokio::fs`.

## Formatting and lint

- `cargo fmt` is authoritative; do not hand-format.
- clippy runs with `-D warnings`. Fix warnings rather than `#[allow]`-ing them; if a suppress
  is genuinely warranted, scope it to the site with a comment explaining why.
- Keep documentation and markdown at 100 columns.

## Documentation

- Public items get a `///` summary. Fallible public functions get an `# Errors` section;
  panicking ones get `# Panics`. This is under-applied on the newer crux-first types and
  service methods — see [TODO](TODO.md).
- Doc examples that appear in real doctests must compile. Prose/plan snippets in `docs/` are
  not compiled and may illustrate freely.
