//! Colours for the text of code blocks. It is only read as far as that takes: words, strings, numbers and
//! comments, which look much the same in most languages.

use std::ops::Range;

use crate::text::{Color, RichText, Style};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Keyword,
    /// What is called, a type, a key or an attribute.
    Name,
    Text,
    /// Also what is written out instead of one, such as `true`.
    Number,
    Comment,
    Added,
    Removed,
}

impl Part {
    fn color(self) -> Color {
        match self {
            Part::Keyword => Color::Purple,
            Part::Name => Color::Blue,
            Part::Text | Part::Removed => Color::Red,
            Part::Number => Color::Brown,
            Part::Comment => Color::Gray,
            Part::Added => Color::Green,
        }
    }
}

type Parts = Vec<(Range<usize>, Part)>;

/// The same text with colours, or as it is if the language is not known.
pub fn colored(source: &str, language: &str) -> RichText {
    let mut out = RichText::new();
    let mut at = 0;
    for (range, part) in parts(source, language) {
        out.push_str(&source[at..range.start], Style::default());
        let style = Style {
            color: Some(part.color()),
            ..Style::default()
        };
        out.push_str(&source[range.clone()], style);
        at = range.end;
    }
    out.push_str(&source[at..], Style::default());
    out
}

/// In order, and none within another.
fn parts(source: &str, language: &str) -> Parts {
    let language = language.trim().to_lowercase();
    match language.as_str() {
        "css" | "scss" | "less" => css(source),
        "html" | "xml" | "svg" | "vue" => html(source),
        "markdown" | "md" => markdown(source),
        "diff" | "patch" => diff(source),
        "json" | "jsonc" | "json5" => scan(source, &JSON),
        "yaml" | "yml" | "base" => scan(source, &YAML),
        "toml" | "ini" => scan(source, &TOML),
        name => language_of(name).map_or_else(Vec::new, |language| scan(source, language)),
    }
}

// ---------------------------------------------------------------- languages

/// How the lines that name something look.
#[derive(Clone, Copy, PartialEq)]
enum Keys {
    None,
    /// A string with a colon after it.
    Json,
    /// What a line starts with, up to this.
    Until(char),
}

struct Language {
    keywords: &'static str,
    constants: &'static str,
    /// What starts a comment that goes on to the end of the line.
    comments: &'static [&'static str],
    /// What a comment is between.
    between: Option<(&'static str, &'static str)>,
    /// What strings are between, those that can go on over several lines first.
    long: &'static [&'static str],
    short: &'static [&'static str],
    /// Characters that words can start with besides letters.
    starts: &'static str,
    any_case: bool,
    /// Whether what starts with a capital is a type.
    types: bool,
    keys: Keys,
}

const PLAIN: Language = Language {
    keywords: "",
    constants: "true false null",
    comments: &["//"],
    between: Some(("/*", "*/")),
    long: &[],
    short: &["\"", "'"],
    starts: "_",
    any_case: false,
    types: true,
    keys: Keys::None,
};

const JSON: Language = Language {
    keys: Keys::Json,
    types: false,
    ..PLAIN
};

const YAML: Language = Language {
    constants: "true false null yes no on off",
    comments: &["#"],
    between: None,
    types: false,
    keys: Keys::Until(':'),
    ..PLAIN
};

const TOML: Language = Language {
    constants: "true false inf nan",
    comments: &["#"],
    between: None,
    long: &["\"\"\"", "'''"],
    types: false,
    keys: Keys::Until('='),
    ..PLAIN
};

const BASH: Language = Language {
    keywords: "if then else elif fi for in do done while until case esac function select time return exit \
               break continue local export readonly declare unset shift source alias set trap eval exec cd echo \
               printf read test sudo",
    constants: "true false",
    comments: &["#"],
    between: None,
    long: &["\"", "'"],
    short: &[],
    starts: "_$",
    types: false,
    ..PLAIN
};

const C: Language = Language {
    keywords: "auto break case char const continue default do double else enum extern float for goto if inline \
               int long register restrict return short signed sizeof static struct switch typedef union \
               unsigned void volatile while bool",
    constants: "true false NULL",
    types: false,
    ..PLAIN
};

const CPP: Language = Language {
    keywords: "alignas alignof auto bool break case catch char class co_await co_return co_yield concept const \
               consteval constexpr constinit continue decltype default delete do double dynamic_cast else enum \
               explicit export extern final float for friend goto if inline int long mutable namespace new \
               noexcept operator override private protected public register reinterpret_cast requires return \
               short signed sizeof static static_assert static_cast struct switch template this throw try \
               typedef typeid typename union unsigned using virtual void volatile while",
    constants: "true false nullptr NULL",
    ..PLAIN
};

const CSHARP: Language = Language {
    keywords: "abstract as async await base bool break byte case catch char checked class const continue decimal \
               default delegate do double else enum event explicit extern finally fixed float for foreach get \
               goto if implicit in init int interface internal is lock long namespace new object operator out \
               override params private protected public readonly record ref return sbyte sealed set short \
               sizeof static string struct switch this throw try typeof uint ulong using var virtual void \
               volatile when where while yield",
    ..PLAIN
};

const GO: Language = Language {
    keywords: "break case chan const continue default defer else fallthrough for func go goto if import \
               interface map package range return select struct switch type var any bool byte error float32 \
               float64 int int8 int16 int32 int64 rune string uint uint8 uint16 uint32 uint64 uintptr",
    constants: "true false nil iota",
    long: &["`"],
    ..PLAIN
};

const JAVA: Language = Language {
    keywords: "abstract assert boolean break byte case catch char class const continue default do double else \
               enum extends final finally float for goto if implements import instanceof int interface long \
               native new package private protected public record return sealed short static strictfp super \
               switch synchronized this throw throws transient try var void volatile while yield",
    long: &["\"\"\""],
    ..PLAIN
};

const JAVASCRIPT: Language = Language {
    keywords: "abstract any as async await boolean break case catch class const continue debugger declare default \
               delete do else enum export extends finally for from function get if implements import in infer \
               instanceof interface is keyof let namespace never new number of private protected public \
               readonly return satisfies set static string super switch symbol this throw try type typeof \
               unknown var void while with yield",
    constants: "true false null undefined NaN Infinity",
    long: &["`"],
    starts: "_$",
    ..PLAIN
};

const KOTLIN: Language = Language {
    keywords: "abstract actual annotation as break by catch class companion const constructor continue \
               crossinline data do else enum expect external final finally for fun get if import in infix init \
               inline inner interface internal is lateinit noinline object open operator out override package \
               private protected public reified return sealed set super suspend tailrec this throw try \
               typealias val var vararg when where while",
    long: &["\"\"\""],
    ..PLAIN
};

const LUA: Language = Language {
    keywords: "and break do else elseif end for function goto if in local not or repeat return then until while",
    constants: "true false nil",
    comments: &["--"],
    between: Some(("--[[", "]]")),
    types: false,
    ..PLAIN
};

const PHP: Language = Language {
    keywords: "abstract and array as break callable case catch class clone const continue declare default do echo \
               else elseif empty enum extends final finally fn for foreach function global goto if implements \
               include include_once instanceof insteadof interface isset list match namespace new or print \
               private protected public readonly require require_once return static switch throw trait try \
               unset use var while xor yield int float string bool void mixed php",
    comments: &["//", "#"],
    starts: "_$",
    ..PLAIN
};

const PYTHON: Language = Language {
    keywords: "and as assert async await break case class continue def del elif else except finally for from \
               global if import in is lambda match nonlocal not or pass raise return try while with yield",
    constants: "True False None self cls",
    comments: &["#"],
    between: None,
    long: &["\"\"\"", "'''"],
    ..PLAIN
};

const RUBY: Language = Language {
    keywords: "alias and begin break case class def defined? do else elsif end ensure for if in include module \
               next not or private protected public raise redo require require_relative rescue retry return \
               super then undef unless until when while yield attr_accessor attr_reader attr_writer",
    constants: "true false nil self",
    comments: &["#"],
    between: Some(("=begin", "=end")),
    starts: "_@$",
    ..PLAIN
};

const RUST: Language = Language {
    keywords: "as async await break const continue crate dyn else enum extern fn for if impl in let loop macro \
               match mod move mut pub ref return static struct super trait type unsafe use where while bool \
               char f32 f64 i8 i16 i32 i64 i128 isize str u8 u16 u32 u64 u128 usize",
    constants: "true false self",
    long: &["\""],
    short: &[],
    ..PLAIN
};

const SQL: Language = Language {
    keywords: "add all alter and any as asc avg begin between bigint blob boolean by case cast char check coalesce \
               column commit constraint contains count create cross current_date current_timestamp date \
               default delete desc distinct drop else end except exists explain flatten foreign from full \
               group having if in index inner insert int integer intersect into is join key left like limit \
               list max min natural not numeric offset on or order outer over partition primary real \
               references replace returning right rollback select set sort sum table task text then timestamp \
               trigger union unique update using values varchar view when where window with without id \
               calendar",
    constants: "true false null",
    comments: &["--"],
    short: &["'", "\"", "`"],
    any_case: true,
    types: false,
    ..PLAIN
};

const SWIFT: Language = Language {
    keywords: "actor any as associatedtype async await break case catch class continue convenience default defer \
               deinit didSet do else enum extension fallthrough fileprivate final for func get guard if import \
               in indirect init inout internal is isolated lazy let mutating nonisolated nonmutating open \
               operator optional override private protocol public repeat required rethrows return set some \
               static struct subscript super switch throw throws try typealias unowned var weak where while \
               willSet",
    constants: "true false nil self Self",
    long: &["\"\"\""],
    short: &["\""],
    ..PLAIN
};

fn language_of(name: &str) -> Option<&'static Language> {
    Some(match name {
        "bash" | "sh" | "shell" | "zsh" | "fish" | "console" => &BASH,
        "c" | "h" | "objective-c" | "objc" => &C,
        "c++" | "cpp" | "cc" | "hpp" | "arduino" => &CPP,
        "c#" | "cs" | "csharp" => &CSHARP,
        "go" | "golang" => &GO,
        "java" | "groovy" => &JAVA,
        "javascript" | "js" | "jsx" | "typescript" | "ts" | "tsx" => &JAVASCRIPT,
        "kotlin" | "kt" => &KOTLIN,
        "lua" => &LUA,
        "php" => &PHP,
        "python" | "py" => &PYTHON,
        "ruby" | "rb" => &RUBY,
        "rust" | "rs" => &RUST,
        "sql" | "sqlseal" | "sqlite" | "postgresql" | "mysql" | "dataview" => &SQL,
        "swift" => &SWIFT,
        _ => return None,
    })
}

// ---------------------------------------------------------------- reading

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn word_end(source: &str, from: usize, more: &str) -> usize {
    let rest = &source[from..];
    from + rest
        .find(|c| !is_word(c) && !more.contains(c))
        .unwrap_or(rest.len())
}

fn line_end(source: &str, from: usize) -> usize {
    source[from..]
        .find('\n')
        .map_or(source.len(), |at| from + at)
}

fn starts_line(source: &str, at: usize) -> bool {
    source[..at]
        .trim_end_matches([' ', '\t'])
        .chars()
        .next_back()
        .is_none_or(|c| c == '\n')
}

/// Where a string or comment ends that started before `from`, which may be with the text.
fn closed(source: &str, from: usize, mark: &str, escapes: bool, long: bool) -> usize {
    let mut at = from;
    while let Some(c) = source[at..].chars().next() {
        if source[at..].starts_with(mark) {
            return at + mark.len();
        }
        if c == '\n' && !long {
            return at;
        }
        at += c.len_utf8();
        if escapes && c == '\\' {
            at += source[at..]
                .chars()
                .next()
                .filter(|c| long || *c != '\n')
                .map_or(0, char::len_utf8);
        }
    }
    at
}

/// A number, with whatever is written right behind it: `0xff`, `1_000u32`, `2.5e-3`, `16px`.
fn number_end(source: &str, from: usize) -> usize {
    let mut at = from;
    let mut last = ' ';
    while let Some(c) = source[at..].chars().next() {
        let next = source[at + c.len_utf8()..].chars().next();
        let goes_on = next.is_some_and(|next| next.is_ascii_digit());
        let is_part = is_word(c)
            || (c == '.' && goes_on)
            || (matches!(c, '+' | '-')
                && matches!(last, 'e' | 'E')
                && goes_on
                && !source[from..].starts_with("0x"));
        if !is_part {
            break;
        }
        last = c;
        at += c.len_utf8();
    }
    at
}

fn has(list: &str, word: &str, any_case: bool) -> bool {
    list.split_whitespace()
        .any(|own| own == word || (any_case && own.eq_ignore_ascii_case(word)))
}

fn scan(source: &str, language: &Language) -> Parts {
    let is = |other: &Language| {
        std::ptr::eq(language.keywords, other.keywords) && !language.keywords.is_empty()
    };
    let (rust, c, bash) = (is(&RUST), is(&C) || is(&CPP) || is(&CSHARP), is(&BASH));
    let mut out = Parts::new();
    let mut at = 0;
    while let Some(first) = source[at..].chars().next() {
        let rest = &source[at..];
        let before = source[..at].chars().next_back();
        let mut add = |end: usize, part: Part| {
            out.push((at..end, part));
            end
        };
        if first.is_whitespace() {
            at += first.len_utf8();
            continue;
        }
        if let Some((open, close)) = language.between.filter(|(open, _)| rest.starts_with(open)) {
            at = add(
                closed(source, at + open.len(), close, false, true),
                Part::Comment,
            );
            continue;
        }
        // In a link or an argument, a `#` belongs to the word before it.
        let apart = |mark: &&&str| **mark != "#" || before.is_none_or(char::is_whitespace);
        if language
            .comments
            .iter()
            .filter(apart)
            .any(|mark| rest.starts_with(mark))
        {
            at = add(line_end(source, at), Part::Comment);
            continue;
        }
        if let Keys::Until(sign) = language.keys
            && let Some(end) = key_end(source, at, sign)
        {
            at = add(end, Part::Name);
            continue;
        }
        if rust && let Some(end) = rust_only(source, at) {
            at = add(end, if first == '#' { Part::Name } else { Part::Text });
            continue;
        }
        if c && first == '#' && starts_line(source, at) {
            at = add(
                word_end(source, at + 1, " ").min(line_end(source, at)),
                Part::Keyword,
            );
            continue;
        }
        let long = language.long.iter().find(|mark| rest.starts_with(**mark));
        let short = language.short.iter().find(|mark| rest.starts_with(**mark));
        if let Some(mark) = long.or(short) {
            let escapes = !(bash && *mark == "'");
            let end = closed(source, at + mark.len(), mark, escapes, long.is_some());
            let is_key = language.keys == Keys::Json && source[end..].trim_start().starts_with(':');
            at = add(end, if is_key { Part::Name } else { Part::Text });
            continue;
        }
        if first.is_ascii_digit() {
            at = add(number_end(source, at), Part::Number);
            continue;
        }
        if first == '@' && !language.starts.contains('@') && rest[1..].starts_with(is_word) {
            at = add(word_end(source, at + 1, "."), Part::Name);
            continue;
        }
        if bash && rest.starts_with("${") {
            at = add(closed(source, at + 2, "}", false, false), Part::Name);
            continue;
        }
        if first.is_alphabetic() || language.starts.contains(first) {
            let end = word_end(
                source,
                at + first.len_utf8(),
                if is(&RUBY) { "?@" } else { "" },
            );
            let word = &source[at..end];
            // A field can be called like a keyword.
            let field = before == Some('.') && !source[..at].ends_with("..");
            let called =
                source[end..].starts_with('(') || (rust && source[end..].starts_with("!("));
            let part = if has(language.keywords, word, language.any_case) && !field {
                Some(Part::Keyword)
            } else if has(language.constants, word, language.any_case) && !field {
                Some(Part::Number)
            } else if matches!(first, '$' | '@')
                || (called && language.keys == Keys::None)
                || (language.types && first.is_uppercase())
            {
                Some(Part::Name)
            } else {
                None
            };
            if let Some(part) = part {
                add(end, part);
            }
            at = end;
            continue;
        }
        at += first.len_utf8();
    }
    out
}

/// Where the key ends that a line starts with, if there is one. In a list it is after the dash.
fn key_end(source: &str, at: usize, sign: char) -> Option<usize> {
    let line = &source[source[..at].rfind('\n').map_or(0, |end| end + 1)..line_end(source, at)];
    let before = line.len() - source[at..line_end(source, at)].len();
    if !line[..before]
        .chars()
        .all(|c| c.is_whitespace() || c == '-')
    {
        return None;
    }
    let rest = &line[before..];
    if rest.starts_with('-') {
        return None;
    }
    if sign == '=' && rest.starts_with('[') {
        return rest.rfind(']').map(|end| at + end + 1);
    }
    let end = rest.match_indices(sign).map(|(end, _)| end).find(|end| {
        // In YAML there is a blank after it, which tells it from the one in a time or an address.
        sign != ':'
            || rest[end + 1..]
                .chars()
                .next()
                .is_none_or(char::is_whitespace)
    })?;
    let key = rest[..end].trim_end();
    let quoted = key.len() > 1
        && ['"', '\'']
            .iter()
            .any(|mark| key.starts_with(*mark) && key.ends_with(*mark));
    let plain = !key.is_empty() && !key.contains(['"', '\'', '#', '{', '[']);
    (quoted || plain).then_some(at + key.len())
}

/// Attributes, raw strings, and characters, which start like lifetimes.
fn rust_only(source: &str, at: usize) -> Option<usize> {
    let rest = &source[at..];
    if rest.starts_with("#[") || rest.starts_with("#![") {
        return Some(closed(source, at, "]", false, true));
    }
    if rest.starts_with("r\"") || rest.starts_with("r#") {
        let marks = rest[1..].bytes().take_while(|byte| *byte == b'#').count();
        let close = format!("\"{}", "#".repeat(marks));
        return rest[1 + marks..]
            .starts_with('"')
            .then(|| closed(source, at + marks + 2, &close, false, true));
    }
    let inner = rest.strip_prefix('\'')?;
    let mut chars = inner.chars();
    let one = chars.next()?;
    if one == '\\' {
        return Some(closed(source, at + 1, "'", true, false));
    }
    (chars.next() == Some('\'')).then(|| at + 2 + one.len_utf8())
}

fn css(source: &str) -> Parts {
    let mut out = Parts::new();
    let (mut at, mut depth) = (0, 0usize);
    while let Some(first) = source[at..].chars().next() {
        let rest = &source[at..];
        let (end, part) = if rest.starts_with("/*") {
            (
                closed(source, at + 2, "*/", false, true),
                Some(Part::Comment),
            )
        } else if matches!(first, '"' | '\'') {
            (
                closed(source, at + 1, &rest[..1], true, false),
                Some(Part::Text),
            )
        } else if first == '@' {
            (word_end(source, at + 1, "-"), Some(Part::Keyword))
        } else if first == '#' && depth > 0 {
            (word_end(source, at + 1, ""), Some(Part::Number))
        } else if first.is_ascii_digit() {
            let end = number_end(source, at);
            (
                end + usize::from(source[end..].starts_with('%')),
                Some(Part::Number),
            )
        } else if is_word(first) || matches!(first, '-' | '.' | '#' | '$') {
            let end = word_end(source, at + first.len_utf8(), "-");
            let part = if depth == 0 {
                Some(Part::Keyword)
            } else if source[end..].trim_start().starts_with(':') {
                Some(Part::Name)
            } else {
                None
            };
            (end, part.filter(|_| end > at + 1 || is_word(first)))
        } else {
            match first {
                '{' => depth += 1,
                '}' => depth = depth.saturating_sub(1),
                _ => {}
            }
            (at + first.len_utf8(), None)
        };
        out.extend(part.map(|part| (at..end, part)));
        at = end;
    }
    out
}

fn html(source: &str) -> Parts {
    let mut out = Parts::new();
    let mut at = 0;
    while let Some(found) = source[at..].find(['<', '&']) {
        at += found;
        let rest = &source[at..];
        if rest.starts_with("<!--") {
            let end = closed(source, at + 4, "-->", false, true);
            out.push((at..end, Part::Comment));
            at = end;
            continue;
        }
        if rest.starts_with('&') {
            let end = word_end(source, at + 1, "#");
            if source[end..].starts_with(';') {
                out.push((at..end + 1, Part::Number));
            }
            at = end;
            continue;
        }
        let name = at + 1 + usize::from(rest[1..].starts_with(['/', '!', '?']));
        let mut end = word_end(source, name, "-:.");
        let tag = source[name..end].to_lowercase();
        if tag.is_empty() {
            at += 1;
            continue;
        }
        out.push((name..end, Part::Keyword));
        while let Some(c) = source[end..].chars().next().filter(|c| *c != '>') {
            let from = end;
            end += c.len_utf8();
            if matches!(c, '"' | '\'') {
                end = closed(source, end, &source[from..end], false, true);
                out.push((from..end, Part::Text));
            } else if is_word(c) || matches!(c, '@' | ':') {
                end = word_end(source, end, "-:.@");
                // Without quotes, a value looks the same.
                let value = source[..from].ends_with('=');
                out.push((from..end, if value { Part::Text } else { Part::Name }));
            }
        }
        at = end;
        // What is in these is in another language.
        let inner = match tag.as_str() {
            "script" => "javascript",
            "style" => "css",
            _ => continue,
        };
        if rest.starts_with("</") || source[at..].is_empty() {
            continue;
        }
        let from = at + 1;
        let until = source[from..]
            .find("</")
            .map_or(source.len(), |end| from + end);
        let moved =
            |(range, part): (Range<usize>, Part)| (range.start + from..range.end + from, part);
        out.extend(parts(&source[from..until], inner).into_iter().map(moved));
        at = until;
    }
    out
}

/// Each line, and where it starts.
fn lines(source: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut at = 0;
    source.split_inclusive('\n').map(move |line| {
        let start = at;
        at += line.len();
        (start, line.trim_end_matches(['\n', '\r']))
    })
}

fn markdown(source: &str) -> Parts {
    let mut out = Parts::new();
    let mut fenced = false;
    for (start, line) in lines(source) {
        let text = line.trim_start();
        let from = start + line.len() - text.len();
        let end = start + line.len();
        if text.starts_with("```") || text.starts_with("~~~") {
            fenced = !fenced;
            out.push((from..end, Part::Text));
            continue;
        }
        if fenced {
            out.push((from..end, Part::Text));
            continue;
        }
        let level = text.bytes().take_while(|byte| *byte == b'#').count();
        if (1..=6).contains(&level) && text[level..].starts_with(' ') {
            out.push((from..end, Part::Keyword));
            continue;
        }
        if text.starts_with('>') {
            out.push((from..end, Part::Comment));
            continue;
        }
        let digits = text.bytes().take_while(u8::is_ascii_digit).count();
        let numbered = digits > 0 && text[digits..].starts_with(". ");
        let mut at = from;
        if numbered || ["- ", "* ", "+ "].iter().any(|mark| text.starts_with(mark)) {
            at += if numbered { digits + 1 } else { 1 };
            out.push((from..at, Part::Number));
        }
        while let Some(found) = source[at..end].find(['`', '[']) {
            at += found;
            let rest = &source[at..end];
            let (length, part) = match rest.strip_prefix('`') {
                Some(inner) => (inner.find('`').map(|close| close + 2), Part::Text),
                None if rest.starts_with("[[") => {
                    (rest.find("]]").map(|close| close + 2), Part::Name)
                }
                None => {
                    let link = rest
                        .find("](")
                        .and_then(|middle| Some(middle + rest[middle..].find(')')? + 1));
                    (link, Part::Name)
                }
            };
            if let Some(length) = length {
                out.push((at..at + length, part));
            }
            at += length.unwrap_or(1);
        }
    }
    out
}

fn diff(source: &str) -> Parts {
    let part = |line: &str| {
        if ["+++", "---", "diff ", "index "]
            .iter()
            .any(|start| line.starts_with(start))
        {
            return Some(Part::Comment);
        }
        match line.bytes().next()? {
            b'@' => Some(Part::Keyword),
            b'+' => Some(Part::Added),
            b'-' => Some(Part::Removed),
            _ => None,
        }
    };
    lines(source)
        .filter_map(|(start, line)| Some((start..start + line.len(), part(line)?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What there is of a kind, in order.
    fn of(part: Part, source: &str, language: &str) -> Vec<String> {
        let found = parts(source, language)
            .into_iter()
            .filter(|(_, own)| *own == part);
        found.map(|(range, _)| source[range].to_owned()).collect()
    }

    #[test]
    fn python_has_its_colors() {
        let source = "# hi\n@app.get('/')\ndef add(a, b=1.5):\n    \"\"\"Two\n    lines\"\"\"\n    return f\"{a}\" if a is None else Path.of(b)";
        assert_eq!(
            of(Part::Keyword, source, "Python"),
            ["def", "return", "if", "is", "else"]
        );
        assert_eq!(
            of(Part::Name, source, "python"),
            ["@app.get", "add", "Path", "of"]
        );
        assert_eq!(
            of(Part::Text, source, "py"),
            ["'/'", "\"\"\"Two\n    lines\"\"\"", "\"{a}\""]
        );
        assert_eq!(of(Part::Number, source, "python"), ["1.5", "None"]);
        assert_eq!(of(Part::Comment, source, "python"), ["# hi"]);
    }

    #[test]
    fn other_languages_have_theirs() {
        let rust = "#[test]\nfn f<'a>(s: &'a str) -> char { println!(\"a \\\" b\"); let _ = r#\"x\"y\"#; '\\'' /* c */ }";
        assert_eq!(
            of(Part::Text, rust, "rust"),
            ["\"a \\\" b\"", "r#\"x\"y\"#", "'\\''"]
        );
        assert_eq!(of(Part::Name, rust, "rust"), ["#[test]", "println"]);
        assert_eq!(of(Part::Comment, rust, "rust"), ["/* c */"]);

        let script = "const a = `x\ny`; // no\nlet s = 'open\nif (a.if) f(0xff)";
        assert_eq!(of(Part::Text, script, "TypeScript"), ["`x\ny`", "'open"]);
        assert_eq!(of(Part::Keyword, script, "js"), ["const", "let", "if"]);
        assert_eq!(of(Part::Number, script, "js"), ["0xff"]);

        let shell = "cd \"$HOME\" # go\nwget http://a.b/#c ${X} $1";
        assert_eq!(of(Part::Comment, shell, "bash"), ["# go"]);
        assert_eq!(of(Part::Name, shell, "bash"), ["${X}", "$1"]);

        assert_eq!(
            of(Part::Keyword, "SELECT * from t -- x", "SQL"),
            ["SELECT", "from"]
        );
        assert_eq!(
            of(Part::Keyword, "#include <a.h>\nint a;", "C"),
            ["#include ", "int"]
        );
    }

    #[test]
    fn what_is_written_down_has_keys() {
        assert_eq!(
            of(Part::Name, "{\"a\": \"b\", \"c\" : [1, true]}", "json"),
            ["\"a\"", "\"c\""]
        );
        assert_eq!(of(Part::Text, "{\"a\": \"b\"}", "json"), ["\"b\""]);
        let yaml = "a: 1 # x\nlist:\n  - when: 10:30\n  - 'q': \"s: t\"\n  - http://x";
        assert_eq!(of(Part::Name, yaml, "yaml"), ["a", "list", "when", "'q'"]);
        assert_eq!(of(Part::Text, yaml, "base"), ["\"s: t\""]);
        assert_eq!(
            of(Part::Name, "[a.b]\nc = \"d = e\"", "toml"),
            ["[a.b]", "c"]
        );
        let css = "a.b { color: #fff; /* x */ margin: 1.5em 20% }";
        assert_eq!(of(Part::Name, css, "css"), ["color", "margin"]);
        assert_eq!(of(Part::Number, css, "css"), ["#fff", "1.5em", "20%"]);
        let html = "<!-- c --><a href=\"x\" id=y>1 &amp; 2</a><script>let a = 1</script>";
        assert_eq!(
            of(Part::Keyword, html, "html"),
            ["a", "a", "script", "let", "script"]
        );
        assert_eq!(of(Part::Name, html, "html"), ["href", "id"]);
        assert_eq!(of(Part::Text, html, "html"), ["\"x\"", "y"]);
        assert_eq!(of(Part::Added, "--- a\n+b\n-c\n d", "diff"), ["+b"]);
        assert_eq!(of(Part::Removed, "--- a\n+b\n-c\n d", "diff"), ["-c"]);
        let markdown = "# T\n- see `x` and [a](b)\n```\n# no\n```";
        assert_eq!(of(Part::Keyword, markdown, "markdown"), ["# T"]);
        assert_eq!(of(Part::Name, markdown, "markdown"), ["[a](b)"]);
    }

    #[test]
    fn nothing_is_lost_or_out_of_place() {
        let sources = [
            "",
            "\"",
            "'\\",
            "'é",
            "/*",
            "<",
            "<a",
            "<é b='",
            "&é;",
            "r#",
            "#[",
            "${",
            "@",
            "日本 = \"語",
            "- : x",
            "[[",
            "`é",
            "1.é",
            "0x",
            "=begin",
            "\\\n\"\\\n",
            "a: 'ü",
            "<script>é",
            "<style>",
            "+é",
            "1. ",
            "🦀🦀('🦀')",
            "\r\n#\r\n",
            "--[[é",
        ];
        let languages = [
            "bash",
            "c",
            "c++",
            "c#",
            "css",
            "diff",
            "go",
            "html",
            "java",
            "javascript",
            "json",
            "kotlin",
            "lua",
            "markdown",
            "php",
            "python",
            "ruby",
            "rust",
            "sql",
            "swift",
            "toml",
            "typescript",
            "yaml",
            "base",
            "dataview",
            "sqlseal",
            "",
            "nonsense",
        ];
        for language in languages {
            for source in sources {
                for source in [
                    source.to_owned(),
                    format!("{source}{source}"),
                    format!("x {source}\n y{source} z"),
                ] {
                    assert_eq!(colored(&source, language).as_str(), source, "{language}");
                    let parts = parts(&source, language);
                    assert!(
                        parts.windows(2).all(|two| two[0].0.end <= two[1].0.start),
                        "{language}: {source}"
                    );
                }
            }
        }
        assert!(parts("if a", "").is_empty() && parts("if a", "nonsense").is_empty());
    }
}
