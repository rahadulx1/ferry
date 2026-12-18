use clap::{Parser, Subcommand};
use ferry_cli::format::{human, parse_rate, table};
use ferry_ipc::{endpoint_path, AddParams, Client, EventMsg, Request, Response};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(name = "ferry", version, about = "Ferry download manager")]
struct Cli {
    /// App-data directory (database, settings, socket)
    #[arg(long, env = "FERRY_DATA_DIR", global = true)]
    data_dir: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the download service in the foreground (what the desktop app does too)
    Daemon,
    /// Add downloads and start them
    Add {
        #[arg(required = true)]
        urls: Vec<String>,
        /// Save into this folder instead of the category folder
        #[arg(long)]
        dir: Option<String>,
        /// Save under this file name (single URL only)
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        connections: Option<u32>,
        /// Speed limit for this download, e.g. 500K or 2M
        #[arg(long)]
        limit: Option<String>,
        /// Verify after download, e.g. sha256:<hex>
        #[arg(long)]
        checksum: Option<String>,
        #[arg(long)]
        referrer: Option<String>,
        #[arg(long)]
        cookie: Option<String>,
        /// Extra header, `Name: value` (repeatable)
        #[arg(long = "header", short = 'H')]
        headers: Vec<String>,
        /// Add without starting ("download later")
        #[arg(long)]
        later: bool,
    },
    /// List downloads
    List {
        #[arg(long)]
        json: bool,
    },
    /// Pause a download (or all with --all)
    Pause {
        id: Option<i64>,
        #[arg(long)]
        all: bool,
    },
    Resume { id: i64 },
    Remove {
        id: i64,
        /// Also delete the downloaded file
        #[arg(long)]
        delete_files: bool,
    },
    /// Replace an expired link and continue
    Refresh { id: i64, url: String },
    /// Set the global speed limit (0 = unlimited)
    Limit { rate: String },
    /// Stream live events until interrupted
    Watch,
    /// Check that the service is running
    Status,
    /// Ask the running service to quit
    Stop,
}

fn data_dir(c: &Cli) -> PathBuf {
    c.data_dir.clone().unwrap_or_else(ferry_core::settings::default_data_dir)
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("ferry: {e}");
            ExitCode::FAILURE
        }
    }
}

type Res<T> = Result<T, Box<dyn std::error::Error>>;

async fn connect(dir: &std::path::Path) -> Res<Client> {
    Client::connect(&endpoint_path(dir)).await.map_err(|e| format!("{e}. Start it with `ferry daemon`.").into())
}

async fn run(cli: Cli) -> Res<()> {
    let dir = data_dir(&cli);
    match cli.cmd {
        Cmd::Daemon => {
            std::fs::create_dir_all(&dir)?;
            let file = tracing_appender::rolling::daily(dir.join("logs"), "ferry.log");
            tracing_subscriber::fmt().with_writer(file).with_ansi(false).init();
            let (_manager, mut server, _lock) = ferry_cli::daemon::start(&dir).await?;
            eprintln!("ferry service running ({})", dir.display());
            tokio::select! {
                _ = server.stopped() => {}
                _ = tokio::signal::ctrl_c() => server.stop(),
            }
            // downloads in flight keep their segment state and resume on next start
        }
        Cmd::Add { urls, dir: save_dir, name, connections, limit, checksum, referrer, cookie, headers, later } => {
            if name.is_some() && urls.len() > 1 {
                return Err("--name works with a single URL".into());
            }
            let speed_limit = limit.as_deref().map(parse_rate).transpose()?;
            let headers = headers
                .iter()
                .map(|h| {
                    h.split_once(':')
                        .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
                        .ok_or_else(|| format!("bad header {h:?}, expected `Name: value`"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            // the daemon runs elsewhere: send an absolute path, not one relative to its cwd
            let save_dir = save_dir.map(|d| std::path::absolute(&d).map(|p| p.to_string_lossy().into_owned())).transpose()?;
            let mut c = connect(&dir).await?;
            for url in urls {
                let r = c
                    .request(&Request::Add(AddParams {
                        url,
                        referrer: referrer.clone(),
                        file_name: name.clone(),
                        dir: save_dir.clone(),
                        connections,
                        speed_limit,
                        checksum: checksum.clone(),
                        cookies: cookie.clone(),
                        headers: headers.clone(),
                        start: !later,
                        ..Default::default()
                    }))
                    .await?;
                if let Response::Added { id } = r {
                    println!("added #{id}");
                }
            }
        }
        Cmd::List { json } => {
            let mut c = connect(&dir).await?;
            if let Response::Downloads { downloads } = c.request(&Request::List).await? {
                if json {
                    println!("{}", serde_json::to_string_pretty(&downloads)?);
                } else {
                    print!("{}", table(&downloads));
                }
            }
        }
        Cmd::Pause { id, all } => {
            let mut c = connect(&dir).await?;
            match (id, all) {
                (_, true) => c.request(&Request::PauseAll).await?,
                (Some(id), false) => c.request(&Request::Pause { id }).await?,
                (None, false) => return Err("give an id or --all".into()),
            };
        }
        Cmd::Resume { id } => {
            connect(&dir).await?.request(&Request::Resume { id }).await?;
        }
        Cmd::Remove { id, delete_files } => {
            connect(&dir).await?.request(&Request::Remove { id, delete_files }).await?;
        }
        Cmd::Refresh { id, url } => {
            connect(&dir).await?.request(&Request::RefreshUrl { id, url }).await?;
        }
        Cmd::Limit { rate } => {
            connect(&dir).await?.request(&Request::SetSpeedLimit { bps: parse_rate(&rate)? }).await?;
        }
        Cmd::Watch => {
            let mut c = connect(&dir).await?;
            c.subscribe().await?;
            while let Some(e) = c.next_event().await? {
                match e {
                    EventMsg::Progress { id, downloaded, total, speed_bps } => {
                        println!("#{id} {} / {} at {}/s", human(downloaded), total.map(human).unwrap_or("?".into()), human(speed_bps))
                    }
                    other => println!("{}", serde_json::to_string(&other)?),
                }
            }
        }
        Cmd::Status => {
            let mut c = connect(&dir).await?;
            if let Response::Pong { version, app_version } = c.request(&Request::Ping).await? {
                println!("ferry {app_version} running (protocol {version})");
            }
        }
        Cmd::Stop => {
            connect(&dir).await?.request(&Request::Shutdown).await?;
            println!("stopped");
        }
    }
    Ok(())
}
