//! What the app asks of the desktop itself: notifications that come at a time, links that lead to it from
//! other apps, being there only once, and the programs that draw a PDF and make one.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use std::{env, thread};

use chrono::{Local, NaiveDateTime};
use gpui::SharedString;
use serde_json::{Value as Json, json};
use zbus::blocking::{Connection, Proxy, connection};
use zbus::zvariant::{OwnedValue, Value};
pub use quire_core::system::{folder, program};

pub use crate::common::*;

/// What was picked in a dialog of the desktop, or nothing. Such dialogs come from a program of their own, and
/// without it nothing would seem to happen.
pub async fn picked<T>(asked: futures::channel::oneshot::Receiver<gpui::Result<Option<T>>>, cx: &mut gpui::AsyncApp) -> Option<T> {
    match asked.await {
        Ok(Ok(picked)) => picked,
        Ok(Err(error)) => {
            let detail = format!(
                "It needs xdg-desktop-portal, and the part of it for your desktop, such as \
                 xdg-desktop-portal-gtk. ({error})"
            );
            let trouble = crate::ask::Trouble::new("The desktop could not ask for files.", detail);
            cx.update(|cx| crate::report(trouble, cx));
            None
        }
        Err(_) => None,
    }
}

/// What shows where a file is, as menus have it.
pub const SHOW: &str = "Show in Files";

/// What the desktop knows the app by. That of its desktop file has to be the same. One that is worked on is
/// another app beside the one that is used.
pub const APP: &str = if cfg!(debug_assertions) { "co.shoze.quire.Devel" } else { "co.shoze.quire" };
const OBJECT: &str =
    if cfg!(debug_assertions) { "/co/shoze/quire/Devel" } else { "/co/shoze/quire" };

/// The same until 27.2.
const OLD: &str = "app.quire.Quire";

/// Gives the desktop file in the home folder the name that Quire has now, as it has no icon and is not in the
/// dock otherwise. An update from within Quire only brings the program there; packages bring all of it.
pub fn leave_old_name() {
    if let Some(data) = folder("XDG_DATA_HOME", ".local/share").filter(|_| !cfg!(debug_assertions)) {
        // It is tried again the next time.
        rename_desktop_file(&data, OLD, APP).ok();
    }
}

fn rename_desktop_file(data: &Path, old: &str, new: &str) -> std::io::Result<()> {
    let file = |name: &str| data.join(format!("applications/{name}.desktop"));
    let icon = |name: &str| data.join(format!("icons/hicolor/256x256/apps/{name}.png"));
    let Ok(text) = fs::read_to_string(file(old)) else {
        return Ok(());
    };
    if icon(old).exists() {
        fs::rename(icon(old), icon(new))?;
    }
    if !file(new).exists() {
        fs::write(file(new), text.replace(old, new))?;
    }
    fs::remove_file(file(old))
}

/// What a program says, if it is there and all went well.
pub fn said(name: &str, arguments: &[&str]) -> Option<String> {
    let made = Command::new(name).args(arguments).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    let text = String::from_utf8(made.stdout).ok()?.trim().to_owned();
    (made.status.success() && !text.is_empty()).then_some(text)
}

/// One of the folders that everybody has, which are called differently in other languages.
fn own_folder(kind: &str, usual: &str) -> PathBuf {
    let home = PathBuf::from(env::var_os("HOME").unwrap_or_default());
    // It is the home folder where there is none.
    let own = said("xdg-user-dir", &[kind]).map(PathBuf::from).filter(|own| *own != home);
    own.unwrap_or_else(|| home.join(usual))
}

pub fn documents() -> PathBuf {
    own_folder("DOCUMENTS", "Documents")
}

pub fn downloads() -> PathBuf {
    own_folder("DOWNLOAD", "Downloads")
}

/// The paper that is usual where this computer is set up for: its width and height in millimetres.
pub fn paper() -> Option<(f64, f64)> {
    let all = said("locale", &["-k", "LC_PAPER"])?;
    let read = |key: &str| all.lines().find_map(|line| line.strip_prefix(key)?.strip_prefix('=')?.parse().ok());
    Some((read("width")?, read("height")?))
}

/// The languages of the person, the first of them first, such as `de_AT`.
pub fn languages() -> Vec<String> {
    let own = |name: &str| env::var(name).ok().filter(|own| !own.is_empty());
    let one = ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter().find_map(own);
    let mut all: Vec<String> = Vec::new();
    for language in own("LANGUAGE").iter().chain(&one).flat_map(|all| all.split(':')) {
        // Without what it is written in.
        let language = language.split(['.', '@']).next().unwrap_or_default().to_owned();
        if !["", "C", "POSIX"].contains(&language.as_str()) && !all.contains(&language) {
            all.push(language);
        }
    }
    all
}

/// The family that Fontconfig takes for a name.
fn family(name: &str) -> Option<String> {
    let all = said("fc-match", &["-f", "%{family}", name])?;
    all.split(',').next().map(str::to_owned)
}

/// The family that the system has for texts with serifs.
pub fn serif() -> SharedString {
    static SERIF: OnceLock<SharedString> = OnceLock::new();
    SERIF.get_or_init(|| family("serif").unwrap_or_else(|| "DejaVu Serif".into()).into()).clone()
}

/// The one with coloured pictures.
pub fn emoji() -> SharedString {
    static EMOJI: OnceLock<SharedString> = OnceLock::new();
    EMOJI.get_or_init(|| family("emoji").unwrap_or_else(|| "Noto Color Emoji".into()).into()).clone()
}

/// The one with letters that are all as wide, where the desktop does not say so itself. Plasma only writes
/// down fonts that were changed; otherwise it has Hack.
pub fn mono() -> SharedString {
    static MONO: OnceLock<SharedString> = OnceLock::new();
    let find = || {
        let hack = family("Hack").filter(|found| is_on("KDE") && found == "Hack");
        hack.or_else(|| family("monospace")).unwrap_or_else(|| "DejaVu Sans Mono".into()).into()
    };
    MONO.get_or_init(find).clone()
}

// ---------------------------------------------------------------- being there once

/// What `org.freedesktop.Application` has, by which desktops open links in an app that is running.
struct Door(Box<dyn Fn(Vec<String>) + Send + Sync>);

#[zbus::interface(name = "org.freedesktop.Application")]
impl Door {
    fn activate(&self, _platform: HashMap<String, OwnedValue>) {
        (self.0)(Vec::new());
    }

    fn open(&self, links: Vec<String>, _platform: HashMap<String, OwnedValue>) {
        (self.0)(links);
    }

    fn activate_action(&self, _name: String, _with: Vec<OwnedValue>, _platform: HashMap<String, OwnedValue>) {}
}

/// Gives `links` to the one that is running, which then comes to the front. False if there is none.
pub fn hand_over(links: &[String]) -> bool {
    let give = || -> zbus::Result<bool> {
        let bus = connection::Builder::session()?.method_timeout(Duration::from_secs(5)).build()?;
        let names = zbus::blocking::fdo::DBusProxy::new(&bus)?;
        if !names.name_has_owner(APP.try_into()?)? {
            return Ok(false);
        }
        let platform: HashMap<&str, Value> = HashMap::new();
        let other = Proxy::new(&bus, APP, OBJECT, "org.freedesktop.Application")?;
        match links {
            [] => other.call::<_, _, ()>("Activate", &(platform,))?,
            links => other.call::<_, _, ()>("Open", &(links, platform))?,
        }
        Ok(true)
    };
    give().unwrap_or(false)
}

/// Hears of links that others hand over.
pub fn listen(act: impl Fn(Vec<String>) + Send + Sync + 'static) {
    static HEARD: OnceLock<Connection> = OnceLock::new();
    let door = || connection::Builder::session()?.serve_at(OBJECT, Door(Box::new(act)))?.name(APP)?.build();
    // Without a bus, each start opens a window of its own.
    if let Ok(bus) = door() {
        HEARD.set(bus).ok();
    }
}

// ---------------------------------------------------------------- notifications

/// Something to be told of at a time.
#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    pub title: String,
    pub text: String,
    pub when: NaiveDateTime,
    /// What a click on it opens.
    pub link: String,
}

const TIME: &str = "%Y-%m-%dT%H:%M:%S";

impl Toast {
    fn read(json: &Json) -> Option<Self> {
        let text = |key: &str| json[key].as_str().map(str::to_owned);
        let when = NaiveDateTime::parse_from_str(json["when"].as_str()?, TIME).ok()?;
        Some(Self { title: text("title")?, text: text("text")?, when, link: text("link")? })
    }

    fn write(&self) -> Json {
        json!({
            "title": self.title,
            "text": self.text,
            "when": self.when.format(TIME).to_string(),
            "link": self.link,
        })
    }
}

/// Whether this is that desktop.
pub fn is_on(desktop: &str) -> bool {
    let names = env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    names.split(':').any(|name| name.eq_ignore_ascii_case(desktop))
}

/// The part of the desktop's settings that is about notifications, if it has one.
fn notification_settings() -> Option<Command> {
    let (name, part) = if is_on("GNOME") {
        ("gnome-control-center", "notifications")
    } else if is_on("KDE") {
        ("systemsettings", "kcm_notifications")
    } else if is_on("XFCE") {
        ("xfce4-notifyd-config", "")
    } else {
        return None;
    };
    let mut command = Command::new(program(name)?);
    command.args(Some(part).filter(|part| !part.is_empty()));
    Some(command)
}

pub fn has_notification_settings() -> bool {
    notification_settings().is_some()
}

pub fn open_notification_settings(_: &gpui::App) {
    let Some(mut command) = notification_settings() else {
        return;
    };
    let quiet = command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if let Ok(mut child) = quiet.spawn() {
        thread::spawn(move || child.wait());
    }
}

const NOTIFICATIONS: &str = "org.freedesktop.Notifications";

/// Whether there is something that shows notifications, and the person has not told it to leave out ours.
pub fn may_notify() -> bool {
    let there = || -> zbus::Result<bool> {
        let bus = connection::Builder::session()?.method_timeout(Duration::from_secs(5)).build()?;
        let names = zbus::blocking::fdo::DBusProxy::new(&bus)?;
        let starts = || names.list_activatable_names().is_ok_and(|all| all.iter().any(|name| name.as_str() == NOTIFICATIONS));
        Ok(names.name_has_owner(NOTIFICATIONS.try_into()?)? || starts())
    };
    if !there().unwrap_or(false) {
        return false;
    }
    // Only GNOME can be asked. Plasma keeps back what it was told to by itself.
    let place = format!(
        "org.gnome.desktop.notifications.application:/org/gnome/desktop/notifications/application/{}/",
        APP.to_lowercase().replace('.', "-"),
    );
    !(is_on("GNOME") && said("gsettings", &["get", &place, "enable"]).as_deref() == Some("false"))
}

/// Has the system tell of these when it is time for them, and of nothing else that it was given before.
///
/// Nothing on Linux holds notifications for later. A timer of the systemd of the person does so here, which
/// starts the app without a window. Where there is none, they only come while the app is open.
pub fn schedule(toasts: &[Toast]) {
    let Some(list) = List::open() else {
        return;
    };
    // What has come due since, but was not told of yet, still is.
    let now = Local::now().naive_local();
    let mut all: Vec<Toast> = list.read().into_iter().filter(|toast| toast.when <= now).collect();
    all.extend(toasts.iter().cloned());
    list.write(&all);
    drop(list);
    let mut times: Vec<_> = all.iter().map(|toast| toast.when).collect();
    times.dedup();
    if !set_timer(&times) {
        static WATCHING: AtomicBool = AtomicBool::new(false);
        if !WATCHING.swap(true, Ordering::Relaxed) {
            thread::spawn(|| remind(true));
        }
    }
}

/// The list of what is to be told of, which only one at a time has.
struct List {
    file: PathBuf,
    _lock: File,
}

impl List {
    fn open() -> Option<Self> {
        let folder = folder("XDG_STATE_HOME", ".local/state")?.join(quire_core::system::NAME);
        fs::create_dir_all(&folder).ok()?;
        let lock = File::create(folder.join("reminders.lock")).ok()?;
        lock.lock().ok()?;
        Some(Self { file: folder.join("reminders.json"), _lock: lock })
    }

    fn read(&self) -> Vec<Toast> {
        let text = fs::read_to_string(&self.file).unwrap_or_default();
        let json: Json = serde_json::from_str(&text).unwrap_or_default();
        json.as_array().into_iter().flatten().filter_map(Toast::read).collect()
    }

    fn write(&self, toasts: &[Toast]) {
        let json = Json::Array(toasts.iter().map(Toast::write).collect());
        let beside = self.file.with_extension("tmp");
        if fs::write(&beside, format!("{json:#}\n")).is_ok() {
            fs::rename(&beside, &self.file).ok();
        }
    }

    /// Takes out what is due by now.
    fn take_due(&self, now: NaiveDateTime) -> (Vec<Toast>, Vec<Toast>) {
        let (due, later): (Vec<_>, Vec<_>) = self.read().into_iter().partition(|toast| toast.when <= now);
        if !due.is_empty() {
            self.write(&later);
        }
        (due, later)
    }
}

const UNIT: &str = if cfg!(debug_assertions) { "quire-devel-reminders" } else { "quire-reminders" };

fn systemctl(arguments: &[&str]) -> bool {
    let mut command = Command::new("systemctl");
    command.arg("--user").args(arguments);
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    command.status().is_ok_and(|status| status.success())
}

/// A path within a line of a unit.
fn quoted(path: &Path) -> String {
    let path = path.to_string_lossy();
    format!("\"{}\"", path.replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%").replace('$', "$$"))
}

fn service(app: &Path) -> String {
    format!(
        "[Unit]\nDescription=Tells of what is due in Quire\n\n\
         [Service]\nType=exec\nExecStart={} {REMIND}\n",
        quoted(app),
    )
}

fn timer(times: &[NaiveDateTime]) -> String {
    let times: String = times.iter().map(|time| format!("OnCalendar={}\n", time.format("%Y-%m-%d %H:%M:%S"))).collect();
    // What was missed while the computer was off is told of once it is on.
    format!(
        "[Unit]\nDescription=What is due in Quire\n\n\
         [Timer]\n{times}AccuracySec=1s\nPersistent=true\n\n\
         [Install]\nWantedBy=timers.target\n"
    )
}

/// False if there is no systemd to do it.
fn set_timer(times: &[NaiveDateTime]) -> bool {
    let Some(units) = folder("XDG_CONFIG_HOME", ".config").map(|folder| folder.join("systemd/user")) else {
        return false;
    };
    let (timer_name, service_name) = (format!("{UNIT}.timer"), format!("{UNIT}.service"));
    let (timer_file, service_file) = (units.join(&timer_name), units.join(&service_name));
    if times.is_empty() {
        if timer_file.exists() {
            systemctl(&["disable", "--now", &timer_name]);
            fs::remove_file(&timer_file).ok();
            fs::remove_file(&service_file).ok();
            systemctl(&["daemon-reload"]);
        }
        return true;
    }
    // This fails where there is none, or where it is not for this person.
    if !systemctl(&["show-environment"]) {
        return false;
    }
    let Ok(app) = env::current_exe() else {
        return false;
    };
    let written = fs::create_dir_all(&units)
        .and_then(|()| fs::write(&service_file, service(&app)))
        .and_then(|()| fs::write(&timer_file, timer(times)));
    written.is_ok()
        && systemctl(&["daemon-reload"])
        && systemctl(&["enable", &timer_name])
        && systemctl(&["restart", &timer_name])
}

/// What the app is started with to tell of what is due, and not to open a window.
pub const REMIND: &str = "--remind";

/// How long a notification can still be clicked. Until then this is there to hear of it.
const CLICKABLE: Duration = Duration::from_secs(12 * 3600);
const LOOK: Duration = Duration::from_secs(20);

/// Tells of all that is due. It goes on for as long as the app is open, or else until nothing that it told of
/// is there any more.
pub fn remind(forever: bool) {
    let session = || connection::Builder::session()?.method_timeout(Duration::from_secs(10)).build();
    let Ok(bus) = session() else {
        return;
    };
    let Ok(desk) = Proxy::new(&bus, NOTIFICATIONS, "/org/freedesktop/Notifications", NOTIFICATIONS) else {
        return;
    };
    let (tell, heard) = std::sync::mpsc::channel::<(u32, bool)>();
    for (signal, clicked) in [("ActionInvoked", true), ("NotificationClosed", false)] {
        let (tell, desk) = (tell.clone(), desk.clone());
        thread::spawn(move || {
            let Ok(signals) = desk.receive_signal(signal) else {
                return;
            };
            for message in signals {
                let body = message.body();
                let id = match clicked {
                    true => body.deserialize::<(u32, String)>().map(|(id, _)| id),
                    false => body.deserialize::<(u32, u32)>().map(|(id, _)| id),
                };
                if id.is_ok_and(|id| tell.send((id, clicked)).is_err()) {
                    return;
                }
            }
        });
    }
    // What is on screen, by what the desktop calls it.
    let mut shown: HashMap<u32, String> = HashMap::new();
    let mut last = std::time::Instant::now();
    loop {
        let now = Local::now().naive_local();
        let Some((due, later)) = List::open().map(|list| list.take_due(now)) else {
            return;
        };
        for toast in due {
            match notify(&desk, &toast) {
                Ok(id) => {
                    shown.insert(id, toast.link);
                    last = std::time::Instant::now();
                }
                Err(error) => eprintln!("could not tell of “{}”: {error}", toast.title),
            }
        }
        if !forever && (shown.is_empty() || last.elapsed() > CLICKABLE) {
            return;
        }
        let next = later.iter().map(|toast| toast.when - now).min().and_then(|next| next.to_std().ok());
        let wait = next.map_or(LOOK, |next| next.clamp(Duration::from_millis(200), LOOK));
        if let Ok((id, clicked)) = heard.recv_timeout(wait) {
            // The click comes before the word that it is gone.
            match (clicked, shown.remove(&id)) {
                (true, Some(link)) => open(&link),
                _ => continue,
            }
        }
    }
}

fn notify(desk: &Proxy, toast: &Toast) -> zbus::Result<u32> {
    let hints: HashMap<&str, Value> = HashMap::from([
        ("desktop-entry", Value::from(APP)),
        ("category", Value::from("x-quire.due")),
        // It stays among those that were missed.
        ("urgency", Value::from(1_u8)),
    ]);
    // Some desktops read the text as markup, and all of them show these three as what they are.
    let text = toast.text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let actions = ["default", "Open"];
    desk.call("Notify", &("Quire", 0_u32, APP, &toast.title, text, &actions[..], hints, -1_i32))
}

/// Opens a link in the app, whether that is running or not.
fn open(link: &str) {
    let links = [link.to_owned()];
    if hand_over(&links) {
        return;
    }
    if let Ok(app) = env::current_exe() {
        // By itself, as it is to outlive this.
        let started = match program("systemd-run") {
            Some(run) => Command::new(run)
                .args(["--user", "--collect", "--quiet"])
                .args([app.as_os_str(), OsStr::new(link)])
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success()),
            None => false,
        };
        if !started && let Ok(mut child) = Command::new(app).arg(link).spawn() {
            thread::spawn(move || child.wait());
        }
    }
}

// ---------------------------------------------------------------- PDFs

/// The first page of a PDF as a PNG of this size, with nothing behind what is on it. Poppler draws it.
pub fn pdf_page(pdf: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    let mut child = Command::new("pdftocairo")
        .args(["-png", "-transp", "-singlefile"])
        .args(["-scale-to-x", &width.to_string(), "-scale-to-y", &height.to_string()])
        .args(["-", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut to = child.stdin.take()?;
    let pdf = pdf.to_owned();
    // It may begin to answer before it has read all.
    let giving = thread::spawn(move || to.write_all(&pdf));
    let made = child.wait_with_output().ok()?;
    giving.join().ok();
    (made.status.success() && !made.stdout.is_empty()).then_some(made.stdout)
}

/// What can turn a page into a PDF.
#[derive(Clone, Debug, PartialEq)]
pub enum Printer {
    /// Any browser that is made of Chromium.
    Browser(PathBuf),
    WeasyPrint(PathBuf),
}

pub fn printer() -> Option<Printer> {
    const BROWSERS: [&str; 14] = [
        "chromium",
        "chromium-browser",
        "google-chrome-stable",
        "google-chrome",
        "brave",
        "brave-browser",
        "vivaldi-stable",
        "vivaldi",
        "microsoft-edge-stable",
        "microsoft-edge",
        "ungoogled-chromium",
        "helium",
        // As it is called on Arch.
        "helium-browser",
        "thorium-browser",
    ];
    let browser = BROWSERS.into_iter().find_map(program).map(Printer::Browser);
    browser
        .or_else(|| program("weasyprint").map(Printer::WeasyPrint))
        .or_else(|| other_browser().map(Printer::Browser))
}

/// A browser made of Chromium that goes by another name or is in a place of its own, as AppImages are. It
/// is found by what the desktop knows of it.
fn other_browser() -> Option<PathBuf> {
    let own = folder("XDG_DATA_HOME", ".local/share");
    let all = env::var("XDG_DATA_DIRS").ok().filter(|all| !all.is_empty());
    let all = all.unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let places = own.into_iter().chain(env::split_paths(&all));
    let mut files: Vec<PathBuf> = places
        .filter_map(|place| fs::read_dir(place.join("applications")).ok())
        .flat_map(|entries| entries.flatten().map(|entry| entry.path()))
        .filter(|file| file.extension().is_some_and(|end| end == "desktop"))
        .collect();
    files.sort();
    let mut browsers = files.iter().filter_map(|file| program(&browser_of(&fs::read_to_string(file).ok()?)?));
    browsers.find(|browser| is_chromium(browser))
}

/// What a desktop file starts, if that is a browser.
fn browser_of(file: &str) -> Option<String> {
    let (_, entry) = file.split_once("[Desktop Entry]")?;
    // Others that may follow are for what else it can do, such as open a private window.
    let entry = entry.split("\n[").next()?;
    let value = |key: &str| {
        let mut lines = entry.lines().filter_map(|line| line.split_once('='));
        lines.find(|(name, _)| name.trim() == key).map(|(_, value)| value.trim())
    };
    if !value("Categories")?.split(';').any(|one| one == "WebBrowser") {
        return None;
    }
    let mut rest = value("Exec")?;
    loop {
        let (word, after) = match rest.strip_prefix('"') {
            Some(quoted) => quoted.split_once('"')?,
            None => rest.split_once(' ').unwrap_or((rest, "")),
        };
        rest = after.trim_start();
        // Some have a variable set for it first.
        if word != "env" && !word.contains('=') {
            return Some(word.to_owned()).filter(|word| !word.is_empty());
        }
    }
}

fn is_chromium(browser: &Path) -> bool {
    const NAMES: [&str; 8] = ["chrom", "helium", "brave", "vivaldi", "edge", "opera", "thorium", "cromite"];
    let name = browser.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    if NAMES.iter().any(|known| name.contains(known)) {
        return true;
    }
    // What is in the usual places only leads to where the rest of it is.
    let real = fs::canonicalize(browser).unwrap_or_else(|_| browser.to_owned());
    let has = |file: &str| real.with_file_name(file).exists();
    has("resources.pak") && !has("resources/app.asar")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page of 20 by 20 with a black square in its lower left quarter.
    fn square() -> Vec<u8> {
        let drawing = "0 g 0 0 10 10 re f";
        let parts = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 20 20] /Contents 4 0 R /Resources << >> >>".to_owned(),
            format!("<< /Length {} >>\nstream\n{drawing}\nendstream", drawing.len()),
        ];
        let mut pdf = "%PDF-1.4\n".to_owned();
        let mut places = Vec::new();
        for (index, part) in parts.iter().enumerate() {
            places.push(pdf.len());
            pdf += &format!("{} 0 obj\n{part}\nendobj\n", index + 1);
        }
        let table = pdf.len();
        pdf += "xref\n0 5\n0000000000 65535 f \n";
        for place in places {
            pdf += &format!("{place:010} 00000 n \n");
        }
        pdf += &format!("trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n");
        pdf.into_bytes()
    }

    #[test]
    fn a_page_is_drawn_on_nothing() {
        if program("pdftocairo").is_none() {
            return;
        }
        let png = pdf_page(&square(), 40, 40).expect("Poppler draws PDFs");
        let drawn = image::load_from_memory(&png).unwrap().into_rgba8();
        assert_eq!(drawn.dimensions(), (40, 40));
        assert_eq!(drawn.get_pixel(5, 35).0, [0, 0, 0, 255]);
        assert_eq!(drawn.get_pixel(35, 5).0[3], 0);
    }

    #[test]
    fn the_desktop_file_gets_the_new_name() {
        let data = env::temp_dir().join(format!("quire-name-{}", std::process::id()));
        let (apps, icons) = (data.join("applications"), data.join("icons/hicolor/256x256/apps"));
        // Without any, as with a package, nothing is made.
        rename_desktop_file(&data, "a.Old", "b.new").unwrap();
        assert!(!data.exists());
        fs::create_dir_all(&apps).unwrap();
        fs::create_dir_all(&icons).unwrap();
        fs::write(apps.join("a.Old.desktop"), "Exec=\"/home/a/quire\" %u\nIcon=a.Old\nStartupWMClass=a.Old\n").unwrap();
        fs::write(icons.join("a.Old.png"), "picture").unwrap();
        for _ in 0..2 {
            rename_desktop_file(&data, "a.Old", "b.new").unwrap();
            let text = fs::read_to_string(apps.join("b.new.desktop")).unwrap();
            assert_eq!(text, "Exec=\"/home/a/quire\" %u\nIcon=b.new\nStartupWMClass=b.new\n");
            assert!(!apps.join("a.Old.desktop").exists() && !icons.join("a.Old.png").exists());
            assert_eq!(fs::read_to_string(icons.join("b.new.png")).unwrap(), "picture");
        }
        fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn a_browser_is_known_by_its_desktop_file() {
        let file = |exec: &str, kind: &str| {
            format!("[Desktop Entry]\nName=A\nExec={exec}\nCategories=Network;{kind};\n[Desktop Action new]\nExec=other\n")
        };
        for (exec, program) in [
            ("helium %U", Some("helium")),
            ("\"/home/a b/Helium.AppImage\" %U", Some("/home/a b/Helium.AppImage")),
            ("env GDK_BACKEND=x11 /opt/x/browser --new %U", Some("/opt/x/browser")),
            ("env A=b", None),
        ] {
            assert_eq!(browser_of(&file(exec, "WebBrowser")).as_deref(), program, "{exec}");
        }
        assert_eq!(browser_of(&file("mail", "Email")), None);
        let folder = env::temp_dir().join(format!("quire-browser-{}", quire_core::fresh_id()));
        fs::create_dir_all(&folder).unwrap();
        let browser = folder.join("own");
        fs::write(&browser, "").unwrap();
        assert!(is_chromium(&folder.join("Helium-0.23.AppImage")));
        assert!(!is_chromium(&browser));
        fs::write(folder.join("resources.pak"), "").unwrap();
        assert!(is_chromium(&browser));
        fs::remove_dir_all(&folder).unwrap();
    }

    fn at(text: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(text, TIME).unwrap()
    }

    #[test]
    fn what_is_due_is_taken_from_the_list_once() {
        let folder = env::temp_dir().join(format!("quire-list-{}", quire_core::fresh_id()));
        fs::create_dir_all(&folder).unwrap();
        let lock = File::create(folder.join("lock")).unwrap();
        let list = List { file: folder.join("list.json"), _lock: lock };
        let toast = |when: &str| Toast {
            title: format!("“{when}”"),
            text: "Tomorrow – Tasks".into(),
            when: at(when),
            link: "quire:page".into(),
        };
        let (first, second) = (toast("2026-12-24T17:00:00"), toast("2026-12-25T09:00:00"));
        list.write(&[first.clone(), second.clone()]);
        assert_eq!(list.read(), [first.clone(), second.clone()]);
        assert_eq!(list.take_due(at("2026-12-24T17:00:00")), (vec![first], vec![second.clone()]));
        assert_eq!(list.take_due(at("2026-12-24T17:00:01")), (vec![], vec![second]));
        fs::remove_dir_all(folder).ok();
    }

    #[test]
    fn units_say_when_and_what() {
        let timer = timer(&[at("2026-12-24T17:00:00"), at("2026-12-25T09:30:00")]);
        assert!(timer.contains("\nOnCalendar=2026-12-24 17:00:00\nOnCalendar=2026-12-25 09:30:00\n"));
        let service = service(Path::new("/opt/my \"100%\" apps/quire"));
        assert!(service.contains("\nExecStart=\"/opt/my \\\"100%%\\\" apps/quire\" --remind\n"));
    }
}
