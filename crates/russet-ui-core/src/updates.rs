//! Toggle-able automatic updates via GitHub Releases (`ForensicIntelligence/Russet`).
//!
//! Zero extra HTTP crate dependencies: uses the OS-native `curl` binary (built into macOS,
//! Windows 10/11, and Linux) so system TLS certificates and proxy settings are respected.

use std::cmp::Ordering;
#[cfg(target_os = "macos")]
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

pub const GITHUB_RELEASES_API: &str =
    "https://api.github.com/repos/ForensicIntelligence/Russet/releases?per_page=15";
pub const GITHUB_RELEASES_PAGE: &str = "https://github.com/ForensicIntelligence/Russet/releases";
pub const COMPILED_BUILD_NUMBER: u64 = 1113;

/// Returns the running bundle's numeric `CFBundleVersion` on macOS when packaged,
/// falling back to `COMPILED_BUILD_NUMBER` so `(semver, build_number)` comparisons always work.
pub fn installed_build_number() -> u64 {
    #[cfg(target_os = "macos")]
    {
        if let Ok(exe) = std::env::current_exe() {
            let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
            if let Some(contents) = exe.parent().and_then(|p| p.parent()) {
                let plist_path = contents.join("Info.plist");
                if let Ok(txt) = std::fs::read_to_string(&plist_path) {
                    if let Some(idx) = txt.find("<key>CFBundleVersion</key>") {
                        let tail = &txt[idx..];
                        if let Some(s0) = tail.find("<string>") {
                            let rest = &tail[s0 + 8..];
                            if let Some(s1) = rest.find("</string>") {
                                if let Ok(n) = rest[..s1].trim().parse::<u64>() {
                                    if n > 0 {
                                        return n;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    COMPILED_BUILD_NUMBER
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHubRelease {
    pub tag_name: String,
    pub version: String,
    pub build_number: Option<u64>,
    pub title: String,
    pub notes: String,
    pub prerelease: bool,
    pub html_url: String,
    pub asset_url: Option<String>,
    pub asset_name: Option<String>,
}

/// Extracts an optional numeric build identifier from a tag (`+1108`), title (`Build 1107`),
/// or release notes so same-semver builds are detected reliably.
pub fn parse_build_number(tag: &str, title: &str, notes: &str) -> Option<u64> {
    if let Some((_, suffix)) = tag.rsplit_once('+') {
        let digits: String = suffix.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(n) = digits.parse::<u64>() {
            if n > 0 {
                return Some(n);
            }
        }
    }
    for text in [title, notes] {
        let lower = text.to_ascii_lowercase();
        let bytes = lower.as_bytes();
        let needle = b"build";
        let mut i = 0;
        while i + needle.len() < bytes.len() {
            if &bytes[i..i + needle.len()] == needle {
                let mut j = i + needle.len();
                while j < bytes.len() && matches!(bytes[j], b' ' | b'#' | b':' | b'-') {
                    j += 1;
                }
                let start = j;
                while j < bytes.len() && bytes[j].is_ascii_digit() {
                    j += 1;
                }
                if j > start {
                    if let Ok(n) = lower[start..j].parse::<u64>() {
                        if n > 0 {
                            return Some(n);
                        }
                    }
                }
                i = j;
            } else {
                i += 1;
            }
        }
    }
    None
}

/// Compares `(semver, build_number)` pairs: SemVer wins first, then `build_number` breaks ties.
pub fn is_newer_release(
    cand_version: &str,
    cand_build: Option<u64>,
    installed_version: &str,
    installed_build: u64,
) -> bool {
    match compare_semver(cand_version, installed_version) {
        Ordering::Greater => true,
        Ordering::Less => false,
        Ordering::Equal => match cand_build {
            Some(cb) if installed_build > 0 => cb > installed_build,
            _ => false,
        },
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheckResult {
    UpToDate { installed: String },
    Available(GitHubRelease),
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallAction {
    /// macOS atomic `.app` swap script has been launched; the host app should terminate cleanly.
    Relaunching(String),
    /// Opened the GitHub Release page in the user's default browser.
    OpenedBrowser(String),
}

/// SemVer 2.0 comparison supporting prereleases (`1.0.0-rc4 < 1.0.0-rc5 < 1.0.0-rc10 < 1.0.0 < 1.0.1`).
pub fn compare_semver(lhs: &str, rhs: &str) -> Ordering {
    fn parse(raw: &str) -> (Vec<u64>, Option<&str>) {
        let trimmed = raw.trim();
        let stripped = trimmed
            .strip_prefix('v')
            .or_else(|| trimmed.strip_prefix('V'))
            .unwrap_or(trimmed);
        let (core, pre) = match stripped.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (stripped, None),
        };
        let nums = core
            .split('.')
            .map(|part| part.parse::<u64>().unwrap_or(0))
            .collect();
        (nums, pre)
    }

    fn compare_prerelease(a: &str, b: &str) -> Ordering {
        // Split into alpha/numeric chunks so rc9 < rc10 and alpha.2 < alpha.10.
        fn chunks(s: &str) -> Vec<(bool, &str)> {
            let mut out = Vec::new();
            let bytes = s.as_bytes();
            let mut i = 0;
            while i < bytes.len() {
                if bytes[i] == b'.' || bytes[i] == b'-' {
                    i += 1;
                    continue;
                }
                let is_num = bytes[i].is_ascii_digit();
                let start = i;
                while i < bytes.len()
                    && bytes[i] != b'.'
                    && bytes[i] != b'-'
                    && bytes[i].is_ascii_digit() == is_num
                {
                    i += 1;
                }
                out.push((is_num, &s[start..i]));
            }
            out
        }

        let ca = chunks(a);
        let cb = chunks(b);
        for ((na, sa), (nb, sb)) in ca.iter().zip(cb.iter()) {
            let ord = if *na && *nb {
                let va = sa.parse::<u64>().unwrap_or(0);
                let vb = sb.parse::<u64>().unwrap_or(0);
                va.cmp(&vb)
            } else {
                sa.to_ascii_lowercase().cmp(&sb.to_ascii_lowercase())
            };
            if ord != Ordering::Equal {
                return ord;
            }
        }
        ca.len().cmp(&cb.len())
    }

    let (a_nums, a_pre) = parse(lhs);
    let (b_nums, b_pre) = parse(rhs);
    let n = a_nums.len().max(b_nums.len());
    for i in 0..n {
        let a = *a_nums.get(i).unwrap_or(&0);
        let b = *b_nums.get(i).unwrap_or(&0);
        match a.cmp(&b) {
            Ordering::Equal => {}
            non_eq => return non_eq,
        }
    }
    match (a_pre, b_pre) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater, // GA > prerelease
        (Some(_), None) => Ordering::Less,    // prerelease < GA
        (Some(a), Some(b)) => compare_prerelease(a, b),
    }
}

fn select_platform_asset(
    assets: &[serde_json::Value],
    target_os: &str,
    target_arch: &str,
) -> Option<(String, String)> {
    let mut best: Option<(i32, String, String)> = None;
    for asset in assets {
        let Some(name) = asset.get("name").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(url) = asset.get("browser_download_url").and_then(|v| v.as_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        let score = match target_os {
            "macos" => {
                if lower.ends_with(".zip") && lower.contains("macos") && lower.contains("universal")
                {
                    100
                } else if lower.ends_with(".zip")
                    && lower.contains("macos")
                    && ((target_arch == "aarch64"
                        && (lower.contains("arm64") || lower.contains("aarch64")))
                        || (target_arch == "x86_64"
                            && (lower.contains("x64") || lower.contains("x86_64"))))
                {
                    95
                } else if lower.ends_with(".zip") && lower.contains("macos") {
                    85
                } else if lower.ends_with(".dmg") && lower.contains("macos") {
                    60
                } else {
                    0
                }
            }
            "windows" => {
                if (lower.ends_with(".exe") || lower.ends_with(".msi")) && lower.contains("windows")
                {
                    100
                } else if lower.ends_with(".zip") && lower.contains("windows") {
                    80
                } else {
                    0
                }
            }
            "linux" => {
                if lower.ends_with(".appimage") {
                    100
                } else if lower.ends_with(".deb") {
                    90
                } else if lower.ends_with(".tar.gz") && lower.contains("linux") {
                    80
                } else {
                    0
                }
            }
            _ => 0,
        };
        if score > 0 && best.as_ref().is_none_or(|(b, _, _)| score > *b) {
            best = Some((score, name.to_string(), url.to_string()));
        }
    }
    best.map(|(_, name, url)| (name, url))
}

/// Parses a GitHub Releases API JSON array and returns the newest release greater than `installed_version`.
pub fn parse_latest_github_release(
    json: &str,
    installed_version: &str,
    include_prereleases: bool,
) -> Result<Option<GitHubRelease>, String> {
    parse_latest_github_release_for(
        json,
        installed_version,
        include_prereleases,
        std::env::consts::OS,
        std::env::consts::ARCH,
    )
}

pub fn parse_latest_github_release_for(
    json: &str,
    installed_version: &str,
    include_prereleases: bool,
    target_os: &str,
    target_arch: &str,
) -> Result<Option<GitHubRelease>, String> {
    parse_latest_github_release_with_build(
        json,
        installed_version,
        0,
        include_prereleases,
        target_os,
        target_arch,
    )
}

pub fn parse_latest_github_release_with_build(
    json: &str,
    installed_version: &str,
    installed_build: u64,
    include_prereleases: bool,
    target_os: &str,
    target_arch: &str,
) -> Result<Option<GitHubRelease>, String> {
    let items: Vec<serde_json::Value> =
        serde_json::from_str(json).map_err(|e| format!("Invalid GitHub Releases JSON: {e}"))?;

    let mut best: Option<GitHubRelease> = None;
    for item in &items {
        if item.get("draft").and_then(|v| v.as_bool()).unwrap_or(false) {
            continue;
        }
        let prerelease = item
            .get("prerelease")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if prerelease && !include_prereleases {
            continue;
        }
        let Some(tag) = item.get("tag_name").and_then(|v| v.as_str()) else {
            continue;
        };
        if tag.is_empty() {
            continue;
        }
        let Some(html_url) = item.get("html_url").and_then(|v| v.as_str()) else {
            continue;
        };
        let stripped = tag
            .strip_prefix('v')
            .or_else(|| tag.strip_prefix('V'))
            .unwrap_or(tag);
        let version = stripped
            .split_once('+')
            .map(|(v, _)| v)
            .unwrap_or(stripped)
            .to_string();
        let title = item
            .get("name")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(tag)
            .to_string();
        let notes = item
            .get("body")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let build_number = parse_build_number(tag, &title, &notes);
        if !is_newer_release(&version, build_number, installed_version, installed_build) {
            continue;
        }
        let assets = item
            .get("assets")
            .and_then(|v| v.as_array())
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let (asset_name, asset_url) = match select_platform_asset(assets, target_os, target_arch) {
            Some((n, u)) => (Some(n), Some(u)),
            None => (None, None),
        };
        let candidate = GitHubRelease {
            tag_name: tag.to_string(),
            version,
            build_number,
            title,
            notes,
            prerelease,
            html_url: html_url.to_string(),
            asset_url,
            asset_name,
        };
        let is_newer = best.as_ref().is_none_or(|cur| {
            is_newer_release(
                &candidate.version,
                candidate.build_number,
                &cur.version,
                cur.build_number.unwrap_or(0),
            )
        });
        if is_newer {
            best = Some(candidate);
        }
    }
    Ok(best)
}

/// Queries GitHub Releases synchronously using the OS `curl` binary. Call from a background thread.
pub fn check_github_releases(
    installed_version: &str,
    include_prereleases: bool,
) -> UpdateCheckResult {
    let ua = format!("Russet/{installed_version}");
    let output = Command::new("curl")
        .args([
            "-fsSL",
            "--max-time",
            "12",
            "-H",
            "Accept: application/vnd.github+json",
            "-H",
            &format!("User-Agent: {ua}"),
            GITHUB_RELEASES_API,
        ])
        .output();

    let out = match output {
        Ok(o) => o,
        Err(e) => return UpdateCheckResult::Error(format!("Could not invoke curl: {e}")),
    };
    if !out.status.success() {
        return UpdateCheckResult::Error(
            "Could not reach GitHub Releases. Check your network connection and try again."
                .to_string(),
        );
    }
    let body = String::from_utf8_lossy(&out.stdout);
    match parse_latest_github_release_with_build(
        &body,
        installed_version,
        installed_build_number(),
        include_prereleases,
        std::env::consts::OS,
        std::env::consts::ARCH,
    ) {
        Ok(Some(release)) => UpdateCheckResult::Available(release),
        Ok(None) => UpdateCheckResult::UpToDate {
            installed: installed_version.to_string(),
        },
        Err(e) => UpdateCheckResult::Error(e),
    }
}

/// Returns the enclosing writable `.app` bundle path when running packaged on macOS.
pub fn can_self_replace_macos_bundle() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let exe = std::env::current_exe().ok()?;
        let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
        // Expected: .../Russet.app/Contents/MacOS/russet-app
        let macos_dir = exe.parent()?;
        let contents_dir = macos_dir.parent()?;
        let app_bundle = contents_dir.parent()?;
        if app_bundle.extension().and_then(|e| e.to_str()) != Some("app") {
            return None;
        }
        let parent = app_bundle.parent()?;
        // Verify parent directory is writable by testing metadata/probe
        let probe = parent.join(format!(".russet-update-probe-{}", std::process::id()));
        if std::fs::File::create(&probe).is_ok() {
            let _ = std::fs::remove_file(&probe);
            return Some(app_bundle.to_path_buf());
        }
        None
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

/// Opens a URL in the user's default system browser.
pub fn open_url_in_browser(url: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let status = Command::new("/usr/bin/open").arg(url).status();
    #[cfg(target_os = "windows")]
    let status = Command::new("cmd").args(["/C", "start", "", url]).status();
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    let status = Command::new("xdg-open").arg(url).status();

    match status {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(format!("Browser launcher exited with {s}")),
        Err(e) => Err(format!("Could not open browser: {e}")),
    }
}

#[cfg(target_os = "macos")]
fn find_app_bundle(dir: &Path, expected_name: &str) -> Option<PathBuf> {
    let direct = dir.join(expected_name);
    if direct.exists() {
        return Some(direct);
    }
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.file_name().and_then(|n| n.to_str()) == Some(expected_name) {
            return Some(p);
        }
        if p.is_dir() && p.extension().and_then(|e| e.to_str()) != Some("app") {
            if let Some(found) = find_app_bundle(&p, expected_name) {
                return Some(found);
            }
        }
    }
    None
}

/// Downloads, verifies, and atomically installs a GitHub Release on macOS `.app` bundles,
/// or opens the GitHub Release page on Windows/Linux/non-bundle builds.
pub fn install_release_update(release: &GitHubRelease) -> Result<InstallAction, String> {
    #[cfg(target_os = "macos")]
    {
        if let (Some(dest_app), Some(asset_url)) = (
            can_self_replace_macos_bundle(),
            release.asset_url.as_deref(),
        ) {
            if asset_url.to_ascii_lowercase().ends_with(".zip") {
                let pid = std::process::id();
                let stage_dir = PathBuf::from(format!("/private/tmp/russet-update-{pid}"));
                let _ = std::fs::remove_dir_all(&stage_dir);
                std::fs::create_dir_all(&stage_dir)
                    .map_err(|e| format!("Could not create staging directory: {e}"))?;

                let zip_path = stage_dir.join("update.zip");
                let dl = Command::new("curl")
                    .args([
                        "-fL",
                        "--max-time",
                        "180",
                        "-H",
                        "User-Agent: Russet-Updater",
                        "-o",
                        &zip_path.to_string_lossy(),
                        asset_url,
                    ])
                    .status()
                    .map_err(|e| format!("Download failed: {e}"))?;
                if !dl.success() {
                    return Err("Failed to download update archive from GitHub.".to_string());
                }

                let extract_dir = stage_dir.join("extracted");
                std::fs::create_dir_all(&extract_dir)
                    .map_err(|e| format!("Could not create extraction directory: {e}"))?;
                let unzip = Command::new("/usr/bin/ditto")
                    .args([
                        "-xk",
                        &zip_path.to_string_lossy(),
                        &extract_dir.to_string_lossy(),
                    ])
                    .status()
                    .map_err(|e| format!("Failed to unpack archive: {e}"))?;
                if !unzip.success() {
                    return Err("Failed to unpack downloaded update archive.".to_string());
                }

                let new_app = find_app_bundle(&extract_dir, "Russet.app").ok_or_else(|| {
                    "No Russet.app bundle found inside release archive.".to_string()
                })?;

                let verify = Command::new("/usr/bin/codesign")
                    .args(["--verify", "--deep", "--strict", &new_app.to_string_lossy()])
                    .status()
                    .map_err(|e| format!("Code signature check failed to run: {e}"))?;
                if !verify.success() {
                    return Err("Downloaded Russet.app failed signature verification.".to_string());
                }

                let esc = |p: &Path| p.to_string_lossy().replace('"', "\\\"");
                let script_path = stage_dir.join("apply_update.sh");
                let script = format!(
                    "#!/bin/sh\n\
                     PID={pid}\n\
                     DEST=\"{dest}\"\n\
                     SRC=\"{src}\"\n\
                     STAGE=\"{stage}\"\n\
                     BACKUP=\"${{DEST}}.update-backup\"\n\
                     while kill -0 \"$PID\" 2>/dev/null; do sleep 0.2; done\n\
                     rm -rf \"$BACKUP\"\n\
                     if mv \"$DEST\" \"$BACKUP\"; then\n\
                       if /usr/bin/ditto \"$SRC\" \"$DEST\"; then\n\
                         /usr/bin/xattr -dr com.apple.quarantine \"$DEST\" >/dev/null 2>&1 || true\n\
                         rm -rf \"$BACKUP\"\n\
                         /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f \"$DEST\" >/dev/null 2>&1 || true\n\
                         /usr/bin/open -n \"$DEST\"\n\
                       else\n\
                         rm -rf \"$DEST\"\n\
                         mv \"$BACKUP\" \"$DEST\"\n\
                       fi\n\
                     fi\n\
                     rm -rf \"$STAGE\"\n",
                    dest = esc(&dest_app),
                    src = esc(&new_app),
                    stage = esc(&stage_dir),
                );
                std::fs::write(&script_path, script)
                    .map_err(|e| format!("Could not write updater script: {e}"))?;
                let _ = Command::new("/bin/chmod")
                    .args(["755", &script_path.to_string_lossy()])
                    .status();
                let _ = Command::new("/bin/sh")
                    .args([
                        "-c",
                        "nohup /bin/sh \"$1\" </dev/null >/dev/null 2>&1 &",
                        "_",
                        &script_path.to_string_lossy(),
                    ])
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status()
                    .map_err(|e| format!("Could not launch updater script: {e}"))?;
                return Ok(InstallAction::Relaunching(release.tag_name.clone()));
            }
        }
    }

    open_url_in_browser(&release.html_url)?;
    Ok(InstallAction::OpenedBrowser(release.html_url.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_ordering_handles_rc_and_ga() {
        assert_eq!(compare_semver("1.0.0-rc4", "1.0.0-rc5"), Ordering::Less);
        assert_eq!(compare_semver("1.0.0-rc9", "1.0.0-rc10"), Ordering::Less);
        assert_eq!(compare_semver("1.0.0-rc5", "1.0.0"), Ordering::Less);
        assert_eq!(compare_semver("1.0.0", "1.0.1"), Ordering::Less);
        assert_eq!(compare_semver("v1.0.0-rc4", "1.0.0-rc4"), Ordering::Equal);
        assert_eq!(compare_semver("1.0.0", "1.0.0-rc9"), Ordering::Greater);
    }

    #[test]
    fn github_releases_parsing_respects_prerelease_toggle_and_platform_assets() {
        let json = r#"[
          {
            "tag_name": "v1.0.0-rc5",
            "name": "Russet v1.0.0-rc5",
            "body": "RC5 improvements",
            "draft": false,
            "prerelease": true,
            "html_url": "https://github.com/ForensicIntelligence/Russet/releases/tag/v1.0.0-rc5",
            "assets": [
              {"name": "Russet-1.0.0-rc5-macos-arm64.app.zip", "browser_download_url": "https://example.com/mac-arm64.zip"},
              {"name": "Russet-1.0.0-rc5-macos-universal.app.zip", "browser_download_url": "https://example.com/mac-univ.zip"},
              {"name": "Russet-1.0.0-rc5-windows-x64-setup.exe", "browser_download_url": "https://example.com/win.exe"},
              {"name": "Russet-1.0.0-rc5-linux-x64.AppImage", "browser_download_url": "https://example.com/linux.AppImage"}
            ]
          },
          {
            "tag_name": "v2.0.0",
            "name": "Draft Release",
            "body": "",
            "draft": true,
            "prerelease": false,
            "html_url": "https://github.com/ForensicIntelligence/Russet/releases/tag/v2.0.0",
            "assets": []
          }
        ]"#;

        let mac = parse_latest_github_release_for(json, "1.0.0-rc4", true, "macos", "aarch64")
            .unwrap()
            .expect("RC5 should be detected when prereleases enabled");
        assert_eq!(mac.tag_name, "v1.0.0-rc5");
        assert_eq!(
            mac.asset_name.as_deref(),
            Some("Russet-1.0.0-rc5-macos-universal.app.zip")
        );

        let win = parse_latest_github_release_for(json, "1.0.0-rc4", true, "windows", "x86_64")
            .unwrap()
            .unwrap();
        assert_eq!(
            win.asset_name.as_deref(),
            Some("Russet-1.0.0-rc5-windows-x64-setup.exe")
        );

        let linux = parse_latest_github_release_for(json, "1.0.0-rc4", true, "linux", "x86_64")
            .unwrap()
            .unwrap();
        assert_eq!(
            linux.asset_name.as_deref(),
            Some("Russet-1.0.0-rc5-linux-x64.AppImage")
        );

        let stable_only =
            parse_latest_github_release_for(json, "1.0.0-rc4", false, "macos", "aarch64").unwrap();
        assert!(stable_only.is_none());

        let up_to_date =
            parse_latest_github_release_for(json, "1.0.0-rc5", true, "macos", "aarch64").unwrap();
        assert!(up_to_date.is_none());

        // Same SemVer with newer Build number (e.g. Build 1100 -> Build 1107) MUST be detected!
        let same_semver_json = r#"[
            {
                "tag_name": "v1.0.0",
                "name": "Russet v1.0.0 (Build 1107)",
                "body": "GA release",
                "draft": false,
                "prerelease": false,
                "html_url": "https://github.com/ForensicIntelligence/Russet/releases/tag/v1.0.0",
                "assets": [
                    { "name": "Russet-v1.0.0-macos-universal.app.zip", "browser_download_url": "https://example.com/u.zip" }
                ]
            }
        ]"#;
        let newer_build = parse_latest_github_release_with_build(
            same_semver_json,
            "1.0.0",
            1100,
            true,
            "macos",
            "aarch64",
        )
        .unwrap()
        .expect("Build 1107 must be detected from installed Build 1100");
        assert_eq!(newer_build.build_number, Some(1107));
        let same_build = parse_latest_github_release_with_build(
            same_semver_json,
            "1.0.0",
            1107,
            true,
            "macos",
            "aarch64",
        )
        .unwrap();
        assert!(same_build.is_none());
    }

    #[test]
    fn menu_prefs_update_toggles_default_and_roundtrip() {
        use crate::theme::MenuBarPrefs;

        let legacy_json = r#"{"show_global_menu":true,"show_in_app_menu":false}"#;
        let legacy: MenuBarPrefs = serde_json::from_str(legacy_json).unwrap();
        assert!(legacy.auto_check_updates);
        assert!(!legacy.auto_install_updates);
        assert!(legacy.include_prereleases);

        let mut custom = legacy;
        custom.auto_check_updates = false;
        custom.auto_install_updates = true;
        custom.include_prereleases = false;
        let roundtrip: MenuBarPrefs =
            serde_json::from_str(&serde_json::to_string(&custom).unwrap()).unwrap();
        assert!(!roundtrip.auto_check_updates);
        assert!(roundtrip.auto_install_updates);
        assert!(!roundtrip.include_prereleases);
    }
}
