use ferry_yt::tools::{check_deno, find_binary, Sidecars};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("fyt-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[cfg(unix)]
pub fn script(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn exe(name: &str) -> String {
    if cfg!(windows) { format!("{name}.exe") } else { name.into() }
}

#[test]
fn bin_dir_wins_over_path_and_env_overrides_both() {
    let (bin, path_dir, other) = (tmp("bin"), tmp("path"), tmp("other"));
    std::fs::write(bin.join(exe("yt-dlp")), "").unwrap();
    std::fs::write(path_dir.join(exe("yt-dlp")), "").unwrap();
    std::fs::write(path_dir.join(exe("ffmpeg")), "").unwrap();
    let path_env = std::env::join_paths([&path_dir]).unwrap();
    let env = |k: &str| match k {
        "PATH" => Some(path_env.clone()),
        _ => None,
    };
    let s = Sidecars::locate(&bin, &env);
    assert_eq!(s.yt_dlp.as_deref(), Some(bin.join(exe("yt-dlp")).as_path()));
    assert_eq!(s.ffmpeg.as_deref(), Some(path_dir.join(exe("ffmpeg")).as_path()));
    assert!(s.deno.is_none());

    let forced = other.join("my-ytdlp");
    std::fs::write(&forced, "").unwrap();
    let env2 = |k: &str| match k {
        "PATH" => Some(path_env.clone()),
        "FERRY_YT_DLP" => Some(OsString::from(&forced)),
        _ => None,
    };
    assert_eq!(Sidecars::locate(&bin, &env2).yt_dlp.as_deref(), Some(forced.as_path()));
    assert!(find_binary("nothing-here", &[bin.as_path()], None).is_none());
}

#[cfg(unix)]
#[tokio::test]
async fn deno_requirement_check() {
    let d = tmp("deno");
    let good = d.join("deno");
    script(&good, "echo 'deno 2.1.4 (stable, release, aarch64-apple-darwin)'; echo 'v8 13.0'");
    let s = Sidecars { deno: Some(good), ..Default::default() };
    assert_eq!(check_deno(&s).await.unwrap(), "2.1.4");

    let missing = Sidecars::default();
    let e = check_deno(&missing).await.unwrap_err().to_string();
    assert!(e.contains("Deno") && e.contains("YouTube"), "{e}");

    let bad = d.join("deno-bad");
    script(&bad, "exit 3");
    let e = check_deno(&Sidecars { deno: Some(bad), ..Default::default() }).await.unwrap_err().to_string();
    assert!(e.contains("Deno"), "{e}");
}
