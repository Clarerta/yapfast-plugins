//! Updates the portable Windows build from this fork's GitHub releases.
//!
//! At start, in the background, a release build asks GitHub for the newest
//! published release of `Clarerta/yapfast-plugins`. When its tag is newer than this build's
//! version, the release's `yapfast.exe` is downloaded to the temporary folder
//! and checked against the release's `SHA256SUMS.txt` while the window shows
//! the progress. Then, without asking, a helper copy of this program is started;
//! it waits for this process to exit, swaps the executable (keeping the previous
//! one beside it), and starts the new version. If the new version exits right
//! away, the helper puts the previous one back and starts it with update checks
//! skipped. The old file is removed after the next start has stayed up.

use std::{
    ffi::OsString,
    fs::{File, OpenOptions},
    io::{Read as _, Write as _},
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    time::Duration,
};

use serde::Deserialize;
use sha2::{Digest, Sha256};
use yapfast_core::runtime::BackgroundRuntime;

use crate::{
    build_info::{self, Channel},
    update::{self, Version},
};

/// The newest published release of the fork's repository.
const LATEST: &str = "https://api.github.com/repos/Clarerta/yapfast-plugins/releases/latest";

/// The release asset holding the program, and the sums it is checked against.
const EXE_ASSET: &str = "yapfast.exe";
const SUMS_ASSET: &str = "SHA256SUMS.txt";

/// The argument that makes this program the helper that swaps the executable.
pub const HELPER_ARGUMENT: &str = "--plugins-update-helper";

/// Set by the helper when it starts a restored previous version, so that it
/// doesn't immediately try the same update again.
const RESTORED_ENV: &str = "YAPFAST_PLUGINS_UPDATE_RESTORED";

/// How long the restart notice stays on screen before Yapfast exits.
const RESTART_NOTICE: Duration = Duration::from_secs(4);

/// How long the "already up to date" notice stays on screen.
const CURRENT_NOTICE: Duration = Duration::from_secs(5);

/// Runs one update check at a time, so a manual one asked for while the
/// startup one runs waits for it and then looks itself.
static CHECK: Mutex<()> = Mutex::new(());

/// How long the helper waits for the old process to exit.
const EXIT_TIMEOUT_MS: u32 = 60_000;

/// How long the helper lets the new version run before deciding it started.
const STARTUP_GRACE: Duration = Duration::from_secs(8);

/// How long the new version stays up before the previous file is removed.
const OLD_CLEANUP_DELAY: Duration = Duration::from_secs(60);

#[derive(Deserialize)]
struct Latest {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

/// A newer published release, with the two assets needed to install it.
struct Available {
    tag: String,
    exe_url: String,
    sums_url: String,
}

/// Starts the background check when this is a release build and the person
/// didn't ask for the preview. The task never keeps the window from opening.
pub fn spawn(runtime: Arc<BackgroundRuntime>, arguments: Vec<String>) {
    if build_info::current().channel() == Channel::Development {
        tracing::debug!("development build: skipping plugins update check");
        return;
    }
    if std::env::var_os(RESTORED_ENV).is_some() {
        tracing::info!("the previous version was restored; skipping plugins update check");
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("yapfast-plugins-update".into())
        .spawn(move || {
            {
                let _running = CHECK
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Err(error) = runtime.block_on(run(&arguments, false)) {
                    tracing::info!(%error, "plugins update check found nothing to install");
                }
            }
            cleanup_old();
        });
    if let Err(error) = spawned {
        tracing::warn!(%error, "could not start the plugins update check");
    }
}

/// Checks now because the person asked from the tray menu, showing the
/// progress and the result in the window. A newer release installs and
/// restarts as the startup check does.
pub fn check_now(runtime: Arc<BackgroundRuntime>, arguments: Vec<String>) {
    if build_info::current().channel() == Channel::Development {
        yapfast_iced::show_plugins_update(yapfast_iced::PluginsStatus::CheckFailed {
            message: "сборка для разработки не обновляется".into(),
        });
        return;
    }
    yapfast_iced::show_plugins_update(yapfast_iced::PluginsStatus::Checking);
    let spawned = std::thread::Builder::new()
        .name("yapfast-plugins-update".into())
        .spawn(move || {
            let _running = CHECK
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Err(error) = runtime.block_on(run(&arguments, true)) {
                tracing::info!(%error, "plugins update check failed");
            }
        });
    if let Err(error) = spawned {
        let message = format!("could not start the updater: {error}");
        yapfast_iced::show_plugins_update(yapfast_iced::PluginsStatus::CheckFailed { message });
    }
}

/// A failed check: a manual one says so in the window; a startup one only
/// logs it.
fn check_failed(manual: bool, error: String) -> String {
    if manual {
        yapfast_iced::show_plugins_update(yapfast_iced::PluginsStatus::CheckFailed {
            message: error.clone(),
        });
    }
    error
}

/// A failed installation, shown in the window for both kinds of check.
fn install_failed(error: String) -> String {
    yapfast_iced::show_plugins_update(yapfast_iced::PluginsStatus::Failed {
        message: error.clone(),
    });
    error
}

/// Asks GitHub, downloads and checks a newer release, then installs it.
async fn run(arguments: &[String], manual: bool) -> Result<(), String> {
    let build = build_info::current();
    let current_text = build.version();
    let Some(current) = Version::parse(current_text) else {
        let error = "this build's version isn't a version".to_owned();
        return Err(check_failed(manual, error));
    };
    let client = update::client().map_err(|error| check_failed(manual, error))?;
    let latest = fetch_latest(&client)
        .await
        .map_err(|error| check_failed(manual, error))?;
    let available = match newer_release(latest, &current) {
        Ok(Some(available)) => available,
        Ok(None) => {
            if manual {
                yapfast_iced::show_plugins_update_for(
                    yapfast_iced::PluginsStatus::Current,
                    CURRENT_NOTICE,
                );
            }
            return Ok(());
        }
        Err(error) => return Err(check_failed(manual, error)),
    };
    let program = std::env::current_exe().map_err(|error| install_failed(error.to_string()))?;
    let folder = program
        .parent()
        .ok_or_else(|| install_failed("Yapfast has no folder".into()))?;
    if !writable(folder) {
        return Err(install_failed(format!(
            "Yapfast can't write to {}",
            folder.display()
        )));
    }
    yapfast_iced::show_plugins_update(yapfast_iced::PluginsStatus::Downloading {
        tag: available.tag.clone(),
    });
    let new_exe = prepare(&client, &available).await.map_err(install_failed)?;
    yapfast_iced::show_plugins_update(yapfast_iced::PluginsStatus::Restarting {
        tag: available.tag,
    });
    // Let the window show the notice before this process ends.
    std::thread::sleep(RESTART_NOTICE);
    let mut command = Command::new(&program);
    command
        .arg(HELPER_ARGUMENT)
        .arg(std::process::id().to_string())
        .arg(&new_exe)
        .arg(&program)
        .args(arguments);
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    match command.spawn() {
        Ok(_) => std::process::exit(0),
        Err(error) => Err(install_failed(format!(
            "could not start the updater: {error}"
        ))),
    }
}

/// Fetches the release's checksums and gets the verified executable, from the
/// cache if it is already there.
async fn prepare(client: &reqwest::Client, available: &Available) -> Result<PathBuf, String> {
    let sums = fetch_sums(client, &available.sums_url).await?;
    let expected = sum_for(&sums, EXE_ASSET)
        .ok_or_else(|| format!("{SUMS_ASSET} has no sum for {EXE_ASSET}"))?;
    cached_or_download(client, available, &expected).await
}

/// The helper: `yapfast --plugins-update-helper PID NEW_EXE TARGET [ARGUMENTS...]`.
/// It waits for `PID`, moves `TARGET` aside, copies `NEW_EXE` into its place,
/// starts it with `ARGUMENTS`, and restores the old file if it exits right away.
pub fn helper() -> anyhow::Result<()> {
    let mut arguments = std::env::args_os().skip(2);
    let pid = arguments
        .next()
        .and_then(|value| value.to_str().and_then(|text| text.parse::<u32>().ok()));
    let new_exe = arguments.next().map(PathBuf::from);
    let target = arguments.next().map(PathBuf::from);
    let relaunch: Vec<OsString> = arguments.collect();
    let result = match (pid, new_exe, target) {
        (Some(pid), Some(new_exe), Some(target)) => swap(pid, &new_exe, &target, &relaunch),
        _ => Err("the helper was started with missing arguments".into()),
    };
    if let Err(error) = result {
        log_helper(&error);
    }
    Ok(())
}

fn swap(pid: u32, new_exe: &Path, target: &Path, relaunch: &[OsString]) -> Result<(), String> {
    wait_for_exit(pid)?;
    let old = old_path(target);
    if old.is_file() {
        std::fs::remove_file(&old)
            .map_err(|error| format!("could not remove {}: {error}", old.display()))?;
    }
    std::fs::rename(target, &old)
        .map_err(|error| format!("could not move {} aside: {error}", target.display()))?;
    if let Err(error) = std::fs::copy(new_exe, target) {
        let _ = std::fs::rename(&old, target);
        let _ = start(target, relaunch, true);
        return Err(format!(
            "could not put the new yapfast.exe in place: {error}"
        ));
    }
    let _ = std::fs::remove_file(new_exe);
    let mut child = match start(target, relaunch, false) {
        Ok(child) => child,
        Err(error) => {
            let _ = std::fs::remove_file(target);
            let _ = std::fs::rename(&old, target);
            let _ = start(target, relaunch, true);
            return Err(format!("could not start the new Yapfast: {error}"));
        }
    };
    std::thread::sleep(STARTUP_GRACE);
    match child.try_wait() {
        Ok(None) => Ok(()),
        Ok(Some(status)) => {
            let _ = std::fs::remove_file(target);
            if let Err(error) = std::fs::rename(&old, target) {
                return Err(format!(
                    "the new Yapfast exited ({status}) and the previous one couldn't be restored: {error}"
                ));
            }
            let _ = start(target, relaunch, true);
            Err(format!(
                "the new Yapfast exited right away ({status}); restored the previous version"
            ))
        }
        Err(error) => Err(format!(
            "could not tell whether the new Yapfast is running: {error}"
        )),
    }
}

fn start(
    program: &Path,
    arguments: &[OsString],
    restored: bool,
) -> std::io::Result<std::process::Child> {
    let mut command = Command::new(program);
    command.args(arguments);
    if restored {
        command.env(RESTORED_ENV, "1");
    } else {
        command.env_remove(RESTORED_ENV);
    }
    command.spawn()
}

/// Waits for the process with `pid` to end, for at most [`EXIT_TIMEOUT_MS`].
fn wait_for_exit(pid: u32) -> Result<(), String> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    };
    // SAFETY: opens the process with only the right to wait on it; the handle
    // is closed before returning.
    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if handle.is_null() {
        // The process is already gone (or isn't ours to wait on).
        return Ok(());
    }
    // SAFETY: `handle` is a valid process handle from OpenProcess.
    let waited = unsafe { WaitForSingleObject(handle, EXIT_TIMEOUT_MS) };
    // SAFETY: `handle` is valid and closed exactly once.
    unsafe { CloseHandle(handle) };
    match waited {
        WAIT_OBJECT_0 => Ok(()),
        WAIT_TIMEOUT => Err("the running Yapfast didn't exit in time".into()),
        other => Err(format!("waiting for the running Yapfast failed ({other})")),
    }
}

fn old_path(program: &Path) -> PathBuf {
    let stem = program
        .file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.is_empty())
        .unwrap_or("yapfast");
    program.with_file_name(format!("{stem}.old.exe"))
}

/// Removes the previous version once the new one has stayed up for a while.
fn cleanup_old() {
    std::thread::sleep(OLD_CLEANUP_DELAY);
    if let Ok(program) = std::env::current_exe() {
        let _ = std::fs::remove_file(old_path(&program));
    }
}

fn log_helper(message: &str) {
    let path = std::env::temp_dir().join("yapfast-update-helper.log");
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{message}");
    }
}

async fn fetch_latest(client: &reqwest::Client) -> Result<Latest, String> {
    let response = client
        .get(LATEST)
        .header("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .and_then(|response| response.error_for_status())
        .map_err(|error| error.without_url().to_string())?;
    let body = response.bytes().await.map_err(|error| error.to_string())?;
    serde_json::from_slice(&body).map_err(|error| error.to_string())
}

/// A newer stable release, or `None` when there is nothing newer to install.
fn newer_release(latest: Latest, current: &Version) -> Result<Option<Available>, String> {
    if latest.draft || latest.prerelease {
        return Ok(None);
    }
    let Some(version) = Version::parse(&latest.tag_name) else {
        return Err(format!("release tag {:?} isn't a version", latest.tag_name));
    };
    if version <= *current {
        return Ok(None);
    }
    let url = |name: &str| {
        latest
            .assets
            .iter()
            .find(|asset| asset.name == name)
            .map(|asset| asset.browser_download_url.clone())
    };
    let exe_url =
        url(EXE_ASSET).ok_or_else(|| format!("release {} has no {EXE_ASSET}", latest.tag_name))?;
    let sums_url = url(SUMS_ASSET)
        .ok_or_else(|| format!("release {} has no {SUMS_ASSET}", latest.tag_name))?;
    if !exe_url.starts_with("https://") || !sums_url.starts_with("https://") {
        return Err("release assets aren't HTTPS".into());
    }
    Ok(Some(Available {
        tag: latest.tag_name,
        exe_url,
        sums_url,
    }))
}

async fn fetch_sums(client: &reqwest::Client, url: &str) -> Result<String, String> {
    let response = client
        .get(url)
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .and_then(|response| response.error_for_status())
        .map_err(|error| error.without_url().to_string())?;
    response.text().await.map_err(|error| error.to_string())
}

/// The lower-case SHA-256 `sums` gives for `name`, as `sha256sum` writes it:
/// `HASH  *NAME` or `HASH  NAME`.
fn sum_for(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let file = parts.next()?;
        let file = file.strip_prefix('*').unwrap_or(file);
        (file == name && hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .then(|| hash.to_ascii_lowercase())
    })
}

fn cache_folder(tag: &str) -> PathBuf {
    let safe: String = tag
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_') {
                character
            } else {
                '_'
            }
        })
        .collect();
    std::env::temp_dir()
        .join("yapfast-plugins-update")
        .join(safe)
}

async fn cached_or_download(
    client: &reqwest::Client,
    available: &Available,
    expected: &str,
) -> Result<PathBuf, String> {
    let folder = cache_folder(&available.tag);
    std::fs::create_dir_all(&folder)
        .map_err(|error| format!("could not make {}: {error}", folder.display()))?;
    let destination = folder.join(EXE_ASSET);
    if destination.is_file() && hash_file(&destination).is_ok_and(|hash| hash == expected) {
        return Ok(destination);
    }
    let part = folder.join("yapfast.exe.part");
    let _ = std::fs::remove_file(&part);
    let mut response = client
        .get(&available.exe_url)
        .header("Accept", "application/octet-stream")
        .timeout(Duration::from_secs(1800))
        .send()
        .await
        .and_then(|response| response.error_for_status())
        .map_err(|error| error.without_url().to_string())?;
    let mut file = File::create(&part)
        .map_err(|error| format!("could not make {}: {error}", part.display()))?;
    let mut hasher = Sha256::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| error.without_url().to_string())?
    {
        hasher.update(&chunk);
        file.write_all(&chunk)
            .map_err(|error| format!("could not write {}: {error}", part.display()))?;
    }
    file.sync_all()
        .map_err(|error| format!("could not save {}: {error}", part.display()))?;
    drop(file);
    let actual = hex(&hasher.finalize());
    if actual != expected {
        let _ = std::fs::remove_file(&part);
        return Err(format!(
            "the downloaded yapfast.exe has SHA-256 {actual}, not {expected}"
        ));
    }
    let _ = std::fs::remove_file(&destination);
    std::fs::rename(&part, &destination)
        .map_err(|error| format!("could not save {}: {error}", destination.display()))?;
    Ok(destination)
}

fn hash_file(path: &Path) -> std::io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex(&hasher.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(DIGITS[usize::from(byte >> 4)] as char);
        out.push(DIGITS[usize::from(byte & 0x0f)] as char);
    }
    out
}

fn writable(folder: &Path) -> bool {
    tempfile::Builder::new()
        .prefix(".yapfast-write-test")
        .tempfile_in(folder)
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    fn latest(tag: &str) -> Latest {
        Latest {
            tag_name: tag.into(),
            draft: false,
            prerelease: false,
            assets: vec![
                Asset {
                    name: EXE_ASSET.into(),
                    browser_download_url: "https://github.com/example/yapfast.exe".into(),
                },
                Asset {
                    name: SUMS_ASSET.into(),
                    browser_download_url: "https://github.com/example/SHA256SUMS.txt".into(),
                },
            ],
        }
    }

    #[test]
    fn a_newer_tag_offers_its_assets_and_an_older_or_draft_is_ignored() {
        assert!(
            newer_release(latest("v0.5.2"), &version("0.5.1"))
                .unwrap()
                .is_some()
        );
        assert!(
            newer_release(latest("v0.5.1"), &version("0.5.1"))
                .unwrap()
                .is_none()
        );
        assert!(
            newer_release(latest("v0.5.0"), &version("0.5.1"))
                .unwrap()
                .is_none()
        );
        let mut draft = latest("v0.5.2");
        draft.draft = true;
        assert!(newer_release(draft, &version("0.5.1")).unwrap().is_none());
        let mut prerelease = latest("v0.5.2");
        prerelease.prerelease = true;
        assert!(
            newer_release(prerelease, &version("0.5.1"))
                .unwrap()
                .is_none()
        );
        let mut missing = latest("v0.5.2");
        missing.assets.retain(|asset| asset.name != EXE_ASSET);
        assert!(newer_release(missing, &version("0.5.1")).is_err());
    }

    #[test]
    fn the_sum_is_read_from_sha256sum_output() {
        let hash = "a".repeat(64);
        let sums = format!("{hash}  *yapfast.exe\n{}  other.exe\n", "b".repeat(64));
        assert_eq!(sum_for(&sums, "yapfast.exe"), Some(hash.clone()));
        assert_eq!(
            sum_for(
                &format!("{}  yapfast.exe\n", hash.to_uppercase()),
                "yapfast.exe"
            ),
            Some(hash.clone())
        );
        assert_eq!(sum_for(&sums, "missing.exe"), None);
        assert_eq!(sum_for("nothex  *yapfast.exe\n", "yapfast.exe"), None);
    }

    #[test]
    fn the_old_file_sits_beside_the_program() {
        assert_eq!(
            old_path(Path::new(r"C:\Yapfast\yapfast.exe")),
            PathBuf::from(r"C:\Yapfast\yapfast.old.exe")
        );
    }
}
