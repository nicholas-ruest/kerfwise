use clap::{Parser, ValueEnum};
use kerfwise::{plan, Project};
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(version, about = "Plan kerf-aware one-dimensional stock cuts")]
struct Cli {
    /// TOML project file.
    project: PathBuf,

    /// Terminal output format.
    #[arg(long, value_enum, default_value_t = Format::Text)]
    format: Format,

    /// Also write a standalone SVG cutting sheet.
    #[arg(long)]
    svg: Option<PathBuf>,

    /// Maximum expanded part count for exact branch-and-bound search.
    #[arg(long, default_value_t = 18)]
    exact_limit: usize,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Format {
    Text,
    Json,
}

fn main() {
    if let Err(error) = run() {
        eprintln!("error: {error}");
        std::process::exit(2);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    let input = std::fs::read_to_string(&cli.project)?;
    let project = Project::from_toml(&input)?;
    let result = plan(&project, cli.exact_limit)?;
    match cli.format {
        Format::Text => print!("{}", result.render_text()),
        Format::Json => println!("{}", serde_json::to_string_pretty(&result)?),
    }
    if let Some(path) = cli.svg {
        std::fs::write(&path, result.render_svg())?;
        eprintln!("wrote {}", path.display());
    }
    Ok(())
}
