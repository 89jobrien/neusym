# Contributing

## Prerequisites

- Rust toolchain, edition 2024.
- The [crux](https://github.com/89jobrien/crux) repo cloned alongside neusym.
  `crux-types` is a path dependency at `../crux/crates/crux-types`, so the layout must be:

  ```text
  ~/dev/crux
  ~/dev/neusym
  ```

- `taskit` on `PATH` for the full gate (`cargo xtask pre-commit` shells out to it).

## Build and test

```bash
cargo build --workspace
cargo test --workspace
cargo test -p neusym-sync                 # single crate
cargo clippy --workspace -- -D warnings
cargo fmt --all -- --check
```

Prefer `cargo nextest run --workspace` locally for faster, filterable runs.

## The gate

Local validation must match CI. Both run through `taskit` as declared in `Cruxfile` and
`taskit.toml`:

| Step                    | Gate  | What it does                                    |
| ----------------------- | ----- | ----------------------------------------------- |
| `self-check`            | yes   | Blocks the rest if it fails                     |
| `fmt --check`           | no    | `cargo fmt` verification                        |
| `lint`                  | no    | clippy                                          |
| `compile-tests`         | no    | Build tests without running                     |
| `test`                  | no    | Run the suite                                   |
| `check-deps`            | no    | `cargo-deny` (see `deny.toml`)                  |
| `check-protocol-drift`  | no    | Diff the tracked port surface                   |

Run the whole thing before pushing:

```bash
cargo xtask pre-commit
```

The pre-commit git hook (`.githooks/pre-commit`) invokes the same command. Do not bypass it
with `--no-verify`.

## Protocol surface

`crates/neusym-core/src/ports.rs` is registered as a protocol surface in `taskit.toml`
(`[[protocol.surfaces]] name = "neusym-core-ports"`). Any change to a port trait is a breaking
change to every adapter and to `NeusymService`. When you touch `ports.rs`:

1. Update all implementors (`neusym-linear`, `neusym-jira`, `neusym-sync`).
2. Run `cargo check --workspace` — port breaks surface as compile errors.
3. Expect `check-protocol-drift` to flag the surface change; regenerate/accept its lock as
   the tooling directs.

## Adding a provider

1. **Core** — add a `Provider` variant, a `Credential` variant (with redacted `Debug`), and
   any provider-specific normalization in `neusym-core`.
2. **Adapter** — new crate `neusym-<provider>` with a client implementing `IssueProvider`;
   map the native payload to `NormalizedIssue`; override `ping`.
3. **Wiring** — extend `default_provider_factory` (`neusym-sync/src/service.rs`) and
   `EnvCredentialResolver` (`neusym-sync/src/credentials.rs`); add the env vars.
4. **Conformance** — add a test running `assert_issue_provider_contract` against a mock HTTP
   server. See [CONFORMANCE](CONFORMANCE.md).
5. **Propagation** — add `[[workspace.propagation]]` entries in `taskit.toml` for the new
   crate.
6. **Docs** — update the crate table in [README](../README.md) and [ARCHITECTURE](ARCHITECTURE.md).

## Conventions

- Follow [CODE_STYLE](CODE_STYLE.md): mod.rs layout, `NeusymError` for all fallible paths,
  ports return domain types, secrets redacted in `Debug` and scrubbed via `obfsck` on output.
- Keep `neusym-core` free of I/O and of adapter dependencies.
- Conventional commits (`feat:`, `fix:`, `refactor:`, `docs:`, `test:`, `chore:`) with the
  crate scope where useful, e.g. `fix(neusym-sync): guard empty FieldLevel plan`.
- Branch flow (from `taskit.toml`): `main` (stable) → `staging` (work) → `release` (publish).
  Do not commit directly to `main`.

## Versioning

Pre-1.0. Version is set once at `[workspace.package]` in the root `Cargo.toml` and inherited
via `version.workspace = true`. Bump the workspace version when shipping breaking changes to
the public surface; see [TODO](TODO.md) for the pending `0.1.0` decision.
