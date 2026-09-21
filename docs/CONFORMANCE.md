# Provider Conformance

Every `IssueProvider` adapter must behave identically at the port boundary so that
`neusym-sync` can treat Linear and Jira interchangeably. `neusym-core` ships a reusable
conformance suite that asserts this contract against any implementation.

## The contract

`neusym_core::test_support::assert_issue_provider_contract(provider: &dyn IssueProvider)`
(`crates/neusym-core/src/test_support.rs`) exercises the full lifecycle and asserts:

1. **create → get round-trip.** After `create`, a `get` by identifier returns the same
   `title` and `description`.
2. **update → get round-trip.** After `update`, a subsequent `get` reflects the new value.
3. **search finds the issue.** `search` with a substring of the title returns a non-empty set
   containing the issue.

The suite operates purely through the trait — it never touches provider internals — so any
type implementing `IssueProvider` can be dropped in.

## Reference implementation

`InMemoryProvider` (same file) is an in-memory `IssueProvider` used as the reference. Its own
test proves the suite passes:

```rust
#[tokio::test]
async fn in_memory_satisfies_contract() {
    let provider = InMemoryProvider::new();
    assert_issue_provider_contract(&provider).await;
}
```

Use `InMemoryProvider` in any test that needs a working provider without network or fixtures.

## Running the suite against an adapter

To conformance-test a real adapter, write a `#[tokio::test]` that constructs the client and
calls the suite. Because the suite performs live `create`/`update` calls, an adapter test must
run against a sandbox instance or a mocked HTTP layer (e.g. `wiremock`) — not a production
tenant.

```rust
// crates/neusym-jira/tests/conformance.rs  (illustrative)
#[tokio::test]
#[ignore = "requires a Jira sandbox or mock server"]
async fn jira_client_satisfies_contract() {
    let client = JiraClient::new(base_url, email, token);
    neusym_core::test_support::assert_issue_provider_contract(&client).await;
}
```

Enable the helper for downstream crates via the `test-support` feature on `neusym-core` if it
is later gated (currently `test_support` compiles unconditionally).

## Current coverage gap

| Adapter         | Runs the conformance suite? |
| --------------- | --------------------------- |
| `InMemoryProvider` | Yes                      |
| `neusym-linear` | **No** (0 tests)            |
| `neusym-jira`   | **No** (0 tests)            |

Neither shipping adapter currently runs the suite against a mock HTTP layer, so their mapping
logic (`parse_issue`, GraphQL field extraction, `priority_to_int`) is unverified in CI. Closing
this is a tracked item — see [TODO](TODO.md) and [TESTING](TESTING.md).

## Adding a new provider

When you add an adapter (e.g. GitHub Issues), conformance is the acceptance bar:

1. Implement `IssueProvider` for the new client.
2. Add a `Provider` variant and a `Credential` variant in `neusym-core`.
3. Extend `default_provider_factory` and `EnvCredentialResolver`.
4. Add a conformance test that runs `assert_issue_provider_contract` against a mock server.

See the "Adding a provider" walkthrough in [CONTRIBUTING](CONTRIBUTING.md).
