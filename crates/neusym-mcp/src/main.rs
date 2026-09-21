//! Command-line and stdio MCP server entry point for neusym.

use clap::Parser;
use rmcp::ServiceExt;

use neusym_core::ports::{HealthCheck, ProviderQuery, SyncOperations};

use neusym_mcp::cli::{Cli, Command, SyncCommand};
use neusym_mcp::tools::NeusymMcp;
use neusym_mcp::{build_service, print_health, print_preview, print_push};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    miette::set_hook(Box::new(|_| {
        Box::new(miette::MietteHandlerOpts::new().build())
    }))?;

    let cli = Cli::parse();

    match cli.command {
        Command::Serve => {
            eprintln!("neusym MCP server starting (stdio)");
            let service = build_service();
            let server = NeusymMcp::new(service);
            let transport = rmcp::transport::io::stdio();
            let _svc = server.serve(transport).await?;
        }
        Command::Search { provider, query } => {
            let svc = build_service();
            let results = svc.search(provider, &query, None).await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&results)?);
            } else {
                for issue in &results {
                    println!("{} {}", issue.identifier, issue.title);
                }
            }
        }
        Command::Get {
            provider,
            identifier,
        } => {
            let svc = build_service();
            let issue = svc.get(provider, &identifier, None).await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&issue)?);
            } else {
                println!("{} {}", issue.identifier, issue.title);
                if let Some(ref desc) = issue.description {
                    println!("{}", desc);
                }
            }
        }
        Command::Sync { action } => match action {
            SyncCommand::Link {
                source_provider,
                source,
                target_provider,
                target,
                direction,
            } => {
                let svc = build_service();
                let mapping = svc
                    .link(
                        source_provider,
                        &source,
                        target_provider,
                        &target,
                        direction,
                    )
                    .await?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&mapping)?);
                } else {
                    println!(
                        "Linked {} <-> {}",
                        mapping.source.identifier, mapping.target.identifier
                    );
                }
            }
            SyncCommand::Preview {
                mapping_id,
                strategy,
                demo,
            } => {
                let svc = build_service();
                let preview = svc
                    .preview_with_mode(&mapping_id, strategy.into(), demo)
                    .await?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&preview)?);
                } else {
                    print_preview(&preview);
                }
            }
            SyncCommand::Push {
                mapping_id,
                strategy,
                demo,
            } => {
                let svc = build_service();
                let event = svc
                    .push_with_mode(&mapping_id, strategy.into(), demo)
                    .await?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&event)?);
                } else {
                    print_push(&event);
                }
            }
            SyncCommand::Status => {
                let svc = build_service();
                let mappings = svc.status().await?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&mappings)?);
                } else {
                    for m in &mappings {
                        println!(
                            "{} {} <-> {}",
                            m.id, m.source.identifier, m.target.identifier
                        );
                    }
                }
            }
        },
        Command::Health => {
            let svc = build_service();
            let report = svc.health().await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print_health(&report);
            }
        }
    }
    Ok(())
}
