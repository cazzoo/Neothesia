use clap::{Parser, Subcommand, ValueEnum};
use community_proto::api::ItemKind;
use community_server::admin::{self, TakedownReason};
use community_server::config::Config;
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "community-server", about = "Community library server")]
struct Cli {
    /// Config file (TOML).
    #[arg(long, global = true, default_value = "community.toml")]
    config: PathBuf,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Run the server (the default).
    Serve,
    /// Moderation commands; they work on the same data dir as the server.
    #[command(subcommand)]
    Admin(Admin),
}

#[derive(Clone, Copy, ValueEnum)]
enum KindArg {
    Song,
    Course,
}

impl From<KindArg> for ItemKind {
    fn from(k: KindArg) -> ItemKind {
        match k {
            KindArg::Song => ItemKind::Song,
            KindArg::Course => ItemKind::Course,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum ReasonArg {
    Copyright,
    Offensive,
    Other,
}

#[derive(Subcommand)]
enum Admin {
    /// List open reports.
    Reports,
    /// Hide an item (reversible).
    Hide { kind: KindArg, id: String },
    /// Undo `hide`.
    Unhide { kind: KindArg, id: String },
    /// Remove the file, keep the record, and refuse the same file in future.
    Takedown {
        kind: KindArg,
        id: String,
        #[arg(long)]
        reason: ReasonArg,
        #[arg(long)]
        note: Option<String>,
    },
    /// Ban an account from writing.
    Ban { nickname: String },
    /// Lift a ban and an upload block.
    Unban { nickname: String },
}

fn run_admin(config: &Config, cmd: Admin) -> Result<(), String> {
    let c = admin::open_db(config)?;
    match cmd {
        Admin::Reports => {
            let reports = admin::open_reports(&c).map_err(|e| e.to_string())?;
            if reports.is_empty() {
                println!("no open reports");
            }
            for r in reports {
                println!("#{} {} {} [{}] {}", r.id, r.kind, r.item_id, r.reason, r.note);
            }
            Ok(())
        }
        Admin::Hide { kind, id } => admin::set_hidden(&c, kind.into(), &id, true),
        Admin::Unhide { kind, id } => admin::set_hidden(&c, kind.into(), &id, false),
        Admin::Takedown { kind, id, reason, note } => {
            let reason = match reason {
                ReasonArg::Copyright => TakedownReason::Copyright,
                ReasonArg::Offensive => TakedownReason::Offensive,
                ReasonArg::Other => TakedownReason::Other,
            };
            admin::takedown(
                &c,
                &config.data_dir,
                community_server::system_now(),
                kind.into(),
                &id,
                reason,
                note.as_deref(),
                config.limits.copyright_strikes_to_block,
            )
        }
        Admin::Ban { nickname } => admin::set_banned(&c, &nickname, true),
        Admin::Unban { nickname } => admin::set_banned(&c, &nickname, false),
    }
}

#[tokio::main]
async fn main() {
    env_logger::init();
    let cli = Cli::parse();
    let config = match Config::load(&cli.config) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("config error: {e}");
            std::process::exit(2);
        }
    };
    let result = match cli.command.unwrap_or(Command::Serve) {
        Command::Serve => community_server::serve(config).await,
        Command::Admin(cmd) => run_admin(&config, cmd),
    };
    if let Err(e) = result {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
