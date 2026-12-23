use anyhow::Result;
use clap::ArgMatches;
use clash_verge_cli::{commands, execute, mcp};

#[tokio::main]
async fn main() {
    let matches = commands::cli_command().get_matches();
    if let Err(error) = run(&matches).await {
        eprintln!("Error: {error:#}");
        std::process::exit(1);
    }
}

async fn run(matches: &ArgMatches) -> Result<()> {
    let globals = commands::global_options(matches)?;
    if matches.subcommand().is_some_and(|(name, _)| name == "mcp") {
        return mcp::serve(&globals).await;
    }
    let Some(execution) = commands::execution(matches)? else {
        commands::cli_command().print_help()?;
        println!();
        return Ok(());
    };
    let value = execute(&globals, &execution).await?;
    if globals.json {
        println!("{}", serde_json::to_string_pretty(&value)?);
    } else if let Some(text) = value.as_str() {
        println!("{text}");
    } else {
        println!("{}", serde_json::to_string_pretty(&value)?);
    }
    Ok(())
}
