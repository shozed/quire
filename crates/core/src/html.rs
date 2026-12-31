//! Pages as HTML.

use std::fmt::Write;
use std::fs;
use std::ops::Range;

use crate::block::{Block, BlockKind, Table, subtree};
use crate::database::{
    Database, Library, Property, PropertyKind, Row, Value, file_parts, value_of,
};
use crate::date::{DateRange, Stamp};
use crate::query::Dialect;
use crate::store::{Here, Node, Workspace};
use crate::tasks::TaskGroup;
use crate::text::{Color, RichText, Style};

/// Pictures past this size are named rather than put into the text.
const LARGEST_PICTURE: u64 = 12 * 1024 * 1024;

pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("<br>"),
            c => out.push(c),
        }
    }
    out
}

pub fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let part = |index: usize| u32::from(chunk.get(index).copied().unwrap_or(0));
        let bits = part(0) << 16 | part(1) << 8 | part(2);
        for index in 0..4 {
            if index <= chunk.len() {
                let digit = bits >> (18 - 6 * index) & 63;
                out.push(char::from(DIGITS[digit as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn css(color: Color) -> &'static str {
    match color {
        Color::Gray => "#8e8e93",
        Color::Brown => "#a2845e",
        Color::Orange => "#ff9500",
        Color::Yellow => "#ffcc00",
        Color::Green => "#34c759",
        Color::Blue => "#007aff",
        Color::Purple => "#af52de",
        Color::Pink => "#ff2d55",
        Color::Red => "#ff3b30",
    }
}

fn day(stamp: Stamp) -> String {
    let day = crate::date::written(stamp.date);
    match stamp.time {
        Some(time) => format!("{day} {}", time.format("%H:%M")),
        None => day,
    }
}

fn days(range: DateRange) -> String {
    match range.end {
        Some(end) => format!("{} – {}", day(range.start), day(end)),
        None => day(range.start),
    }
}

/// A value the way it reads outside the app, where nothing keeps "today" up to date.
pub fn plain_value(workspace: &Workspace, property: &Property, value: &Value) -> String {
    match (value, &property.kind) {
        (Value::Number(number), PropertyKind::Number { format }) => format.show(*number),
        (Value::Date(range), _) => days(*range),
        (Value::Checked(on), _) => if *on { "✓" } else { "" }.into(),
        (Value::Links(ids), _) => {
            let titles = ids.iter().filter_map(|id| match workspace.row(id) {
                Some(row) => Some(
                    workspace
                        .node(id)
                        .map_or(row.title.as_str(), Node::title)
                        .to_owned(),
                ),
                None => crate::links::dangling(id).map(str::to_owned),
            });
            titles.collect::<Vec<_>>().join(", ")
        }
        (Value::Files(files), _) => {
            let names = files.iter().map(|file| file_parts(file).1);
            names.collect::<Vec<_>>().join(", ")
        }
        (Value::Choices(names), _) => names.join(", "),
        _ => value.plain(),
    }
}

/// The columns and rows of a database as its view shows them, the title first.
pub fn records<'a>(
    workspace: &'a Workspace,
    id: &str,
    view: Option<&str>,
) -> (Vec<&'a Property>, Vec<&'a Row>) {
    let Some(database) = workspace.node(id).and_then(|node| node.database.as_ref()) else {
        return Default::default();
    };
    arranged(&workspace.seen_from(id), workspace.rows(id), database, view)
}

fn arranged<'a>(
    here: &Here,
    rows: impl Iterator<Item = &'a Row>,
    database: &'a Database,
    view: Option<&str>,
) -> (Vec<&'a Property>, Vec<&'a Row>) {
    let Some(view) = database.view_or_default(view) else {
        return (database.properties.iter().collect(), rows.collect());
    };
    let rows = database.arrange(here, view, rows, Stamp::today().date);
    let mut properties: Vec<&Property> = database.shown(view).collect();
    properties.sort_by_key(|property| property.kind != PropertyKind::Title);
    (properties, rows)
}

struct Writer<'a> {
    workspace: &'a Workspace,
    /// The page that is written, if it is one.
    page: Option<&'a str>,
    blocks: &'a [Block],
    equations: Equations<'a>,
    out: String,
}

/// Has an equation, on a line of its own or not, as HTML. Without that, it is written as it is typed.
pub type Equations<'a> = &'a dyn Fn(&str, bool) -> Option<String>;

fn inline(text: &RichText, equations: Equations) -> String {
    let mut out = String::new();
    for (range, style) in text.ranges() {
        let source = &text.as_str()[range];
        let set = if style.math {
            equations(source, false)
        } else {
            None
        };
        let is_set = set.is_some();
        let mut piece = set.unwrap_or_else(|| escape(source));
        let Style {
            bold,
            italic,
            underline,
            strike,
            code,
            math,
            link,
            color,
            background,
        } = style;
        for (on, tag) in [
            (*code, "code"),
            ((*math || *italic) && !is_set, "i"),
            (*bold, "b"),
            (*underline, "u"),
            (*strike, "s"),
        ] {
            if on {
                piece = format!("<{tag}>{piece}</{tag}>");
            }
        }
        if color.is_some() || background.is_some() {
            let mut style = String::new();
            if let Some(color) = color {
                write!(style, "color:{};", css(*color)).ok();
            }
            if let Some(color) = background {
                write!(style, "background:{}33;", css(*color)).ok();
            }
            piece = format!("<span style=\"{style}\">{piece}</span>");
        }
        // Links to other pages lead nowhere outside the app.
        let outside = |link: &&String| {
            ["https://", "http://", "mailto:"]
                .iter()
                .any(|scheme| link.starts_with(scheme))
        };
        if let Some(link) = link.as_ref().filter(outside) {
            piece = format!("<a href=\"{}\">{piece}</a>", escape(link));
        }
        out.push_str(&piece);
    }
    out
}

impl Writer<'_> {
    fn text(&self, block: &Block) -> String {
        inline(&block.text, self.equations)
    }

    fn line(&mut self, tag: &str, inner: &str) {
        let inner = if inner.is_empty() { "<br>" } else { inner };
        writeln!(self.out, "<{tag}>{inner}</{tag}>").ok();
    }

    fn table(
        &mut self,
        head: Option<Vec<String>>,
        rows: Vec<Vec<String>>,
        side: bool,
        widths: &[f32],
    ) {
        self.out.push_str("<table>\n");
        for width in widths {
            writeln!(self.out, "<col style=\"width: {width}%\">").ok();
        }
        if let Some(head) = head {
            self.out.push_str("<tr>");
            for cell in head {
                write!(self.out, "<th>{cell}</th>").ok();
            }
            self.out.push_str("</tr>\n");
        }
        for row in rows {
            self.out.push_str("<tr>");
            for (index, cell) in row.into_iter().enumerate() {
                if side && index == 0 {
                    write!(self.out, "<td><b>{cell}</b></td>").ok();
                } else {
                    write!(self.out, "<td>{cell}</td>").ok();
                }
            }
            self.out.push_str("</tr>\n");
        }
        self.out.push_str("</table>\n");
    }

    fn simple_table(&mut self, table: &Table) {
        let mut rows = table.rows.iter().map(|row| {
            row.iter()
                .map(|cell| inline(cell, self.equations))
                .collect()
        });
        let head = if table.header_row { rows.next() } else { None };
        self.table(head, rows.collect(), table.header_column, &table.widths);
    }

    fn database(&mut self, id: &str, view: Option<&str>) {
        if let Some(node) = self.workspace.node(id) {
            self.node(node, view);
        }
    }

    fn node(&mut self, node: &Node, view: Option<&str>) {
        let workspace = self.workspace;
        let Some(database) = &node.database else {
            return;
        };
        let here = workspace.seen_from(self.page.unwrap_or(&node.row.id));
        let (properties, rows) = arranged(&here, workspace.rows_of(node), database, view);
        let head = properties
            .iter()
            .map(|property| escape(database.label(property)));
        let rows = rows.into_iter().map(|row| {
            let cells = properties.iter().map(|property| {
                let value = value_of(&here, database, row, property);
                escape(&plain_value(workspace, property, &value))
            });
            cells.collect()
        });
        self.table(Some(head.collect()), rows.collect(), false, &[]);
    }

    /// What a query about tasks found.
    fn tasks(&mut self, groups: &[TaskGroup]) {
        for group in groups {
            if let Some(title) = &group.title {
                let title = format!("<b>{}</b> ({})", escape(title), group.count);
                self.line("p", &title);
            }
            self.out.push_str("<ul>\n");
            for task in &group.tasks {
                let ticked = if task.todo.done { " checked" } else { "" };
                let text = inline(&task.text, self.equations);
                let (open, close) = ("<ul>".repeat(task.depth), "</ul>".repeat(task.depth));
                writeln!(
                    self.out,
                    "{open}<li><input type=checkbox{ticked} disabled> {text}</li>{close}"
                )
                .ok();
            }
            self.out.push_str("</ul>\n");
        }
    }

    fn picture(&mut self, source: &str, width: Option<f32>) {
        let source = if source.starts_with("https://") || source.starts_with("http://") {
            source.to_owned()
        } else {
            let path = self.workspace.root().join(source);
            let small = fs::metadata(&path).is_ok_and(|about| about.len() <= LARGEST_PICTURE);
            let Some(bytes) = small.then(|| fs::read(&path).ok()).flatten() else {
                let name = source.rsplit('/').next().unwrap_or(source);
                return self.line("p", &escape(&format!("[{name}]")));
            };
            let extension = source.rsplit('.').next().unwrap_or("png").to_lowercase();
            let kind = match extension.as_str() {
                "jpg" => "jpeg",
                "svg" => "svg+xml",
                other => other,
            };
            format!("data:image/{kind};base64,{}", base64(&bytes))
        };
        let source = escape(&source);
        let width = width
            .map(|width| format!(" style=\"width:{:.0}%\"", width * 100.))
            .unwrap_or_default();
        writeln!(self.out, "<div><img src=\"{source}\"{width}></div>").ok();
    }

    fn inner(&mut self, range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        self.out.push_str("<div class=\"inner\">\n");
        self.range(range);
        self.out.push_str("</div>\n");
    }

    fn range(&mut self, range: Range<usize>) {
        let blocks = self.blocks;
        let mut index = range.start;
        while index < range.end {
            let block = &blocks[index];
            let own = subtree(blocks, index);
            let children = index + 1..own.end;
            let list = match block.kind {
                BlockKind::Bullet => Some("ul"),
                BlockKind::Numbered => Some("ol"),
                BlockKind::Todo { .. } => Some("ul"),
                _ => None,
            };
            let Some(list) = list else {
                self.block(block, children);
                index = own.end;
                continue;
            };
            writeln!(self.out, "<{list}>").ok();
            let same = std::mem::discriminant(&block.kind);
            while index < range.end && std::mem::discriminant(&blocks[index].kind) == same {
                let item = &blocks[index];
                let own = subtree(blocks, index);
                let tick = match item.kind {
                    BlockKind::Todo { checked: true } => "<input type=checkbox checked disabled> ",
                    BlockKind::Todo { .. } => "<input type=checkbox disabled> ",
                    _ => "",
                };
                write!(self.out, "<li>{tick}{}", self.text(item)).ok();
                if own.len() > 1 {
                    self.out.push('\n');
                    self.range(index + 1..own.end);
                }
                self.out.push_str("</li>\n");
                index = own.end;
            }
            writeln!(self.out, "</{list}>").ok();
        }
    }

    fn block(&mut self, block: &Block, children: Range<usize>) {
        let text = self.text(block);
        match &block.kind {
            BlockKind::Heading { level, .. } => self.line(&format!("h{level}"), &text),
            BlockKind::Toggle { .. } => {
                writeln!(self.out, "<details open><summary>{text}</summary>").ok();
                self.inner(children);
                self.out.push_str("</details>\n");
                return;
            }
            BlockKind::Quote => self.line("blockquote", &text),
            BlockKind::Callout { icon } => {
                let icon = escape(crate::markdown::callout_icon(icon));
                self.line("aside", &format!("<span>{icon}</span><div>{text}</div>"));
            }
            BlockKind::Code { language } if Dialect::of(language).is_some() => {
                let host = self.page.unwrap_or_default();
                let source = block.text.as_str();
                let tasks = self.workspace.query_tasks(host, language, source);
                match self.workspace.query(host, language, source) {
                    _ if let Some(Ok(groups)) = &tasks => self.tasks(groups),
                    Ok(node) => self.node(&node, None),
                    Err(_) => self.line("pre", &escape(block.text.as_str()).replace("<br>", "\n")),
                }
            }
            BlockKind::Code { .. } => {
                let code = escape(block.text.as_str()).replace("<br>", "\n");
                self.line("pre", &code);
            }
            BlockKind::Equation => match (self.equations)(block.text.as_str(), true) {
                Some(set) => self.line("div", &format!("<center>{set}</center>")),
                None => self.line("p", &format!("<i>{text}</i>")),
            },
            BlockKind::Divider => self.out.push_str("<hr>\n"),
            BlockKind::Image { source, width } => {
                self.picture(source, *width);
                if !block.text.is_empty() {
                    self.line("p", &format!("<i>{text}</i>"));
                }
            }
            BlockKind::File { source } => {
                let name = source.rsplit('/').next().unwrap_or(source);
                let shown = if text.is_empty() { escape(name) } else { text };
                self.line("p", &format!("📎 {shown}"));
            }
            BlockKind::Bookmark { url, .. } => {
                let url = escape(url);
                let shown = if text.is_empty() { url.clone() } else { text };
                self.line("p", &format!("<a href=\"{url}\">{shown}</a>"));
            }
            BlockKind::Table(table) => self.simple_table(table),
            BlockKind::Page { id } => {
                let icon = self
                    .workspace
                    .node(id)
                    .and_then(|node| node.look.icon.clone());
                let icon = icon.as_deref().and_then(crate::icon::emoji).unwrap_or("📄");
                self.line("div", &format!("{} {text}", escape(icon)));
            }
            BlockKind::Database { id, view } => {
                let id = id.clone();
                self.line("h3", &text);
                self.database(&id, view.as_deref());
            }
            BlockKind::Contents => {
                self.out.push_str("<nav>\n");
                for block in self.blocks {
                    if let BlockKind::Heading { level, .. } = block.kind {
                        let text = escape(block.text.as_str());
                        let inset = (level - 1) * 18;
                        writeln!(
                            self.out,
                            "<div style=\"padding-left:{inset}px\">{text}</div>"
                        )
                        .ok();
                    }
                }
                self.out.push_str("</nav>\n");
            }
            BlockKind::Columns | BlockKind::Column { .. } => {
                let class = if block.kind == BlockKind::Columns {
                    "columns"
                } else {
                    "column"
                };
                writeln!(self.out, "<div class=\"{class}\">").ok();
                self.range(children);
                self.out.push_str("</div>\n");
                return;
            }
            // Items of lists never come here.
            BlockKind::Paragraph
            | BlockKind::Bullet
            | BlockKind::Numbered
            | BlockKind::Todo { .. } => self.line("p", &text),
        }
        self.inner(children);
    }
}

/// What is on a page, without its title. A database is a table; a row starts with its properties.
pub fn body(workspace: &Workspace, id: &str) -> String {
    body_with(workspace, id, &|_, _| None)
}

/// The same with equations that something else has set.
pub fn body_with(workspace: &Workspace, id: &str, equations: Equations) -> String {
    let Some(node) = workspace.node(id) else {
        return String::new();
    };
    let blocks = workspace.blocks(id);
    let mut writer = Writer {
        page: Some(id),
        workspace,
        blocks: &blocks,
        equations,
        out: String::new(),
    };
    if node.is_database() {
        writer.database(id, None);
        return writer.out;
    }
    let database = node
        .parent
        .as_deref()
        .and_then(|parent| workspace.node(parent))
        .and_then(|parent| parent.database.as_ref());
    if let Some(database) = database {
        for property in &database.properties {
            let value = value_of(workspace, database, &node.row, property);
            let text = plain_value(workspace, property, &value);
            if property.kind != PropertyKind::Title && !text.is_empty() {
                let (name, text) = (escape(&property.name), escape(&text));
                writer.line("div", &format!("<b>{name}:</b> {text}"));
            }
        }
        writer.line("div", "");
    }
    writer.range(0..blocks.len());
    writer.out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown;

    fn workspace() -> (std::path::PathBuf, Workspace) {
        let root = std::env::temp_dir().join(format!("quire-html-{}", crate::fresh_id()));
        let workspace = Workspace::open(&root).unwrap();
        (root, workspace)
    }

    #[test]
    fn encodes_base64() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn lists_nest_and_text_is_escaped() {
        let (root, mut workspace) = workspace();
        let page = workspace.add_page(None, "Page").unwrap();
        let blocks = markdown::read("- a <b>\n  - inner\n- c\n\n[bad](javascript:alert) **x**\n");
        workspace.save_blocks(&page, &blocks).unwrap();
        let html = body(&workspace, &page);
        assert!(html.contains("<li>a &lt;b&gt;\n<ul>\n<li>inner</li>\n</ul>\n</li>\n<li>c</li>"));
        assert!(!html.contains("javascript"), "{html}");
        assert!(html.contains("<b>x</b>"));
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn a_database_in_a_page_is_a_table() {
        let (root, mut workspace) = workspace();
        let page = workspace.add_page(None, "Page").unwrap();
        let tasks = workspace.add_database(Some(&page), "Tasks").unwrap();
        let row = workspace.add_page(Some(&tasks), "Pack & go").unwrap();
        let mut number = String::new();
        workspace
            .update_database(&tasks, |database| {
                let kind = PropertyKind::Number {
                    format: crate::database::NumberFormat::Euro,
                };
                number = database.add_property("Cost", kind);
            })
            .unwrap();
        workspace
            .set_value(&row, &number, Value::Number(12.))
            .unwrap();
        let block = Block::new(
            BlockKind::Database {
                id: tasks,
                view: None,
            },
            "Tasks",
        );
        workspace.save_blocks(&page, &[block]).unwrap();
        let html = body(&workspace, &page);
        assert!(html.contains("<table>"), "{html}");
        assert!(html.contains("<th>Name</th>"), "{html}");
        assert!(html.contains("<td>Pack &amp; go</td>"), "{html}");
        assert!(html.contains("<td>€12.00</td>"), "{html}");
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn equations_are_as_they_were_set_or_typed() {
        let (root, mut workspace) = workspace();
        let page = workspace.add_page(None, "P").unwrap();
        workspace
            .save_blocks(&page, &markdown::read("So $a<b$ is.\n\n$$\nx^2\n$$\n"))
            .unwrap();
        assert!(body(&workspace, &page).contains("So <i>a&lt;b</i> is."));
        let set = |source: &str, display: bool| Some(format!("[{source}|{display}]"));
        let html = body_with(&workspace, &page, &set);
        assert!(html.contains("So [a<b|false] is."), "{html}");
        assert!(html.contains("<center>[x^2|true]</center>"), "{html}");
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn pictures_are_as_wide_as_on_the_page() {
        let (root, mut workspace) = workspace();
        let page = workspace.add_page(None, "P").unwrap();
        let picture = BlockKind::Image {
            source: "https://a.org/b.png".into(),
            width: Some(0.5),
        };
        workspace
            .save_blocks(&page, &[Block::new(picture, "")])
            .unwrap();
        let html = body(&workspace, &page);
        assert!(
            html.contains("<img src=\"https://a.org/b.png\" style=\"width:50%\">"),
            "{html}"
        );
        fs::remove_dir_all(root).ok();
    }
}
