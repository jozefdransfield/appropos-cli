mod api;
mod artifacts;

use api::{CheckRequest, Recommendation, RecommendationType};
use clap::Parser;
use cli_colors::Colorizer;
use itertools::Itertools;
use std::error::Error;
use std::process::ExitCode;

#[derive(Parser)]
#[command(version, about = "Appropos: Software Version Checker")]
struct Args {
    /// Also show apps that are up to date or untracked, everything found on this computer,
    /// and why any apps couldn't be read
    #[arg(long)]
    verbose: bool,

    /// Where the Appropos API is running
    #[arg(
        long,
        env = "APPROPOS_API_URL",
        default_value = "https://api.appropos.app"
    )]
    url: String,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("appropos: {}", describe(e.as_ref()));
            ExitCode::FAILURE
        }
    }
}

/// An error with its causes, as the first message alone often doesn't say what went wrong.
fn describe(error: &dyn Error) -> String {
    let mut message = error.to_string();
    let mut cause = error.source();
    while let Some(error) = cause {
        message.push_str(&format!(": {error}"));
        cause = error.source();
    }
    message
}

fn run() -> Result<(), Box<dyn Error>> {
    let args = Args::parse();

    let results = artifacts::list();

    if results.is_empty() {
        eprintln!("appropos: nothing appropriate.");
        std::process::exit(1);
    }

    if args.verbose {
        for result in &results {
            match result {
                Ok(artifact) => {
                    let meta = artifact
                        .meta
                        .iter()
                        .map(|(k, v)| format!("{k}={v}"))
                        .join(", ");
                    println!(
                        "{} - {} - {} - {} - {}",
                        artifact.name, artifact.id, artifact.source, artifact.version, meta
                    );
                }
                Err(e) => println!("appropos: failed to parse plist: {}", e),
            }
        }
        println!("\n\n");

        let unreadable = results.iter().filter(|result| result.is_err()).count();
        if unreadable > 0 {
            let apps = if unreadable == 1 { "app" } else { "apps" };
            eprintln!("appropos: {unreadable} {apps} couldn't be read\n");
        }
    }

    let info = os_info::get();

    let os = match info.os_type() {
        os_info::Type::Macos => "macos",
        os_info::Type::Windows => "windows",
        _ => "unknown",
    };

    let request = CheckRequest {
        os,
        os_version: info.version().to_string(),
        artifacts: results.into_iter().flatten().collect(),
    };

    let recommendations = api::check(&args.url, &request)?;
    let of_type = |kind| {
        recommendations
            .iter()
            .filter(|r| r.kind == kind)
            .collect_vec()
    };

    let colorizer = Colorizer::new();
    if args.verbose {
        print_section(
            colorizer.underline(colorizer.green("Up to Date:")),
            of_type(None),
        );
        print_section(
            colorizer.underline(colorizer.green("Untracked by Appropos:")),
            of_type(Some(RecommendationType::Untracked)),
        );
    }
    if !args.verbose {
        println!(
            "{}\n",
            summary(
                of_type(None).len(),
                of_type(Some(RecommendationType::Untracked)).len()
            )
        );
    }
    // Updates come last, so they are what people see when the output ends.
    print_section(
        colorizer.underline(colorizer.red("Recommended Updates:")),
        of_type(Some(RecommendationType::Update)),
    );
    Ok(())
}

/// What isn't listed without --verbose, on one line.
fn summary(up_to_date: usize, untracked: usize) -> String {
    format!("{up_to_date} up to date · {untracked} untracked (use --verbose to list them)")
}

fn print_section(title: String, recommendations: Vec<&Recommendation>) {
    println!("{title} - ({})", recommendations.len());
    if recommendations.is_empty() {
        println!("None");
    }
    for recommendation in recommendations {
        print_recommendation(recommendation);
    }
    println!();
}

fn print_recommendation(app: &Recommendation) {
    let version = match (app.kind, &app.recommended_version) {
        (Some(RecommendationType::Update), Some(latest)) => format!("{} → {latest}", app.version),
        _ => app.version.clone(),
    };
    println!("{} - {} - {version} - {}", app.name, app.id, app.source);
}

#[cfg(test)]
mod tests {
    use super::summary;

    #[test]
    fn summary_counts_the_apps_not_listed() {
        assert_eq!(
            summary(3, 72),
            "3 up to date · 72 untracked (use --verbose to list them)"
        );
    }
}
