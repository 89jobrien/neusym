//! Command-line argument model for provider queries and sync operations.

use clap::{Parser, Subcommand, ValueEnum};
use neusym_core::{ConflictStrategy, Provider, SyncDirection};

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum CliStrategy {
    #[value(alias = "source_wins")]
    SourceWins,
    #[value(alias = "target_wins")]
    TargetWins,
    #[value(alias = "report_only")]
    ReportOnly,
}

impl From<CliStrategy> for ConflictStrategy {
    fn from(s: CliStrategy) -> Self {
        match s {
            CliStrategy::SourceWins => ConflictStrategy::SourceWins,
            CliStrategy::TargetWins => ConflictStrategy::TargetWins,
            CliStrategy::ReportOnly => ConflictStrategy::ReportOnly,
        }
    }
}

#[derive(Parser)]
#[command(name = "neusym", about = "Jira/Linear sync bridge")]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,

    /// Output as JSON
    #[arg(long, global = true)]
    pub json: bool,
}

#[derive(Subcommand)]
pub enum Command {
    /// Start MCP server (stdio transport)
    Serve,
    /// Search issues in a provider
    Search {
        #[arg(long)]
        provider: Provider,
        query: String,
    },
    /// Get a single issue by identifier
    Get {
        #[arg(long)]
        provider: Provider,
        identifier: String,
    },
    /// Sync operations
    Sync {
        #[command(subcommand)]
        action: SyncCommand,
    },
    /// Provider and mapping health check
    Health,
}

#[derive(Subcommand)]
pub enum SyncCommand {
    /// Link two issues for sync
    Link {
        #[arg(long)]
        source_provider: Provider,
        #[arg(long)]
        source: String,
        #[arg(long)]
        target_provider: Provider,
        #[arg(long)]
        target: String,
        #[arg(long, default_value = "bidirectional")]
        direction: SyncDirection,
    },
    /// Preview sync changes without mutating either provider
    Preview {
        mapping_id: String,
        #[arg(long, default_value = "source-wins")]
        strategy: CliStrategy,
        #[arg(long)]
        demo: bool,
    },
    /// Push changes from source to target
    Push {
        mapping_id: String,
        #[arg(long, default_value = "source-wins")]
        strategy: CliStrategy,
        #[arg(long)]
        demo: bool,
    },
    /// Show all sync mappings
    Status,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sync_preview_subcommand() {
        let cli = Cli::try_parse_from([
            "neusym",
            "sync",
            "preview",
            "JOB-1",
            "--strategy",
            "source-wins",
            "--demo",
        ])
        .unwrap();

        match cli.command {
            Command::Sync {
                action:
                    SyncCommand::Preview {
                        mapping_id, demo, ..
                    },
            } => {
                assert_eq!(mapping_id, "JOB-1");
                assert!(demo);
            }
            _ => panic!("expected preview command"),
        }
    }
}
