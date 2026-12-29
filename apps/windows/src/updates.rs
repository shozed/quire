//! New versions of Quire. They are looked for among the releases on GitHub, and one for Windows is taken
//! only if it is signed with the key of Quire. It goes where this one is, for the next time.
//!
//! `curl`, which is part of Windows, fetches them. A build that is being worked on does without updates.

use std::cmp::Reverse;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};
use std::{env, fs, io};

use ed25519_dalek::{Signature, VerifyingKey};
use gpui::{App, AsyncApp, Global};
use serde_json::Value as Json;

use crate::ask::{self, Trouble};
use crate::{prefs, win};

const RELEASES: &str = "https://api.github.com/repos/shozed/quire/releases?per_page=50";
/// The public half of the key, in Base64. The other is only where Quire is released.
const KEY: &str = include_str!("../../../scripts/update-key.pub");
/// What the file for this kind of computer is called in a release. Its signature is beside it.
const FILE: &str = if cfg!(target_arch = "aarch64") {
    "quire-windows-arm64.exe"
} else {
    "quire-windows-x64.exe"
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
        cfg!(windows).then(|| Self {
            feed: RELEASES.into(),
            key: KEY.into(),
        })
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
}

struct Updates {
    source: Source,
    /// Where this Quire is. Windows would name another place once it has been moved aside.
    own: PathBuf,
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
    sweep(&own);
    cx.set_global(Updates {
        source,
        own,
        doing: Doing::Nothing,
        ready: None,
        declined: None,
        restart: false,
    });
    cx.on_app_quit(|cx| {
        finish(cx);
        async {}
    })
    .detach();
    let mut at_once = prefs::get().updates.on_open;
    cx.spawn(async move |cx| {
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
    let source = cx.update(|cx| can_check(cx).then(|| cx.global::<Updates>().source.clone()));
    let Some(source) = source else {
        return;
    };
    set(Doing::Looking, cx);
    let feed = source.feed.clone();
    let found = cx
        .background_executor()
        .spawn(async move { newest(&feed) })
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
    let quietly = !asked && prefs::get().updates.install;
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
        win::wait_for(last, Duration::from_secs(20));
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

/// The newest release that has something for this computer, if it is newer than `own`.
fn choose(releases: &Json, own: &str) -> Option<Release> {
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
            file: asset(FILE)?,
            signature: asset(&format!("{FILE}{SIGNATURE}"))?,
        };
        Some((version, found))
    });
    releases
        .min_by_key(|(version, _)| Reverse(version.clone()))
        .map(|(_, release)| release)
}

fn newest(feed: &str) -> Result<Option<Release>, String> {
    let folder = folder()?;
    let to = folder.join("releases.json");
    let read =
        fetch(feed, &to, 8 << 20).and_then(|()| fs::read(&to).map_err(|error| error.to_string()));
    fs::remove_dir_all(&folder).ok();
    let releases: Json =
        serde_json::from_slice(&read?).map_err(|_| "GitHub answered something else")?;
    Ok(choose(&releases, OWN))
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
    // That of Windows, whatever else is called that.
    let curl =
        env::var_os("SystemRoot").map(|system| Path::new(&system).join(r"System32\curl.exe"));
    let mut command = Command::new(curl.unwrap_or_else(|| "curl".into()));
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
    let done = win::quiet(&mut command)
        .output()
        .map_err(|error| error.to_string())?;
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
        let (new, signature) = (folder.join("quire.exe"), folder.join("quire.sig"));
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

/// The beginning of what a Quire is called that has been moved aside.
fn aside(own: &Path) -> Option<String> {
    Some(format!("{}.old-", own.file_stem()?.to_str()?))
}

/// Puts a new program in the place of another, which may be running. Windows lets that be renamed, but not
/// be written over or removed.
fn put(new: &Path, own: &Path) -> io::Result<()> {
    let aside = aside(own).ok_or(io::ErrorKind::InvalidFilename)?;
    let old = own.with_file_name(format!("{aside}{}.exe", quire_core::fresh_id()));
    // First beside it, as it comes from elsewhere and may not get here whole.
    let next = own.with_extension("new");
    let done = fs::copy(new, &next)
        .and_then(|_| fs::rename(own, &old))
        .and_then(|()| {
            fs::rename(&next, own).inspect_err(|_| {
                fs::rename(&old, own).ok();
            })
        });
    if done.is_err() {
        fs::remove_file(&next).ok();
    }
    done
}

/// Removes those that were moved aside. One that is still running stays until the next time.
fn sweep(own: &Path) {
    let (Some(aside), Some(folder)) = (aside(own), own.parent()) else {
        return;
    };
    for file in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = file.file_name();
        if name
            .to_str()
            .is_some_and(|name| name.starts_with(&aside) && name.ends_with(".exe"))
        {
            fs::remove_file(file.path()).ok();
        }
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
        let signature = format!("{FILE}{SIGNATURE}");
        let both = [FILE, &signature];
        let mut draft = release("2027.4.1", &both);
        draft["draft"] = json!(true);
        let all = json!([
            draft,
            release("2027.3.1", &["quire-macOS-arm64.zip"]),
            release("2027.2.9", &both),
            release("2027.2.10", &both),
            // Without a signature it could not be taken.
            release("2027.2.11", &[FILE]),
            release("nightly", &both),
        ]);
        let found = choose(&all, "2027.1.17").unwrap();
        assert_eq!(
            (found.version.as_str(), found.notes.as_str()),
            ("2027.2.10", "- One")
        );
        assert_eq!(found.file, format!("https://x/2027.2.10/{FILE}"));
        assert_eq!(choose(&all, "2027.2.10"), None);
        assert_eq!(
            choose(&json!({ "message": "not found" }), "2027.1.17"),
            None
        );
        // Versions had the whole year once. 27.1 is there for them as 2027.1.23, in the repository they look in.
        assert!(choose(&json!([release("2027.1.23", &both)]), "2027.1.22").is_some());
        let all = json!([
            release("27.1.10", &both),
            release("27.1.9", &both),
            release("27.1", &both)
        ]);
        assert_eq!(choose(&all, "27.1.0").unwrap().version, "27.1.10");
        assert_eq!(choose(&all, "27.1.10"), None);
        assert_eq!(choose(&json!([release("27.1", &both)]), "27.1.0"), None);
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
        let (own, new) = (folder.join("quire.exe"), folder.join("fetched"));
        fs::write(&own, "old").unwrap();
        fs::write(&new, "new").unwrap();
        put(&new, &own).unwrap();
        assert_eq!(fs::read_to_string(&own).unwrap(), "new");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 3);
        fs::remove_file(&new).unwrap();
        // One that never came leaves things as they are.
        assert!(put(&new, &own).is_err());
        assert_eq!(fs::read_to_string(&own).unwrap(), "new");
        sweep(&own);
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        fs::remove_dir_all(&folder).unwrap();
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
