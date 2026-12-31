//! What the app asks of Windows itself: notifications that come at a time, links that lead to it from other
//! apps, and pictures of a PDF. Elsewhere, where the app is only built to be tested, none of it is there.

use std::path::PathBuf;
use std::process::Command;

use chrono::NaiveDateTime;

/// Something to be told of at a time.
#[derive(Clone, Debug)]
#[cfg_attr(not(windows), allow(dead_code))]
pub struct Toast {
    pub title: String,
    pub text: String,
    pub when: NaiveDateTime,
    /// What a click on it opens.
    pub link: String,
}

/// Has a program run without a window of its own flashing up.
pub fn quiet(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

pub use crate::common::*;

/// What was picked in a dialog of the system, or nothing.
pub async fn picked<T>(
    asked: futures::channel::oneshot::Receiver<gpui::Result<Option<T>>>,
    _: &mut gpui::AsyncApp,
) -> Option<T> {
    asked.await.ok().and_then(Result::ok).flatten()
}

/// Windows Settings has a page for them.
pub fn has_notification_settings() -> bool {
    true
}

pub fn open_notification_settings(cx: &gpui::App) {
    cx.open_url("ms-settings:notifications");
}

/// What shows where a file is, as menus have it.
pub const SHOW: &str = "Show in File Explorer";

pub fn documents() -> PathBuf {
    std::env::home_dir().unwrap_or_default().join("Documents")
}

pub fn downloads() -> PathBuf {
    std::env::home_dir().unwrap_or_default().join("Downloads")
}

#[cfg(not(windows))]
pub use elsewhere::*;
#[cfg(windows)]
pub use here::*;

#[cfg(windows)]
mod here {
    use std::fs::{self, OpenOptions};
    use std::io::Write;
    use std::path::PathBuf;
    use std::sync::Once;
    use std::time::Duration;

    use chrono::{Local, TimeZone};
    use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::Foundation::DateTime;
    use windows::Storage::Streams::{DataReader, DataWriter, InMemoryRandomAccessStream};
    use windows::UI::Color;
    use windows::UI::Notifications::{
        NotificationSetting, ScheduledToastNotification, ToastNotification,
        ToastNotificationManager, ToastNotifier,
    };
    use windows::Win32::Foundation::{CloseHandle, ERROR_PIPE_CONNECTED, HANDLE};
    use windows::Win32::Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_INBOUND, ReadFile,
    };
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
        PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
    };
    use windows::Win32::System::Registry::{
        HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteTreeW, RegGetValueW, RegSetKeyValueW,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };
    use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
    use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
    use windows::core::{HSTRING, PCWSTR, Result};

    use super::Toast;

    /// What Windows knows the app by. While it is being worked on it is another, which leaves the reminders
    /// of the one that is installed alone.
    const APP: &str = if cfg!(debug_assertions) {
        "co.shoze.quire.Dev"
    } else {
        "co.shoze.quire"
    };
    /// The same until 27.2.
    const OLD: &str = "Quire.Quire";
    /// Kept beside the settings, as notifications take their picture from a file.
    const ICON: &[u8] = include_bytes!("../assets/quire.png");

    fn set(key: &str, name: &str, value: &str) -> Result<()> {
        let (key, name) = (HSTRING::from(key), HSTRING::from(name));
        let value: Vec<u16> = value.encode_utf16().chain([0]).collect();
        let size = size_of_val(&value[..]) as u32;
        // SAFETY: all of them live until it returns, and the size is that of the text.
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &key,
                &name,
                REG_SZ.0,
                Some(value.as_ptr().cast()),
                size,
            )
            .ok()
        }
    }

    /// Takes back what Windows knows of the app by its old name. It still has the reminders that were
    /// scheduled by that, and would show each of them twice.
    fn forget_old() {
        let key = HSTRING::from(format!(r"Software\Classes\AppUserModelId\{OLD}"));
        let name = HSTRING::from("DisplayName");
        // SAFETY: both texts live until it returns, and nothing is written.
        let there = unsafe {
            RegGetValueW(HKEY_CURRENT_USER, &key, &name, RRF_RT_REG_SZ, None, None, None)
        };
        if there.is_err() {
            return;
        }
        let taken_back = || -> Result<()> {
            let old = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(OLD))?;
            for toast in old.GetScheduledToastNotifications()? {
                old.RemoveFromSchedule(&toast)?;
            }
            ToastNotificationManager::History()?.ClearWithId(&HSTRING::from(OLD))
        };
        match taken_back() {
            // SAFETY: the text lives until it returns.
            Ok(()) => drop(unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &key) }),
            // The key stays, so that it is tried again the next time.
            Err(error) => eprintln!("could not take back the old reminders: {error}"),
        }
    }

    /// Has Windows know the app: by its name in notifications, and for links that begin with `quire:`.
    pub fn register() {
        // SAFETY: the text lives until it returns.
        unsafe { SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(APP)) }.ok();
        let own = format!(r"Software\Classes\AppUserModelId\{APP}");
        set(&own, "DisplayName", "Quire").ok();
        if let Some(home) = quire_core::system::home() {
            let icon = home.join("quire.png");
            fs::create_dir_all(&home).ok();
            // An older version may have left another there.
            let same = fs::read(&icon).is_ok_and(|there| there == ICON);
            if same || fs::write(&icon, ICON).is_ok() {
                set(&own, "IconUri", &icon.to_string_lossy()).ok();
            }
        }
        // While it is being worked on, links go on leading to the one that is installed.
        let Some(program) = std::env::current_exe()
            .ok()
            .filter(|_| !cfg!(debug_assertions))
        else {
            return;
        };
        std::thread::spawn(forget_old);
        // Updates leave the installer out, so Windows would go on showing the version that it had.
        if program.with_file_name("uninstall.exe").exists() {
            set(
                r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Quire",
                "DisplayVersion",
                crate::updates::VERSION,
            )
            .ok();
        }
        let program = program.to_string_lossy();
        set(r"Software\Classes\quire", "", "URL:Quire").ok();
        set(r"Software\Classes\quire", "URL Protocol", "").ok();
        set(
            r"Software\Classes\quire\DefaultIcon",
            "",
            &format!("\"{program}\",0"),
        )
        .ok();
        set(
            r"Software\Classes\quire\shell\open\command",
            "",
            &format!("\"{program}\" \"%1\""),
        )
        .ok();
    }

    // ------------------------------------------------------------ notifications

    fn notifier() -> Result<ToastNotifier> {
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP))
    }

    pub fn may_notify() -> bool {
        // An app that has never told of anything has no setting yet, and is allowed to.
        let setting = notifier().and_then(|notifier| notifier.Setting());
        setting.map_or(true, |setting| setting == NotificationSetting::Enabled)
    }

    /// Has the system hold these and no others.
    pub fn schedule(toasts: &[Toast]) {
        static KNOWN: Once = Once::new();
        if !toasts.is_empty() {
            KNOWN.call_once(|| {
                be_known().ok();
            });
        }
        let done = notifier().and_then(|notifier| {
            for old in notifier.GetScheduledToastNotifications()? {
                notifier.RemoveFromSchedule(&old)?;
            }
            toasts.iter().try_for_each(|toast| add(&notifier, toast))
        });
        if let Err(error) = done {
            eprintln!("could not schedule notifications: {error}");
        }
    }

    /// Windows takes what is scheduled by an app that has never told of anything, and then never shows it.
    /// So this tells of something that is not shown, and takes it back.
    fn be_known() -> Result<()> {
        let content = XmlDocument::new()?;
        content.LoadXml(&HSTRING::from(
            "<toast><visual><binding template=\"ToastGeneric\"><text>Quire</text></binding></visual></toast>",
        ))?;
        let (tag, group) = (HSTRING::from("known"), HSTRING::from("quire"));
        let toast = ToastNotification::CreateToastNotification(&content)?;
        toast.SetTag(&tag)?;
        toast.SetGroup(&group)?;
        toast.SetSuppressPopup(true)?;
        notifier()?.Show(&toast)?;
        ToastNotificationManager::History()?.RemoveGroupedTagWithId(
            &tag,
            &group,
            &HSTRING::from(APP),
        )
    }

    fn add(notifier: &ToastNotifier, toast: &Toast) -> Result<()> {
        // An hour that a change of the clocks skips has no moment.
        let Some(when) = Local.from_local_datetime(&toast.when).earliest() else {
            return Ok(());
        };
        let escaped = |text: &str| {
            let kept: String = text.chars().filter(|letter| !letter.is_control()).collect();
            kept.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('"', "&quot;")
        };
        let content = XmlDocument::new()?;
        content.LoadXml(&HSTRING::from(format!(
            "<toast activationType=\"protocol\" launch=\"{}\"><visual><binding template=\"ToastGeneric\">\
             <text>{}</text><text>{}</text></binding></visual></toast>",
            escaped(&toast.link),
            escaped(&toast.title),
            escaped(&toast.text),
        )))?;
        // In steps of 100 nanoseconds since 1601.
        let ticks = (when.timestamp() + 11_644_473_600) * 10_000_000;
        let scheduled = ScheduledToastNotification::CreateScheduledToastNotification(
            &content,
            DateTime {
                UniversalTime: ticks,
            },
        )?;
        notifier.AddToSchedule(&scheduled)
    }

    // ------------------------------------------------------------ one app at a time

    fn pipe() -> String {
        let user = std::env::var("USERNAME").unwrap_or_default();
        format!(r"\\.\pipe\quire-{user}")
    }

    /// Hands `links` to the app that is open already, which comes to the front. Whether there is one.
    pub fn hand_over(links: &[String]) -> bool {
        let Ok(mut pipe) = OpenOptions::new().write(true).open(pipe()) else {
            return false;
        };
        // SAFETY: it only lets the other app come to the front, which this one was started to be in.
        unsafe { AllowSetForegroundWindow(ASFW_ANY) }.ok();
        let text = links.join("\n") + "\n";
        pipe.write_all(text.as_bytes()).is_ok()
    }

    /// A handle is a number, and this one is only used by the thread it goes to.
    struct Pipe(HANDLE);
    unsafe impl Send for Pipe {}

    /// Listens for what others are started with from now on.
    pub fn listen(tell: impl Fn(Vec<String>) + Send + 'static) {
        let name = HSTRING::from(pipe());
        // SAFETY: the name lives until it returns.
        let pipe = unsafe {
            CreateNamedPipeW(
                PCWSTR(name.as_ptr()),
                PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                0,
                64 * 1024,
                0,
                None,
            )
        };
        if pipe.is_invalid() {
            return;
        }
        let pipe = Pipe(pipe);
        std::thread::spawn(move || {
            let pipe = pipe;
            loop {
                // SAFETY: the pipe is open until the end of this thread, and the buffer as long as it says.
                unsafe {
                    if let Err(error) = ConnectNamedPipe(pipe.0, None)
                        && error.code() != ERROR_PIPE_CONNECTED.to_hresult()
                    {
                        CloseHandle(pipe.0).ok();
                        return;
                    }
                    let mut text = Vec::new();
                    let mut part = [0_u8; 4096];
                    let mut read = 0;
                    while text.len() < 64 * 1024
                        && ReadFile(pipe.0, Some(&mut part), Some(&mut read), None).is_ok()
                        && read > 0
                    {
                        text.extend_from_slice(&part[..read as usize]);
                    }
                    DisconnectNamedPipe(pipe.0).ok();
                    let text = String::from_utf8_lossy(&text);
                    tell(
                        text.lines()
                            .filter(|line| !line.is_empty())
                            .map(str::to_owned)
                            .collect(),
                    );
                }
            }
        });
    }

    /// Waits for another program to end, by its number.
    pub fn wait_for(program: u32, most: Duration) {
        // SAFETY: it is closed once, after it was waited for.
        unsafe {
            // One that has ended already cannot be opened.
            if let Ok(program) = OpenProcess(PROCESS_SYNCHRONIZE, false, program) {
                WaitForSingleObject(program, most.as_millis() as u32);
                CloseHandle(program).ok();
            }
        }
    }

    // ------------------------------------------------------------ PDF

    /// The first page of a PDF as a PNG of this size, on nothing.
    pub fn pdf_page(pdf: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
        let draw = || -> Result<Vec<u8>> {
            let source = InMemoryRandomAccessStream::new()?;
            let writer = DataWriter::CreateDataWriter(&source)?;
            writer.WriteBytes(pdf)?;
            writer.StoreAsync()?.join()?;
            writer.FlushAsync()?.join()?;
            writer.DetachStream()?;
            source.Seek(0)?;
            let page = PdfDocument::LoadFromStreamAsync(&source)?
                .join()?
                .GetPage(0)?;
            let options = PdfPageRenderOptions::new()?;
            options.SetDestinationWidth(width)?;
            options.SetDestinationHeight(height)?;
            options.SetBackgroundColor(Color {
                A: 0,
                R: 255,
                G: 255,
                B: 255,
            })?;
            // In high contrast it would swap colours, which are set to those of the text here anyway.
            options.SetIsIgnoringHighContrast(true)?;
            let drawn = InMemoryRandomAccessStream::new()?;
            page.RenderWithOptionsToStreamAsync(&drawn, &options)?
                .join()?;
            let size = drawn.Size()? as u32;
            let reader = DataReader::CreateDataReader(&drawn.GetInputStreamAt(0)?)?;
            reader.LoadAsync(size)?.join()?;
            let mut png = vec![0; size as usize];
            reader.ReadBytes(&mut png)?;
            Ok(png)
        };
        // The thread of the windows must not wait for the system, which may in turn wait for it.
        std::thread::scope(|scope| scope.spawn(draw).join().ok()?.ok())
    }

    /// Edge, which is part of Windows.
    pub fn edge() -> Option<PathBuf> {
        ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"]
            .iter()
            .filter_map(std::env::var_os)
            .map(|folder| PathBuf::from(folder).join(r"Microsoft\Edge\Application\msedge.exe"))
            .find(|program| program.is_file())
    }
}

#[cfg(not(windows))]
mod elsewhere {
    use std::path::PathBuf;
    use std::time::Duration;

    use super::Toast;

    pub fn register() {}

    pub fn may_notify() -> bool {
        true
    }

    pub fn schedule(_: &[Toast]) {}

    pub fn hand_over(_: &[String]) -> bool {
        false
    }

    pub fn listen(_: impl Fn(Vec<String>) + Send + 'static) {}

    pub fn wait_for(_: u32, _: Duration) {}

    pub fn pdf_page(_: &[u8], _: u32, _: u32) -> Option<Vec<u8>> {
        None
    }

    pub fn edge() -> Option<PathBuf> {
        None
    }
}

#[cfg(all(test, windows))]
mod tests {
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
        let png = super::pdf_page(&square(), 40, 40).expect("Windows draws PDFs");
        let drawn = image::load_from_memory(&png).unwrap().into_rgba8();
        assert_eq!(drawn.dimensions(), (40, 40));
        assert_eq!(drawn.get_pixel(5, 35).0, [0, 0, 0, 255]);
        assert_eq!(drawn.get_pixel(35, 5).0[3], 0);
    }

    #[test]
    fn edge_is_there_to_make_pdfs() {
        assert!(super::edge().is_some());
    }
}
