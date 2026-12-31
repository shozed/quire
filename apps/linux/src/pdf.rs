//! A page as a PDF, set from its HTML by a browser that is there anyway, or by WeasyPrint.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use gpui::AsyncApp;

use crate::linux::{self, Printer};
use crate::sheet::Sheet;

/// Pictures from elsewhere may never come.
const PATIENCE: Duration = Duration::from_secs(60);

/// Writes HTML to a PDF file, in these fonts for text and for code. This takes a moment.
pub async fn write(html: &str, on: Sheet, fonts: [&str; 2], to: &Path, cx: &AsyncApp) -> Result<(), String> {
    let (html, to) = (on_paper(html, on, fonts), to.to_owned());
    cx.background_executor().spawn(async move { print(&html, &to) }).await
}

fn print(html: &str, to: &Path) -> Result<(), String> {
    let printer = linux::printer().ok_or(
        "To make a PDF, Quire needs Chromium, Google Chrome or another browser like them, or WeasyPrint. \
         Install one of them and try again",
    )?;
    let folder = env::temp_dir().join(format!("quire-pdf-{}", quire_core::fresh_id()));
    let say = |error: std::io::Error| error.to_string();
    let printed = (|| {
        fs::create_dir_all(&folder).map_err(say)?;
        let page = folder.join("page.html");
        fs::write(&page, html).map_err(say)?;
        let made = folder.join("page.pdf");
        let mut command = match &printer {
            Printer::Browser(program) => {
                let mut command = Command::new(program);
                command
                    .args(["--headless=new", "--disable-gpu", "--no-first-run", "--no-pdf-header-footer"])
                    .args(["--disable-extensions"])
                    // One of its own, or it would hand this to a window that is open and end at once.
                    .arg(format!("--user-data-dir={}", folder.join("profile").display()))
                    .arg(format!("--print-to-pdf={}", made.display()))
                    .arg(&page);
                command
            }
            Printer::WeasyPrint(program) => {
                let mut command = Command::new(program);
                command.arg(&page).arg(&made);
                command
            }
        };
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        let mut child = command.spawn().map_err(say)?;
        let start = Instant::now();
        while child.try_wait().map_err(say)?.is_none() {
            if start.elapsed() > PATIENCE {
                child.kill().ok();
                child.wait().ok();
                return Err("The browser did not come to an end with it".into());
            }
            thread::sleep(Duration::from_millis(30));
        }
        if !made.exists() {
            return Err("The browser made nothing of it".into());
        }
        // The place it goes to may be on another disk.
        fs::copy(&made, to).map_err(say)?;
        Ok(())
    })();
    fs::remove_dir_all(&folder).ok();
    printed
}

/// Paper is white, also at night, and has its margins from the sheet and not from the page. Nothing in the
/// page is run. Browsers have a switch for that too, but with it do not print.
///
/// The fonts go by their names. Without a window a browser does not ask the desktop for its font, but
/// fontconfig, which has Cantarell for that wherever it is installed.
fn on_paper(html: &str, on: Sheet, fonts: [&str; 2]) -> String {
    const POLICY: &str = "<meta http-equiv=\"Content-Security-Policy\" content=\"script-src 'none'\">";
    let (width, height) = on.size();
    let [text, code] = fonts.map(|font| font.replace(['"', '\\', '<', '\n'], ""));
    let style = format!(
        "<style>body{{font-family:\"{text}\",system-ui,sans-serif!important}}\
         pre,code{{font-family:\"{code}\",monospace}}:root{{color-scheme:light}}@page{{size:{width}pt {height}pt;margin:19mm}}\
         @media print{{body{{margin:0;max-width:none;padding:0}}}}</style>"
    );
    match html.split_once("<head>").and_then(|(before, rest)| Some((before, rest.split_once("</head>")?))) {
        Some((before, (head, after))) => format!("{before}<head>{POLICY}{head}{style}</head>{after}"),
        None => format!("{POLICY}{style}{html}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sheet::Paper;

    #[test]
    fn a_page_for_paper_runs_nothing() {
        let on = Sheet { paper: Some(Paper::A5), landscape: true, text: 12 };
        let fonts = ["Adwaita Sans", "A\"</style>\\ Mono"];
        let page = on_paper("<html><head><title>One</title></head><body>two</body></html>", on, fonts);
        assert!(page.starts_with("<html><head><meta http-equiv=\"Content-Security-Policy\""));
        assert!(page.contains("</style></head><body>two"));
        assert!(page.contains("@page{size:595pt 420pt;margin:19mm}"));
        assert!(page.contains("body{font-family:\"Adwaita Sans\",system-ui"));
        assert!(page.contains("code{font-family:\"A/style> Mono\",monospace}"));
        assert!(on_paper("two", on, fonts).starts_with("<meta"));
    }

    /// With what is there to do it, if anything is.
    #[test]
    fn a_page_becomes_a_pdf() {
        if linux::printer().is_none() {
            return;
        }
        let to = env::temp_dir().join(format!("quire-test-{}.pdf", quire_core::fresh_id()));
        print("<html><head></head><body><h1>One</h1></body></html>", &to).unwrap();
        let made = fs::read(&to).unwrap();
        fs::remove_file(&to).ok();
        assert!(made.starts_with(b"%PDF"));
    }
}
