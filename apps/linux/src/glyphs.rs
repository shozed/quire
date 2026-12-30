//! The symbols of the app, drawn with the icons of Lucide.
//!
//! They keep the names they have on the Mac, as pages of a folder say `symbol:book.fill` there too and
//! have to look alike on all. Here each name stands for one of Lucide's. What the app itself has on its
//! buttons is drawn as the icon theme of the desktop has it, if that does.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{LazyLock, RwLock};

use gpui::{AssetSource, SharedString};
use gpui_kit_assets::AllAssets;
use native_theme_gpui::icons::mask_drawable;
use native_theme_gpui::native_theme::icons::{FreedesktopLoader, IconData};

/// A name, the icon for it, and words that describe it to those who look for one. Lucide only has outlines.
/// Those with a plus are filled, which looks well where there is nothing within the outline.
type Row = (&'static str, &'static str, &'static str);

/// Those that a page can have for an icon, in the order they are offered in.
pub const OFFERED: &[Row] = &[
    ("doc.text.fill", "+file", "page document file"),
    ("doc", "file", "page document file"),
    ("doc.richtext", "file-chart-column", "page document report"),
    ("book.fill", "book-text", "reading library"),
    ("book", "book-open", "reading library books"),
    ("book.closed.fill", "book", "reading article wiki"),
    ("books.vertical.fill", "library", "library shelf"),
    ("bookmark.fill", "+bookmark", "reading save"),
    ("text.book.closed", "book-open-text", "reading open book"),
    ("note.text", "sticky-note", "sticky note"),
    ("square.and.pencil", "square-pen", "write draft"),
    ("pencil", "pencil", "write draw edit"),
    ("highlighter", "highlighter", "marker pen"),
    ("paintbrush.fill", "paintbrush", "paint art"),
    ("signature", "signature", "sign contract"),
    ("newspaper.fill", "newspaper", "news article"),
    ("folder.fill", "+folder", "directory files"),
    ("folder", "folder", "directory files"),
    ("tray.fill", "inbox", "inbox"),
    ("archivebox.fill", "archive", "archive parcel box"),
    ("paperclip", "paperclip", "attachment"),
    ("pin.fill", "+pin", "important"),
    ("tag.fill", "tag", "label price"),
    ("calendar", "calendar-days", "date month day"),
    (
        "calendar.badge.clock",
        "calendar-clock",
        "appointment date time",
    ),
    ("clock.fill", "clock", "time hour"),
    ("clock.arrow.circlepath", "rotate-ccw-clock", "past time"),
    ("stopwatch", "timer", "time timer"),
    ("bell.fill", "+bell", "reminder alarm"),
    ("alarm", "alarm-clock", "reminder clock"),
    (
        "checkmark.circle.fill",
        "circle-check-big",
        "done todo task tick",
    ),
    ("checkmark.circle", "circle-check", "done todo task tick"),
    ("checkmark", "check", "done todo task tick"),
    ("checklist", "list-checks", "todo tasks"),
    ("list.bullet", "list", "items"),
    ("list.clipboard", "clipboard-list", "tasks form"),
    ("target", "target", "goal aim"),
    ("medal.fill", "medal", "award win prize"),
    ("trophy.fill", "trophy", "win crown award"),
    ("flag.fill", "+flag", "goal country milestone"),
    ("star.fill", "+star", "favourite"),
    ("star", "star", "favourite"),
    ("heart.fill", "+heart", "love favourite health"),
    ("heart", "heart", "love favourite health"),
    ("heart.slash", "heart-crack", "sad"),
    ("bolt.fill", "+zap", "energy power electricity"),
    ("sparkles", "sparkles", "magic new"),
    ("flame.fill", "flame", "fire hot"),
    ("lightbulb.fill", "lightbulb", "idea"),
    ("sun.max.fill", "sun", "weather day summer"),
    ("moon.fill", "+moon", "weather night sleep"),
    ("cloud.fill", "+cloud", "weather sky"),
    ("snowflake", "snowflake", "weather winter cold"),
    ("drop.fill", "+droplet", "water weather rain"),
    ("wind", "wind", "weather"),
    ("leaf.fill", "leaf", "plant nature garden"),
    ("leaf.arrow.circlepath", "recycle", "nature green recycle"),
    ("globe.europe.africa.fill", "earth", "world earth travel"),
    ("globe", "globe", "world internet web"),
    ("map.fill", "map", "travel place"),
    ("mappin.and.ellipse", "map-pin", "place location"),
    ("location.fill", "+navigation", "place"),
    ("safari", "compass", "compass travel"),
    ("signpost.right.fill", "signpost", "way travel"),
    ("airplane", "plane", "aeroplane travel trip flight"),
    ("car.fill", "car", "travel drive"),
    ("bus.fill", "bus", "travel transport"),
    ("tram.fill", "train-front", "travel railway transport"),
    ("ferry.fill", "ship", "travel boat ship"),
    ("figure.walk", "footprints", "person sport hike"),
    ("suitcase.fill", "luggage", "travel trip holiday"),
    ("briefcase.fill", "briefcase", "job business"),
    ("house.fill", "+house", "home"),
    ("house", "house", "home"),
    ("building.2.fill", "building-2", "city office town"),
    ("building.fill", "building", "city office town"),
    ("building.columns.fill", "landmark", "museum university law"),
    ("banknote.fill", "banknote", "money finance budget"),
    (
        "graduationcap.fill",
        "graduation-cap",
        "school university study",
    ),
    ("studentdesk", "school", "school study"),
    ("paintpalette.fill", "palette", "colour art"),
    ("photo.fill", "image", "picture image"),
    ("photo.on.rectangle", "images", "picture album"),
    ("camera.fill", "camera", "photo"),
    ("video.fill", "video", "film record"),
    ("film.fill", "film", "movie cinema"),
    ("play.rectangle.fill", "presentation", "presentation"),
    ("music.note", "music", "song audio"),
    ("headphones", "headphones", "music audio"),
    ("mic.fill", "mic", "podcast record audio"),
    ("speaker.wave.2.fill", "volume-2", "sound audio"),
    ("megaphone.fill", "megaphone", "announcement news"),
    ("gamecontroller.fill", "gamepad-2", "games play"),
    ("puzzlepiece.fill", "puzzle", "games extension"),
    ("theatermasks.fill", "drama", "party theatre celebration"),
    ("crown.fill", "crown", "chess games"),
    ("cup.and.saucer.fill", "coffee", "coffee tea"),
    ("fork.knife", "utensils", "food restaurant recipe"),
    ("cart.fill", "shopping-cart", "trolley shopping groceries"),
    ("bag.fill", "shopping-bag", "shopping store"),
    ("basket.fill", "shopping-basket", "shopping food groceries"),
    ("gift.fill", "gift", "present birthday"),
    ("creditcard.fill", "credit-card", "money budget"),
    ("chart.bar.fill", "chart-column", "statistics report"),
    ("chart.pie.fill", "chart-pie", "statistics report"),
    ("chart.xyaxis.line", "chart-area", "statistics report graph"),
    (
        "chart.line.uptrend.xyaxis",
        "trending-up",
        "statistics finance growth",
    ),
    (
        "chart.line.downtrend.xyaxis",
        "trending-down",
        "statistics finance loss",
    ),
    ("waveform.path.ecg", "activity", "health medicine pulse"),
    (
        "cross.case.fill",
        "briefcase-medical",
        "doctor medicine first aid",
    ),
    ("function", "square-function", "maths sum"),
    ("percent", "percent", "maths"),
    ("x.squareroot", "radical", "maths"),
    ("ruler.fill", "ruler", "measure maths"),
    ("person.fill", "+user", "contact people"),
    ("person", "user", "contact people"),
    ("person.2.fill", "users", "friends team"),
    ("person.3.fill", "user-group", "family team group"),
    ("person.crop.rectangle", "contact", "contact card"),
    ("message.fill", "+message-circle", "chat talk"),
    (
        "bubble.left.and.bubble.right",
        "messages-square",
        "chat talk",
    ),
    ("envelope.fill", "mail", "mail letter email"),
    ("envelope", "mail-open", "mail letter email"),
    ("paperplane.fill", "send", "send"),
    ("phone.fill", "phone", "call"),
    ("brain.head.profile", "brain", "mind think"),
    ("flask.fill", "flask-conical", "science chemistry"),
    ("atom", "atom", "science physics"),
    ("ladybug.fill", "bug", "insect error"),
    ("pawprint.fill", "paw-print", "animal pet"),
    ("hammer.fill", "hammer", "tools"),
    ("wrench.and.screwdriver.fill", "wrench", "spanner tools"),
    ("cone.fill", "traffic-cone", "building works"),
    ("gearshape.fill", "cog", "settings"),
    ("gearshape", "settings", "settings"),
    (
        "slider.horizontal.3",
        "sliders-horizontal",
        "settings filter",
    ),
    ("lock.fill", "lock", "private secret password"),
    ("lock.open.fill", "lock-open", "open"),
    ("key.fill", "key", "password"),
    ("shield.fill", "+shield", "safe security"),
    ("desktopcomputer", "monitor", "screen computer"),
    ("laptopcomputer", "laptop", "computer"),
    ("iphone", "smartphone", "mobile phone"),
    ("keyboard", "keyboard", "type"),
    ("printer.fill", "printer", "paper"),
    ("terminal.fill", "square-terminal", "code command"),
    (
        "chevron.left.forwardslash.chevron.right",
        "code-xml",
        "program",
    ),
    ("cpu.fill", "cpu", "chip processor"),
    ("server.rack", "server", "computer network"),
    ("externaldrive.fill", "hard-drive", "disk storage"),
    ("wifi", "wifi", "internet network"),
    ("network", "network", "internet"),
    ("link", "link", "web url"),
    ("qrcode", "qr-code", "scan"),
    ("cube.fill", "box", "box 3d"),
    ("shippingbox.fill", "package", "parcel delivery box"),
    ("square.stack.3d.up.fill", "layers", "layers"),
    ("tablecells", "table", "table database"),
    ("square.grid.2x2.fill", "layout-grid", "dashboard apps"),
    ("rectangle.3.group.fill", "kanban", "board kanban"),
    (
        "point.3.connected.trianglepath.dotted",
        "waypoints",
        "graph network",
    ),
    ("arrow.triangle.branch", "workflow", "process diagram"),
    ("magnifyingglass", "search", "search find"),
    ("eye.fill", "eye", "see watch"),
    ("eyeglasses", "glasses", "read"),
    ("ear.fill", "ear", "listen"),
    ("hand.thumbsup.fill", "thumbs-up", "like good"),
    ("hand.thumbsdown.fill", "thumbs-down", "dislike bad"),
    ("hand.raised.fill", "hand", "touch"),
    ("face.smiling.fill", "face-grinning", "happy smile"),
    ("face.smiling", "face-slightly-smiling", "happy smile"),
    ("questionmark.circle.fill", "badge-question-mark", "help"),
    (
        "questionmark.circle",
        "circle-question-mark",
        "help question",
    ),
    ("info.circle.fill", "badge-info", "about"),
    ("info.circle", "info", "about"),
    ("exclamationmark.triangle", "triangle-alert", "alert danger"),
    ("exclamationmark.circle", "circle-alert", "alert"),
    ("infinity", "infinity", "forever repeat"),
    ("trash", "trash", "bin rubbish"),
    ("circle.fill", "+circle", "dot"),
    ("circle", "circle", "dot"),
];

/// Those that only the app itself uses.
const OWN: &[(&str, &str)] = &[
    ("arrow.down", "arrow-down"),
    ("arrow.down.to.line", "download"),
    ("arrow.up.and.down.and.arrow.left.and.right", "move"),
    ("arrow.left", "arrow-left"),
    ("arrow.left.and.right", "move-horizontal"),
    ("arrow.left.to.line", "arrow-left-to-line"),
    ("arrow.right", "arrow-right"),
    ("arrow.right.to.line", "arrow-right-to-line"),
    ("arrow.triangle.2.circlepath", "refresh-cw"),
    ("arrow.turn.down.right", "corner-down-right"),
    ("arrow.up", "arrow-up"),
    ("arrow.up.arrow.down", "arrow-up-down"),
    ("arrow.up.left.and.arrow.down.right", "maximize-2"),
    ("arrow.up.right", "external-link"),
    ("arrow.up.right.square", "external-link"),
    ("arrow.up.to.line", "upload"),
    ("arrow.uturn.backward", "undo-2"),
    ("bell.badge", "bell-dot"),
    ("bold", "bold"),
    ("character", "baseline"),
    ("a.square.fill", "highlighter"),
    ("curlybraces", "braces"),
    ("italic", "italic"),
    ("minus", "minus"),
    ("number", "hash"),
    ("rectangle.split.3x1", "columns-3"),
    ("repeat", "repeat"),
    ("strikethrough", "strikethrough"),
    ("sum", "sigma"),
    ("textformat", "type"),
    ("underline", "underline"),
    ("birthday.cake", "cake"),
    ("bookmark", "bookmark"),
    ("building.columns", "landmark"),
    ("calendar.badge.plus", "calendar-plus"),
    ("checkmark.shield.fill", "shield-check"),
    ("checkmark.square", "square-check"),
    ("chevron.down", "chevron-down"),
    ("chevron.left", "chevron-left"),
    ("chevron.right", "chevron-right"),
    ("chevron.up", "chevron-up"),
    ("chevron.right.circle", "circle-chevron-right"),
    ("chevron.right.square", "square-chevron-right"),
    ("cross.case", "briefcase-medical"),
    ("cup.and.saucer", "coffee"),
    ("disclosure.closed", "chevron-right"),
    ("disclosure.open", "chevron-down"),
    ("doc.badge.plus", "file-plus"),
    ("doc.on.clipboard", "clipboard-paste"),
    ("doc.on.doc", "copy"),
    ("doc.plaintext", "file"),
    ("doc.text", "file-text"),
    ("ellipsis", "ellipsis"),
    ("exclamationmark.bubble", "message-square-warning"),
    ("eye.slash", "eye-off"),
    ("line.3.horizontal", "menu"),
    ("line.3.horizontal.decrease", "list-filter"),
    ("line.3.horizontal.decrease.circle", "list-filter"),
    ("list.bullet.indent", "list-tree"),
    ("list.number", "list-ordered"),
    ("macwindow.badge.plus", "app-window"),
    ("minus.circle", "circle-minus"),
    ("photo", "image"),
    ("plus", "plus"),
    ("plus.square.dashed", "square-plus"),
    ("plus.square.on.square", "copy-plus"),
    ("questionmark.square.dashed", "square-dashed"),
    ("rectangle.3.group", "kanban"),
    ("rectangle.on.rectangle", "layers"),
    ("rectangle.split.2x1", "columns-2"),
    ("scissors", "scissors"),
    ("sidebar.leading", "panel-left"),
    ("square.and.arrow.down", "save"),
    ("square.and.arrow.up", "share"),
    ("star.slash", "star-off"),
    ("sunrise.fill", "sunrise"),
    ("tablecells.badge.ellipsis", "table-properties"),
    ("text.alignleft", "text-align-start"),
    ("text.magnifyingglass", "text-search"),
    ("text.quote", "text-quote"),
    ("textformat.123", "hash"),
    ("textformat.size", "a-large-small"),
    ("textformat.size.smaller", "a-arrow-down"),
    ("tray", "inbox"),
    ("window.maximize", "square"),
    ("window.minimize", "minus"),
    ("window.restore", "copy"),
    ("xmark", "x"),
    ("xmark.circle.fill", "circle-x"),
];

/// What icon themes have for the symbols on buttons, by the names of the freedesktop specification and those
/// that Adwaita and Breeze have beside it. Only what all of them draw alike is here, and more is in `STRONG`.
const DESKTOP: &[(&str, &[&str])] = &[
    ("arrow.triangle.2.circlepath", &["view-refresh"]),
    ("arrow.uturn.backward", &["edit-undo"]),
    ("chevron.down", &["go-down"]),
    ("chevron.left", &["go-previous"]),
    ("chevron.right", &["go-next"]),
    ("chevron.up", &["go-up"]),
    ("doc.badge.plus", &["document-new"]),
    ("doc.on.clipboard", &["edit-paste"]),
    ("doc.on.doc", &["edit-copy"]),
    ("ellipsis", &["view-more-horizontal", "overflow-menu"]),
    (
        "gearshape",
        &["configure", "emblem-system", "preferences-system"],
    ),
    ("line.3.horizontal", &["open-menu", "application-menu"]),
    ("magnifyingglass", &["edit-find"]),
    ("minus", &["list-remove"]),
    ("plus", &["list-add"]),
    ("scissors", &["edit-cut"]),
    ("sidebar.leading", &["sidebar-show", "sidebar-expand-left"]),
    ("trash", &["user-trash", "edit-delete"]),
    ("window.maximize", &["window-maximize"]),
    ("window.minimize", &["window-minimize"]),
    ("window.restore", &["window-restore"]),
    ("xmark", &["window-close"]),
];

static ALL: LazyLock<HashMap<&'static str, SharedString>> = LazyLock::new(|| {
    let offered = OFFERED.iter().map(|(name, icon, _)| (*name, *icon));
    let path = |icon: &str| match icon.strip_prefix('+') {
        Some(icon) => format!("{FILLED}{icon}.svg").into(),
        None => format!("{PLAIN}{icon}.svg").into(),
    };
    offered
        .chain(OWN.iter().copied())
        .map(|(name, icon)| (name, path(icon)))
        .collect()
});

/// The same in the theme of GNOME, whose apps have nothing else.
const STRONG: &[(&str, &[&str])] = &[
    ("arrow.down.to.line", &["folder-download"]),
    ("arrow.up.arrow.down", &["view-sort-descending"]),
    ("bold", &["format-text-bold"]),
    ("bookmark", &["user-bookmarks"]),
    ("calendar", &["x-office-calendar"]),
    ("checklist", &["checkbox-checked"]),
    ("checkmark", &["object-select"]),
    ("chevron.down", &["pan-down"]),
    ("ellipsis", &["view-more"]),
    ("eye.slash", &["view-conceal"]),
    ("disclosure.closed", &["pan-end"]),
    ("disclosure.open", &["pan-down"]),
    ("doc.text", &["text-x-generic"]),
    ("folder", &["folder"]),
    ("house", &["user-home", "go-home"]),
    ("italic", &["format-text-italic"]),
    ("link", &["insert-link"]),
    ("list.bullet", &["view-list-bullet"]),
    ("list.number", &["view-list-ordered"]),
    ("magnifyingglass", &["system-search", "edit-find"]),
    ("paperclip", &["mail-attachment"]),
    ("pencil", &["document-edit"]),
    ("photo", &["image-x-generic"]),
    ("square.and.arrow.up", &["send-to"]),
    ("square.and.pencil", &["document-new"]),
    ("star", &["non-starred"]),
    ("strikethrough", &["format-text-strikethrough"]),
    ("tablecells", &["x-office-spreadsheet"]),
    ("underline", &["format-text-underline"]),
];

/// The names in the icon theme for a symbol, if that is to come from there.
fn named(name: &str) -> Option<&'static [&'static str]> {
    let find = |all: &'static [(&'static str, &'static [&'static str])]| {
        all.iter()
            .find(|(own, _)| *own == name)
            .map(|(_, names)| *names)
    };
    STRONG_ON
        .load(Relaxed)
        .then(|| find(STRONG))
        .flatten()
        .or_else(|| find(DESKTOP))
}

/// Whether symbols are drawn as strongly as those of GNOME.
static STRONG_ON: AtomicBool = AtomicBool::new(false);

pub fn set_strong(on: bool) {
    STRONG_ON.store(on, Relaxed);
}

/// The icon theme of the desktop, if it has one.
static THEME: RwLock<Option<String>> = RwLock::new(None);

pub fn set_theme(name: Option<&str>) {
    if let Ok(mut theme) = THEME.write() {
        *theme = name.map(str::to_owned);
    }
}

/// Where `Symbols` has the file for a symbol. Pages from a Mac can have any of thousands, so for one without
/// an icon of its own the nearest is taken: `book.closed.circle` is drawn as `book.closed` or `book` are.
pub fn path(name: &str) -> Option<SharedString> {
    let mut start = name;
    loop {
        let own = ALL
            .get(start)
            .or_else(|| ALL.get(format!("{start}.fill").as_str()));
        if let Some(own) = own {
            return Some(own.clone());
        }
        start = start.rsplit_once('.')?.0;
    }
}

/// The same for a symbol on a button, which looks as those of other apps on this desktop do.
pub fn button_path(name: &str) -> Option<SharedString> {
    let theme = THEME.read().ok()?.clone();
    match theme.filter(|_| named(name).is_some()) {
        // With the theme in it, as what was drawn once is kept by its path.
        Some(theme) => Some(format!("{THEMED}{theme}/{name}").into()),
        None => path(name).map(strong),
    }
}

/// The same symbol with thicker lines, for beside those of GNOME.
pub fn strong(path: SharedString) -> SharedString {
    match path.strip_prefix(PLAIN).filter(|_| STRONG_ON.load(Relaxed)) {
        Some(name) => format!("{THICK}{name}").into(),
        None => path,
    }
}

// ---------------------------------------------------------------- their files

const PLAIN: &str = "symbols/";
const FILLED: &str = "filled/";
const THICK: &str = "thick/";
const THEMED: &str = "desktop/";

/// The files of all symbols by the paths they have here, and those of Lucide by their own.
pub struct Symbols;

/// An icon in the desktop's theme that is a mere shape, which takes on the colour of the text around it.
fn from_desktop(theme: &str, name: &str) -> Option<Cow<'static, [u8]>> {
    let names = named(name)?;
    let shape =
        |icon: &IconData| matches!(icon, IconData::Svg(_)) && mask_drawable(icon) == Some(true);
    match FreedesktopLoader::any(names)
        .theme(theme)
        .size(16)
        .load_where(shape)?
    {
        IconData::Svg(svg) => Some(svg),
        _ => None,
    }
}

impl AssetSource for Symbols {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let lucide = |name: &str| AllAssets.load(&format!("icons/{name}"));
        if let Some(name) = path.strip_prefix(PLAIN) {
            lucide(name)
        } else if let Some(name) = path.strip_prefix(THICK) {
            let thicken = |svg: Cow<'static, [u8]>| {
                let svg = String::from_utf8_lossy(&svg);
                Cow::Owned(
                    svg.replacen("stroke-width=\"2\"", "stroke-width=\"2.75\"", 1)
                        .into_bytes(),
                )
            };
            Ok(lucide(name)?.map(thicken))
        } else if let Some(name) = path.strip_prefix(FILLED) {
            let fill = |svg: Cow<'static, [u8]>| {
                let svg = String::from_utf8_lossy(&svg);
                Cow::Owned(
                    svg.replacen("fill=\"none\"", "fill=\"currentColor\"", 1)
                        .into_bytes(),
                )
            };
            Ok(lucide(name)?.map(fill))
        } else if let Some((theme, name)) = path
            .strip_prefix(THEMED)
            .and_then(|path| path.split_once('/'))
        {
            match (from_desktop(theme, name), self::path(name)) {
                (Some(icon), _) => Ok(Some(icon)),
                (None, Some(path)) => self.load(&strong(path)),
                (None, None) => Ok(None),
            }
        } else {
            AllAssets.load(path)
        }
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        AllAssets.list(path)
    }
}

/// Whether there is a picture for a symbol.
pub fn has(name: &str) -> bool {
    path(name).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearest_symbol_stands_in_for_one_there_is_not() {
        assert_eq!(path("house.fill").as_deref(), Some("filled/house.svg"));
        assert_eq!(
            path("house.circle.fill").as_deref(),
            Some("symbols/house.svg")
        );
        assert_eq!(
            path("calendar.day.timeline.left").as_deref(),
            Some("symbols/calendar-days.svg")
        );
        assert_eq!(
            path("chevron.right").as_deref(),
            Some("symbols/chevron-right.svg")
        );
        assert_eq!(path("no.such.symbol"), None);
    }

    #[test]
    fn no_symbol_is_there_twice() {
        assert_eq!(ALL.len(), OFFERED.len() + OWN.len());
    }

    #[test]
    fn a_button_has_a_symbol_whatever_the_theme_lacks() {
        for (name, _) in DESKTOP.iter().chain(STRONG) {
            assert!(path(name).is_some(), "{name}");
            assert!(
                Symbols
                    .load(&format!("{THEMED}no such theme/{name}"))
                    .unwrap()
                    .is_some(),
                "{name}"
            );
        }
    }

    #[test]
    fn each_symbol_has_a_file() {
        for (name, path) in ALL.iter() {
            let file = Symbols.load(path).unwrap();
            let file = file.unwrap_or_else(|| panic!("{name} has no file {path}"));
            // What is within may be filled anyway, as the hole of a tag is.
            let whole = String::from_utf8_lossy(&file)
                .split_once('>')
                .unwrap()
                .0
                .to_owned();
            let filled = whole.contains("fill=\"currentColor\"");
            assert_eq!(filled, path.starts_with(FILLED), "{name}");
        }
    }
}
