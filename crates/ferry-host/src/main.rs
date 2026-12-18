use std::path::PathBuf;
use std::process::{Command, Stdio};

fn home() -> PathBuf {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_default()
}

fn ferry_bin() -> PathBuf {
    if let Some(p) = std::env::var_os("FERRY_BIN") {
        return p.into();
    }
    let exe = std::env::current_exe().unwrap_or_default();
    exe.with_file_name(if cfg!(windows) { "ferry.exe" } else { "ferry" })
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // `ferry-host --install --chrome-id <id>... --firefox-id <id>...` registers with browsers
    if args.first().map(String::as_str) == Some("--install") || args.first().map(String::as_str) == Some("--uninstall") {
        if args[0] == "--uninstall" {
            match ferry_host::manifest::uninstall(&home()) {
                Ok(n) => println!("removed {n} manifest(s)"),
                Err(e) => return fail(e),
            }
            return std::process::ExitCode::SUCCESS;
        }
        let (mut chrome, mut firefox) = (vec![], vec![]);
        let mut it = args[1..].iter();
        while let Some(a) = it.next() {
            match (a.as_str(), it.next()) {
                ("--chrome-id", Some(v)) => chrome.push(v.clone()),
                ("--firefox-id", Some(v)) => firefox.push(v.clone()),
                _ => {
                    eprintln!("usage: ferry-host --install [--chrome-id ID]... [--firefox-id ID]...");
                    return std::process::ExitCode::FAILURE;
                }
            }
        }
        let me = std::env::current_exe().unwrap_or_default();
        return match ferry_host::manifest::install(&home(), &me, &chrome, &firefox) {
            Ok(b) => {
                println!("registered with: {}", if b.is_empty() { "no browsers found".into() } else { b.join(", ") });
                std::process::ExitCode::SUCCESS
            }
            Err(e) => fail(e),
        };
    }

    let data_dir = ferry_core::settings::default_data_dir();
    let dd = data_dir.clone();
    let launch = move || {
        let (bin, dd) = (ferry_bin(), dd.clone());
        async move {
            // start the service detached; the browser owns our stdio, so keep it away from the child
            let _ = Command::new(bin)
                .arg("--data-dir")
                .arg(dd)
                .arg("daemon")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }
    };
    match ferry_host::run(tokio::io::stdin(), tokio::io::stdout(), &data_dir, launch).await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => fail(e),
    }
}

fn fail(e: impl std::fmt::Display) -> std::process::ExitCode {
    eprintln!("ferry-host: {e}");
    std::process::ExitCode::FAILURE
}
