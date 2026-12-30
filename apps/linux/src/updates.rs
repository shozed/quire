//! New versions of Quire. They are looked for among the releases on GitHub, and one for Linux is taken only
//! if it is signed with the key of Quire.
//!
//! One that is a package goes to the system to install, which asks for a password. Any other goes where this
//! one is, for the next time. `curl` fetches them. A build that is being worked on does without updates.

use std::cmp::Reverse;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};
use std::{env, fs, io, thread};

use ed25519_dalek::{Signature, VerifyingKey};
use gpui::{App, AsyncApp, Global};
use serde_json::Value as Json;

use crate::ask::{self, Trouble};
use crate::{linux, prefs};

const RELEASES: &str = "https://api.github.com/repos/shozed/quire/releases?per_page=50";
/// The public half of the key, in Base64. The other is only where Quire is released.
const KEY: &str = include_str!("../../../scripts/update-key.pub");
/// What the files for this kind of computer are called in a release. The signature of each is beside it.
const FILE: &str = if cfg!(target_arch = "aarch64") {
    "quire-linux-arm64"
} else {
    "quire-linux-x64"
};
const SIGNATURE: &str = ".sig";
const OWN: &str = env!("CARGO_PKG_VERSION");
/// Of this Quire, as people see it.
pub const VERSION: &str = quire_core::version_shown(env!("CARGO_PKG_VERSION"));

/// Before the first look, while there is enough to do.
const SOON: Duration = Duration::from_secs(15);
/// The same if it is to be done each time Quire is opened.
const AT_ONCE: Duration = Duration::from_secs(2);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// How often to see whether a day has gone by.
const HOUR: Duration = Duration::from_secs(60 * 60);
/// Has when the last look was.
const LAST: &str = "last-update-look";
/// Tells a Quire that comes after another which one to wait for.
const AFTER: &str = "--after=";

/// Where to look, and what the signature is checked with.
#[derive(Clone, Debug)]
struct Source {
    feed: String,
    key: String,
}

impl Source {
    /// A build that is being worked on can be told of another, to try this out.
    fn own() -> Option<Self> {
        if cfg!(debug_assertions) {
            return Some(Self {
                feed: env::var("QUIRE_FEED").ok()?,
                key: env::var("QUIRE_KEY").ok()?,
            });
        }
        Some(Self {
            feed: RELEASES.into(),
            key: KEY.into(),
        })
    }
}

/// How this Quire came to be here, and so how another one does.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Rpm,
    Pacman,
    /// Of Debian, Ubuntu and those made from them.
    Deb,
    /// Only the program, in a folder of the person.
    Alone,
}

impl Kind {
    /// None if it is not for this to change, as with a system that is made as a whole.
    fn of(own: &Path) -> Option<Self> {
        let path = own.to_str()?;
        if linux::said("rpm", &["-qf", "--qf", "%{NAME}", path]).as_deref() == Some("quire") {
            let whole = Path::new("/run/ostree-booted").exists();
            return (!whole && linux::program("dnf").is_some()).then_some(Self::Rpm);
        }
        if linux::said("pacman", &["-Qqo", path]).as_deref() == Some("quire") {
            return Some(Self::Pacman);
        }
        // It says `quire: /usr/bin/quire`.
        if linux::said("dpkg-query", &["-S", path]).is_some_and(|said| said.starts_with("quire:")) {
            return linux::program("apt-get").map(|_| Self::Deb);
        }
        let trial = own.with_file_name(format!(".quire-{}", quire_core::fresh_id()));
        let free = fs::write(&trial, "").is_ok();
        fs::remove_file(&trial).ok();
        free.then_some(Self::Alone)
    }

    fn file(self) -> String {
        let end = match self {
            Self::Rpm => ".rpm",
            Self::Pacman => ".pkg.tar.zst",
            Self::Deb => ".deb",
            Self::Alone => "",
        };
        format!("{FILE}{end}")
    }
}

/// A release that is newer than this Quire.
#[derive(Clone, Debug, PartialEq)]
struct Release {
    version: String,
    /// What is new.
    notes: String,
    file: String,
    signature: String,
}

#[derive(Debug, Default, PartialEq)]
enum Doing {
    #[default]
    Nothing,
    Looking,
    /// Waits for someone to say whether they want it.
    Asking,
    Getting(String),
    Installing(String),
}

struct Updates {
    source: Source,
    /// Where this Quire is. The system would say that it is gone once there is another.
    own: PathBuf,
    kind: Kind,
    doing: Doing,
    /// The version that is there already, and what is still to be put in the place of this one.
    ready: Option<(String, Option<PathBuf>)>,
    /// One that was offered and is not wanted now.
    declined: Option<String>,
    restart: bool,
}

impl Global for Updates {}

/// Begins to look for updates once a day, and also now if that is wanted. To be called once, when the app
/// is up.
pub fn start(cx: &mut App) {
    let (Some(source), Ok(own)) = (Source::own(), env::current_exe()) else {
        return;
    };
    cx.on_app_quit(|cx| {
        finish(cx);
        async {}
    })
    .detach();
    let mut at_once = prefs::get().updates.on_open;
    cx.spawn(async move |cx| {
        let place = own.clone();
        // Asking the system for it takes a moment.
        let Some(kind) = cx
            .background_executor()
            .spawn(async move { Kind::of(&place) })
            .await
        else {
            return;
        };
        cx.update(|cx| {
            let (doing, ready, declined) = (Doing::Nothing, None, None);
            cx.set_global(Updates {
                source,
                own,
                kind,
                doing,
                ready,
                declined,
                restart: false,
            });
            cx.refresh_windows();
        });
        cx.background_executor()
            .timer(if at_once { AT_ONCE } else { SOON })
            .await;
        loop {
            if prefs::get().updates.check && (at_once || is_due(last(), SystemTime::now())) {
                look(false, cx).await;
            }
            at_once = false;
            cx.background_executor().timer(HOUR).await;
        }
    })
    .detach();
}

/// Whether a day has gone by since the last look, or the clock was set back behind it.
fn is_due(last: Option<SystemTime>, now: SystemTime) -> bool {
    last.is_none_or(|last| now.duration_since(last).map_or(true, |since| since >= DAY))
}

fn last() -> Option<SystemTime> {
    let seconds = fs::read_to_string(quire_core::system::home()?.join(LAST))
        .ok()?
        .trim()
        .parse()
        .ok()?;
    SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(seconds))
}

fn remember_look() {
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    if let Some(home) = quire_core::system::home() {
        let written = fs::create_dir_all(&home)
            .and_then(|()| fs::write(home.join(LAST), now.as_secs().to_string()));
        if let Err(error) = written {
            eprintln!("could not remember when updates were looked for: {error}");
        }
    }
}

/// Whether this Quire can be updated at all.
pub fn are_there(cx: &App) -> bool {
    cx.has_global::<Updates>()
}

/// Whether they can be installed without anybody being asked, which packages of the system cannot.
pub fn are_quiet(cx: &App) -> bool {
    cx.try_global::<Updates>()
        .is_some_and(|updates| updates.kind == Kind::Alone)
}

/// Whether one can look for them now, and not while that is going on.
pub fn can_check(cx: &App) -> bool {
    cx.try_global::<Updates>()
        .is_some_and(|updates| updates.doing == Doing::Nothing)
}

/// What is going on, if anything is.
pub fn status(cx: &App) -> Option<String> {
    let updates = cx.try_global::<Updates>()?;
    match (&updates.doing, &updates.ready) {
        (Doing::Looking, _) => Some("Looking for updates…".into()),
        (Doing::Getting(version), _) => Some(format!("Getting {version}…")),
        (Doing::Installing(version), _) => Some(format!("Installing {version}…")),
        (Doing::Nothing, Some((version, _))) => {
            Some(format!("{version} is there when Quire is next opened"))
        }
        (Doing::Asking, _) | (Doing::Nothing, None) => None,
    }
}

/// Looks for one, and says so also when there is none.
pub fn check(cx: &mut App) {
    if can_check(cx) {
        cx.spawn(async move |cx| look(true, cx).await).detach();
    }
}

fn set(doing: Doing, cx: &mut AsyncApp) {
    cx.update(|cx| {
        cx.global_mut::<Updates>().doing = doing;
        cx.refresh_windows();
    });
}

/// `asked` for when someone waits for the answer. A look that came to nothing, as without a network or when
/// Quire was quit before it was done, is made up for before the day is over.
async fn look(asked: bool, cx: &mut AsyncApp) {
    let there = cx.update(|cx| {
        let updates = can_check(cx).then(|| cx.global::<Updates>())?;
        Some((updates.source.clone(), updates.kind))
    });
    let Some((source, kind)) = there else {
        return;
    };
    set(Doing::Looking, cx);
    let feed = source.feed.clone();
    let found = cx
        .background_executor()
        .spawn(async move { newest(&feed, &kind.file()) })
        .await;
    set(Doing::Nothing, cx);
    let release = match found {
        Ok(Some(release)) => release,
        Ok(None) if asked => {
            remember_look();
            let detail = format!("{VERSION} is the newest version.");
            return ask::says("Quire is up to date".into(), detail, cx).await;
        }
        Ok(None) => return remember_look(),
        Err(error) => return fail("Quire could not look for updates.", error, asked, cx).await,
    };
    let version = release.version.clone();
    let (is_ready, is_declined) = cx.update(|cx| {
        let updates = cx.global::<Updates>();
        let ready = updates
            .ready
            .as_ref()
            .is_some_and(|(ready, _)| *ready == version);
        (ready, updates.declined.as_ref() == Some(&version))
    });
    if !asked && (is_ready || is_declined) {
        return remember_look();
    }
    // By itself, it is there the next time.
    let quietly = !asked && kind == Kind::Alone && prefs::get().updates.install;
    if !quietly {
        let title = format!("Quire {version} is available");
        let detail = match brief(&release.notes) {
            notes if notes.is_empty() => format!("You have {VERSION}."),
            notes => format!("You have {VERSION}. What is new:\n\n{notes}"),
        };
        set(Doing::Asking, cx);
        let wanted = ask::offers(title, detail, "Install and Restart", "Later", cx).await;
        set(Doing::Nothing, cx);
        if !wanted {
            remember_look();
            cx.update(|cx| cx.global_mut::<Updates>().declined = Some(version));
            return;
        }
    }
    if !is_ready {
        set(Doing::Getting(version.clone()), cx);
        let got = cx
            .background_executor()
            .spawn(async move { get(&release, &source.key) })
            .await;
        set(Doing::Nothing, cx);
        match got {
            Ok(new) if kind != Kind::Alone => {
                set(Doing::Installing(version), cx);
                let done = cx
                    .background_executor()
                    .spawn(async move { hand_over(&new, kind) })
                    .await;
                set(Doing::Nothing, cx);
                match done {
                    Ok(true) => cx.update(|cx| {
                        remember_look();
                        cx.global_mut::<Updates>().restart = true;
                        cx.quit();
                    }),
                    // Whoever did not give the password knows.
                    Ok(false) => {}
                    Err(error) => {
                        fail("Quire could not install the update.", error, true, cx).await
                    }
                }
                return;
            }
            Ok(new) => cx.update(|cx| {
                remember_look();
                cx.global_mut::<Updates>().ready = Some((version, Some(new)));
                cx.refresh_windows();
            }),
            Err(error) => {
                return fail("Quire could not get the update.", error, !quietly, cx).await;
            }
        }
    }
    if quietly {
        return;
    }
    // Now rather than on the way out, when nobody could be told of what went wrong.
    match cx.update(install) {
        Ok(()) => cx.update(|cx| {
            cx.global_mut::<Updates>().restart = true;
            cx.quit();
        }),
        Err(error) => {
            fail(
                "Quire could not install the update.",
                error.to_string(),
                true,
                cx,
            )
            .await
        }
    }
}

async fn fail(title: &str, error: String, asked: bool, cx: &mut AsyncApp) {
    if !asked {
        // The next look may go better.
        eprintln!("{title} {error}");
        return;
    }
    let window = cx.update(|cx| cx.active_window().or_else(|| cx.windows().first().copied()));
    if let Some(window) = window {
        ask::tell(Trouble::new(title, error), window, cx).await;
    }
}

/// Puts what is there in the place of this Quire, unless that has been done.
fn install(cx: &mut App) -> io::Result<()> {
    let updates = cx.global_mut::<Updates>();
    if let Some((_, new)) = &mut updates.ready
        && let Some(from) = new.clone()
    {
        put(&from, &updates.own)?;
        *new = None;
        if let Some(folder) = from.parent() {
            fs::remove_dir_all(folder).ok();
        }
    }
    Ok(())
}

/// The last thing before the app ends.
fn finish(cx: &mut App) {
    if !are_there(cx) {
        return;
    }
    if let Err(error) = install(cx) {
        eprintln!("could not install the update: {error}");
    }
    let updates = cx.global::<Updates>();
    if updates.restart {
        // With what this one was started with, but for the links, which have been followed.
        let same = env::args_os().skip(1).filter(|argument| {
            let argument = argument.to_string_lossy();
            !argument.starts_with("quire:") && !argument.starts_with(AFTER)
        });
        let after = format!("{AFTER}{}", std::process::id());
        if let Err(error) = Command::new(&updates.own).args(same).arg(after).spawn() {
            eprintln!("could not start again: {error}");
        }
    }
}

/// Waits for the Quire to end that this one comes after. To be called before anything else.
pub fn wait() {
    let last = env::args().find_map(|argument| argument.strip_prefix(AFTER)?.parse().ok());
    if let Some(last) = last {
        wait_for(last, Duration::from_secs(20));
    }
}

fn wait_for(process: u32, most: Duration) {
    let (start, place) = (Instant::now(), PathBuf::from(format!("/proc/{process}")));
    while place.exists() && start.elapsed() < most {
        thread::sleep(Duration::from_millis(30));
    }
}

// ---------------------------------------------------------------- looking

fn numbers(version: &str) -> Option<Vec<u32>> {
    let parts = version.trim_start_matches('v').split('.');
    let mut numbers: Vec<u32> = parts.map(|part| part.parse().ok()).collect::<Option<_>>()?;
    // 27.1 is the same as 27.1.0.
    while numbers.last() == Some(&0) {
        numbers.pop();
    }
    Some(numbers)
}

/// The newest release that has this file, if it is newer than `own`.
fn choose(releases: &Json, own: &str, file: &str) -> Option<Release> {
    let own = numbers(own)?;
    let releases = releases.as_array()?.iter().filter_map(|release| {
        let is = |key: &str| release[key].as_bool().unwrap_or_default();
        if is("draft") || is("prerelease") {
            return None;
        }
        let tag = release["tag_name"].as_str()?;
        let version = numbers(tag).filter(|version| *version > own)?;
        let asset = |name: &str| {
            let mut assets = release["assets"].as_array()?.iter();
            let asset = assets.find(|asset| asset["name"] == name)?;
            Some(asset["browser_download_url"].as_str()?.to_owned())
        };
        let found = Release {
            version: tag.trim_start_matches('v').to_owned(),
            notes: release["body"]
                .as_str()
                .unwrap_or_default()
                .trim()
                .to_owned(),
            file: asset(file)?,
            signature: asset(&format!("{file}{SIGNATURE}"))?,
        };
        Some((version, found))
    });
    releases
        .min_by_key(|(version, _)| Reverse(version.clone()))
        .map(|(_, release)| release)
}

fn newest(feed: &str, file: &str) -> Result<Option<Release>, String> {
    let folder = folder()?;
    let to = folder.join("releases.json");
    let read =
        fetch(feed, &to, 8 << 20).and_then(|()| fs::read(&to).map_err(|error| error.to_string()));
    fs::remove_dir_all(&folder).ok();
    let releases: Json =
        serde_json::from_slice(&read?).map_err(|_| "GitHub answered something else")?;
    Ok(choose(&releases, OWN, file))
}

/// What is new, short enough for a dialog, and without the marks of Markdown at the start of a line.
fn brief(notes: &str) -> String {
    const LINES: usize = 12;
    const LETTERS: usize = 120;
    let mut lines: Vec<String> = notes
        .lines()
        .map(|line| {
            let line = line.trim_end();
            let line = match line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
                Some(point) => format!("• {point}"),
                None => line.trim_start_matches('#').trim_start().to_owned(),
            };
            match line.char_indices().nth(LETTERS) {
                Some((end, _)) => format!("{}…", &line[..end]),
                None => line,
            }
        })
        .collect();
    if lines.len() > LINES {
        lines.truncate(LINES);
        lines.push("…".into());
    }
    lines.join("\n")
}

// ---------------------------------------------------------------- getting one

/// One of its own for what is fetched.
fn folder() -> Result<PathBuf, String> {
    let folder = env::temp_dir().join(format!("quire-update-{}", quire_core::fresh_id()));
    fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
    Ok(folder)
}

fn fetch(from: &str, to: &Path, most: u64) -> Result<(), String> {
    let safe = if cfg!(debug_assertions) {
        "=http,https"
    } else {
        "=https"
    };
    let mut command = Command::new("curl");
    command
        .args(["--silent", "--show-error", "--fail", "--location"])
        .args(["--proto", safe, "--proto-redir", safe])
        .args([
            "--connect-timeout",
            "20",
            "--max-time",
            "900",
            "--max-filesize",
            &most.to_string(),
        ])
        .arg("--output")
        .arg(to)
        .args(["--url", from])
        .stdin(Stdio::null());
    let done = command
        .output()
        .map_err(|error| format!("curl could not be started: {error}"))?;
    if done.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&done.stderr);
    let said = said
        .lines()
        .next()
        .unwrap_or("curl failed")
        .trim_start_matches("curl: ")
        .to_owned();
    // With the number of the error before it.
    Err(said
        .split_once(") ")
        .map_or(said.clone(), |(_, what)| what.to_owned()))
}

/// Fetches a release. What is not signed as it should be is thrown away.
fn get(release: &Release, key: &str) -> Result<PathBuf, String> {
    let folder = folder()?;
    let got = (|| {
        // The system goes by the end of the name of a package.
        let name = release
            .file
            .rsplit('/')
            .next()
            .filter(|name| name.starts_with(FILE))
            .unwrap_or(FILE);
        let (new, signature) = (folder.join(name), folder.join("signature"));
        fetch(&release.signature, &signature, 4 << 10)?;
        fetch(&release.file, &new, 512 << 20)?;
        let signature = fs::read_to_string(&signature).map_err(|error| error.to_string())?;
        let all = fs::read(&new).map_err(|error| error.to_string())?;
        if !is_signed(&all, &signature, key) {
            return Err(
                "it is not signed with the key of Quire, so it may not be from there".into(),
            );
        }
        Ok(new)
    })();
    if got.is_err() {
        fs::remove_dir_all(&folder).ok();
    }
    got
}

fn is_signed(file: &[u8], signature: &str, key: &str) -> bool {
    let check = || {
        let key = VerifyingKey::from_bytes(&bytes(key)?.try_into().ok()?).ok()?;
        let signature = Signature::from_bytes(&bytes(signature)?.try_into().ok()?);
        key.verify_strict(file, &signature).ok()
    };
    check().is_some()
}

/// What Base64 stands for.
fn bytes(text: &str) -> Option<Vec<u8>> {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut all = Vec::new();
    let (mut held, mut bits) = (0_u32, 0);
    for letter in text.trim().trim_end_matches('=').bytes() {
        let place = LETTERS.iter().position(|other| *other == letter)?;
        held = held << 6 | place as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            all.push((held >> bits) as u8);
            held &= (1 << bits) - 1;
        }
    }
    Some(all)
}

// ---------------------------------------------------------------- in its place

/// Puts a new program in the place of another, which may be running, and then goes on with what it was.
fn put(new: &Path, own: &Path) -> io::Result<()> {
    // First beside it, as it comes from elsewhere and may not get here whole.
    let next = own.with_extension("new");
    let done = fs::copy(new, &next)
        .and_then(|_| fs::set_permissions(&next, fs::Permissions::from_mode(0o755)))
        .and_then(|()| fs::rename(&next, own));
    if done.is_err() {
        fs::remove_file(&next).ok();
    }
    done
}

/// Has the system install a package. False if whoever was asked for a password gave none.
fn hand_over(package: &Path, kind: Kind) -> Result<bool, String> {
    let mut command = Command::new("pkexec");
    match kind {
        Kind::Pacman => command.args(["pacman", "-U", "--noconfirm"]),
        // Another may be at it, such as what installs updates of the system by itself.
        Kind::Deb => command.args(["apt-get", "install", "-y", "-o", "DPkg::Lock::Timeout=60"]),
        _ => command.args(["dnf", "install", "-y"]),
    };
    let done = command.arg(package).stdin(Stdio::null()).output();
    if let Some(folder) = package.parent() {
        fs::remove_dir_all(folder).ok();
    }
    let done = done.map_err(|error| {
        format!("pkexec, which asks for the password, could not be started: {error}")
    })?;
    let said = String::from_utf8_lossy(&done.stderr);
    match done.status.code() {
        Some(0) => Ok(true),
        Some(126) => Ok(false),
        // The last of it says what went wrong.
        _ => Err(said
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("The system did not say why")
            .into()),
    }
}

#[cfg(test)]
mod tests {
    use ed25519_dalek::{Signer, SigningKey};
    use serde_json::json;

    use super::*;

    fn release(tag: &str, files: &[&str]) -> Json {
        let asset = |name: &&str| json!({ "name": name, "browser_download_url": format!("https://x/{tag}/{name}") });
        let assets: Vec<Json> = files.iter().map(asset).collect();
        json!({ "tag_name": tag, "draft": false, "prerelease": false, "body": "- One\n", "assets": assets })
    }

    #[test]
    fn the_newest_release_for_this_computer_is_chosen() {
        let (file, other) = (Kind::Rpm.file(), Kind::Alone.file());
        let signature = format!("{file}{SIGNATURE}");
        let both = [file.as_str(), &signature];
        let mut draft = release("2027.4.1", &both);
        draft["draft"] = json!(true);
        let all = json!([
            draft,
            release("2027.3.1", &["quire-macOS-arm64.zip"]),
            release("2027.2.9", &both),
            release("2027.2.10", &both),
            // Without a signature it could not be taken.
            release("2027.2.11", &[&file]),
            release("nightly", &both),
        ]);
        let found = choose(&all, "2027.1.17", &file).unwrap();
        assert_eq!(
            (found.version.as_str(), found.notes.as_str()),
            ("2027.2.10", "- One")
        );
        assert_eq!(found.file, format!("https://x/2027.2.10/{file}"));
        // Nothing there is for one that came in another way.
        assert_eq!(choose(&all, "2027.1.17", &other), None);
        assert_eq!(choose(&all, "2027.2.10", &file), None);
        assert_eq!(
            choose(&json!({ "message": "not found" }), "2027.1.17", &file),
            None
        );
        // Versions had the whole year once. 27.1 is there for them as 2027.1.23, in the repository they look in.
        assert!(choose(&json!([release("2027.1.23", &both)]), "2027.1.22", &file).is_some());
        let all = json!([
            release("27.1.10", &both),
            release("27.1.9", &both),
            release("27.1", &both)
        ]);
        assert_eq!(choose(&all, "27.1.0", &file).unwrap().version, "27.1.10");
        assert_eq!(choose(&all, "27.1.10", &file), None);
        assert_eq!(
            choose(&json!([release("27.1", &both)]), "27.1.0", &file),
            None
        );
    }

    #[test]
    fn a_look_is_due_after_a_day() {
        let now = SystemTime::now();
        assert!(is_due(None, now));
        assert!(is_due(Some(now - DAY), now));
        assert!(!is_due(Some(now - HOUR), now));
        assert!(!is_due(Some(now), now));
        // The clock was wrong then, or is now.
        assert!(is_due(Some(now + HOUR), now));
    }

    #[test]
    fn only_what_is_signed_with_the_key_is_taken() {
        assert_eq!(bytes("UXVpcmU="), Some(b"Quire".to_vec()));
        assert_eq!(bytes("+/+/\n"), Some(vec![0xfb, 0xff, 0xbf]));
        assert_eq!(bytes("no key"), None);
        assert_eq!(bytes(KEY).map(|key| key.len()), Some(32));

        let letters = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let base = |all: &[u8]| {
            let mut text = String::new();
            for part in all.chunks(3) {
                let held = part
                    .iter()
                    .fold(0_u32, |held, byte| held << 8 | u32::from(*byte))
                    << (8 * (3 - part.len()));
                for place in 0..=part.len() {
                    text.push(char::from(
                        letters[(held >> (18 - 6 * place)) as usize & 63],
                    ));
                }
            }
            text
        };
        let own = SigningKey::from_bytes(&[7; 32]);
        let key = base(own.verifying_key().as_bytes());
        let signature = base(&own.sign(b"a new Quire").to_bytes());
        assert!(is_signed(b"a new Quire", &signature, &key));
        assert!(!is_signed(b"another Quire", &signature, &key));
        assert!(!is_signed(b"a new Quire", &signature, KEY));
        assert!(!is_signed(b"a new Quire", "", &key));
    }

    #[test]
    fn a_new_one_takes_the_place_of_the_old() {
        let folder = folder().unwrap();
        let (own, new) = (folder.join("quire"), folder.join("fetched"));
        fs::write(&own, "old").unwrap();
        fs::write(&new, "new").unwrap();
        put(&new, &own).unwrap();
        assert_eq!(fs::read_to_string(&own).unwrap(), "new");
        assert_eq!(
            fs::metadata(&own).unwrap().permissions().mode() & 0o777,
            0o755
        );
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 2);
        fs::remove_file(&new).unwrap();
        // One that never came leaves things as they are.
        assert!(put(&new, &own).is_err());
        assert_eq!(fs::read_to_string(&own).unwrap(), "new");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn one_waits_for_the_other_to_end() {
        let mut other = Command::new("sleep").arg("0.2").spawn().unwrap();
        let (start, id) = (Instant::now(), other.id());
        let ending = thread::spawn(move || other.wait());
        wait_for(id, Duration::from_secs(10));
        assert!(start.elapsed() > Duration::from_millis(100));
        assert!(start.elapsed() < Duration::from_secs(9));
        ending.join().unwrap().unwrap();
    }

    #[test]
    fn what_is_new_fits_a_dialog() {
        assert_eq!(
            brief("## New\n- Tabs\n* Pages\nall"),
            "New\n• Tabs\n• Pages\nall"
        );
        assert_eq!(brief(&"a\n".repeat(30)).lines().count(), 13);
        assert_eq!(brief(&"é".repeat(300)).chars().count(), 121);
    }
}
