//! The symbols of the app, drawn with the icons of Windows.
//!
//! They keep the names they have on the Mac, as pages of a folder say `symbol:book.fill` there too and
//! have to look alike on both. Here each name stands for a glyph of Segoe Fluent Icons.

use std::collections::HashMap;
use std::sync::LazyLock;

use gpui_winui::icons::glyphs as g;
use gpui_winui::icons::Glyph;

/// A name, the glyph for it, and words that describe it to those who look for one.
type Row = (&'static str, Glyph, &'static str);

/// Those that a page can have for an icon, in the order they are offered in.
pub const OFFERED: &[Row] = &[
    ("doc.text.fill", g::PAGE_SOLID, "page document file"),
    ("doc", g::DOCUMENT, "page document file"),
    ("doc.richtext", g::REPORT_DOCUMENT, "page document report"),
    ("book.fill", g::DICTIONARY, "reading library"),
    ("book", g::LIBRARY, "reading library books"),
    (
        "book.closed.fill",
        g::KNOWLEDGE_ARTICLE,
        "reading article wiki",
    ),
    ("books.vertical.fill", g::BOOKMARKS, "library shelf"),
    ("bookmark.fill", g::READING_LIST, "reading save"),
    ("text.book.closed", g::READING_MODE, "reading open book"),
    ("note.text", g::QUICK_NOTE, "sticky note"),
    ("square.and.pencil", g::EDIT, "write draft"),
    ("pencil", g::PENCIL, "write draw edit"),
    ("highlighter", g::HIGHLIGHT, "marker pen"),
    ("paintbrush.fill", g::BRUSH_SIZE, "paint art"),
    ("signature", g::SIGNATURE_CAPTURE, "sign contract"),
    ("newspaper.fill", g::PREVIEW, "news article"),
    ("folder.fill", g::FOLDER_FILL, "directory files"),
    ("folder", g::FOLDER, "directory files"),
    ("tray.fill", g::DOCK_BOTTOM, "inbox"),
    ("archivebox.fill", g::PACKAGE, "archive parcel box"),
    ("paperclip", g::ATTACH, "attachment"),
    ("pin.fill", g::PIN_FILL, "important"),
    ("tag.fill", g::TAG, "label price"),
    ("calendar", g::CALENDAR, "date month day"),
    (
        "calendar.badge.clock",
        g::DATE_TIME,
        "appointment date time",
    ),
    ("clock.fill", g::CLOCK, "time hour"),
    ("clock.arrow.circlepath", g::HISTORY, "past time"),
    ("stopwatch", g::STOPWATCH, "time timer"),
    ("bell.fill", g::RINGER, "reminder alarm"),
    ("alarm", g::REMINDER, "reminder clock"),
    (
        "checkmark.circle.fill",
        g::COMPLETED_SOLID,
        "done todo task tick",
    ),
    ("checkmark.circle", g::COMPLETED, "done todo task tick"),
    ("checkmark", g::CHECK_MARK, "done todo task tick"),
    ("checklist", g::CHECK_LIST, "todo tasks"),
    ("list.bullet", g::BULLETED_LIST, "items"),
    ("list.clipboard", g::CLIPBOARD_LIST, "tasks form"),
    ("target", g::BULLSEYE, "goal aim"),
    ("medal.fill", g::CERTIFICATE, "award win prize"),
    ("trophy.fill", g::PARTY_LEADER, "win crown award"),
    ("flag.fill", g::FLAG, "goal country milestone"),
    ("star.fill", g::FAVORITE_STAR_FILL, "favourite"),
    ("star", g::FAVORITE_STAR, "favourite"),
    ("heart.fill", g::HEART_FILL, "love favourite health"),
    ("heart", g::HEART, "love favourite health"),
    ("heart.slash", g::HEART_BROKEN, "sad"),
    ("bolt.fill", g::LIGHTNING_BOLT, "energy power electricity"),
    ("sparkles", g::EFFECTS, "magic new"),
    ("flame.fill", g::CALORIES, "fire hot"),
    ("lightbulb.fill", g::LIGHTBULB, "idea"),
    ("sun.max.fill", g::BRIGHTNESS, "weather day summer"),
    ("moon.fill", g::QUIET_HOURS, "weather night sleep"),
    ("cloud.fill", g::CLOUD, "weather sky"),
    ("snowflake", g::FRIGID, "weather winter cold"),
    ("drop.fill", g::DROP, "water weather rain"),
    ("wind", g::WIND_DIRECTION, "weather"),
    ("leaf.fill", g::LEAF_TWO, "plant nature garden"),
    (
        "leaf.arrow.circlepath",
        g::SUSTAINABLE,
        "nature green recycle",
    ),
    ("globe.europe.africa.fill", g::GLOBE, "world earth travel"),
    ("globe", g::WORLD, "world internet web"),
    ("map.fill", g::MAP_LAYERS, "travel place"),
    ("mappin.and.ellipse", g::POI, "place location"),
    ("location.fill", g::LOCATION, "place"),
    ("safari", g::MAP_COMPASS_TOP, "compass travel"),
    ("signpost.right.fill", g::DIRECTIONS, "way travel"),
    (
        "airplane",
        g::AIRPLANE_SOLID,
        "aeroplane travel trip flight",
    ),
    ("car.fill", g::CAR, "travel drive"),
    ("bus.fill", g::BUS_SOLID, "travel transport"),
    ("tram.fill", g::TRAIN_SOLID, "travel railway transport"),
    ("ferry.fill", g::FERRY_SOLID, "travel boat ship"),
    ("figure.walk", g::WALK, "person sport hike"),
    ("suitcase.fill", g::WORK_SOLID, "travel trip holiday"),
    ("briefcase.fill", g::WORK, "job business"),
    ("house.fill", g::HOME_SOLID, "home"),
    ("house", g::HOME, "home"),
    ("building.2.fill", g::CITY_NEXT, "city office town"),
    ("building.fill", g::CITY_NEXT2, "city office town"),
    (
        "building.columns.fill",
        g::COURTHOUSE,
        "museum university law",
    ),
    ("banknote.fill", g::BANK, "money finance budget"),
    (
        "graduationcap.fill",
        g::EDUCATION,
        "school university study",
    ),
    ("studentdesk", g::LEARNING_TOOLS, "school study"),
    ("paintpalette.fill", g::COLOR, "colour art"),
    ("photo.fill", g::PICTURE, "picture image"),
    ("photo.on.rectangle", g::PHOTO2, "picture album"),
    ("camera.fill", g::CAMERA, "photo"),
    ("video.fill", g::VIDEO_SOLID, "film record"),
    ("film.fill", g::MOVIES, "movie cinema"),
    ("play.rectangle.fill", g::SLIDESHOW, "presentation"),
    ("music.note", g::MUSIC_NOTE, "song audio"),
    ("headphones", g::HEADPHONE, "music audio"),
    ("mic.fill", g::MICROPHONE, "podcast record audio"),
    ("speaker.wave.2.fill", g::VOLUME, "sound audio"),
    ("megaphone.fill", g::MEGAPHONE, "announcement news"),
    ("gamecontroller.fill", g::GAME, "games play"),
    ("puzzlepiece.fill", g::PUZZLE, "games extension"),
    (
        "theatermasks.fill",
        g::EMOJI_TAB_CELEBRATION_OBJECTS,
        "party theatre celebration",
    ),
    ("crown.fill", g::CHESS, "chess games"),
    ("cup.and.saucer.fill", g::CAFE, "coffee tea"),
    (
        "fork.knife",
        g::EMOJI_TAB_FOOD_PLANTS,
        "food restaurant recipe",
    ),
    ("cart.fill", g::SHOPPING_CART, "trolley shopping groceries"),
    ("bag.fill", g::SHOP, "shopping store"),
    ("basket.fill", g::GROCERIES, "shopping food groceries"),
    ("gift.fill", g::GIFTBOX_OPEN, "present birthday"),
    ("creditcard.fill", g::PAYMENT_CARD, "money budget"),
    ("chart.bar.fill", g::FOUR_BARS, "statistics report"),
    ("chart.pie.fill", g::PIE_SINGLE, "statistics report"),
    (
        "chart.xyaxis.line",
        g::AREA_CHART,
        "statistics report graph",
    ),
    (
        "chart.line.uptrend.xyaxis",
        g::STOCK_UP,
        "statistics finance growth",
    ),
    (
        "chart.line.downtrend.xyaxis",
        g::STOCK_DOWN,
        "statistics finance loss",
    ),
    ("waveform.path.ecg", g::DIAGNOSTIC, "health medicine pulse"),
    ("cross.case.fill", g::HEALTH, "doctor medicine first aid"),
    ("function", g::CALCULATOR, "maths sum"),
    ("percent", g::CALCULATOR_PERCENTAGE, "maths"),
    ("x.squareroot", g::CALCULATOR_SQUAREROOT, "maths"),
    ("ruler.fill", g::RULER, "measure maths"),
    ("person.fill", g::CONTACT_SOLID, "contact people"),
    ("person", g::CONTACT, "contact people"),
    ("person.2.fill", g::PEOPLE, "friends team"),
    ("person.3.fill", g::FAMILY, "family team group"),
    ("person.crop.rectangle", g::CONTACT_INFO, "contact card"),
    ("message.fill", g::MESSAGE, "chat talk"),
    ("bubble.left.and.bubble.right", g::CHAT_BUBBLES, "chat talk"),
    ("envelope.fill", g::MAIL_FILL, "mail letter email"),
    ("envelope", g::MAIL, "mail letter email"),
    ("paperplane.fill", g::SEND_FILL, "send"),
    ("phone.fill", g::PHONE, "call"),
    ("brain.head.profile", g::THOUGHT_BUBBLE, "mind think"),
    ("flask.fill", g::BEAKER, "science chemistry"),
    ("atom", g::PROCESSING, "science physics"),
    ("ladybug.fill", g::BUG, "insect error"),
    ("pawprint.fill", g::EMOJI_TAB_SMILES_ANIMALS, "animal pet"),
    ("hammer.fill", g::REPAIR, "tools"),
    (
        "wrench.and.screwdriver.fill",
        g::DEVELOPER_TOOLS,
        "spanner tools",
    ),
    ("cone.fill", g::CONSTRUCTION_CONE, "building works"),
    ("gearshape.fill", g::SETTINGS_SOLID, "settings"),
    ("gearshape", g::SETTINGS, "settings"),
    ("slider.horizontal.3", g::EQUALIZER, "settings filter"),
    ("lock.fill", g::LOCK, "private secret password"),
    ("lock.open.fill", g::UNLOCK, "open"),
    ("key.fill", g::PERMISSIONS, "password"),
    ("shield.fill", g::SHIELD, "safe security"),
    ("desktopcomputer", g::TV_MONITOR, "screen computer"),
    ("laptopcomputer", g::DEVICE_LAPTOP_NO_PIC, "computer"),
    ("iphone", g::CELL_PHONE, "mobile phone"),
    ("keyboard", g::KEYBOARD_CLASSIC, "type"),
    ("printer.fill", g::PRINT, "paper"),
    ("terminal.fill", g::COMMAND_PROMPT, "code command"),
    (
        "chevron.left.forwardslash.chevron.right",
        g::CODE,
        "program",
    ),
    ("cpu.fill", g::CPU, "chip processor"),
    ("server.rack", g::NETWORK_TOWER, "computer network"),
    ("externaldrive.fill", g::HARD_DRIVE, "disk storage"),
    ("wifi", g::WIFI, "internet network"),
    ("network", g::MY_NETWORK, "internet"),
    ("link", g::LINK, "web url"),
    ("qrcode", g::QR_CODE, "scan"),
    ("cube.fill", g::PRINTER3_D, "box 3d"),
    (
        "shippingbox.fill",
        g::PROVISIONING_PACKAGE,
        "parcel delivery box",
    ),
    ("square.stack.3d.up.fill", g::MAP_DRIVE, "layers"),
    ("tablecells", g::GRID_VIEW, "table database"),
    ("square.grid.2x2.fill", g::TILES, "dashboard apps"),
    ("rectangle.3.group.fill", g::VIEW_DASHBOARD, "board kanban"),
    (
        "point.3.connected.trianglepath.dotted",
        g::RELATIONSHIP,
        "graph network",
    ),
    ("arrow.triangle.branch", g::FLOW, "process diagram"),
    ("magnifyingglass", g::SEARCH, "search find"),
    ("eye.fill", g::VIEW, "see watch"),
    ("eyeglasses", g::GLASSES2, "read"),
    ("ear.fill", g::EAR, "listen"),
    ("hand.thumbsup.fill", g::LIKE_SOLID, "like good"),
    ("hand.thumbsdown.fill", g::DISLIKE_SOLID, "dislike bad"),
    ("hand.raised.fill", g::TOUCH, "touch"),
    ("face.smiling.fill", g::EMOJI2, "happy smile"),
    ("face.smiling", g::EMOJI, "happy smile"),
    (
        "questionmark.circle.fill",
        g::STATUS_CIRCLE_QUESTION_MARK,
        "help",
    ),
    ("questionmark.circle", g::HELP, "help question"),
    ("info.circle.fill", g::INFO_SOLID, "about"),
    ("info.circle", g::INFO, "about"),
    ("exclamationmark.triangle", g::WARNING, "alert danger"),
    ("exclamationmark.circle", g::IMPORTANT, "alert"),
    ("infinity", g::REPEAT_ALL, "forever repeat"),
    ("trash", g::DELETE, "bin rubbish"),
    ("circle.fill", g::CIRCLE_FILL, "dot"),
    ("circle", g::CIRCLE_RING, "dot"),
];

/// Those that only the app itself uses.
const OWN: &[(&str, Glyph)] = &[
    ("arrow.down", g::DOWN),
    ("arrow.down.to.line", g::DOWNLOAD),
    ("arrow.up.and.down.and.arrow.left.and.right", g::MOVE),
    ("arrow.left", g::BACK),
    ("arrow.left.and.right", g::FIT_PAGE),
    ("arrow.left.to.line", g::GO_TO_START),
    ("arrow.right", g::FORWARD),
    ("arrow.right.to.line", g::NEXT),
    ("arrow.triangle.2.circlepath", g::SYNC),
    ("arrow.turn.down.right", g::GOTO_TODAY),
    ("arrow.up", g::UP),
    ("arrow.up.arrow.down", g::SORT),
    ("arrow.up.left.and.arrow.down.right", g::FULL_SCREEN),
    ("arrow.up.right", g::OPEN_IN_NEW_WINDOW),
    ("arrow.up.right.square", g::OPEN_IN_NEW_WINDOW),
    ("arrow.up.to.line", g::UPLOAD),
    ("arrow.uturn.backward", g::UNDO),
    ("bell.badge", g::RINGER),
    ("bold", g::BOLD),
    ("character", g::FONT_COLOR),
    ("a.square.fill", g::HIGHLIGHT),
    ("curlybraces", g::CODE),
    ("italic", g::ITALIC),
    ("minus", g::REMOVE),
    ("number", g::DIALPAD),
    ("rectangle.split.3x1", g::VIEW_DASHBOARD),
    ("repeat", g::REPEAT_ALL),
    ("strikethrough", g::STRIKETHROUGH),
    ("sum", g::CALCULATOR_ADDITION),
    ("textformat", g::FONT),
    ("underline", g::UNDERLINE),
    ("birthday.cake", g::EMOJI_TAB_CELEBRATION_OBJECTS),
    ("bookmark", g::READING_LIST),
    ("building.columns", g::COURTHOUSE),
    ("calendar.badge.plus", g::EVENT12),
    ("checkmark.shield.fill", g::SHIELD_TASK),
    ("checkmark.square", g::CHECKBOX_COMPOSITE),
    ("chevron.down", g::CHEVRON_DOWN),
    ("chevron.left", g::CHEVRON_LEFT),
    ("chevron.right", g::CHEVRON_RIGHT),
    ("chevron.up", g::CHEVRON_UP),
    ("chevron.right.circle", g::CHEVRON_RIGHT),
    ("chevron.right.square", g::CHEVRON_RIGHT),
    ("cross.case", g::HEALTH),
    ("cup.and.saucer", g::CAFE),
    ("doc.badge.plus", g::ADD_TO),
    ("doc.on.clipboard", g::PASTE),
    ("doc.on.doc", g::COPY),
    ("doc.plaintext", g::DOCUMENT),
    ("doc.text", g::PAGE),
    ("ellipsis", g::MORE),
    ("exclamationmark.bubble", g::COMMENT),
    ("eye.slash", g::HIDE),
    ("line.3.horizontal", g::GLOBAL_NAV_BUTTON),
    ("line.3.horizontal.decrease", g::FILTER),
    ("line.3.horizontal.decrease.circle", g::FILTER),
    ("list.bullet.indent", g::BULLETED_LIST2),
    ("list.number", g::LIST),
    ("macwindow.badge.plus", g::NEW_WINDOW),
    ("minus.circle", g::REMOVE_FROM),
    ("photo", g::PICTURE),
    ("plus", g::ADD),
    ("plus.square.dashed", g::ADD_TO),
    ("plus.square.on.square", g::COPY),
    ("questionmark.square.dashed", g::UNKNOWN),
    ("rectangle.3.group", g::VIEW_DASHBOARD),
    ("rectangle.on.rectangle", g::NEW_WINDOW),
    ("rectangle.split.2x1", g::TWO_PAGE),
    ("scissors", g::CUT),
    ("sidebar.leading", g::OPEN_PANE),
    ("square.and.arrow.down", g::SAVE_AS),
    ("square.and.arrow.up", g::SHARE),
    ("star.slash", g::UNFAVORITE),
    ("sunrise.fill", g::BRIGHTNESS),
    ("tablecells.badge.ellipsis", g::GRID_VIEW),
    ("text.alignleft", g::ALIGN_LEFT),
    ("text.magnifyingglass", g::SEARCH),
    ("text.quote", g::RIGHT_DOUBLE_QUOTE),
    ("textformat.123", g::DIALPAD),
    ("textformat.size", g::FONT_SIZE),
    ("textformat.size.smaller", g::FONT_DECREASE),
    ("tray", g::DOCK_BOTTOM),
    ("xmark", g::CANCEL),
    ("xmark.circle.fill", g::STATUS_CIRCLE_ERROR_X),
];

static ALL: LazyLock<HashMap<&'static str, Glyph>> = LazyLock::new(|| {
    let offered = OFFERED.iter().map(|(name, glyph, _)| (*name, *glyph));
    offered.chain(OWN.iter().copied()).collect()
});

/// The glyph for a symbol. Pages from a Mac can have any of thousands, so for one without a glyph of its
/// own the nearest is taken: `book.closed.circle` is drawn as `book.closed` or `book` are.
pub fn glyph(name: &str) -> Option<Glyph> {
    let mut start = name;
    loop {
        let kinds = [String::new(), ".fill".to_owned()];
        let own = kinds
            .iter()
            .find_map(|end| ALL.get(format!("{start}{end}").as_str()));
        if let Some(own) = own {
            return Some(*own);
        }
        start = start.rsplit_once('.')?.0;
    }
}

/// Whether there is a picture for a symbol.
pub fn has(name: &str) -> bool {
    glyph(name).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearest_symbol_stands_in_for_one_there_is_not() {
        assert_eq!(glyph("house.fill"), Some(g::HOME_SOLID));
        assert_eq!(glyph("house.circle.fill"), Some(g::HOME));
        assert_eq!(glyph("calendar.day.timeline.left"), Some(g::CALENDAR));
        assert_eq!(glyph("no.such.symbol"), None);
    }

    #[test]
    fn no_symbol_is_there_twice() {
        assert_eq!(ALL.len(), OFFERED.len() + OWN.len());
    }
}
