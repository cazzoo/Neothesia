use clap::Parser;
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "community-server", about = "Community library server")]
struct Cli {
    /// Config file (TOML).
    #[arg(long, global = true, default_value = "community.toml")]
    config: PathBuf,
}

#[tokio::main]
async fn main() {
    env_logger::init();
    let cli = Cli::parse();
    let config = match community_server::config::Config::load(&cli.config) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("config error: {e}");
            std::process::exit(2);
        }
    };
    if let Err(e) = community_server::serve(config).await {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
