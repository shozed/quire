//! Sets equations with the LaTeX that is on this computer, and says what to install when it lacks
//! something.
//!
//! Each equation is a run of `pdflatex` in the background, which takes about a tenth of a second.
//! What comes out is kept as a PDF and drawn from that at any size and in any colour.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use gpui::{
    App, Bounds, Context, Corners, Entity, Global, Hsla, IntoElement, Pixels, RenderImage, Rgba,
    Size, Task, Window, canvas, div, point, prelude::*, px, size,
};
use image::Frame;
use quire_core::edit::unmarked;
use quire_core::{RichText, Style};

use crate::line::Look;
use crate::linux;

/// Where to get LaTeX from.
pub const TEX_LIVE: &str = "https://tug.org/texlive/";

/// How long an equation has to have been left alone before what is typed of it is set.
const PAUSE: Duration = Duration::from_millis(120);
/// Some equations never end, such as `\loop\iftrue\repeat`.
const LIMIT: Duration = Duration::from_secs(20);
/// How many are set at once.
const ATONCE: usize = 4;
/// Computer Modern is small for its size, beside the fonts of the system.
const ENLARGED: f32 = 1.2;
/// Around each equation, in points, as glyphs may reach out of their boxes.
const MARGIN: f32 = 2.;
/// The longest side a picture may have, in pixels.
const LONGEST: f32 = 8192.;

// ---------------------------------------------------------------- packages

/// A LaTeX package that is only loaded for equations that use it.
struct Package {
    name: &'static str,
    /// What to have `tlmgr` install for it, which includes what it needs in turn.
    install: &'static [&'static str],
    /// The commands and environments that ask for it.
    words: &'static [&'static str],
}

const fn package(
    name: &'static str,
    install: &'static [&'static str],
    words: &'static [&'static str],
) -> Package {
    Package {
        name,
        install,
        words,
    }
}

/// In the order they are to be loaded.
const PACKAGES: [Package; 19] = [
    package("amsmath", &["amsmath"], &[]),
    package("amssymb", &["amsfonts"], &[]),
    package(
        "mathtools",
        &["mathtools"],
        &[
            "coloneqq", "Coloneqq", "eqqcolon", "vcentcolon", "dblcolon", "prescript", "mathclap",
            "mathllap", "mathrlap", "underbracket", "overbracket", "xleftrightarrow",
            "xLeftarrow", "xRightarrow", "xLeftrightarrow", "xhookleftarrow", "xhookrightarrow",
            "xmapsto", "splitfrac", "DeclarePairedDelimiter", "dcases", "rcases", "drcases",
            "psmallmatrix", "bsmallmatrix", "multlined",
        ],
    ),
    package("xcolor", &["xcolor"], &["color", "textcolor", "colorbox", "fcolorbox", "definecolor"]),
    package("bm", &["tools"], &["bm"]),
    package("mathrsfs", &["jknapltx", "rsfs"], &["mathscr"]),
    package("cancel", &["cancel"], &["cancel", "bcancel", "xcancel", "cancelto"]),
    package("mhchem", &["mhchem", "chemgreek"], &["ce", "pu"]),
    package(
        "physics",
        &["physics"],
        &[
            "dv", "pdv", "fdv", "dd", "abs", "norm", "ev", "expval", "mel", "matrixel", "comm",
            "acomm", "grad", "curl", "laplacian", "vb", "va", "vu", "qq", "ketbra", "dyad",
            "Tr", "eval", "mqty", "pmqty", "bmqty",
        ],
    ),
    package(
        "siunitx",
        &["siunitx"],
        &["SI", "si", "unit", "num", "ang", "SIrange", "qtyrange", "numrange"],
    ),
    package("braket", &["braket"], &["bra", "ket", "braket", "Bra", "Ket", "Braket"]),
    package("tikz", &["pgf"], &["tikz", "tikzpicture"]),
    package("tikz-cd", &["tikz-cd"], &["tikzcd"]),
    package(
        "stmaryrd",
        &["stmaryrd"],
        &[
            "llbracket", "rrbracket", "llparenthesis", "rrparenthesis", "llceil", "rrceil",
            "llfloor", "rrfloor", "mapsfrom", "longmapsfrom", "Mapsto", "Mapsfrom", "lightning",
            "shortrightarrow", "shortleftarrow", "bigsqcap", "interleave",
        ],
    ),
    package(
        "esint",
        &["esint", "esint-type1"],
        &["oiint", "varoiint", "fint", "sqint", "ointctrclockwise", "varointclockwise"],
    ),
    package("dsfont", &["doublestroke"], &["mathds"]),
    package("bbm", &["bbm-macros", "bbm"], &["mathbbm"]),
    package("slashed", &["carlisle"], &["slashed"]),
    package("units", &["units"], &["nicefrac", "unitfrac"]),
];

/// Fonts by how their names begin, and what has them.
const FONTS: [(&str, &str); 6] = [
    ("rsfs", "rsfs"),
    ("esint", "esint"),
    ("stmary", "stmaryrd"),
    ("dsrom", "doublestroke"),
    ("bbm", "bbm"),
    ("ms", "amsfonts"),
];

/// The commands in `source`, and its environments, that it does not define itself.
fn words(source: &str) -> HashSet<&str> {
    let name = |text: &str| text.bytes().take_while(u8::is_ascii_alphabetic).count();
    let mut found = HashSet::new();
    let mut defined = HashSet::new();
    let mut rest = source;
    let mut defines = false;
    while let Some(at) = rest.find('\\') {
        rest = &rest[at + 1..];
        let length = name(rest);
        if length == 0 {
            // `\\` or `\{`, of which the second character begins nothing.
            rest = rest.get(rest.chars().next().map_or(0, char::len_utf8)..).unwrap_or_default();
            continue;
        }
        let word = &rest[..length];
        rest = &rest[length..];
        if std::mem::take(&mut defines) {
            defined.insert(word);
        }
        match word {
            "newcommand" | "renewcommand" | "providecommand" | "def" => defines = true,
            "begin" => {
                if let Some(inner) = rest.strip_prefix('{') {
                    found.insert(&inner[..name(inner)]);
                }
            }
            // Two packages have one of these, and only one of them takes braces.
            "qty" if rest.starts_with(['{', '[']) => _ = found.insert("SI"),
            "qty" => _ = found.insert("dv"),
            _ => _ = found.insert(word),
        }
    }
    found.retain(|word| !defined.contains(word));
    found
}

/// The packages an equation needs.
fn packages(source: &str) -> Vec<&'static Package> {
    let words = words(source);
    let mut wanted: Vec<_> = PACKAGES
        .iter()
        .filter(|package| {
            matches!(package.name, "amsmath" | "amssymb")
                || package.words.iter().any(|word| words.contains(word))
        })
        .collect();
    // It has these too, and the two do not get along.
    if wanted.iter().any(|package| package.name == "physics") {
        wanted.retain(|package| package.name != "braket");
    }
    wanted
}

// ---------------------------------------------------------------- what LaTeX is given

/// Whether there are line breaks, and columns, that are not within an environment or braces.
fn breaks(source: &str) -> (bool, bool) {
    let (mut lines, mut columns) = (false, false);
    let mut depth = 0;
    let mut rest = source;
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        match c {
            '\\' if rest.starts_with("begin") => depth += 1,
            '\\' if rest.starts_with("end") => depth -= 1,
            '\\' => {
                lines |= depth == 0 && rest.starts_with('\\');
                rest = &rest[rest.chars().next().map_or(0, char::len_utf8)..];
            }
            '%' => rest = rest.find('\n').map_or("", |end| &rest[end..]),
            '{' => depth += 1,
            '}' => depth -= 1,
            '&' => columns |= depth == 0,
            _ => {}
        }
    }
    (lines, columns)
}

/// What is wrong with the braces, if they do not match.
fn braces(source: &str) -> Option<&'static str> {
    let mut open = 0;
    let mut chars = source.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => _ = chars.next(),
            '%' => _ = chars.by_ref().find(|&c| c == '\n'),
            '{' => open += 1,
            '}' if open == 0 => return Some("There is a } without a { before it."),
            '}' => open -= 1,
            _ => {}
        }
    }
    (open > 0).then_some("There is a { without a } after it.")
}

/// The equation as it can stand within a line, which is where it is set, for its size to be known.
fn formula(source: &str, display: bool) -> String {
    // An empty line would end the paragraph, and with it the equation.
    let lines: Vec<_> = unmarked(source.trim()).lines().filter(|line| !line.trim().is_empty()).collect();
    let mut text = lines.join("\n");
    for (from, open, close) in [
        ("align", "\\begin{aligned}", "\\end{aligned}"),
        ("flalign", "\\begin{aligned}", "\\end{aligned}"),
        ("split", "\\begin{aligned}", "\\end{aligned}"),
        ("alignat", "\\begin{alignedat}", "\\end{alignedat}"),
        ("gather", "\\begin{gathered}", "\\end{gathered}"),
        ("multline", "\\begin{multlined}", "\\end{multlined}"),
        ("eqnarray", "\\begin{array}{rcl}", "\\end{array}"),
        ("equation", "", ""),
        ("displaymath", "", ""),
        ("math", "", ""),
    ] {
        for star in ["", "*"] {
            text = text
                .replace(&format!("\\begin{{{from}{star}}}"), open)
                .replace(&format!("\\end{{{from}{star}}}"), close);
        }
    }
    if display {
        let around = match breaks(&text) {
            (_, true) => Some("aligned"),
            (true, false) => Some("gathered"),
            _ => None,
        };
        if let Some(around) = around {
            text = format!("\\begin{{{around}}}\n{text}\n\\end{{{around}}}");
        }
    }
    text
}

fn document(source: &str, display: bool) -> String {
    let formula = formula(source, display);
    let packages: String = packages(&formula)
        .iter()
        .map(|package| format!("\\quireneeds{{{}}}\n", package.name))
        .collect();
    let style = if display { "\\displaystyle" } else { "" };
    // Uses nothing that BasicTeX does not have, such as the `standalone` class.
    format!(
        r"\documentclass{{article}}
\def\quireneeds#1{{\IfFileExists{{#1.sty}}{{\usepackage{{#1}}}}{{\typeout{{QUIRE-MISSING #1}}}}}}
{packages}\newbox\quirebox
\makeatletter
\providecommand\lt{{<}}\providecommand\gt{{>}}
\def\label#1{{}}\let\notag\relax\let\nonumber\relax
\def\quiretag#1{{\qquad(\text{{#1}})}}\def\quiretagstar#1{{\qquad\text{{#1}}}}
\protected\def\tag{{\@ifstar\quiretagstar\quiretag}}
\let\dft@tag\tag
\makeatother
\begin{{document}}
\setbox\quirebox\hbox{{${style}
{formula}
$}}%
\typeout{{QUIRE-BOX \the\wd\quirebox\space\the\ht\quirebox\space\the\dp\quirebox}}%
\pdfhorigin0pt\pdfvorigin0pt\hoffset0pt\voffset0pt
\pdfpagewidth\dimexpr\wd\quirebox+{MARGIN}pt+{MARGIN}pt\relax
\pdfpageheight\dimexpr\ht\quirebox+\dp\quirebox+{MARGIN}pt+{MARGIN}pt\relax
\shipout\vbox{{\kern{MARGIN}pt\hbox{{\kern{MARGIN}pt\box\quirebox}}}}
\end{{document}}
"
    )
}

// ---------------------------------------------------------------- what it answers

/// Why an equation cannot be shown.
#[derive(Clone, Debug, PartialEq)]
pub enum Problem {
    NoLatex,
    /// What is not installed, and what to run to install it if that is known.
    Missing {
        packages: Vec<String>,
        command: Option<String>,
    },
    Wrong(String),
}

impl Problem {
    pub fn text(&self) -> String {
        match self {
            Self::NoLatex => "Equations are set with LaTeX, which is not on this computer yet.".into(),
            Self::Missing { packages, .. } => match packages.as_slice() {
                [only] => format!("This needs the LaTeX package {only}, which is not installed."),
                [all @ .., last] => format!(
                    "This needs the LaTeX packages {} and {last}, which are not installed.",
                    all.join(", ")
                ),
                [] => "This needs a LaTeX package that is not installed.".into(),
            },
            Self::Wrong(what) => what.clone(),
        }
    }

    /// What to run in a terminal to be rid of it.
    pub fn command(&self) -> Option<String> {
        match self {
            Self::NoLatex => Manager::here().map(|manager| manager.latex().into()),
            Self::Missing { command, .. } => command.clone(),
            Self::Wrong(_) => None,
        }
    }

    /// Whether installing something may solve it.
    pub fn wants_install(&self) -> bool {
        !matches!(self, Self::Wrong(_))
    }
}

/// What a log of LaTeX says.
#[derive(Debug, Default, PartialEq)]
struct Said {
    /// Width, height above the baseline and depth below it, in points.
    size: Option<[f32; 3]>,
    /// What to install.
    missing: Vec<String>,
    error: Option<String>,
}

fn read_log(log: &str) -> Said {
    let mut said = Said::default();
    let mut miss = |package: &str| {
        if !package.is_empty() && !said.missing.iter().any(|known| known == package) {
            said.missing.push(package.to_owned());
        }
    };
    let mut lines = log.lines();
    while let Some(line) = lines.next() {
        if let Some(name) = line.strip_prefix("QUIRE-MISSING ") {
            let known = PACKAGES.iter().find(|package| package.name == name.trim());
            known.map_or(&[][..], |known| known.install).iter().for_each(|name| miss(name));
        } else if let Some(sizes) = line.strip_prefix("QUIRE-BOX ") {
            let mut sizes = sizes.split_whitespace().map(|size| size.trim_end_matches("pt").parse());
            if let (Some(Ok(width)), Some(Ok(height)), Some(Ok(depth))) =
                (sizes.next(), sizes.next(), sizes.next())
            {
                said.size = Some([width, height, depth]);
            }
        } else if let Some(error) = line.strip_prefix("! ")
            && said.error.is_none()
            && !error.starts_with(' ')
        {
            // A file that a package needs in turn, most often named after what has it.
            let file = error.split_once("File `").and_then(|(_, rest)| rest.split_once("' not found"));
            if let Some((file, _)) = file {
                let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
                match PACKAGES.iter().find(|package| package.name == stem) {
                    Some(known) => known.install.iter().for_each(|name| miss(name)),
                    None => miss(stem),
                }
            }
            // Fonts, as in "Font U/rsfs/m/n/10=rsfs10 at 10.0pt not loadable: Metric (TFM) file".
            let font = error
                .split_once("I can't find file `")
                .map(|(_, font)| font)
                .or_else(|| {
                    let (font, _) = error.split_once("not loadable")?;
                    font.split_once('=').map(|(_, font)| font)
                });
            let font = font.and_then(|font| FONTS.iter().find(|(start, _)| font.starts_with(start)));
            if let Some((_, package)) = font {
                miss(package);
            }
            let mut text = error.replacen("LaTeX Error: ", "", 1);
            if text.starts_with("Undefined control sequence") {
                // The line after ends where reading stopped, which is with what is not known.
                let place = lines.by_ref().find(|line| line.starts_with("l."));
                let word = place.and_then(|place| place.rfind('\\').map(|at| place[at..].trim()));
                if let Some(word) = word {
                    text = format!("LaTeX does not know {word}.");
                }
            }
            said.error = Some(text);
        }
    }
    said
}

// ---------------------------------------------------------------- running it

/// What installs programs on this Linux, which is what has LaTeX in most cases.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Manager {
    Dnf,
    Pacman,
    Apt,
    Zypper,
}

impl Manager {
    fn here() -> Option<Self> {
        let all = [("dnf", Self::Dnf), ("pacman", Self::Pacman), ("zypper", Self::Zypper), ("apt", Self::Apt)];
        all.into_iter().find(|(name, _)| linux::program(name).is_some()).map(|(_, manager)| manager)
    }

    /// Installs as much LaTeX as equations commonly need.
    fn latex(self) -> &'static str {
        match self {
            Self::Dnf => "sudo dnf install texlive-scheme-basic texlive-collection-latexrecommended",
            Self::Pacman => "sudo pacman -S texlive-latex texlive-latexrecommended",
            Self::Apt => "sudo apt install texlive-latex-recommended",
            Self::Zypper => "sudo zypper install texlive-collection-latexrecommended",
        }
    }

    /// Installs packages by the names that TeX Live has for them.
    fn packages(self, packages: &[String]) -> String {
        let each = |start: &str| {
            let names = packages.iter().map(|package| format!(" texlive-{package}"));
            format!("{start}{}", names.collect::<String>())
        };
        match self {
            Self::Dnf => each("sudo dnf install"),
            Self::Zypper => each("sudo zypper install"),
            // These only have them in large bundles.
            Self::Pacman => "sudo pacman -S texlive-latexextra texlive-mathscience texlive-fontsextra".into(),
            Self::Apt => "sudo apt install texlive-latex-extra texlive-science texlive-fonts-extra".into(),
        }
    }
}

fn folders(within: &Path) -> Vec<PathBuf> {
    fs::read_dir(within).into_iter().flatten().flatten().map(|own| own.path()).collect()
}

/// The folder with `pdflatex` in it. That of TeX Live's own installer is seldom on the PATH of a desktop.
fn programs() -> Option<PathBuf> {
    let mut places: Vec<PathBuf> = env::var_os("PATH").iter().flat_map(env::split_paths).collect();
    let home = PathBuf::from(env::var_os("HOME").unwrap_or_default());
    // Newest first.
    let mut years = folders(Path::new("/usr/local/texlive"));
    years.extend(folders(Path::new("/opt/texlive")));
    years.extend(folders(&home.join("texlive")));
    years.sort_by_key(|year| year.file_name().map(ToOwned::to_owned));
    years.push(home.join(".TinyTeX"));
    for year in years.iter().rev() {
        places.extend(folders(&year.join("bin")));
    }
    places.into_iter().find(|place| place.join("pdflatex").is_file())
}

/// What installs `packages` in the TeX whose programs are in `bin`.
fn install(bin: &Path, packages: &[String]) -> Option<String> {
    if packages.is_empty() {
        return None;
    }
    // From `<root>/bin/<platform>/pdflatex`, whatever links lead there. That of a distribution is made of
    // its packages, and `tlmgr` is not to be used on it.
    let real = fs::canonicalize(bin.join("pdflatex")).ok()?;
    let own = real.ancestors().nth(4).filter(|root| root.join("tlpkg").is_dir() && root.join("bin").is_dir());
    let (Some(root), true) = (own, bin.join("tlmgr").is_file() && !bin.starts_with("/usr/bin")) else {
        return Manager::here().map(|manager| manager.packages(packages));
    };
    let known = env::var_os("PATH").is_some_and(|path| env::split_paths(&path).any(|place| place == bin));
    let mine = env::var_os("HOME").is_some_and(|home| root.starts_with(home));
    let tlmgr = match (mine, known) {
        (true, true) => "tlmgr".to_owned(),
        // `sudo` does not look where the person does.
        _ => bin.join("tlmgr").to_string_lossy().replace(' ', "\\ "),
    };
    Some(format!("{}{tlmgr} install {}", if mine { "" } else { "sudo " }, packages.join(" ")))
}

/// An equation as LaTeX has set it, in points.
struct Typeset {
    pdf: Vec<u8>,
    width: f32,
    height: f32,
    depth: f32,
}

/// Removes a folder once done with it, however that comes about.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok();
    }
}

fn typeset(source: &str, display: bool) -> Result<Typeset, Problem> {
    let bin = programs().ok_or(Problem::NoLatex)?;
    run(&bin, source, display)
}

fn run(bin: &Path, source: &str, display: bool) -> Result<Typeset, Problem> {
    let failed = |error: std::io::Error| Problem::Wrong(format!("LaTeX could not be run: {error}"));

    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    let scratch = Scratch(env::temp_dir().join(format!("quire-tex-{}-{count}", std::process::id())));
    let folder = &scratch.0;
    fs::create_dir_all(folder).map_err(failed)?;
    fs::write(folder.join("equation.tex"), document(source, display)).map_err(failed)?;

    let known = env::var_os("PATH").unwrap_or_default();
    let path = env::join_paths(std::iter::once(bin.to_owned()).chain(env::split_paths(&known)));
    let mut command = Command::new(bin.join("pdflatex"));
    command
        // Notes come from anywhere, so no equation gets to start other programs.
        .args(["-no-shell-escape", "-interaction=nonstopmode", "-halt-on-error", "equation.tex"])
        .current_dir(folder)
        .env("PATH", path.unwrap_or(known))
        .env("openout_any", "p")
        // Or lines of the log are broken in the middle of words.
        .env("max_print_line", "1000")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = command.spawn().map_err(failed)?;
    let start = Instant::now();
    while child.try_wait().map_err(failed)?.is_none() {
        if start.elapsed() > LIMIT {
            child.kill().ok();
            child.wait().ok();
            return Err(Problem::Wrong("LaTeX did not come to an end with this.".into()));
        }
        thread::sleep(Duration::from_millis(5));
    }

    let log = fs::read(folder.join("equation.log")).unwrap_or_default();
    let said = read_log(&String::from_utf8_lossy(&log));
    if !said.missing.is_empty() {
        let command = install(bin, &said.missing);
        return Err(Problem::Missing { packages: said.missing, command });
    }
    if let Some(error) = said.error {
        // What LaTeX says of these is about how it tried to go on.
        return Err(Problem::Wrong(braces(source).map_or(error, str::to_owned)));
    }
    let pdf = fs::read(folder.join("equation.pdf")).ok();
    match (pdf, said.size) {
        (Some(pdf), Some([width, height, depth])) => Ok(Typeset {
            pdf,
            width,
            height,
            depth,
        }),
        _ => Err(Problem::Wrong("LaTeX made nothing of this.".into())),
    }
}

/// An equation as HTML that browsers understand. Where LaTeX does not get along with it, there is none.
/// This waits for LaTeX.
pub fn html(source: &str, display: bool) -> Option<String> {
    let Typeset { pdf, width, height, depth } = typeset(source, display).ok()?;
    // Fine enough for paper.
    const ZOOM: f32 = 8.;
    let (wide, high) = (width + 2. * MARGIN, height + depth + 2. * MARGIN);
    let zoom = ZOOM.min(LONGEST / wide.max(high));
    let png = linux::pdf_page(&pdf, (wide * zoom).ceil() as u32, (high * zoom).ceil() as u32)?;
    let png = quire_core::html::base64(&png);
    // In parts of the size of the text, which LaTeX has as ten points.
    let em = |points: f32| points / 10. * ENLARGED;
    Some(format!(
        "<img style=\"width:{:.3}em;height:{:.3}em;vertical-align:{:.3}em;margin:0 {:.3}em;border-radius:0\" \
         src=\"data:image/png;base64,{png}\">",
        em(wide),
        em(high),
        -em(depth + MARGIN),
        -em(MARGIN),
    ))
}

// ---------------------------------------------------------------- pictures

/// An equation ready to be put on screen.
#[derive(Clone)]
pub struct Drawn {
    image: Arc<RenderImage>,
    /// The picture, with the margin around the equation.
    size: Size<Pixels>,
    margin: Pixels,
    /// From the top of the picture to the baseline.
    baseline: Pixels,
}

impl Drawn {
    /// How much room it takes in a line of text.
    pub fn advance(&self) -> Pixels {
        self.size.width - self.margin * 2.
    }

    /// The same at a share of its size.
    pub fn scaled(&self, by: f32) -> Self {
        Self {
            image: self.image.clone(),
            size: self.size.map(|side| side * by),
            margin: self.margin * by,
            baseline: self.baseline * by,
        }
    }

    /// Draws it with its left edge and its baseline where `at` is.
    pub fn paint_at(&self, at: gpui::Point<Pixels>, window: &mut Window) {
        let origin = point(at.x - self.margin, at.y - self.baseline);
        self.paint(Bounds::new(origin, self.size), window);
    }

    /// Draws it in the middle of `bounds`, smaller if it would not fit.
    fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window) {
        let fit = (bounds.size.width / self.size.width)
            .min(bounds.size.height / self.size.height)
            .min(1.);
        let size = self.size.map(|side| side * fit);
        // On whole pixels, or it would be blurred.
        let scale = window.scale_factor();
        let whole = |at: Pixels| px((f32::from(at) * scale).round() / scale);
        let origin = point(
            whole(bounds.left() + (bounds.size.width - size.width) / 2.),
            whole(bounds.top() + (bounds.size.height - size.height) / 2.),
        );
        let place = Bounds::new(origin, size);
        window.paint_image(place, place, Corners::default(), self.image.clone(), 0, false).ok();
    }

    /// As an element of its own.
    pub fn element(self) -> impl IntoElement {
        let size = self.size;
        div().w(size.width).max_w_full().h(size.height).child(
            canvas(|_, _, _| (), move |bounds, _, window, _| self.paint(bounds, window)).size_full(),
        )
    }
}

/// Black turns into the colour of the text, and other colours stay what they are.
fn tint(pixel: [u8; 4], ink: Rgba) -> [u8; 4] {
    let [blue, green, red, alpha] = pixel;
    if alpha == 0 {
        return [0; 4];
    }
    // As drawn, the colours are already multiplied by the alpha.
    let own = [blue, green, red].map(|part| (f32::from(part) / f32::from(alpha)).min(1.));
    let dark = 1. - own.iter().fold(0_f32, |most, &part| most.max(part));
    let mix = |own: f32, ink: f32| ((own + ink * dark).clamp(0., 1.) * 255.).round() as u8;
    let solid = 1. + (ink.a - 1.) * dark;
    [
        mix(own[0], ink.b),
        mix(own[1], ink.g),
        mix(own[2], ink.r),
        (f32::from(alpha) * solid).round() as u8,
    ]
}

/// The picture of a PDF at `zoom` pixels to the point of TeX.
fn picture(pdf: &[u8], width: f32, height: f32, zoom: f32, ink: Rgba) -> Option<Arc<RenderImage>> {
    let (wide, high) = ((width * zoom).ceil() as u32, (height * zoom).ceil() as u32);
    let png = linux::pdf_page(pdf, wide, high)?;
    let mut drawn = image::load_from_memory(&png).ok()?.into_rgba8();
    for pixel in drawn.pixels_mut() {
        // A PNG has red first and its colours as they are. GPUI wants blue first.
        let [red, green, blue, alpha] = pixel.0;
        let over = |part: u8| (u32::from(part) * u32::from(alpha) / 255) as u8;
        pixel.0 = tint([over(blue), over(green), over(red), alpha], ink);
    }
    Some(Arc::new(RenderImage::new(vec![Frame::new(drawn)])))
}

// ---------------------------------------------------------------- keeping them

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    source: String,
    display: bool,
}

/// A picture is for one size of the text, one screen and one colour.
type Tone = [u32; 6];

struct Made {
    result: Result<Typeset, Problem>,
    pictures: RefCell<HashMap<Tone, Drawn>>,
    /// Set only because it was passed through while typing.
    draft: bool,
    /// To be tried again, as something may have been installed.
    stale: bool,
}

/// Every equation set since the app was opened, shared by all pages.
pub struct Tex {
    made: HashMap<Key, Made>,
    waiting: VecDeque<(Key, bool)>,
    running: HashSet<Key>,
    /// What is being typed, until there is a pause.
    draft: Option<(Key, Task<()>)>,
    /// The last that worked of the equation being typed, by where that is.
    last: Option<(u64, Key)>,
}

struct Shared(Entity<Tex>);

impl Global for Shared {}

/// How an equation stands.
pub enum Shown {
    Waiting,
    Drawn(Drawn),
    Faulty(Problem),
}

/// Tells when an equation is done.
pub fn shared(cx: &mut App) -> Entity<Tex> {
    if !cx.has_global::<Shared>() {
        let tex = cx.new(|_| Tex {
            made: HashMap::new(),
            waiting: VecDeque::new(),
            running: HashSet::new(),
            draft: None,
            last: None,
        });
        cx.set_global(Shared(tex));
    }
    cx.global::<Shared>().0.clone()
}

/// How equations are to look: the size of the text around them, its colour, and the pixels to a
/// point of the screen.
#[derive(Clone, Copy)]
pub struct Tones {
    pub size: Pixels,
    pub color: Hsla,
    pub scale: f32,
}

/// The equation, or how far along it is. `typing` says where, if it is being typed there.
pub fn show(source: &str, display: bool, tones: Tones, typing: Option<u64>, cx: &mut App) -> Shown {
    let key = Key {
        source: source.trim().to_owned(),
        display,
    };
    shared(cx).update(cx, |tex, cx| {
        tex.ask(&key, typing.is_some(), cx);
        let Some(made) = tex.made.get(&key) else {
            return Shown::Waiting;
        };
        match &made.result {
            Ok(_) => {
                if let Some(place) = typing {
                    tex.last = Some((place, key.clone()));
                }
                made.draw(tones).map_or(Shown::Waiting, Shown::Drawn)
            }
            Err(problem) => Shown::Faulty(problem.clone()),
        }
    })
}

/// What there was of the equation being typed at `place` when it last worked.
pub fn last(place: u64, tones: Tones, cx: &mut App) -> Option<Drawn> {
    let tex = shared(cx);
    let tex = tex.read(cx);
    let (_, key) = tex.last.as_ref().filter(|(own, _)| *own == place)?;
    tex.made.get(key)?.draw(tones)
}

/// Why an equation that was asked for cannot be shown, if it cannot.
pub fn problem(source: &str, display: bool, cx: &mut App) -> Option<Problem> {
    let key = Key {
        source: source.trim().to_owned(),
        display,
    };
    shared(cx).read(cx).made.get(&key)?.result.as_ref().err().cloned()
}

/// Tries again what failed for want of something that may be there now.
pub fn retry(cx: &mut App) {
    shared(cx).update(cx, |tex, cx| {
        let mut any = false;
        for made in tex.made.values_mut() {
            if matches!(&made.result, Err(problem) if problem.wants_install()) {
                made.stale = true;
                any = true;
            }
        }
        if any {
            cx.notify();
        }
    });
}

/// The equations within a text, which are the runs of that style.
pub fn within(text: &RichText) -> impl Iterator<Item = (Range<usize>, &Style)> {
    text.ranges().filter(|(range, style)| style.math && !text.as_str()[range.clone()].trim().is_empty())
}

/// The height that lines of `text` need for the equations in it.
pub fn line_height(text: &RichText, look: &Look, cx: &App) -> Pixels {
    let Some(tex) = cx.try_global::<Shared>() else {
        return look.line_height;
    };
    let tex = tex.0.read(cx);
    let em = f32::from(look.size);
    let zoom = em * ENLARGED / 10.;
    let mut least = f32::from(look.line_height);
    for (range, _) in within(text) {
        let key = Key {
            source: text.as_str()[range].trim().to_owned(),
            display: false,
        };
        if let Some(Ok(set)) = tex.made.get(&key).map(|made| &made.result) {
            // Text stands about this much above the middle of its line.
            let rise = em * 0.36;
            least = least
                .max((set.height * zoom - rise) * 2. + 4.)
                .max((set.depth * zoom + rise) * 2. + 4.);
        }
    }
    px(least.ceil())
}

impl Made {
    fn draw(&self, tones: Tones) -> Option<Drawn> {
        let set = self.result.as_ref().ok()?;
        let ink = Rgba::from(tones.color);
        let tone = [f32::from(tones.size), tones.scale, ink.r, ink.g, ink.b, ink.a].map(f32::to_bits);
        if let Some(drawn) = self.pictures.borrow().get(&tone) {
            return Some(drawn.clone());
        }
        let (width, height) = (set.width + MARGIN * 2., set.height + set.depth + MARGIN * 2.);
        let zoom = f32::from(tones.size) * ENLARGED / 10.;
        // A picture that would be too large for the screen's memory is a coarser one.
        let fine = (zoom * tones.scale).min(LONGEST / width.max(height));
        let image = picture(&set.pdf, width, height, fine, ink)?;
        let pixels = image.size(0);
        let side = |pixels: gpui::DevicePixels| px(i32::from(pixels) as f32 * zoom / fine);
        let drawn = Drawn {
            size: size(side(pixels.width), side(pixels.height)),
            margin: px(MARGIN * zoom),
            baseline: px((set.height + MARGIN) * zoom),
            image,
        };
        self.pictures.borrow_mut().insert(tone, drawn.clone());
        Some(drawn)
    }
}

impl Tex {
    /// Sees to it that an equation is set, unless it has been.
    fn ask(&mut self, key: &Key, typing: bool, cx: &mut Context<Self>) {
        if let Some(made) = self.made.get_mut(key) {
            made.draft &= typing;
            if !std::mem::take(&mut made.stale) {
                return;
            }
        }
        if key.source.is_empty()
            || self.running.contains(key)
            || self.waiting.iter().any(|(waiting, _)| waiting == key)
            || self.draft.as_ref().is_some_and(|(draft, _)| draft == key)
        {
            return;
        }
        if !typing {
            self.waiting.push_back((key.clone(), false));
            return self.advance(cx);
        }
        let next = key.clone();
        let pause = cx.spawn(async move |tex, cx| {
            cx.background_executor().timer(PAUSE).await;
            tex.update(cx, |tex, cx| {
                // Ahead of the rest of the page, as someone is watching this one.
                tex.waiting.push_front((next, true));
                tex.advance(cx);
                tex.draft = None;
            })
            .ok();
        });
        // Which gives up on what was typed before.
        self.draft = Some((key.clone(), pause));
    }

    fn advance(&mut self, cx: &mut Context<Self>) {
        while self.running.len() < ATONCE
            && let Some((key, draft)) = self.waiting.pop_front()
        {
            self.running.insert(key.clone());
            let own = key.clone();
            let work = cx.background_spawn(async move { typeset(&own.source, own.display) });
            cx.spawn(async move |tex, cx| {
                let result = work.await;
                tex.update(cx, |tex, cx| tex.finish(key, draft, result, cx)).ok();
            })
            .detach();
        }
    }

    fn finish(
        &mut self,
        key: Key,
        draft: bool,
        result: Result<Typeset, Problem>,
        cx: &mut Context<Self>,
    ) {
        self.running.remove(&key);
        if draft {
            // Of all that was passed through on the way here only the last that worked is of use.
            let worked = result.is_ok();
            let last = self.last.as_ref().map(|(_, key)| key);
            let gone = self
                .made
                .extract_if(|key, made| made.draft && (worked || Some(key) != last))
                .map(|(_, made)| made);
            for made in gone {
                for drawn in made.pictures.into_inner().into_values() {
                    cx.drop_image(drawn.image, None);
                }
            }
        }
        let made = Made {
            result,
            pictures: RefCell::default(),
            draft,
            stale: false,
        };
        self.made.insert(key, made);
        self.advance(cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(source: &str) -> Vec<&'static str> {
        packages(source).iter().skip(2).map(|package| package.name).collect()
    }

    #[test]
    fn packages_are_loaded_for_what_uses_them() {
        assert!(names(r"\frac{a}{b} \\ \{x\}").is_empty());
        assert_eq!(names(r"\ce{H2O}"), ["mhchem"]);
        assert_eq!(names(r"\begin{tikzcd} A \arrow[r] & B \end{tikzcd}"), ["tikz-cd"]);
        assert_eq!(names(r"\cancel{x} \mathscr{L}"), ["mathrsfs", "cancel"]);
        // Not the start of another command, nor one the equation makes itself.
        assert!(names(r"\cdot \center").is_empty());
        assert!(names(r"\newcommand{\abs}[1]{|#1|} \abs{x}").is_empty());
        assert_eq!(names(r"\qty{5}{\metre}"), ["siunitx"]);
        assert_eq!(names(r"\qty(\frac12)"), ["physics"]);
        assert_eq!(names(r"\bra{a}"), ["braket"]);
        assert_eq!(names(r"\bra{a} \dv{x}"), ["physics"]);
    }

    #[test]
    fn marks_around_a_pasted_equation_go() {
        assert_eq!(unmarked("$$ x $$"), "x");
        assert_eq!(unmarked("$x$"), "x");
        assert_eq!(unmarked("\\[\nx\n\\]"), "x");
        assert_eq!(unmarked("\\(x\\)"), "x");
        assert_eq!(unmarked("$a$ and $b$"), "$a$ and $b$");
        assert_eq!(unmarked("$5\\$"), "$5\\$");
        assert_eq!(unmarked("$"), "$");
        assert_eq!(unmarked(" x\n"), " x\n");
    }

    #[test]
    fn displays_fit_within_a_line() {
        assert_eq!(formula("a\n\n b", true), "a\n b");
        assert_eq!(
            formula(r"\begin{align*}a&=b\end{align*}", true),
            r"\begin{aligned}a&=b\end{aligned}"
        );
        assert_eq!(formula(r"\begin{equation}x\end{equation}", true), "x");
        assert_eq!(formula(r"a \\ b", true), "\\begin{gathered}\na \\\\ b\n\\end{gathered}");
        assert_eq!(formula(r"a &= b", true), "\\begin{aligned}\na &= b\n\\end{aligned}");
        let matrix = r"\begin{pmatrix}1 & 2 \\ 3 & 4\end{pmatrix} \& % & \\";
        assert_eq!(formula(matrix, true), matrix);
    }

    #[test]
    fn braces_are_matched() {
        assert_eq!(braces(r"\frac{a}{b} \{ % {"), None);
        assert_eq!(braces("\\frac{a"), Some("There is a { without a } after it."));
        assert_eq!(braces("a}"), Some("There is a } without a { before it."));
    }

    #[test]
    fn logs_are_understood() {
        assert_eq!(read_log("x\nQUIRE-BOX 82.6pt 14.7pt 9.1pt\n[1]").size, Some([82.6, 14.7, 9.1]));
        let said = read_log("QUIRE-MISSING mhchem\nQUIRE-MISSING cancel\n! Undefined control sequence.\nl.9 \\ce\n");
        assert_eq!(said.missing, ["mhchem", "chemgreek", "cancel"]);
        let said = read_log("! LaTeX Error: File `chemgreek.sty' not found.\n");
        assert_eq!(said.missing, ["chemgreek"]);
        assert_eq!(read_log("! I can't find file `rsfs10'.").missing, ["rsfs"]);
        let font = "! Font U/rsfs/m/n/10=rsfs10 at 10.0pt not loadable: Metric (TFM) file not found.";
        assert_eq!(read_log(font).missing, ["rsfs"]);
        let said = read_log("! Undefined control sequence.\nl.15 a + \\foo\n          x\n!  ==> Fatal error\n");
        assert_eq!(said.error.as_deref(), Some("LaTeX does not know \\foo."));
        assert!(said.missing.is_empty());
    }

    #[test]
    fn colors_of_an_equation_stay_and_black_follows_the_text() {
        let white = Rgba { r: 1., g: 1., b: 1., a: 0.8 };
        assert_eq!(tint([0, 0, 0, 255], white), [255, 255, 255, 204]);
        assert_eq!(tint([0, 0, 255, 255], white), [0, 0, 255, 255]);
        assert_eq!(tint([0, 0, 128, 128], white), [0, 0, 255, 128]);
        assert_eq!(tint([0, 0, 0, 0], white), [0, 0, 0, 0]);
    }

    #[test]
    fn packages_come_from_the_distribution() {
        let all = ["siunitx", "bbm"].map(str::to_owned);
        assert_eq!(Manager::Dnf.packages(&all), "sudo dnf install texlive-siunitx texlive-bbm");
        assert!(Manager::Pacman.packages(&all).starts_with("sudo pacman -S texlive-"));
    }

    /// With the LaTeX that is there, if there is one.
    #[test]
    fn latex_sets_equations() {
        if programs().is_none() {
            return;
        }
        let set = |source| typeset(source, true).map(|set| (set.width, set.height + set.depth));
        for source in [
            r"\int_0^\infty e^{-x^2}\,dx = \frac{\sqrt\pi}{2}",
            "\\begin{align}\n a &= b \\tag{1} \\\\\n\n c &= d \\label{x} \\nonumber\n\\end{align}",
            r"\begin{equation*}\begin{split} a &= b \\ &= c \end{split}\end{equation*}",
            r"a \\ b",
            r"x % and a remark",
            r"\color{red} x \lt y \tag*{*}",
            r"\text{für } f\colon A \to B",
            r"\coloneqq \bm{v}",
        ] {
            let (width, height) = set(source).unwrap_or_else(|problem| panic!("{source}: {problem:?}"));
            assert!(width > 5. && height > 3., "{source}");
        }
        assert_eq!(set(r"x + \nosuch"), Err(Problem::Wrong("LaTeX does not know \\nosuch.".into())));
        for source in [r"\frac{a", "}", r"\left( x", "x^2^3", r"\end{document}"] {
            assert!(matches!(set(source), Err(Problem::Wrong(_))), "{source}");
        }
        let made = typeset("x", false).ok().unwrap();
        let ink = Rgba { r: 0., g: 0., b: 0., a: 1. };
        assert_eq!(picture(&made.pdf, made.width, made.height, 4., ink).is_some(), linux::program("pdftocairo").is_some());
    }
}
