//! Updates the app from its own GitHub releases, only when the person asks.
//! It downloads with curl over HTTPS, checks the file, then swaps the whole app in one step.
//! The checks catch a damaged, mixed up or unexpected download. They can't prove who made it, because the app has no
//! Apple developer certificate: whoever controls the GitHub repository controls the updates.
use crate::shell::run;
use serde_json::Value;
use std::ffi::CString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const BUNDLE_ID: &str = "com.jamalxcode.logincontrol";
const LATEST: &str = "https://api.github.com/repos/jamalxcode/loginview/releases/latest";
const DOWNLOADS: &str = "https://github.com/jamalxcode/loginview/releases/download/";
/// Always the same name, so the README can link straight to the newest download.
const FILE: &str = "LoginControl.zip";
const QUICK: Duration = Duration::from_secs(30);
/// No real release comes close to this, so a bigger one is a mistake or worse.
const TOO_BIG: u64 = 200 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub notes: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

fn numbers(v: &str) -> Option<[u64; 3]> {
    let mut parts = v.strip_prefix('v').unwrap_or(v).split('.');
    let r = [parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, parts.next()?.parse().ok()?];
    parts.next().is_none().then_some(r)
}
pub fn is_newer(new: &str, old: &str) -> bool { matches!((numbers(new), numbers(old)), (Some(n), Some(o)) if n > o) }

fn parse(json: &str) -> Result<Release, String> {
    let odd = |what: &str| format!("GitHub’s answer about the newest release {what}, so nothing was changed.");
    let v: Value = serde_json::from_str(json).map_err(|_| odd("couldn’t be read"))?;
    let tag = v["tag_name"].as_str().unwrap_or_default();
    numbers(tag).ok_or_else(|| odd("has no clear version number"))?;
    let version = tag.trim_start_matches('v').to_string();
    let asset = v["assets"].as_array().and_then(|a| a.iter().find(|x| x["name"] == FILE)).ok_or_else(|| odd("has no app to download"))?;
    let url = asset["browser_download_url"].as_str().unwrap_or_default().to_string();
    let sha256 = asset["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).unwrap_or_default().to_lowercase();
    let size = asset["size"].as_u64().unwrap_or(0);
    if url != format!("{DOWNLOADS}{tag}/{FILE}") { return Err(odd("points somewhere unexpected")); }
    if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) { return Err(odd("has no checksum")); }
    if size == 0 || size > TOO_BIG { return Err(odd("gives an unlikely size")); }
    Ok(Release { version, notes: v["body"].as_str().unwrap_or_default().trim().to_string(), url, sha256, size })
}

/// The newest release, or None when nothing has been published.
pub fn latest() -> Result<Option<Release>, String> {
    let r = run("/usr/bin/curl", &["-sS", "--proto", "=https", "--max-time", "20", "-A", "LoginControl", "-H", "Accept: application/vnd.github+json",
        "-w", "\n%{http_code}", LATEST], QUICK);
    if !r.ok { return Err(format!("GitHub couldn’t be reached. Check your internet connection and try again.\n\n{}", r.err.trim())); }
    let (body, code) = r.out.rsplit_once('\n').unwrap_or(("", &r.out));
    match code.trim() {
        "200" => parse(body).map(Some),
        "404" => Ok(None),
        "403" | "429" => Err("GitHub is limiting requests from your network. Try again in an hour.".into()),
        c => Err(format!("GitHub answered with error {c}. Try again later.")),
    }
}

/// The app bundle this program runs from.
pub fn this_app() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let app = exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")).ok_or("This copy isn’t running from an app, so it can’t update itself.")?;
    if app.components().any(|c| c.as_os_str() == "AppTranslocation") {
        return Err("macOS is running this copy from a temporary place. Move Login Control to your Applications folder, open it from there and try again.".into());
    }
    Ok(app.to_path_buf())
}

/// Checks that `app` is what the release promised.
fn check(app: &Path, version: &str) -> Result<(), String> {
    let bad = |why: &str| format!("The download {why}, so nothing was changed.");
    if !app.symlink_metadata().is_ok_and(|m| m.is_dir()) { return Err(bad("doesn’t contain Login Control")); }
    let info = plist::Value::from_file(app.join("Contents/Info.plist")).map_err(|_| bad("can’t be read"))?;
    let get = |k: &str| info.as_dictionary().and_then(|d| d.get(k)).and_then(|v| v.as_string()).unwrap_or_default().to_string();
    if get("CFBundleIdentifier") != BUNDLE_ID { return Err(bad("is a different app")); }
    if get("CFBundleShortVersionString") != version { return Err(bad("is a different version")); }
    if !run("/usr/bin/codesign", &["--verify", "--deep", "--strict", &app.to_string_lossy()], QUICK).ok { return Err(bad("is damaged")); }
    Ok(())
}

/// Swaps two folders in one step, so there is never a moment without an app.
fn swap(a: &Path, b: &Path) -> Result<(), String> {
    let c = |p: &Path| CString::new(p.to_string_lossy().as_bytes()).map_err(|e| e.to_string());
    let (a, b) = (c(a)?, c(b)?);
    if unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP) } == 0 { return Ok(()); }
    Err(format!("The new version couldn’t take the place of this one, so nothing was changed.\n\n{}", std::io::Error::last_os_error()))
}

/// Downloads `r` and puts it where `app` is. The old version is kept as a zip file.
pub fn install(r: &Release, app: &Path) -> Result<(), String> {
    let folder = app.parent().ok_or("The app has no folder.")?;
    // Next to the app, because a swap only works on the same disk.
    let work = folder.join(format!(".LoginControl-update-{}", std::process::id()));
    std::fs::create_dir(&work).map_err(|e| format!("Login Control can’t change the folder it’s in, so it can’t update itself there.\n\n{e}"))?;
    let done = fetch(r, &work).and_then(|new| place(&new, app, folder));
    let _ = std::fs::remove_dir_all(&work);
    done
}
fn fetch(r: &Release, work: &Path) -> Result<PathBuf, String> {
    let zip = work.join("new.zip").to_string_lossy().into_owned();
    let d = run("/usr/bin/curl", &["-fsSL", "--proto", "=https", "--proto-redir", "=https", "--connect-timeout", "20", "--max-time", "600",
        "--max-filesize", &TOO_BIG.to_string(), "-A", "LoginControl", "-o", &zip, &r.url], Duration::from_secs(610));
    if !d.ok { return Err(format!("The download didn’t finish, so nothing was changed.\n\n{}", d.err.trim())); }
    let sum = run("/usr/bin/shasum", &["-a", "256", &zip], QUICK);
    if sum.out.split_whitespace().next() != Some(r.sha256.as_str()) { return Err("The download doesn’t match its checksum, so nothing was changed.".into()); }
    let out = work.join("new");
    if !run("/usr/bin/ditto", &["-x", "-k", &zip, &out.to_string_lossy()], QUICK).ok { return Err("The download couldn’t be unpacked, so nothing was changed.".into()); }
    let new = out.join("Login Control.app");
    check(&new, &r.version)?;
    Ok(new)
}
fn place(new: &Path, app: &Path, folder: &Path) -> Result<(), String> {
    swap(new, app)?;
    // `new` now holds the old version. In the Trash it would make cleaning apps offer to remove this app's settings too.
    let keep = PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Library/Application Support/Login Control");
    let zip = keep.join("Previous Version.zip");
    let part = keep.join("Previous Version.part");
    let kept = std::fs::create_dir_all(&keep).is_ok()
        && run("/usr/bin/ditto", &["-c", "-k", "--keepParent", &new.to_string_lossy(), &part.to_string_lossy()], QUICK).ok
        && std::fs::rename(&part, &zip).is_ok();
    // Without a saved copy, leave the old version beside the new one rather than lose it.
    if !kept { let _ = std::fs::rename(new, folder.join(format!("Login Control {VERSION}.app"))); }
    Ok(())
}

/// Opens `app` once this process has ended. Call it right before quitting.
pub fn reopen_after_quit(app: &Path) -> Result<(), String> {
    Command::new("/bin/sh")
        .args(["-c", "n=0; while /bin/kill -0 \"$1\" 2>/dev/null && [ $n -lt 150 ]; do /bin/sleep 0.2; n=$((n+1)); done; /usr/bin/open \"$2\"", "sh"])
        .arg(std::process::id().to_string())
        .arg(app)
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(tag: &str, url: &str, digest: &str) -> String {
        format!(r#"{{"tag_name":"{tag}","body":"Notes","assets":[{{"name":"other.txt"}},{{"name":"LoginControl.zip","size":9,"browser_download_url":"{url}","digest":"{digest}"}}]}}"#)
    }

    #[test]
    fn versions_compare_as_numbers() {
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(is_newer("v1.0.0", "0.9.9"));
        assert!(!is_newer("0.2.0", "0.2.0"));
        assert!(!is_newer("0.1.0", "0.2.0"));
        assert!(!is_newer("1.0.0-beta", "0.2.0"));
        assert!(numbers(VERSION).is_some());
    }

    #[test]
    fn only_a_complete_answer_from_this_repository_counts() {
        let sum = format!("sha256:{}", "ab".repeat(32));
        let url = format!("{DOWNLOADS}v1.2.3/LoginControl.zip");
        let r = parse(&answer("v1.2.3", &url, &sum)).unwrap();
        assert_eq!((r.version.as_str(), r.size, r.sha256.len()), ("1.2.3", 9, 64));
        assert!(parse(&answer("v1.2.3", "https://example.com/LoginControl.zip", &sum)).is_err());
        assert!(parse(&answer("v1.2.3", &url, "")).is_err());
        assert!(parse(&answer("v1.2.4", &url, &sum)).is_err());
        assert!(parse(&answer("newest", &url, &sum)).is_err());
        assert!(parse("<html>").is_err());
    }

    #[test]
    fn swapping_trades_places_and_a_wrong_app_is_refused() {
        let d = std::env::temp_dir().join(format!("lc-update-{}", std::process::id()));
        let (a, b) = (d.join("a.app"), d.join("b.app"));
        for (p, id) in [(&a, "one"), (&b, BUNDLE_ID)] {
            std::fs::create_dir_all(p.join("Contents")).unwrap();
            std::fs::write(p.join("Contents/Info.plist"), format!("<plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>{id}</string><key>CFBundleShortVersionString</key><string>1.0.0</string></dict></plist>")).unwrap();
        }
        assert!(check(&a, "1.0.0").unwrap_err().contains("different app"));
        assert!(check(&b, "2.0.0").unwrap_err().contains("different version"));
        assert!(check(&b, "1.0.0").unwrap_err().contains("damaged")); // It isn't signed.
        assert!(check(&d.join("none.app"), "1.0.0").is_err());
        swap(&a, &b).unwrap();
        assert!(std::fs::read_to_string(a.join("Contents/Info.plist")).unwrap().contains(BUNDLE_ID));
        assert!(swap(&a, &d.join("none.app")).is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
