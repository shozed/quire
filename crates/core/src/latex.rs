//! Sets equations with the LaTeX that is on this computer, and says what to install when it lacks something.
//!
//! Each equation is a run of `pdflatex`, which takes about a tenth of a second and makes a PDF.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Once;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use crate::edit::unmarked;

/// Where to get LaTeX from.
pub const SITE: &str = own::SITE;

/// Some equations never end, such as `\loop\iftrue\repeat`.
const LIMIT: Duration = Duration::from_secs(20);
/// The first run of a new MiKTeX, or of one that was updated, makes what all others start from, which has
/// been seen to take over ten seconds.
const FIRST: Duration = Duration::from_secs(180);
/// Around each equation, in points, as glyphs may reach out of their boxes.
pub const MARGIN: f32 = 2.;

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
            "coloneqq",
            "Coloneqq",
            "eqqcolon",
            "vcentcolon",
            "dblcolon",
            "prescript",
            "mathclap",
            "mathllap",
            "mathrlap",
            "underbracket",
            "overbracket",
            "xleftrightarrow",
            "xLeftarrow",
            "xRightarrow",
            "xLeftrightarrow",
            "xhookleftarrow",
            "xhookrightarrow",
            "xmapsto",
            "splitfrac",
            "DeclarePairedDelimiter",
            "dcases",
            "rcases",
            "drcases",
            "psmallmatrix",
            "bsmallmatrix",
            "multlined",
        ],
    ),
    package(
        "xcolor",
        &["xcolor"],
        &["color", "textcolor", "colorbox", "fcolorbox", "definecolor"],
    ),
    package("bm", &["tools"], &["bm"]),
    package("mathrsfs", &["jknapltx", "rsfs"], &["mathscr"]),
    package(
        "cancel",
        &["cancel"],
        &["cancel", "bcancel", "xcancel", "cancelto"],
    ),
    package("mhchem", &["mhchem", "chemgreek"], &["ce", "pu"]),
    package(
        "physics",
        &["physics"],
        &[
            "dv",
            "pdv",
            "fdv",
            "dd",
            "abs",
            "norm",
            "ev",
            "expval",
            "mel",
            "matrixel",
            "comm",
            "acomm",
            "grad",
            "curl",
            "laplacian",
            "vb",
            "va",
            "vu",
            "qq",
            "ketbra",
            "dyad",
            "Tr",
            "eval",
            "mqty",
            "pmqty",
            "bmqty",
        ],
    ),
    package(
        "siunitx",
        &["siunitx"],
        &[
            "SI", "si", "unit", "num", "ang", "SIrange", "qtyrange", "numrange",
        ],
    ),
    package(
        "braket",
        &["braket"],
        &["bra", "ket", "braket", "Bra", "Ket", "Braket"],
    ),
    package("tikz", &["pgf"], &["tikz", "tikzpicture"]),
    package("tikz-cd", &["tikz-cd"], &["tikzcd"]),
    package(
        "stmaryrd",
        &["stmaryrd"],
        &[
            "llbracket",
            "rrbracket",
            "llparenthesis",
            "rrparenthesis",
            "llceil",
            "rrceil",
            "llfloor",
            "rrfloor",
            "mapsfrom",
            "longmapsfrom",
            "Mapsto",
            "Mapsfrom",
            "lightning",
            "shortrightarrow",
            "shortleftarrow",
            "bigsqcap",
            "interleave",
        ],
    ),
    package(
        "esint",
        &["esint", "esint-type1"],
        &[
            "oiint",
            "varoiint",
            "fint",
            "sqint",
            "ointctrclockwise",
            "varointclockwise",
        ],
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
            rest = rest
                .get(rest.chars().next().map_or(0, char::len_utf8)..)
                .unwrap_or_default();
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
    let lines: Vec<_> = unmarked(source.trim())
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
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
            Self::NoLatex => own::NONE.into(),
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
            Self::NoLatex => own::latex(),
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
            known
                .map_or(&[][..], |known| known.install)
                .iter()
                .for_each(|name| miss(name));
        } else if let Some(sizes) = line.strip_prefix("QUIRE-BOX ") {
            let mut sizes = sizes
                .split_whitespace()
                .map(|size| size.trim_end_matches("pt").parse());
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
            let file = error
                .split_once("File `")
                .and_then(|(_, rest)| rest.split_once("' not found"));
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
            let font =
                font.and_then(|font| FONTS.iter().find(|(start, _)| font.starts_with(start)));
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

// ---------------------------------------------------------------- where it is

fn folders(within: &Path) -> Vec<PathBuf> {
    fs::read_dir(within)
        .into_iter()
        .flatten()
        .flatten()
        .map(|own| own.path())
        .collect()
}

/// Whether it is MiKTeX that has its programs in `bin`.
fn is_miktex(bin: &Path) -> bool {
    bin.join(format!("miktex{}", env::consts::EXE_SUFFIX))
        .is_file()
}

/// Has a program run without a window of its own flashing up.
fn quiet(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

#[cfg(target_os = "macos")]
mod own {
    use super::*;

    pub const SITE: &str = "https://www.tug.org/mactex/morepackages.html";
    pub const NONE: &str = "Equations are set with LaTeX, which is not on this Mac yet. \
                            BasicTeX is a small one that will do.";

    /// What installs LaTeX itself.
    pub fn latex() -> Option<String> {
        ["/opt/homebrew/bin/brew", "/usr/local/bin/brew"]
            .iter()
            .any(|brew| Path::new(brew).exists())
            .then(|| "brew install --cask basictex".into())
    }

    /// The folder with `pdflatex` in it. Apps are not told the PATH that Terminal has.
    pub fn programs() -> Option<PathBuf> {
        let mut places = vec![PathBuf::from("/Library/TeX/texbin")];
        // Newest first.
        let mut years = folders(Path::new("/usr/local/texlive"));
        years.sort();
        for year in years.iter().rev() {
            places.extend(folders(&year.join("bin")));
        }
        places.extend(["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"].map(PathBuf::from));
        places.extend(env::var_os("PATH").iter().flat_map(env::split_paths));
        places
            .into_iter()
            .find(|place| place.join("pdflatex").is_file())
    }

    /// What installs `packages` in the TeX whose programs are in `bin`.
    pub fn install(bin: &Path, packages: &[String]) -> Option<String> {
        let tlmgr = bin.join("tlmgr");
        if packages.is_empty() || !tlmgr.exists() {
            return None;
        }
        // From `<root>/bin/<platform>/pdflatex`, whatever links lead there.
        let real = fs::canonicalize(bin).ok()?;
        let root = real.ancestors().nth(2)?;
        // Whether the list of what is installed can be written to. Opening it changes nothing.
        let own = fs::OpenOptions::new()
            .append(true)
            .open(root.join("tlpkg/texlive.tlpdb"))
            .is_ok();
        let sudo = if own { "" } else { "sudo " };
        // The installer of MacTeX and BasicTeX puts this folder on the PATH of Terminal.
        let tlmgr = if bin == Path::new("/Library/TeX/texbin") {
            "tlmgr".into()
        } else {
            tlmgr.to_string_lossy().replace(' ', "\\ ")
        };
        Some(format!("{sudo}{tlmgr} install {}", packages.join(" ")))
    }
}

#[cfg(windows)]
mod own {
    use super::*;

    pub const SITE: &str = "https://miktex.org/download";
    pub const NONE: &str = "Equations are set with LaTeX, which is not on this computer yet. \
                            MiKTeX is one that will do.";

    /// How Windows has the names of programs.
    const EXE: &str = env::consts::EXE_SUFFIX;

    /// What installs LaTeX itself.
    pub fn latex() -> Option<String> {
        Some("winget install MiKTeX.MiKTeX".into())
    }

    /// The folder with `pdflatex` in it. What was installed since the app was opened is not on its PATH yet.
    pub fn programs() -> Option<PathBuf> {
        let mut places: Vec<PathBuf> = env::var_os("PATH")
            .iter()
            .flat_map(env::split_paths)
            .collect();
        let home = |name: &str| env::var_os(name).map(PathBuf::from).unwrap_or_default();
        for place in [home("LOCALAPPDATA").join("Programs"), home("ProgramFiles")] {
            let bin = place.join("MiKTeX").join("miktex").join("bin");
            places.extend(folders(&bin));
            places.push(bin);
        }
        // Newest first.
        let drive = env::var("SystemDrive").unwrap_or_default();
        let mut years = folders(Path::new(&format!("{drive}/texlive")));
        years.sort();
        years.push(home("APPDATA").join("TinyTeX"));
        for year in years.iter().rev() {
            places.extend(folders(&year.join("bin")));
        }
        places
            .into_iter()
            .find(|place| place.join(format!("pdflatex{EXE}")).is_file())
    }

    /// What installs `packages` in the TeX whose programs are in `bin`.
    pub fn install(bin: &Path, packages: &[String]) -> Option<String> {
        if packages.is_empty() {
            return None;
        }
        let (program, verb) = if is_miktex(bin) {
            // Its `install` stops at the first package that is there already.
            (format!("miktex{EXE}"), "packages require")
        } else {
            ("tlmgr.bat".to_owned(), "install")
        };
        let whole = bin.join(&program);
        if !whole.is_file() {
            return None;
        }
        let known = env::var_os("PATH")
            .is_some_and(|path| env::split_paths(&path).any(|place| place == bin));
        let program = if known {
            program.split('.').next().unwrap_or_default().to_owned()
        } else {
            format!("& \"{}\"", whole.display())
        };
        Some(format!("{program} {verb} {}", packages.join(" ")))
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod own {
    use super::*;

    pub const SITE: &str = "https://tug.org/texlive/";
    pub const NONE: &str = "Equations are set with LaTeX, which is not on this computer yet.";

    /// What installs LaTeX itself.
    pub fn latex() -> Option<String> {
        Manager::here().map(|manager| manager.latex().into())
    }

    /// The folder with `pdflatex` in it. That of TeX Live's own installer is seldom on the PATH of a desktop.
    pub fn programs() -> Option<PathBuf> {
        let mut places: Vec<PathBuf> = env::var_os("PATH")
            .iter()
            .flat_map(env::split_paths)
            .collect();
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
        places
            .into_iter()
            .find(|place| place.join("pdflatex").is_file())
    }

    /// What installs `packages` in the TeX whose programs are in `bin`.
    pub fn install(bin: &Path, packages: &[String]) -> Option<String> {
        if packages.is_empty() {
            return None;
        }
        // From `<root>/bin/<platform>/pdflatex`, whatever links lead there. That of a distribution is made of
        // its packages, and `tlmgr` is not to be used on it.
        let real = fs::canonicalize(bin.join("pdflatex")).ok()?;
        let own = real
            .ancestors()
            .nth(4)
            .filter(|root| root.join("tlpkg").is_dir() && root.join("bin").is_dir());
        let (Some(root), true) = (
            own,
            bin.join("tlmgr").is_file() && !bin.starts_with("/usr/bin"),
        ) else {
            return Manager::here().map(|manager| manager.packages(packages));
        };
        let known = env::var_os("PATH")
            .is_some_and(|path| env::split_paths(&path).any(|place| place == bin));
        let mine = env::var_os("HOME").is_some_and(|home| root.starts_with(home));
        let tlmgr = match (mine, known) {
            (true, true) => "tlmgr".to_owned(),
            // `sudo` does not look where the person does.
            _ => bin.join("tlmgr").to_string_lossy().replace(' ', "\\ "),
        };
        Some(format!(
            "{}{tlmgr} install {}",
            if mine { "" } else { "sudo " },
            packages.join(" ")
        ))
    }
}

/// What MiKTeX has under a name of its own.
const IN_MIKTEX: [(&str, &str); 3] = [
    ("tools", "latex-tools"),
    ("jknapltx", "jknappen"),
    ("bbm-macros", "bbm"),
];

/// The same packages as MiKTeX knows them. It installs none of them if there is one that it does not.
fn in_miktex(packages: Vec<String>) -> Vec<String> {
    let mut known = Vec::new();
    for package in packages {
        let own = IN_MIKTEX.iter().find(|(name, _)| *name == package);
        let name = own.map_or(package, |(_, own)| (*own).to_owned());
        if !known.contains(&name) {
            known.push(name);
        }
    }
    known
}

/// What installs programs on this Linux, which is what has LaTeX in most cases.
#[cfg(any(test, not(any(windows, target_os = "macos"))))]
#[derive(Clone, Copy, Debug, PartialEq)]
enum Manager {
    Dnf,
    Pacman,
    Apt,
    Zypper,
}

#[cfg(any(test, not(any(windows, target_os = "macos"))))]
impl Manager {
    fn here() -> Option<Self> {
        let all = [
            ("dnf", Self::Dnf),
            ("pacman", Self::Pacman),
            ("zypper", Self::Zypper),
            ("apt", Self::Apt),
        ];
        all.into_iter()
            .find(|(name, _)| crate::system::program(name).is_some())
            .map(|(_, manager)| manager)
    }

    /// Installs as much LaTeX as equations commonly need.
    fn latex(self) -> &'static str {
        match self {
            Self::Dnf => {
                "sudo dnf install texlive-scheme-basic texlive-collection-latexrecommended"
            }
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
            Self::Pacman => {
                "sudo pacman -S texlive-latexextra texlive-mathscience texlive-fontsextra".into()
            }
            Self::Apt => {
                "sudo apt install texlive-latex-extra texlive-science texlive-fonts-extra".into()
            }
        }
    }
}

// ---------------------------------------------------------------- running it

/// An equation as LaTeX has set it, in points.
pub struct Typeset {
    pub pdf: Vec<u8>,
    pub width: f32,
    pub height: f32,
    pub depth: f32,
}

/// Removes a folder once done with it, however that comes about.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok();
    }
}

/// This waits for LaTeX.
pub fn typeset(source: &str, display: bool) -> Result<Typeset, Problem> {
    let bin = own::programs().ok_or(Problem::NoLatex)?;
    // Only one is to do that work, and the others wait for it here.
    static READY: Once = Once::new();
    if is_miktex(&bin) {
        READY.call_once(|| {
            run(&bin, "x", false, FIRST).ok();
        });
    }
    run(&bin, source, display, LIMIT)
}

fn run(bin: &Path, source: &str, display: bool, limit: Duration) -> Result<Typeset, Problem> {
    let failed = |error: std::io::Error| Problem::Wrong(format!("LaTeX could not be run: {error}"));

    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    let scratch =
        Scratch(env::temp_dir().join(format!("quire-tex-{}-{count}", std::process::id())));
    let folder = &scratch.0;
    fs::create_dir_all(folder).map_err(failed)?;
    fs::write(folder.join("equation.tex"), document(source, display)).map_err(failed)?;

    let known = env::var_os("PATH").unwrap_or_default();
    let path = env::join_paths(std::iter::once(bin.to_owned()).chain(env::split_paths(&known)));
    let mut command = Command::new(bin.join(format!("pdflatex{}", env::consts::EXE_SUFFIX)));
    if is_miktex(bin) {
        // It would ask in a window of its own. The other is what the variable below is for TeX Live.
        command.args(["--disable-installer", "--max-print-line=1000"]);
    }
    command
        // Notes come from anywhere, so no equation gets to start other programs.
        .args([
            "-no-shell-escape",
            "-interaction=nonstopmode",
            "-halt-on-error",
            "equation.tex",
        ])
        .current_dir(folder)
        .env("PATH", path.unwrap_or(known))
        .env("openout_any", "p")
        // Or lines of the log are broken in the middle of words.
        .env("max_print_line", "1000")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = quiet(&mut command).spawn().map_err(failed)?;
    let start = Instant::now();
    while child.try_wait().map_err(failed)?.is_none() {
        if start.elapsed() > limit {
            child.kill().ok();
            child.wait().ok();
            return Err(Problem::Wrong(
                "LaTeX did not come to an end with this.".into(),
            ));
        }
        thread::sleep(Duration::from_millis(5));
    }

    let log = fs::read(folder.join("equation.log")).unwrap_or_default();
    let said = read_log(&String::from_utf8_lossy(&log));
    if !said.missing.is_empty() {
        let packages = if is_miktex(bin) {
            in_miktex(said.missing)
        } else {
            said.missing
        };
        let command = own::install(bin, &packages);
        return Err(Problem::Missing { packages, command });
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

#[cfg(test)]
mod tests {
    use super::*;

    fn names(source: &str) -> Vec<&'static str> {
        packages(source)
            .iter()
            .skip(2)
            .map(|package| package.name)
            .collect()
    }

    #[test]
    fn packages_are_loaded_for_what_uses_them() {
        assert!(names(r"\frac{a}{b} \\ \{x\}").is_empty());
        assert_eq!(names(r"\ce{H2O}"), ["mhchem"]);
        assert_eq!(
            names(r"\begin{tikzcd} A \arrow[r] & B \end{tikzcd}"),
            ["tikz-cd"]
        );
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
        assert_eq!(
            formula(r"a \\ b", true),
            "\\begin{gathered}\na \\\\ b\n\\end{gathered}"
        );
        assert_eq!(
            formula(r"a &= b", true),
            "\\begin{aligned}\na &= b\n\\end{aligned}"
        );
        let matrix = r"\begin{pmatrix}1 & 2 \\ 3 & 4\end{pmatrix} \& % & \\";
        assert_eq!(formula(matrix, true), matrix);
    }

    #[test]
    fn braces_are_matched() {
        assert_eq!(braces(r"\frac{a}{b} \{ % {"), None);
        assert_eq!(
            braces("\\frac{a"),
            Some("There is a { without a } after it.")
        );
        assert_eq!(braces("a}"), Some("There is a } without a { before it."));
    }

    #[test]
    fn logs_are_understood() {
        assert_eq!(
            read_log("x\nQUIRE-BOX 82.6pt 14.7pt 9.1pt\n[1]").size,
            Some([82.6, 14.7, 9.1])
        );
        let said = read_log(
            "QUIRE-MISSING mhchem\nQUIRE-MISSING cancel\n! Undefined control sequence.\nl.9 \\ce\n",
        );
        assert_eq!(said.missing, ["mhchem", "chemgreek", "cancel"]);
        let said = read_log("! LaTeX Error: File `chemgreek.sty' not found.\n");
        assert_eq!(said.missing, ["chemgreek"]);
        assert_eq!(read_log("! I can't find file `rsfs10'.").missing, ["rsfs"]);
        let font =
            "! Font U/rsfs/m/n/10=rsfs10 at 10.0pt not loadable: Metric (TFM) file not found.";
        assert_eq!(read_log(font).missing, ["rsfs"]);
        let said = read_log(
            "! Undefined control sequence.\nl.15 a + \\foo\n          x\n!  ==> Fatal error\n",
        );
        assert_eq!(said.error.as_deref(), Some("LaTeX does not know \\foo."));
        assert!(said.missing.is_empty());
    }

    /// With the LaTeX that is there, if there is one.
    #[test]
    fn latex_sets_equations() {
        if own::programs().is_none() {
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
            let (width, height) =
                set(source).unwrap_or_else(|problem| panic!("{source}: {problem:?}"));
            assert!(width > 5. && height > 3., "{source}");
        }
        assert_eq!(
            set(r"x + \nosuch"),
            Err(Problem::Wrong("LaTeX does not know \\nosuch.".into()))
        );
        for source in [r"\frac{a", "}", r"\left( x", "x^2^3", r"\end{document}"] {
            assert!(matches!(set(source), Err(Problem::Wrong(_))), "{source}");
        }
    }

    #[test]
    fn miktex_has_names_of_its_own() {
        let own = |names: &[&str]| in_miktex(names.iter().map(|name| (*name).to_owned()).collect());
        assert_eq!(own(&["jknapltx", "rsfs"]), ["jknappen", "rsfs"]);
        assert_eq!(own(&["bbm-macros", "bbm", "siunitx"]), ["bbm", "siunitx"]);
    }

    #[test]
    fn packages_come_from_the_distribution() {
        let all = ["siunitx", "bbm"].map(str::to_owned);
        assert_eq!(
            Manager::Dnf.packages(&all),
            "sudo dnf install texlive-siunitx texlive-bbm"
        );
        assert!(
            Manager::Pacman
                .packages(&all)
                .starts_with("sudo pacman -S texlive-")
        );
    }
}
