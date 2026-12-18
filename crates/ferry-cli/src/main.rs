use clap::{Parser, Subcommand};
use ferry_cli::format::{human, parse_rate, table};
use ferry_ipc::{endpoint_path, GrabParams, AddParams, Client, EventMsg, Request, Response, YtParams};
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
        #[arg(required_unless_present = "pattern")]
        urls: Vec<String>,
        /// Batch pattern, e.g. `http://h/file[001-100].zip` or `img_[a-c].png`
        #[arg(long, conflicts_with = "urls")]
        pattern: Option<String>,
        /// Save under this file name (single URL only)
        #[arg(long)]
        name: Option<String>,
        #[command(flatten)]
        opts: AddOpts,
    },
    /// Add every URL in a text file (one per line, `#` comments)
    Import {
        file: PathBuf,
        #[command(flatten)]
        opts: AddOpts,
    },
    /// Write all download URLs as a list (to FILE, or stdout)
    Export { file: Option<PathBuf> },
    /// Crawl a page and list the files it links to (add them all with --add)
    Grab {
        url: String,
        /// Page hops to follow from the start page (0 = only the start page)
        #[arg(long, default_value_t = 1)]
        depth: u32,
        /// Only these file extensions, comma separated (e.g. zip,pdf)
        #[arg(long, value_delimiter = ',')]
        ext: Vec<String>,
        /// Only URLs matching this glob (`*`, `?`); repeatable
        #[arg(long)]
        include: Vec<String>,
        /// Skip URLs matching this glob; repeatable
        #[arg(long)]
        exclude: Vec<String>,
        /// Also follow links to other hosts
        #[arg(long)]
        other_hosts: bool,
        #[arg(long)]
        max_pages: Option<usize>,
        #[arg(long)]
        max_files: Option<usize>,
        /// Add every file found instead of only listing them
        #[arg(long)]
        add: bool,
        #[command(flatten)]
        opts: AddOpts,
    },
    /// Download a YouTube video or playlist (needs the yt-dlp and Deno components)
    Yt {
        url: String,
        /// Print the quality picker data (resolutions, bitrates, chapters) as JSON and exit
        #[arg(long)]
        info: bool,
        /// mp4-best, mp4-compatible, mp4-<height>, mp3-best, mp3-320 or audio-original
        #[arg(long, default_value = "mp4-best")]
        format: String,
        /// Subtitle languages, comma separated (embedded in MP4)
        #[arg(long, value_delimiter = ',')]
        subs: Vec<String>,
        /// Save subtitles as .srt instead of embedding
        #[arg(long)]
        subs_srt: bool,
        /// Use the login cookies of this browser (chrome, firefox, ...)
        #[arg(long)]
        cookies_from_browser: Option<String>,
        /// Playlist positions to download, e.g. 1,3,5 (default: all)
        #[arg(long, value_delimiter = ',')]
        items: Option<Vec<usize>>,
        #[arg(long)]
        dir: Option<String>,
        #[arg(long)]
        later: bool,
    },
    /// Install or update the yt-dlp component now
    YtUpdate {
        #[arg(long)]
        force: bool,
    },
    /// List downloads
    List {
        #[arg(long)]
        json: bool,
        /// Only downloads with this status: queued, downloading, paused, completed or failed
        #[arg(long)]
        status: Option<String>,
    },
    /// Print a shell completion script (bash, zsh, fish, powershell, elvish)
    Completions { shell: String },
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

#[derive(clap::Args, Clone)]
struct AddOpts {
    /// Save into this folder instead of the category folder
    #[arg(long)]
    dir: Option<String>,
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
}

impl AddOpts {
    fn params(&self, url: String, name: Option<String>) -> Res<AddParams> {
        let headers = self
            .headers
            .iter()
            .map(|h| {
                h.split_once(':')
                    .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
                    .ok_or_else(|| format!("bad header {h:?}, expected `Name: value`"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        // the daemon runs elsewhere: send an absolute path, not one relative to its cwd
        let dir = self.dir.as_ref().map(|d| std::path::absolute(d).map(|p| p.to_string_lossy().into_owned())).transpose()?;
        Ok(AddParams {
            url,
            referrer: self.referrer.clone(),
            file_name: name,
            dir,
            connections: self.connections,
            speed_limit: self.limit.as_deref().map(parse_rate).transpose()?,
            checksum: self.checksum.clone(),
            cookies: self.cookie.clone(),
            headers,
            start: !self.later,
            ..Default::default()
        })
    }
}

fn report_many(r: Response) {
    if let Response::AddedMany { ids, failed } = r {
        println!("added {} download(s)", ids.len());
        for f in failed {
            eprintln!("failed: {}: {}", f.url, f.error);
        }
    }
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
            let (_manager, mut server, _lock, exit) = ferry_cli::daemon::start(&dir).await?;
            eprintln!("ferry service running ({})", dir.display());
            tokio::select! {
                _ = server.stopped() => {}
                _ = tokio::signal::ctrl_c() => server.stop(),
                _ = exit.notified() => server.stop(),
            }
            // downloads in flight keep their segment state and resume on next start
        }
        Cmd::Add { urls, pattern, name, opts } => {
            if let Some(pattern) = pattern {
                if name.is_some() {
                    return Err("--name does not work with --pattern".into());
                }
                let params = opts.params(String::new(), None)?;
                report_many(connect(&dir).await?.request(&Request::AddBatch { pattern, params }).await?);
                return Ok(());
            }
            if name.is_some() && urls.len() > 1 {
                return Err("--name works with a single URL".into());
            }
            let mut c = connect(&dir).await?;
            for url in urls {
                let r = c.request(&Request::Add(opts.params(url, name.clone())?)).await?;
                if let Response::Added { id } = r {
                    println!("added #{id}");
                }
            }
        }
        Cmd::Import { file, opts } => {
            let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
            let params = opts.params(String::new(), None)?;
            report_many(connect(&dir).await?.request(&Request::Import { text, params }).await?);
        }
        Cmd::Export { file } => {
            if let Response::Text { text } = connect(&dir).await?.request(&Request::Export).await? {
                match file {
                    Some(f) => std::fs::write(&f, text).map_err(|e| format!("{}: {e}", f.display()))?,
                    None => print!("{text}"),
                }
            }
        }
        Cmd::Grab { url, depth, ext, include, exclude, other_hosts, max_pages, max_files, add, opts } => {
            let params = opts.params(String::new(), None)?;
            let r = connect(&dir)
                .await?
                .request(&Request::Grab(GrabParams {
                    url,
                    depth,
                    extensions: ext,
                    include,
                    exclude,
                    other_hosts,
                    max_pages,
                    max_files,
                    add,
                    params,
                }))
                .await?;
            if let Response::Grabbed { files, pages_crawled, truncated, added, failed } = r {
                for f in &files {
                    println!("{}", f.url);
                }
                eprintln!("{} file(s) found on {pages_crawled} page(s){}", files.len(), if truncated { " (stopped at a limit)" } else { "" });
                if add {
                    eprintln!("added {} download(s)", added.len());
                    for f in failed {
                        eprintln!("failed: {}: {}", f.url, f.error);
                    }
                }
            }
        }
        Cmd::Yt { url, info, format, subs, subs_srt, cookies_from_browser, items, dir: save_dir, later } => {
            if info {
                if let Response::YtInfo { info } =
                    connect(&dir).await?.request(&Request::YtInfo { url, cookies_from_browser }).await?
                {
                    println!("{}", serde_json::to_string_pretty(&info)?);
                }
                return Ok(());
            }
            eprintln!("{}", ferry_yt::TERMS_NOTICE);
            let save_dir = save_dir.map(|d| std::path::absolute(&d).map(|p| p.to_string_lossy().into_owned())).transpose()?;
            let r = connect(&dir)
                .await?
                .request(&Request::AddYoutube(YtParams {
                    url,
                    format,
                    subtitle_langs: subs,
                    subtitles_srt: subs_srt,
                    cookies_from_browser,
                    items,
                    dir: save_dir,
                    queue_id: None,
                    start: !later,
                }))
                .await?;
            if let Response::AddedMany { ids, .. } = r {
                let ids: Vec<String> = ids.iter().map(|i| format!("#{i}")).collect();
                println!("added {}", ids.join(" "));
            }
        }
        Cmd::YtUpdate { force } => {
            if let Response::Text { text } = connect(&dir).await?.request(&Request::YtUpdate { force }).await? {
                println!("{text}");
            }
        }
        Cmd::Completions { shell } => {
            let shell: clap_complete::Shell = shell.parse().map_err(|_| format!("unknown shell {shell:?}"))?;
            clap_complete::generate(shell, &mut <Cli as clap::CommandFactory>::command(), "ferry", &mut std::io::stdout());
        }
        Cmd::List { json, status } => {
            if let Some(s) = &status {
                if !["queued", "downloading", "paused", "completed", "failed"].contains(&s.as_str()) {
                    return Err(format!("unknown status {s:?}").into());
                }
            }
            let mut c = connect(&dir).await?;
            if let Response::Downloads { mut downloads } = c.request(&Request::List).await? {
                if let Some(s) = &status {
                    downloads.retain(|d| &d.status == s);
                }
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
                    EventMsg::Progress { id, downloaded, total, speed_bps, connections } => {
                        let done = total.map(human).unwrap_or("?".into());
                        if connections == 0 && speed_bps == 0 {
                            println!("#{id} {} / {done} waiting for a connection", human(downloaded))
                        } else {
                            println!("#{id} {} / {done} at {}/s ({connections} conn)", human(downloaded), human(speed_bps))
                        }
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
