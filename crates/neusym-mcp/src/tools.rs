//! MCP tool handlers for provider queries, synchronization, and health checks.

use std::sync::Arc;

use obfsck::ObfuscationLevel;
use rmcp::model::{CallToolResult, Content, RawContent};
use rmcp::{ServerHandler, tool};
use schemars::JsonSchema;
use serde::Deserialize;

use neusym_core::ports::{HealthCheck, ProviderQuery, SyncOperations};
use neusym_core::{ConflictStrategy, Credential, Provider, SyncDirection};
use neusym_sync::NeusymService;

/// Serialize a service result into a scrubbed MCP tool response.
///
/// Ok values become a pretty-printed JSON success payload; errors become an
/// error payload carrying the message. Either way the text is passed through
/// `scrub_result` before returning.
fn respond<T: serde::Serialize>(
    result: neusym_core::Result<T>,
) -> Result<CallToolResult, rmcp::Error> {
    let call = match result {
        Ok(value) => CallToolResult::success(vec![Content::text(
            serde_json::to_string_pretty(&value).unwrap_or_default(),
        )]),
        Err(e) => CallToolResult::error(vec![Content::text(e.to_string())]),
    };
    Ok(scrub_result(call))
}

fn scrub_result(result: CallToolResult) -> CallToolResult {
    let content = result
        .content
        .into_iter()
        .map(|c| {
            if let RawContent::Text(ref t) = c.raw {
                let (scrubbed, _) = obfsck::obfuscate_text(&t.text, ObfuscationLevel::Standard);
                Content::text(scrubbed)
            } else {
                c
            }
        })
        .collect();
    CallToolResult {
        content,
        is_error: result.is_error,
    }
}

#[derive(Clone)]
pub struct NeusymMcp {
    service: Arc<NeusymService>,
}

impl NeusymMcp {
    /// Exposes `service` through the neusym MCP tool set.
    pub fn new(service: Arc<NeusymService>) -> Self {
        Self { service }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SearchArgs {
    pub provider: Provider,
    pub query: String,
    pub linear_api_key: Option<String>,
    pub jira_base_url: Option<String>,
    pub jira_email: Option<String>,
    pub jira_api_token: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetArgs {
    pub provider: Provider,
    pub identifier: String,
    pub linear_api_key: Option<String>,
    pub jira_base_url: Option<String>,
    pub jira_email: Option<String>,
    pub jira_api_token: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct LinkArgs {
    pub source_provider: Provider,
    pub source: String,
    pub target_provider: Provider,
    pub target: String,
    #[serde(default = "default_direction")]
    pub direction: SyncDirection,
}

fn default_direction() -> SyncDirection {
    SyncDirection::Bidirectional
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PushArgs {
    pub mapping_id: String,
    #[serde(default = "default_strategy")]
    pub strategy: ConflictStrategy,
    #[serde(default)]
    pub demo: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PreviewArgs {
    pub mapping_id: String,
    #[serde(default = "default_strategy")]
    pub strategy: ConflictStrategy,
    #[serde(default)]
    pub demo: bool,
}

fn default_strategy() -> ConflictStrategy {
    ConflictStrategy::SourceWins
}

trait HasCredentialFields {
    fn linear_api_key(&self) -> Option<&String>;
    fn jira_base_url(&self) -> Option<&String>;
    fn jira_email(&self) -> Option<&String>;
    fn jira_api_token(&self) -> Option<&String>;
}

impl HasCredentialFields for SearchArgs {
    fn linear_api_key(&self) -> Option<&String> {
        self.linear_api_key.as_ref()
    }
    fn jira_base_url(&self) -> Option<&String> {
        self.jira_base_url.as_ref()
    }
    fn jira_email(&self) -> Option<&String> {
        self.jira_email.as_ref()
    }
    fn jira_api_token(&self) -> Option<&String> {
        self.jira_api_token.as_ref()
    }
}

impl HasCredentialFields for GetArgs {
    fn linear_api_key(&self) -> Option<&String> {
        self.linear_api_key.as_ref()
    }
    fn jira_base_url(&self) -> Option<&String> {
        self.jira_base_url.as_ref()
    }
    fn jira_email(&self) -> Option<&String> {
        self.jira_email.as_ref()
    }
    fn jira_api_token(&self) -> Option<&String> {
        self.jira_api_token.as_ref()
    }
}

fn extract_credential(provider: Provider, args: &dyn HasCredentialFields) -> Option<Credential> {
    match provider {
        Provider::Linear => args
            .linear_api_key()
            .map(|k| Credential::Linear { api_key: k.clone() }),
        Provider::Jira => {
            match (
                args.jira_base_url(),
                args.jira_email(),
                args.jira_api_token(),
            ) {
                (Some(u), Some(e), Some(t)) => Some(Credential::Jira {
                    base_url: u.clone(),
                    email: e.clone(),
                    api_token: t.clone(),
                }),
                _ => None,
            }
        }
    }
}

#[tool(tool_box)]
impl NeusymMcp {
    #[tool(description = "Search issues in a provider (Linear or Jira)")]
    async fn search(&self, #[tool(aggr)] args: SearchArgs) -> Result<CallToolResult, rmcp::Error> {
        let creds = extract_credential(args.provider, &args);
        respond(self.service.search(args.provider, &args.query, creds).await)
    }

    #[tool(description = "Get a single issue by identifier")]
    async fn get(&self, #[tool(aggr)] args: GetArgs) -> Result<CallToolResult, rmcp::Error> {
        let creds = extract_credential(args.provider, &args);
        respond(
            self.service
                .get(args.provider, &args.identifier, creds)
                .await,
        )
    }

    #[tool(description = "Link two issues for bidirectional sync")]
    async fn sync_link(&self, #[tool(aggr)] args: LinkArgs) -> Result<CallToolResult, rmcp::Error> {
        respond(
            self.service
                .link(
                    args.source_provider,
                    &args.source,
                    args.target_provider,
                    &args.target,
                    args.direction,
                )
                .await,
        )
    }

    #[tool(description = "Push changes from source to target provider")]
    async fn sync_push(&self, #[tool(aggr)] args: PushArgs) -> Result<CallToolResult, rmcp::Error> {
        respond(
            self.service
                .push_with_mode(&args.mapping_id, args.strategy, args.demo)
                .await,
        )
    }

    #[tool(description = "Preview sync changes without mutating either provider")]
    async fn sync_preview(
        &self,
        #[tool(aggr)] args: PreviewArgs,
    ) -> Result<CallToolResult, rmcp::Error> {
        respond(
            self.service
                .preview_with_mode(&args.mapping_id, args.strategy, args.demo)
                .await,
        )
    }

    #[tool(description = "Show all sync mappings and drift state")]
    async fn sync_status(&self) -> Result<CallToolResult, rmcp::Error> {
        respond(self.service.status().await)
    }

    #[tool(description = "Health check for providers and sync mappings")]
    async fn sync_health(&self) -> Result<CallToolResult, rmcp::Error> {
        respond(self.service.health().await)
    }
}

#[tool(tool_box)]
impl ServerHandler for NeusymMcp {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_args_default_strategy_is_source_wins() {
        let args: PreviewArgs = serde_json::from_value(serde_json::json!({
            "mapping_id": "JOB-1"
        }))
        .unwrap();

        assert!(matches!(args.strategy, ConflictStrategy::SourceWins));
    }

    #[test]
    fn default_strategy_is_source_wins() {
        assert!(matches!(default_strategy(), ConflictStrategy::SourceWins));
    }

    #[test]
    fn default_direction_is_bidirectional() {
        assert!(matches!(default_direction(), SyncDirection::Bidirectional));
    }
}
