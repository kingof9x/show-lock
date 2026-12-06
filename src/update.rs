//! Updates: find the newest published Show Lock (GitHub releases, made with
//! Actions > Build and release > Run workflow) and install it.
//!
//! Installing downloads that release's Show-Lock-Setup.exe and runs it
//! silently with `/RUN`: it closes every Show Lock, puts the new one in
//! place (keeping the settings) and starts it again.
//!
//! The repository is public, so no sign-in is needed. It uses curl.exe,
//! which comes with Windows 10 and 11.

#![cfg_attr(not(windows), allow(dead_code))]

/// This copy's version (0.0.0 for test builds, which aren't releases).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const REPO: &str = "kingof9x/show-lock";
const SETUP: &str = "Show-Lock-Setup.exe";

/// A published version that can be installed.
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    /// "1.3"
    pub version: String,
    setup_url: String,
}

/// The newest release if it's newer than this copy; `None` if this copy is
/// up to date.
pub fn check() -> Result<Option<Release>, String> {
    let body = get_text(&format!(
        "https://api.github.com/repos/{REPO}/releases/latest"
    ))?;
    parse_latest(&body, VERSION)
}

fn parse_latest(body: &str, current: &str) -> Result<Option<Release>, String> {
    let Some(tag) = json_string(body, "tag_name") else {
        return Err("No version of Show Lock has been published yet.".into());
    };
    let version = tag.trim_start_matches(['v', 'V']).to_string();
    if !newer(&version, current) {
        return Ok(None);
    }
    if !body.contains(&format!("\"{SETUP}\"")) {
        return Err(format!(
            "Version {version} has no installer ({SETUP}) to download."
        ));
    }
    Ok(Some(Release {
        setup_url: format!("https://github.com/{REPO}/releases/download/{tag}/{SETUP}"),
        version,
    }))
}

/// Download the release's installer and start it. Every Show Lock,
/// including this one, is closed by it and the new one started, so the
/// caller just waits to be closed.
#[cfg(windows)]
pub fn install(release: &Release) -> Result<(), String> {
    let folder = std::env::temp_dir().join("show-lock-update");
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).map_err(|e| format!("Couldn't make a download folder: {e}"))?;
    let setup = folder.join(SETUP);
    let out = curl()
        .arg("-o")
        .arg(&setup)
        .arg(&release.setup_url)
        .output()
        .map_err(|e| format!("Couldn't start the download: {e}"))?;
    if !out.status.success() || !setup.is_file() {
        return Err(failed("The download", &out));
    }
    // Not a child of ours: the installer closes this process.
    std::process::Command::new(&setup)
        .args(["/S", "/RUN"])
        .spawn()
        .map_err(|e| format!("Couldn't start the installer: {e}"))?;
    Ok(())
}

#[cfg(not(windows))]
pub fn install(_release: &Release) -> Result<(), String> {
    Err("Updates only work on Windows.".into())
}

#[cfg(windows)]
fn curl() -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let mut c = std::process::Command::new("curl.exe");
    c.args([
        "-sSL",
        "--fail",
        "--connect-timeout",
        "15",
        "--retry",
        "2",
        "-A",
        "show-lock-updater",
    ]);
    c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    c
}

#[cfg(windows)]
fn failed(what: &str, out: &std::process::Output) -> String {
    let err = String::from_utf8_lossy(&out.stderr);
    if err.contains("resolve") || err.contains("connect") || err.contains("timed out") {
        "Couldn't reach GitHub. Check the internet connection.".into()
    } else {
        format!("{what} failed: {}", err.trim())
    }
}

#[cfg(windows)]
fn get_text(url: &str) -> Result<String, String> {
    let out = curl()
        .args(["-H", "Accept: application/vnd.github+json"])
        .args(["-w", "\n%{http_code}"])
        .arg(url)
        .output()
        .map_err(|e| format!("Couldn't run curl.exe: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let (body, code) = text.rsplit_once('\n').unwrap_or((&text, ""));
    match code {
        "200" => Ok(body.to_string()),
        // No release yet (test builds don't count).
        "404" => Err("No version of Show Lock has been published yet.".into()),
        "" | "000" => Err("Couldn't reach GitHub. Check the internet connection.".into()),
        _ => Err(format!("GitHub answered {code}. Try again later.")),
    }
}

#[cfg(not(windows))]
fn get_text(_url: &str) -> Result<String, String> {
    Err("Updates only work on Windows.".into())
}

/// "1.10" is newer than "1.9"; missing parts count as 0.
pub fn newer(a: &str, b: &str) -> bool {
    let parts = |s: &str| -> Vec<u64> {
        s.split('.')
            .map(|x| x.trim().parse().unwrap_or(0))
            .collect()
    };
    let (a, b) = (parts(a), parts(b));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (
            a.get(i).copied().unwrap_or(0),
            b.get(i).copied().unwrap_or(0),
        );
        if x != y {
            return x > y;
        }
    }
    false
}

/// The first string value of `"key"` in a JSON text (enough for GitHub's
/// release info, without a JSON library).
fn json_string(json: &str, key: &str) -> Option<String> {
    let at = json.find(&format!("\"{key}\""))? + key.len() + 2;
    let rest = json[at..].trim_start().strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => out.push(chars.next()?),
            c => out.push(c),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(newer("1.10", "1.9"));
        assert!(newer("0.2", "0.1.0"));
        assert!(newer("1.0", "0.0.0"));
        assert!(!newer("0.1", "0.1.0"));
        assert!(!newer("0.0.9", "0.1.0"));
    }

    #[test]
    fn reads_github_release() {
        let body = r#"{"url":"x","tag_name": "v1.2","name":"Show Lock 1.2","assets":[{"name":"Show-Lock-Setup.exe"},{"name":"Show-Lock-windows.zip"}]}"#;
        let r = parse_latest(body, "1.1.0").unwrap().unwrap();
        assert_eq!(r.version, "1.2");
        assert_eq!(
            r.setup_url,
            "https://github.com/kingof9x/show-lock/releases/download/v1.2/Show-Lock-Setup.exe"
        );
        assert_eq!(parse_latest(body, "1.2.0").unwrap(), None);
        let no_setup = r#"{"tag_name":"v1.3","assets":[{"name":"Show-Lock-windows.zip"}]}"#;
        assert!(parse_latest(no_setup, "1.2").is_err());
        assert!(parse_latest("{}", "1.2").is_err());
    }
}
