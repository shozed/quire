//! Links between files as Obsidian writes them, `[[Plans]]` or `![[Tasks.base#Board]]`, turned
//! into links by id for the time a page is in memory, and back.
//!
//! In memory a link is `[Plans](page:<id>)`, with `#<heading>` after the id if it has one, and `!`
//! before the heading if it embeds the page. One that leads nowhere yet is `[Plans](wiki:Plans)`.

use std::collections::HashMap;

use crate::date::Stamp;
use crate::markdown::{self, link, percent_decode, read_target, write_inline, write_target};
use crate::text::RichText;

pub(crate) const PAGE_MARK: &str = " <!--{\"page\":true}-->";
const FILE_MARK: &str = " <!--{\"file\":true}-->";

/// The page a link of the kind kept in memory leads to.
pub fn page_of(link: &str) -> Option<&str> {
    let rest = link.strip_prefix("page:")?;
    Some(rest.split_once('#').map_or(rest, |(id, _)| id))
}

/// What a link that leads nowhere yet is looking for: the title of a page to make.
pub fn wanted(link: &str) -> Option<&str> {
    let rest = link.strip_prefix("wiki:")?;
    let rest = rest.strip_prefix('!').unwrap_or(rest);
    let path = rest.split_once('#').map_or(rest, |(path, _)| path);
    let name = path.rsplit('/').next().unwrap_or(path).trim();
    (!name.is_empty()).then(|| name.strip_suffix(".md").unwrap_or(name))
}

/// Whether a link leads out of the app, to the web or to a new mail. Only these are ever opened: a link in a file
/// from elsewhere must not start other things.
pub fn is_outside(link: &str) -> bool {
    ["https://", "http://", "mailto:"]
        .iter()
        .any(|scheme| link.starts_with(scheme))
}

pub(crate) fn is_picture(path: &str) -> bool {
    let extension = path.rsplit('.').next().unwrap_or_default().to_lowercase();
    [
        "png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "avif", "heic", "tiff",
    ]
    .contains(&extension.as_str())
}

#[derive(Clone, Debug)]
pub(crate) struct Entry {
    /// Within the folder, with `/` and with its extension.
    pub path: String,
    lower: String,
    /// `None` for a file that is no page and no database.
    pub id: Option<String>,
}

/// Every file of the folder by its name.
#[derive(Clone, Debug, Default)]
pub(crate) struct Places {
    entries: Vec<Entry>,
    names: HashMap<String, Vec<usize>>,
}

fn last(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

impl Places {
    pub fn add(&mut self, path: String, id: Option<String>) {
        let lower = path.to_lowercase();
        let name = last(&lower).to_owned();
        self.names.entry(name).or_default().push(self.entries.len());
        self.entries.push(Entry { path, lower, id });
    }

    /// The file a link means, from a page in the folder `from`. Follows Obsidian step by step, so
    /// that both always agree on it.
    pub fn find(&self, target: &str, from: &str) -> Option<&Entry> {
        self.search(target, from).map(|(entry, _)| entry)
    }

    /// What a link leads to, and whether that is sure: of two that are as near as each other, which
    /// one Obsidian takes depends on which it saw first.
    fn search(&self, target: &str, from: &str) -> Option<(&Entry, bool)> {
        let mut wanted = target.to_lowercase();
        let named = |wanted: &str| self.names.get(last(wanted));
        let mut found = named(&wanted).filter(|_| last(&wanted).contains('.'));
        if found.is_none() {
            wanted.push_str(".md");
            found = named(&wanted);
        }
        let found: Vec<&Entry> = found?.iter().map(|&index| &self.entries[index]).collect();
        if found.len() == 1 && last(&wanted) == wanted {
            return Some((found[0], true));
        }
        let mut from = from.to_lowercase();
        if wanted.starts_with("./") || wanted.starts_with("../") {
            let mut rest = wanted.as_str();
            rest = rest.strip_prefix("./").unwrap_or(rest);
            while let Some(outer) = rest.strip_prefix("../") {
                rest = outer;
                from = folder(&from).to_owned();
            }
            let path = if from.is_empty() {
                rest.to_owned()
            } else {
                format!("{from}/{rest}")
            };
            return found
                .into_iter()
                .find(|entry| entry.lower == path)
                .map(|entry| (entry, true));
        }
        let absolute = wanted.strip_prefix('/').map(str::to_owned);
        let path = absolute.clone().unwrap_or(wanted);
        if let Some(entry) = found.iter().find(|entry| entry.lower == path) {
            return Some((entry, true));
        }
        if absolute.is_some() {
            return None;
        }
        let near = |entry: &&Entry| entry.lower.starts_with(&from);
        // Those in the same folder first, then the one with the shortest path.
        let rank = |entry: &&Entry| (!near(entry), entry.path.encode_utf16().count());
        let found = found
            .into_iter()
            .filter(|entry| entry.lower.ends_with(&path));
        let best = found
            .clone()
            .min_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.path.cmp(&b.path)))?;
        Some((
            best,
            found.filter(|entry| rank(entry) == rank(&best)).count() == 1,
        ))
    }

    /// The shortest text that leads to `path`, or `None` if no link in brackets can.
    pub fn name(&self, path: &str, from: &str) -> Option<String> {
        if path.contains(['#', '^', '[', ']', '|']) {
            return None;
        }
        let bare = path.strip_suffix(".md").unwrap_or(path);
        let leads = |text: &str| {
            self.search(text, from)
                .is_none_or(|(entry, sure)| sure && entry.path == path)
        };
        [last(bare), bare]
            .into_iter()
            .find(|text| leads(text))
            .map_or_else(|| Some(path.to_owned()), |text| Some(text.to_owned()))
    }
}

/// What there is to know of a page to link to it.
pub(crate) struct Target {
    pub title: String,
    pub path: String,
    pub parent: Option<String>,
    /// The ids and names of a database's views.
    pub views: Option<Vec<(String, String)>>,
}

/// Where links are read and written.
pub(crate) struct Context<'a> {
    pub places: &'a Places,
    /// The page they are on, and the folder it is in.
    pub own: &'a str,
    pub from: &'a str,
    pub target: &'a dyn Fn(&str) -> Option<Target>,
}

/// What links looked like in the file, by what they are in memory.
pub(crate) type Memo = HashMap<String, String>;

struct Wiki<'a> {
    embed: bool,
    path: &'a str,
    heading: Option<&'a str>,
    label: Option<&'a str>,
}

/// The link in double brackets that starts `source`, and what follows it.
fn wiki(source: &str) -> Option<(Wiki<'_>, &str)> {
    let embed = source.starts_with('!');
    let rest = source
        .strip_prefix('!')
        .unwrap_or(source)
        .strip_prefix("[[")?;
    let (inner, tail) = rest.split_once("]]")?;
    if inner.trim().is_empty() || inner.contains("[[") {
        return None;
    }
    let (target, label) = match inner.split_once('|') {
        // In a table the bar is guarded.
        Some((target, label)) => (target.strip_suffix('\\').unwrap_or(target), Some(label)),
        None => (inner, None),
    };
    let target = target.trim();
    let (path, heading) = match target.split_once('#') {
        Some((path, heading)) => (path, Some(heading)),
        None => (target, None),
    };
    let wiki = Wiki {
        embed,
        path,
        heading,
        label,
    };
    Some((wiki, tail))
}

/// Says which view of a database is shown where its name does not. Obsidian leaves it out of the page.
fn mark_view(id: &str) -> String {
    // Two dashes could end the comment.
    let mark = serde_json::json!({ "view": id })
        .to_string()
        .replace("--", "-\\u002d");
    format!(" <!--{mark}-->")
}

/// The id in such a mark.
fn view_mark(text: &str) -> Option<String> {
    let mark = text.trim().strip_prefix("<!--")?.strip_suffix("-->")?;
    let mark: serde_json::Map<String, serde_json::Value> = serde_json::from_str(mark).ok()?;
    let view = mark.get("view").filter(|_| mark.len() == 1)?;
    view.as_str().map(str::to_owned)
}

fn plain(text: &str) -> String {
    write_inline(&RichText::from(text))
}

/// The text of a label, if it is no more than text and can stand in double brackets.
fn words(label: &str) -> Option<String> {
    let text = markdown::read_inline(label);
    let bare = text.runs().iter().all(|run| run.style.is_plain());
    let text = text.as_str();
    let fits = !text.contains(['|', '\n']) && !text.contains("[[") && !text.contains("]]");
    (bare && fits && !text.ends_with(']') && !text.trim().is_empty()).then(|| text.to_owned())
}

fn with_heading(title: &str, heading: Option<&str>) -> String {
    match heading {
        Some(heading) => format!("{title} > {}", heading.replace('#', " > ")),
        None => title.to_owned(),
    }
}

impl Context<'_> {
    /// A link from a file as it is in memory.
    fn take(&self, link: &Wiki) -> String {
        let label = |usual: &str| plain(link.label.unwrap_or(usual));
        let mark = if link.embed { "!" } else { "" };
        let found = match (link.path, link.heading) {
            ("", Some(_)) => Some((Some(self.own.to_owned()), String::new())),
            _ => self
                .places
                .find(link.path, self.from)
                .map(|entry| (entry.id.clone(), entry.path.clone())),
        };
        match found {
            Some((Some(id), _)) => {
                let title = (self.target)(&id)
                    .map(|target| target.title)
                    .unwrap_or_default();
                let heading = match (link.heading, link.embed) {
                    (None, false) => String::new(),
                    (heading, _) => format!("#{mark}{}", heading.unwrap_or_default()),
                };
                let shown = label(&with_heading(&title, link.heading));
                return format!(
                    "[{shown}]({})",
                    write_target(&format!("page:{id}{heading}"))
                );
            }
            Some((None, path)) if link.embed && is_picture(&path) => {
                let label = match link.label {
                    // A size, or a caption with or without one.
                    Some(label) => match label.rsplit_once('|') {
                        Some((text, size)) => format!("{}|{size}", plain(text)),
                        None if markdown::is_size(label) => format!("|{label}"),
                        None => plain(label),
                    },
                    None => String::new(),
                };
                return format!("![{label}]({})", write_target(&path));
            }
            Some((None, path)) if !link.embed && link.heading.is_none() => {
                return format!("[{}]({})", label(last(&path)), write_target(&path));
            }
            _ => {}
        }
        if let (false, None, Some(_)) = (link.embed, link.heading, link.label)
            && Stamp::parse(link.path).is_some_and(|stamp| stamp.time.is_none())
        {
            return format!("[{}](date:{})", label(""), link.path);
        }
        let heading = link
            .heading
            .map(|heading| format!("#{heading}"))
            .unwrap_or_default();
        let whole = format!("{}{heading}", link.path);
        format!(
            "[{}]({})",
            label(&whole),
            write_target(&format!("wiki:{mark}{whole}"))
        )
    }

    /// `[label](target)` from a file, if it leads to a page or needs another path.
    fn take_plain(&self, picture: bool, label: &str, target: &str) -> Option<String> {
        if target.contains(':') || target.is_empty() {
            return None;
        }
        if let Some(heading) = target.strip_prefix('#') {
            let target = write_target(&format!("page:{}#{}", self.own, percent_decode(heading)));
            return (!picture).then(|| format!("[{label}]({target})"));
        }
        let target = percent_decode(target);
        let (path, heading) = match target.split_once('#') {
            Some((path, heading)) => (path, format!("#{heading}")),
            None => (target.as_str(), String::new()),
        };
        let entry = self.places.find(path, self.from)?;
        match &entry.id {
            Some(id) => {
                let heading = match (picture, heading.strip_prefix('#')) {
                    (true, heading) => format!("#!{}", heading.unwrap_or_default()),
                    (false, _) => heading,
                };
                let target = write_target(&format!("page:{id}{heading}"));
                Some(format!("[{label}]({target})"))
            }
            None if entry.path == path => None,
            None => {
                let mark = if picture { "!" } else { "" };
                Some(format!("{mark}[{label}]({})", write_target(&entry.path)))
            }
        }
    }

    /// A whole line that is a page or a database set into this one, or an embedded file.
    fn take_line(&self, line: &str) -> Option<String> {
        let (link, rest) = wiki(line)?;
        let marked = view_mark(rest);
        if !rest.is_empty() && marked.is_none() {
            return None;
        }
        let entry = self.places.find(link.path, self.from)?;
        if marked.is_some() && !(link.embed && entry.id.is_some()) {
            return None;
        }
        match (&entry.id, link.embed) {
            (Some(id), true) => {
                let target = (self.target)(id)?;
                let views = target.views?;
                let named = link
                    .heading
                    .and_then(|name| views.iter().find(|(_, view)| view == name));
                let own = marked.and_then(|own| views.iter().find(|(id, _)| *id == own));
                // Someone may have put another name there since, and left the mark as it was.
                let own = own.filter(|(_, own)| named.is_none_or(|(_, name)| name == own));
                let view = own.or(named).map(|(id, _)| id.clone());
                let view = serde_json::Value::from(view);
                let title = plain(&target.title);
                Some(format!(
                    "[{title}](page:{id}) <!--{{\"database\":{view}}}-->"
                ))
            }
            (Some(id), false) => {
                let target = (self.target)(id)?;
                let own = target.parent.as_deref() == Some(self.own)
                    && target.views.is_none()
                    && link.heading.is_none()
                    && link.label.is_none_or(|label| label == target.title);
                own.then(|| format!("{}{PAGE_MARK}", self.take(&link)))
            }
            (None, true) if !is_picture(&entry.path) && link.heading.is_none() => {
                let name = plain(link.label.unwrap_or(last(&entry.path)));
                Some(format!(
                    "[{name}]({}){FILE_MARK}",
                    write_target(&entry.path)
                ))
            }
            _ => None,
        }
    }

    /// `[label](target)` from memory as a file has it, or `None` to leave it be.
    fn give(&self, label: &str, target: &str) -> Option<String> {
        let target = read_target(target);
        let text = words(label);
        let bracket = |mark: &str, target: &str, shown: Option<&str>| match shown {
            Some(shown) => format!("{mark}[[{target}|{shown}]]"),
            None => format!("{mark}[[{target}]]"),
        };
        if let Some(rest) = target.strip_prefix("wiki:") {
            let (mark, path) = match rest.strip_prefix('!') {
                Some(path) => ("!", path),
                None => ("", rest),
            };
            return Some(match text {
                Some(text) if text == path => bracket(mark, path, None),
                Some(text) => bracket(mark, path, Some(&text)),
                None => format!("{mark}[{label}]({})", encode(path)),
            });
        }
        if let Some(day) = target.strip_prefix("date:") {
            let day = Stamp::parse(day).filter(|stamp| stamp.time.is_none())?;
            return Some(bracket("", &day.to_string(), Some(&text?)));
        }
        let id = page_of(&target)?;
        let heading = target.split_once('#').map(|(_, heading)| heading);
        let (mark, heading) = match heading.and_then(|heading| heading.strip_prefix('!')) {
            Some(heading) => ("!", Some(heading).filter(|heading| !heading.is_empty())),
            None => ("", heading),
        };
        let page = (self.target)(id)?;
        let after = heading
            .map(|heading| format!("#{heading}"))
            .unwrap_or_default();
        if id == self.own && heading.is_some() {
            let Some(text) = text else {
                return Some(format!("{mark}[{label}]({})", encode(&after)));
            };
            let usual = text == with_heading(&page.title, heading);
            return Some(bracket(mark, &after, (!usual).then_some(text.as_str())));
        }
        let (Some(name), Some(text)) = (self.places.name(&page.path, self.from), text) else {
            return Some(format!(
                "{mark}[{label}]({}{})",
                encode(&page.path),
                encode(&after)
            ));
        };
        // A title that cannot be the name of a file is put beside it.
        let usual = text == with_heading(&name, heading);
        Some(bracket(
            mark,
            &format!("{name}{after}"),
            (!usual).then_some(text.as_str()),
        ))
    }

    fn give_line(&self, line: &str) -> Option<String> {
        let (whole, extra) = line.rsplit_once(" <!--")?;
        let (label, target, "") = link(whole)? else {
            return None;
        };
        let extra = extra.strip_suffix("-->")?;
        let extra: serde_json::Map<String, serde_json::Value> = serde_json::from_str(extra).ok()?;
        if extra.len() != 1 {
            return None;
        }
        if extra.contains_key("page") {
            let page = (self.target)(target.strip_prefix("page:")?)?;
            let own = page.parent.as_deref() == Some(self.own) && page.views.is_none();
            return own
                .then(|| self.give(label, target))
                .flatten()
                .filter(|text| text.starts_with("[["));
        }
        if let Some(view) = extra.get("database") {
            let page = (self.target)(target.strip_prefix("page:")?)?;
            let name = self.places.name(&page.path, self.from)?;
            let views = page.views?;
            let Some((view, called)) = view
                .as_str()
                .and_then(|view| views.iter().find(|(id, _)| id == view))
            else {
                return Some(format!("![[{name}]]"));
            };
            let fits = !called.is_empty() && !called.contains(['#', '^', '[', ']', '|']);
            let heading = if fits {
                format!("#{called}")
            } else {
                String::new()
            };
            // By its name alone, the first of those that are called the same would be found.
            let first = views
                .iter()
                .find(|(_, name)| name == called)
                .is_some_and(|(id, _)| id == view);
            let mark = if fits && first {
                String::new()
            } else {
                mark_view(view)
            };
            return Some(format!("![[{name}{heading}]]{mark}"));
        }
        let path = read_target(target);
        let named = words(label).is_some_and(|label| label == last(&path));
        let local = extra.contains_key("file") && !path.contains(':');
        if !local || !named || is_picture(&path) {
            return None;
        }
        Some(format!("![[{}]]", self.places.name(&path, self.from)?))
    }
}

/// For an ordinary link to a file: all that would end it, or be taken for something else.
fn encode(path: &str) -> String {
    let mut out = String::new();
    for (at, c) in path.char_indices() {
        match c {
            '#' if at == 0 => out.push('#'),
            ' ' | '(' | ')' | '%' | '#' | '^' | '[' | ']' | '|' | '<' | '>' | '\\' => {
                out.push_str(&format!("%{:02X}", c as u32));
            }
            c => out.push(c),
        }
    }
    out
}

/// Goes over a page's Markdown and lets `line` change each line that is not code.
fn each_line(source: &str, mut line: impl FnMut(&str) -> String) -> String {
    let mut out = String::with_capacity(source.len());
    // The number of ticks that ends the code now open; zero for an equation.
    let mut open: Option<usize> = None;
    for whole in source.split_inclusive('\n') {
        let body = whole.trim();
        let ticks = body.bytes().take_while(|&byte| byte == b'`').count();
        let code = match open {
            Some(0) => {
                open = open.filter(|_| body != "$$");
                true
            }
            Some(count) => {
                open = open.filter(|_| ticks < count || ticks != body.len());
                true
            }
            None if ticks >= 3 && !body[ticks..].contains('`') => {
                open = Some(ticks);
                true
            }
            None if body == "$$" => {
                open = Some(0);
                true
            }
            None => false,
        };
        if code || body.is_empty() {
            out.push_str(whole);
            continue;
        }
        let start = whole.len() - whole.trim_start().len();
        out.push_str(&whole[..start]);
        out.push_str(&line(body));
        out.push_str(&whole[start + body.len()..]);
    }
    out
}

/// Goes over a line and lets `swap` replace what starts with a bracket, saying how long that was.
fn each_link(line: &str, mut swap: impl FnMut(&str) -> Option<(String, usize)>) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(c) = rest.chars().next() {
        let used = match c {
            '\\' => 1 + rest[1..].chars().next().map_or(0, char::len_utf8),
            '`' => {
                let ticks = rest.bytes().take_while(|&byte| byte == b'`').count();
                markdown::closing_ticks(&rest[ticks..], ticks).map_or(ticks, |end| end + 2 * ticks)
            }
            '<' if rest.starts_with("<!--") => rest.find("-->").map_or(4, |end| end + 3),
            '[' | '!' => match swap(rest) {
                Some((new, used)) => {
                    out.push_str(&new);
                    rest = &rest[used..];
                    continue;
                }
                None => 1,
            },
            c => c.len_utf8(),
        };
        out.push_str(&rest[..used]);
        rest = &rest[used..];
    }
    out
}

/// The link of the ordinary kind that starts `source`: whether it is a picture, its label, its
/// target and its length.
fn ordinary(source: &str) -> Option<(bool, &str, &str, usize)> {
    let picture = source.starts_with('!');
    let (label, target, tail) = link(source.strip_prefix('!').unwrap_or(source))?;
    Some((picture, label, target, source.len() - tail.len()))
}

/// What comes up on the way through a page: its links, and the text around them.
pub(crate) enum Seen<'a> {
    Link { target: &'a str, embed: bool },
    Text(&'a str),
}

/// Goes over a page as its file has it, but for what is code.
pub(crate) fn each_seen(source: &str, mut act: impl FnMut(Seen)) {
    each_line(source, |line| {
        let mut seen = Vec::new();
        let rest = each_link(line, |rest| {
            let (target, embed, used) = if let Some((link, tail)) = wiki(rest) {
                (link.path.to_owned(), link.embed, rest.len() - tail.len())
            } else {
                let (picture, _, target, used) = ordinary(rest)?;
                let path = percent_decode(target);
                let path = path.split('#').next().unwrap_or_default().to_owned();
                (
                    if target.contains(':') {
                        String::new()
                    } else {
                        path
                    },
                    picture,
                    used,
                )
            };
            seen.push((target, embed));
            Some((String::from("]"), used))
        });
        for (target, embed) in &seen {
            act(Seen::Link {
                target,
                embed: *embed,
            });
        }
        act(Seen::Text(&without_code(&rest)));
        String::new()
    });
}

/// A line with a blank for each piece of code in it.
fn without_code(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = rest.find('`') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let ticks = rest.bytes().take_while(|&byte| byte == b'`').count();
        let end =
            markdown::closing_ticks(&rest[ticks..], ticks).map_or(ticks, |end| end + 2 * ticks);
        out.push('`');
        rest = &rest[end..];
    }
    out + rest
}

/// A page's Markdown from its file with its links by id, and what those were.
pub(crate) fn read(source: &str, context: &Context) -> (String, Memo) {
    let mut memo = Memo::new();
    if !source.contains('[') {
        return (source.to_owned(), memo);
    }
    let body = each_line(source, |line| read_line(line, context, &mut memo));
    (body, memo)
}

fn read_line(line: &str, context: &Context, memo: &mut Memo) -> String {
    if let Some(new) = context.take_line(line) {
        memo.insert(new.clone(), line.to_owned());
        return new;
    }
    let table = line.starts_with('|');
    each_link(line, |rest| {
        let (new, used) = if let Some((link, tail)) = wiki(rest) {
            (context.take(&link), rest.len() - tail.len())
        } else {
            let (picture, label, target, used) = ordinary(rest)?;
            let old = || rest[..used].to_owned();
            (
                context
                    .take_plain(picture, label, target)
                    .unwrap_or_else(old),
                used,
            )
        };
        let new = if table && new != rest[..used] {
            new.replace('|', "\\|")
        } else {
            new
        };
        if new != rest[..used] {
            memo.insert(new.clone(), rest[..used].to_owned());
        }
        Some((new, used))
    })
}

/// A page's Markdown as its file has it. Links that still mean the same keep the form they had.
pub(crate) fn write(body: &str, memo: &Memo, context: &Context) -> String {
    if !body.contains('[') {
        return body.to_owned();
    }
    let same = |new: &str| {
        let old = memo.get(new)?;
        (read_line(old, context, &mut Memo::new()) == new).then(|| old.clone())
    };
    each_line(body, |line| {
        if let Some(old) = same(line).or_else(|| context.give_line(line)) {
            return old;
        }
        let table = line.starts_with('|');
        each_link(line, |rest| {
            let (picture, label, target, used) = ordinary(rest)?;
            let whole = &rest[..used];
            // In a table a link is only read as in one when it stands in one.
            let old = if table {
                memo.get(whole)
                    .filter(|old| {
                        read_line(&format!("|{old}"), context, &mut Memo::new())[1..] == *whole
                    })
                    .cloned()
            } else {
                same(whole)
            };
            let new = old.or_else(|| {
                let new = (!picture).then(|| context.give(label, target)).flatten()?;
                Some(if table { new.replace('|', "\\|") } else { new })
            });
            Some((new.unwrap_or_else(|| whole.to_owned()), used))
        })
    })
}

/// How a link that a value holds but that leads nowhere reads; `None` for something else.
pub fn dangling(text: &str) -> Option<&str> {
    let inside = text.strip_prefix("[[")?.strip_suffix("]]")?;
    Some(inside.split_once('|').map_or(inside, |(_, label)| label))
}

/// `body` with the links to a page that say its old title saying the new one.
pub(crate) fn relabel(body: &str, id: &str, old: &str, new: &str) -> String {
    if !body.contains(&format!("(page:{id}")) {
        return body.to_owned();
    }
    each_line(body, |line| {
        each_link(line, |rest| {
            let (false, label, target, used) = ordinary(rest)? else {
                return None;
            };
            let link = read_target(target);
            let heading = link.split_once('#').map(|(_, heading)| heading);
            let heading = heading.map(|heading| heading.strip_prefix('!').unwrap_or(heading));
            let heading = heading.filter(|heading| !heading.is_empty());
            let same = page_of(&link) == Some(id) && label == plain(&with_heading(old, heading));
            let label = if same {
                plain(&with_heading(new, heading))
            } else {
                label.to_owned()
            };
            Some((format!("[{label}]({target})"), used))
        })
    })
}

/// The path in `[[path]]`, or `None` if `text` is no link.
pub(crate) fn inner(text: &str) -> Option<&str> {
    let (link, "") = wiki(text.trim())? else {
        return None;
    };
    (!link.embed && !link.path.is_empty()).then_some(link.path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places() -> Places {
        let mut places = Places::default();
        for (path, id) in [
            ("Plans.md", Some("p")),
            ("Plans/Trip.md", Some("t")),
            ("Plans/Notes.md", Some("n1")),
            ("Old/Deep/Notes.md", Some("n2")),
            ("Work/Notes.md", Some("n3")),
            ("Tasks.base", Some("d")),
            ("v1.2.md", Some("v")),
            ("a-b.md", Some("ab")),
            ("C#.md", Some("c")),
            ("Attachments/pic one.png", None),
            ("Attachments/doc.pdf", None),
        ] {
            places.add(path.into(), id.map(str::to_owned));
        }
        places
    }

    fn target(id: &str) -> Option<Target> {
        let (title, path, parent) = match id {
            "p" => ("Plans", "Plans.md", None),
            "t" => ("Trip", "Plans/Trip.md", Some("p")),
            "n1" => ("Notes", "Plans/Notes.md", Some("p")),
            "n2" => ("Notes", "Old/Deep/Notes.md", None),
            "n3" => ("Notes", "Work/Notes.md", None),
            "d" => ("Tasks", "Tasks.base", None),
            "v" => ("v1.2", "v1.2.md", None),
            "ab" => ("a/b", "a-b.md", None),
            "c" => ("C#", "C#.md", None),
            _ => return None,
        };
        let views = [
            ("w1", "Table"),
            ("w2", "By Status"),
            ("w3", "Table"),
            ("w--4", "A#B"),
        ];
        let views = views
            .map(|(id, name)| (id.to_owned(), name.to_owned()))
            .to_vec();
        Some(Target {
            title: title.into(),
            path: path.into(),
            parent: parent.map(str::to_owned),
            views: (id == "d").then_some(views),
        })
    }

    #[test]
    fn a_name_that_two_pages_answer_to_equally_is_not_used() {
        let mut places = Places::default();
        for path in [
            "A/x/Tasks.md",
            "A/y/Tasks.md",
            "Ä/x/Tasks 2.md",
            "Far/away/Tasks 2.md",
        ] {
            places.add(path.into(), Some(path.into()));
        }
        assert_eq!(
            places.name("A/y/Tasks.md", "A").as_deref(),
            Some("A/y/Tasks")
        );
        assert_eq!(
            places.name("Ä/x/Tasks 2.md", "A").as_deref(),
            Some("Tasks 2")
        );
        assert_eq!(places.name("A/y/Tasks.md", "A/y").as_deref(), Some("Tasks"));
    }

    #[test]
    fn only_the_web_and_mail_are_outside() {
        for link in ["https://a.b", "http://a.b/c", "mailto:a@b.c"] {
            assert!(is_outside(link), "{link}");
        }
        for link in ["page:1", "wiki:Plans", "file:///etc", "javascript:x", "quire://a", "a.b", ""] {
            assert!(!is_outside(link), "{link}");
        }
    }

    #[test]
    fn links_lead_where_obsidian_takes_them() {
        let places = places();
        let find =
            |link: &str, from: &str| places.find(link, from).map(|entry| entry.path.as_str());
        assert_eq!(find("plans", ""), Some("Plans.md"));
        assert_eq!(find("Plans.md", ""), Some("Plans.md"));
        assert_eq!(find("Tasks", ""), None);
        assert_eq!(find("Tasks.base", ""), Some("Tasks.base"));
        assert_eq!(find("v1.2", ""), Some("v1.2.md"));
        assert_eq!(find("Notes", ""), Some("Work/Notes.md"));
        assert_eq!(find("Notes", "Plans"), Some("Plans/Notes.md"));
        assert_eq!(find("Deep/Notes", ""), Some("Old/Deep/Notes.md"));
        assert_eq!(find("./Trip", "Plans"), Some("Plans/Trip.md"));
        assert_eq!(find("../Work/Notes", "Plans"), Some("Work/Notes.md"));
        assert_eq!(find("/Notes", ""), None);
        assert_eq!(places.name("Work/Notes.md", "").as_deref(), Some("Notes"));
        assert_eq!(
            places.name("Work/Notes.md", "Plans").as_deref(),
            Some("Work/Notes")
        );
        assert_eq!(places.name("C#.md", ""), None);
    }

    fn there_and_back(own: &str, from: &str, source: &str) -> String {
        let places = places();
        let context = Context {
            places: &places,
            own,
            from,
            target: &target,
        };
        let (body, memo) = read(source, &context);
        assert_eq!(write(&body, &memo, &context), source, "through {body}");
        // Without the memory of how it was, it may look different but must mean the same.
        let fresh = write(&body, &Memo::new(), &context);
        assert_eq!(read(&fresh, &context).0, body, "through {fresh}");
        body
    }

    #[test]
    fn links_keep_the_form_they_have() {
        for (source, wanted) in [
            ("See [[Plans]].", "See [Plans](page:p)."),
            ("[[plans|the *plan*]]", "[the \\*plan\\*](page:p)"),
            ("[[Plans/Trip#Day 1|x]]", "[x](page:t#Day%201)"),
            ("[[Plans#A#B]]", "[Plans > A > B](page:p#A#B)"),
            ("[[#Here]]", "[Work > Here](page:w#Here)"),
            ("a ![[Plans]] b", "a [Plans](page:p#!) b"),
            ("![[Plans#^x-1]]", "[Plans > ^x-1](page:p#!^x-1)"),
            ("[[Nowhere/Yet|soon]]", "[soon](wiki:Nowhere/Yet)"),
            ("![[Nowhere]]", "[Nowhere](wiki:!Nowhere)"),
            (
                "[[2026-12-22|22 December 2026]]",
                "[22 December 2026](date:2026-12-22)",
            ),
            ("![[pic one.png]]", "![](Attachments/pic%20one.png)"),
            ("![[pic one.png|300]]", "![|300](Attachments/pic%20one.png)"),
            (
                "![[pic one.png|cap|300]]",
                "![cap|300](Attachments/pic%20one.png)",
            ),
            ("![x](pic%20one.png)", "![x](Attachments/pic%20one.png)"),
            (
                "![x](Attachments/pic%20one.png)",
                "![x](Attachments/pic%20one.png)",
            ),
            (
                "![[doc.pdf]]",
                "[doc.pdf](Attachments/doc.pdf) <!--{\"file\":true}-->",
            ),
            ("[[doc.pdf|it]]", "[it](Attachments/doc.pdf)"),
            ("[**bold**](Plans.md#Top)", "[**bold**](page:p#Top)"),
            ("[there](#A%20b)", "[there](page:t#A%20b)"),
            (
                "[web](https://example.com/Plans)",
                "[web](https://example.com/Plans)",
            ),
            ("`[[Plans]]` and \\[[Plans]]", "`[[Plans]]` and \\[[Plans]]"),
            (
                "```\n[[Plans]]\n```\n[[Plans]]",
                "```\n[[Plans]]\n```\n[Plans](page:p)",
            ),
            ("| a | [[Plans\\|b]] |", "| a | [b](page:p) |"),
            ("- [ ] call [[Trip]] ^id", "- [ ] call [Trip](page:t) ^id"),
            ("[[C#]]", "[C#](wiki:C#)"),
            ("text[^1] and [x] [[]] [[", "text[^1] and [x] [[]] [["),
            (
                "![[Tasks.base#By Status]]",
                "[Tasks](page:d) <!--{\"database\":\"w2\"}-->",
            ),
            (
                "![[Tasks.base]]",
                "[Tasks](page:d) <!--{\"database\":null}-->",
            ),
            // The second of two that are called the same, and one whose name cannot be in a link.
            (
                "![[Tasks.base#Table]] <!--{\"view\":\"w3\"}-->",
                "[Tasks](page:d) <!--{\"database\":\"w3\"}-->",
            ),
            (
                "![[Tasks.base]] <!--{\"view\":\"w-\\u002d4\"}-->",
                "[Tasks](page:d) <!--{\"database\":\"w--4\"}-->",
            ),
            (
                "![[Tasks.base#Table]]",
                "[Tasks](page:d) <!--{\"database\":\"w1\"}-->",
            ),
            ("in [[Tasks.base|Tasks]]", "in [Tasks](page:d)"),
        ] {
            let body = if source.starts_with("[[#") {
                // A heading of the same page.
                let places = places();
                let own = |id: &str| {
                    (id == "w").then(|| Target {
                        title: "Work".into(),
                        path: "Work.md".into(),
                        parent: None,
                        views: None,
                    })
                };
                let context = Context {
                    places: &places,
                    own: "w",
                    from: "",
                    target: &own,
                };
                let (body, _) = read(source, &context);
                assert_eq!(write(&body, &Memo::new(), &context), source);
                body
            } else {
                there_and_back("t", "", source)
            };
            assert_eq!(body, wanted, "{source}");
        }
        // On a line of its own a page inside this one is shown as such.
        let inside = there_and_back("p", "", "One\n\n[[Trip]]\n\n- [[Trip]]\n");
        assert_eq!(
            inside,
            "One\n\n[Trip](page:t) <!--{\"page\":true}-->\n\n- [Trip](page:t)\n"
        );
    }

    #[test]
    fn a_mark_gives_way_to_the_name_of_another_view() {
        let places = places();
        let context = Context {
            places: &places,
            own: "t",
            from: "",
            target: &target,
        };
        for (source, wanted) in [
            ("![[Tasks.base#By Status]] <!--{\"view\":\"w3\"}-->", "w2"),
            ("![[Tasks.base#Renamed]] <!--{\"view\":\"w3\"}-->", "w3"),
            ("![[Tasks.base#Table]] <!--{\"view\":\"gone\"}-->", "w1"),
        ] {
            let (body, _) = read(source, &context);
            assert_eq!(
                body,
                format!("[Tasks](page:d) <!--{{\"database\":\"{wanted}\"}}-->"),
                "{source}"
            );
        }
    }

    #[test]
    fn new_links_are_as_short_as_can_be() {
        let places = places();
        let context = Context {
            places: &places,
            own: "p",
            from: "Plans",
            target: &target,
        };
        let put = |body: &str| write(body, &Memo::new(), &context);
        assert_eq!(
            put("[Notes](page:n1) [Notes](page:n3)"),
            "[[Notes]] [[Work/Notes|Notes]]"
        );
        assert_eq!(put("[a/b](page:ab)"), "[[a-b|a/b]]");
        assert_eq!(put("[C#](page:c)"), "[C#](C%23.md)");
        assert_eq!(put("[**x**](page:t#A b)"), "[**x**](Plans/Trip.md#A%20b)");
        assert_eq!(put("[**x**](page:p#A b)"), "[**x**](#A%20b)");
        assert_eq!(put("[gone](page:zzz)"), "[gone](page:zzz)");
        assert_eq!(put("[x](page:t) <!--{\"page\":true}-->"), "[[Trip|x]]");
        assert_eq!(
            put("[Notes](page:n3) <!--{\"page\":true}-->"),
            "[[Work/Notes|Notes]] <!--{\"page\":true}-->"
        );
        assert_eq!(page_of("page:abc#x"), Some("abc"));
        assert_eq!(wanted("wiki:!Some/Page#Part"), Some("Page"));
    }
}
