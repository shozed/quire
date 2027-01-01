//! Goes through what was once wrong with Quire on Coffee, in windows that never come on screen, and
//! prints what happened: one `PROBE <letter> <name>: <facts>` line for each.
//!
//! What is not as it has to be is told at the end, as a probe that panicked would hide the ones after
//! it. `QUIRE_SHOTS` (or `QUIRE_AUDIT_SHOTS`) names a
//! folder for pictures of what it saw.
//!
//! Run with `cargo test --test audit -- --nocapture` on a Mac.

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use coffee::*;
use objc2::MainThreadMarker;
use objc2_app_kit::NSFontManager;
use objc2_foundation::{NSDate, NSRunLoop};

fn home() -> PathBuf {
    std::env::temp_dir().join(format!("quire-audit-{}", std::process::id()))
}

fn notes() -> PathBuf {
    home().join("Notes")
}

fn shot(d: &mut Driver, name: &str) {
    let folder = std::env::var("QUIRE_AUDIT_SHOTS").or_else(|_| std::env::var("QUIRE_SHOTS"));
    if let Ok(folder) = folder {
        d.shot(&format!("{folder}/{}.png", name.replace(' ', "-")));
    }
}

/// What all files in the folder say, one after another.
fn written(folder: &Path) -> String {
    let mut all = String::new();
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            all += &written(&path);
        } else if path.extension().is_some_and(|end| end == "md") {
            all += &fs::read_to_string(&path).unwrap_or_default();
        }
    }
    all
}

// ---------------------------------------------------------------- the tree

/// A node's place in the window, as `coffee tree` prints it.
#[derive(Clone, Copy, Debug)]
struct Frame {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Frame {
    fn middle(self) -> Point {
        pt(self.x + self.w / 2., self.y + self.h / 2.)
    }
}

/// A line's frame, which `coffee tree` writes last: `  W×H at (X, Y)`.
fn frame_of(line: &str) -> Option<Frame> {
    let (head, tail) = line.rsplit_once(" at (")?;
    let (x, y) = tail.split(')').next()?.split_once(", ")?;
    let (w, h) = head.rsplit(' ').next()?.split_once('×')?;
    Some(Frame { x: x.parse().ok()?, y: y.parse().ok()?, w: w.parse().ok()?, h: h.parse().ok()? })
}

/// What a text node says, unescaped, or `None` for a node that isn't one.
fn says_of(line: &str) -> Option<String> {
    let start = line.find("text \"")? + 6;
    let mut out = String::new();
    let mut chars = line[start..].chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.push(chars.next()?),
            '"' => return Some(out),
            c => out.push(c),
        }
    }
    None
}

/// The frame of the first node whose line has these words in it.
fn frame_with(d: &mut Driver, words: &str) -> Option<Frame> {
    let tree = d.tree(None);
    let line = tree.lines().find(|line| line.contains(words))?;
    frame_of(line)
}

/// Opens a page from the sidebar, which is the system's and so not in the tree.
fn pick(d: &mut Driver, title: &str) -> bool {
    let there = quire_coffee::drive::pick(d.cx(), title);
    d.settle();
    there
}

/// The frame of the text node that says exactly this.
fn text_frame(d: &mut Driver, exact: &str) -> Option<Frame> {
    let tree = d.tree(None);
    tree.lines().find(|line| says_of(line).is_some_and(|says| says == exact)).and_then(frame_of)
}

/// The frames of the text nodes whose words start with this.
fn text_frames(d: &mut Driver, prefix: &str) -> Vec<Frame> {
    let tree = d.tree(None);
    tree.lines()
        .filter(|line| says_of(line).is_some_and(|says| says.starts_with(prefix)))
        .filter_map(frame_of)
        .collect()
}

/// Whether a line is keyed `t<id>`: the editor's node for one block of text, whose frame is the
/// whole of the text, every visual line of it.
fn keyed_block(line: &str) -> bool {
    line.find("#t").is_some_and(|at| line[at + 2..].chars().next().is_some_and(|c| c.is_ascii_digit()))
}

/// The frame of the page's first block of text.
fn block_frame(d: &mut Driver) -> Option<Frame> {
    let tree = d.tree(None);
    tree.lines().find(|line| keyed_block(line)).and_then(frame_of)
}

/// How many paragraphs of this kind are drawn inside the window, one per visual line.
fn visible_paragraphs(d: &mut Driver, prefix: &str) -> usize {
    // The tree has them where they are in the page, which is not where that is scrolled to.
    let up = page_scroll(d).0;
    let tree = d.tree(None);
    let mut lines = BTreeSet::new();
    for frame in tree
        .lines()
        .filter(|line| says_of(line).is_some_and(|says| says.starts_with(prefix)))
        .filter_map(frame_of)
        .filter(|frame| frame.y - up > 90. && frame.y - up < 780.)
    {
        lines.insert((frame.y * 10.).round() as i64);
    }
    lines.len()
}

// ---------------------------------------------------------------- what has to be so

/// What did not turn out as it has to, all of which is told at the end.
static WRONG: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn check(ok: bool, what: &str) {
    if !ok {
        println!("WRONG {what}");
        WRONG.lock().unwrap().push(what.to_owned());
    }
}

// ---------------------------------------------------------------- the clock

/// Turns the run loop for one breath, which is what AppKit puts off: menus, popovers, and the text
/// view that becomes first responder after a click.
fn turn() {
    let until = NSDate::dateWithTimeIntervalSinceNow(0.05);
    NSRunLoop::currentRunLoop().runUntilDate(&until);
}

/// One breath, settled.
fn breathe(d: &mut Driver) -> u32 {
    turn();
    d.settle()
}

/// Turns the run loop for `seconds`, settling after each turn, and says how many frames were drawn
/// and how long the settling took: a timer only lands when the run loop turns, not in `settle`.
fn run_loop(d: &mut Driver, seconds: f64) -> u32 {
    run_loop_timed(d, seconds).0
}

fn run_loop_timed(d: &mut Driver, seconds: f64) -> (u32, f64) {
    let start = Instant::now();
    let (mut frames, mut settled) = (0, 0.);
    while start.elapsed().as_secs_f64() < seconds {
        turn();
        let at = Instant::now();
        frames += d.settle();
        settled += at.elapsed().as_secs_f64();
    }
    (frames, settled)
}

fn top(d: &mut Driver) {
    d.cx().scroll_to("page", pt(0., 0.), false);
    d.settle();
}

fn page_scroll(d: &mut Driver) -> (f32, f32, f32) {
    let scroll = d.cx().scroll("page");
    (scroll.offset.y, scroll.content.h, scroll.viewport.h)
}

/// Scrolls the page to its end with a wheel gesture, and says which sign of `total.y` did it. A
/// positive `total.y` is fingers moving up, which scrolls the content's top into view.
fn scroll_to_end(d: &mut Driver) -> (f32, f32, f32, f32) {
    let at = pt(700., 450.);
    let before = page_scroll(d).0;
    d.scroll(at, pt(0., -600.), false);
    let sign = if page_scroll(d).0 > before { -1. } else { 1. };
    let mut last = page_scroll(d).0;
    for _ in 0..60 {
        d.scroll(at, pt(0., sign * 3000.), false);
        let now = page_scroll(d).0;
        if (now - last).abs() < 0.5 {
            break;
        }
        last = now;
    }
    let (offset, content, viewport) = page_scroll(d);
    (sign, offset, content, viewport)
}

fn median(values: &mut [f64]) -> f64 {
    if values.is_empty() {
        return 0.;
    }
    values.sort_by(|a, b| a.partial_cmp(b).unwrap());
    values[values.len() / 2]
}

fn largest(values: &[f64]) -> f64 {
    values.iter().copied().fold(0., f64::max)
}

// ---------------------------------------------------------------- the folder

fn write_fixtures() {
    let mut blocks = String::new();
    for _ in 0..14 {
        blocks.push_str("```\n");
        for line in 1..=30 {
            blocks.push_str(&format!("line {line}\n"));
        }
        blocks.push_str("```\n\n");
    }
    for n in 1..=60 {
        blocks.push_str(&format!("Para {n} lorem ipsum dolor sit amet\n\n"));
    }
    fs::write(notes().join("Blocks.md"), blocks).unwrap();

    let mut plain = String::new();
    for n in 1..=400 {
        plain.push_str(&format!("Plain {n} lorem ipsum dolor sit amet\n\n"));
    }
    fs::write(notes().join("Plain.md"), plain).unwrap();

    fs::write(
        notes().join("Links.md"),
        "Before [website](https://example.com/page) after\n\nBefore [scheme](ssh://example.com) after\n\nLast line\n",
    )
    .unwrap();

    let mut wrap = String::new();
    while wrap.len() < 900 {
        wrap.push_str("the quick brown fox jumps over the lazy dog while the coffee grows cold ");
    }
    wrap.push_str("\n\nEnd\n");
    fs::write(notes().join("Wrap.md"), wrap).unwrap();

    fs::write(notes().join("Save.md"), "Original text\n").unwrap();
    for (name, body) in [("Tabs A", "Body of A"), ("Tabs B", "Body of B"), ("Tabs C", "Body of C")] {
        fs::write(notes().join(format!("{name}.md")), format!("{body}\n")).unwrap();
    }
    fs::write(notes().join("Table.md"), "| h1 | h2 |\n| --- | --- |\n| a | b |\n").unwrap();
}

fn big() -> usize {
    let mut out = String::new();
    for n in 1..=3000 {
        let head = format!("Big {n} ");
        let fill = "lorem ipsum dolor sit amet consectetur adipiscing elit sed do eiusmod tempor";
        let mut line = head.clone();
        for word in fill.split(' ') {
            if line.len() + word.len() + 1 > 80 {
                break;
            }
            line.push_str(word);
            line.push(' ');
        }
        out.push_str(line.trim_end());
        out.push_str("\n\n");
    }
    fs::write(notes().join("Big.md"), out).unwrap();
    3000
}

/// How many lines of a note in the folder start with `|`.
fn table_rows() -> usize {
    fs::read_to_string(notes().join("Table.md"))
        .unwrap_or_default()
        .lines()
        .filter(|line| line.starts_with('|'))
        .count()
}

/// How long the longest line of a note in the folder is (Wrap.md's long paragraph).
fn longest_line(name: &str) -> usize {
    fs::read_to_string(notes().join(name)).unwrap_or_default().lines().map(|line| line.chars().count()).max().unwrap_or(0)
}

// ---------------------------------------------------------------- the probes

/// I: a write that fails is never tried again, so the page loses what was typed.
fn i_failed_save(d: &mut Driver) {
    if !pick(d, "Save") {
        println!("PROBE I failed-save: the sidebar has no Save");
        check(false, "I: there was nothing to look at");
        return;
    }
    run_loop(d, 0.3);
    let Some(block) = block_frame(d) else {
        println!("PROBE I failed-save: the page has no block of text");
        check(false, "I: there was nothing to look at");
        return;
    };
    let at = pt(block.x + 40., block.y + block.h / 2.);
    d.click(at.x, at.y);
    run_loop(d, 0.2);
    d.key("cmd-down");
    run_loop(d, 0.1);
    let locked = fs::set_permissions(notes(), fs::Permissions::from_mode(0o555)).is_ok();
    d.type_text(" PRECIOUS");
    run_loop(d, 1.5);
    let tree = d.tree(None);
    let alert = d.command("sheet");
    let up = !alert.contains("no alert or panel is waiting");
    println!(
        "PROBE I failed-save: folder made read-only {locked}, tree shows PRECIOUS {}, alert {up}{}",
        tree.contains("PRECIOUS"),
        if up { format!(" [{}]", alert.trim().replace('\n', " | ")) } else { String::new() }
    );
    if up {
        let answer = d.command("sheet 0");
        println!("PROBE I failed-save: answered the alert ok {}", answer.trim());
        breathe(d);
    }
    let _ = fs::set_permissions(notes(), fs::Permissions::from_mode(0o755));
    run_loop(d, 3.0);
    if !pick(d, "Plain") {
        println!("PROBE I failed-save: the sidebar has no Plain to leave for");
        check(false, "I: there was nothing to look at");
        return;
    }
    run_loop(d, 0.3);
    if !pick(d, "Save") {
        println!("PROBE I failed-save: the sidebar has no Save to come back to");
        check(false, "I: there was nothing to look at");
        return;
    }
    run_loop(d, 0.3);
    let tree = d.tree(None);
    println!(
        "PROBE I failed-save: back on Save, Save.md has PRECIOUS {}, anywhere in the folder {}, tree has PRECIOUS {}",
        fs::read_to_string(notes().join("Save.md")).unwrap_or_default().contains("PRECIOUS"),
        written(&notes()).contains("PRECIOUS"),
        tree.contains("PRECIOUS")
    );
    check(up, "I: nobody is told of a page that could not be saved");
    let saved = fs::read_to_string(notes().join("Save.md")).unwrap_or_default();
    check(saved.contains("PRECIOUS"), "I: what could not be saved at first is lost");
}

/// A: at the end of a long page the paragraphs are not drawn, or are drawn blank.
fn a_blank(d: &mut Driver) {
    for (page, prefix) in [("Plain", "Plain "), ("Blocks", "Para ")] {
        if !pick(d, page) {
            println!("PROBE A blank-text: the sidebar has no {page}");
            check(false, "A: there was nothing to look at");
            continue;
        }
        top(d);
        run_loop(d, 0.3);
        let (sign, offset, content, viewport) = scroll_to_end(d);
        run_loop(d, 0.3);
        let visible = visible_paragraphs(d, prefix);
        println!(
            "PROBE A blank-text {page}: at the end offset {offset:.0}, content {content:.0}, viewport {viewport:.0}, {visible} paragraphs drawn in the window (down is total.y {sign:+.0})"
        );
        check(visible > 8, "A: the end of a long page is blank");
        shot(d, &format!("A-{page}-end"));
        for (name, share) in [("25%", 0.25), ("50%", 0.5), ("75%", 0.75)] {
            let y = ((content - viewport) * share).max(0.);
            d.cx().scroll_to("page", pt(0., y), false);
            d.settle();
            let at = page_scroll(d).0;
            println!("PROBE A blank-text {page} at {name}: offset {at:.0}, {} paragraphs drawn in the window", visible_paragraphs(d, prefix));
            shot(d, &format!("A-{page}-{}", name.trim_end_matches('%')));
        }
    }
}

/// B: a link opens on a plain click, and a link with a scheme that isn't http.
fn b_links(d: &mut Driver) {
    if !pick(d, "Links") {
        println!("PROBE B links: the sidebar has no Links");
        check(false, "B: there was nothing to look at");
        return;
    }
    run_loop(d, 0.3);
    for (piece, says) in [("website", "https://example.com/page"), ("scheme", "ssh://example.com")] {
        let Some(frame) = text_frame(d, piece) else {
            println!("PROBE B links: the page has no text node {piece:?}");
            check(false, "B: there was nothing to look at");
            continue;
        };
        let at = frame.middle();
        d.click(at.x, at.y);
        run_loop(d, 0.2);
        println!("PROBE B links: a plain click on {says} opened {:?}", d.opened_urls());
        check(d.opened_urls().is_empty(), "B: a plain click opens a link");
    }
}

/// C: the caret blinks while it is typed in, so it is invisible when the next letter comes.
fn c_caret(d: &mut Driver) {
    if !pick(d, "Save") {
        println!("PROBE C caret: the sidebar has no Save");
        check(false, "C: there was nothing to look at");
        return;
    }
    run_loop(d, 0.3);
    let Some(block) = block_frame(d) else {
        println!("PROBE C caret: the page has no block of text");
        check(false, "C: there was nothing to look at");
        return;
    };
    let at = pt(block.x + 40., block.y + block.h / 2.);
    d.click(at.x, at.y);
    run_loop(d, 0.2);
    let scale = d.cx().scale_factor();
    let (mut marks, mut seen) = (String::new(), 0);
    for _ in 0..24 {
        d.type_text("x");
        run_loop(d, 0.07);
        let caret = frame_with(d, "#caret").filter(|frame| frame.w <= 4.);
        let Some(caret) = caret else {
            marks.push('?');
            continue;
        };
        let picture = d.pixels();
        let centre = caret.middle();
        let ink = pixel(&picture, centre.x, centre.y, scale);
        let behind = pixel(&picture, centre.x + 12., centre.y, scale);
        if ink.iter().zip(behind).any(|(one, other)| one.abs_diff(other) > 8) {
            marks.push('#');
            seen += 1;
        } else {
            marks.push('.');
        }
    }
    println!("PROBE C caret: right after each of 24 keystrokes {marks} ({seen} of 24 visible)");
    check(seen == 24, "C: the caret is not to be seen while typing");
}

/// One pixel of the window, `x` and `y` in points, as the deskewed BGRA8 shot keeps it.
fn pixel(shot: &Shot, x: f32, y: f32, scale: f32) -> [u8; 3] {
    if shot.width == 0 || shot.height == 0 {
        return [0; 3];
    }
    let column = ((x * scale).round() as i64).clamp(0, shot.width as i64 - 1) as usize;
    let row = ((y * scale).round() as i64).clamp(0, shot.height as i64 - 1) as usize;
    let at = (row * shot.width as usize + column) * 4;
    [shot.bgra[at + 2], shot.bgra[at + 1], shot.bgra[at]]
}

/// F: cmd-backspace on the last visual line of a paragraph deletes the whole paragraph.
fn f_line_delete(d: &mut Driver) {
    if !pick(d, "Wrap") {
        println!("PROBE F line-delete: the sidebar has no Wrap");
        check(false, "F: there was nothing to look at");
        return;
    }
    top(d);
    run_loop(d, 0.3);
    let before = longest_line("Wrap.md");
    let Some(block) = block_frame(d) else {
        println!("PROBE F line-delete: the page has no block of text");
        check(false, "F: there was nothing to look at");
        return;
    };
    // The last visual line of the paragraph, near its start, so the caret lands in it.
    let at = pt(block.x + 30., block.y + block.h - 8.);
    d.click(at.x, at.y);
    run_loop(d, 0.2);
    d.key("cmd-right");
    run_loop(d, 0.1);
    d.key("cmd-backspace");
    run_loop(d, 0.8);
    println!("PROBE F line-delete: the paragraph had {before} characters, Wrap.md now has {}", longest_line("Wrap.md"));
    let left = longest_line("Wrap.md");
    check(left < before && left > before / 2, "F: more than a line goes with cmd-backspace");
}

/// G: dragging a selection past the bottom of the page does not scroll it.
fn g_autoscroll(d: &mut Driver) {
    if !pick(d, "Plain") {
        println!("PROBE G autoscroll: the sidebar has no Plain");
        check(false, "G: there was nothing to look at");
        return;
    }
    top(d);
    run_loop(d, 0.3);
    let Some(block) = text_frames(d, "Plain 3 ").into_iter().next() else {
        println!("PROBE G autoscroll: the window has no Plain 3");
        check(false, "G: there was nothing to look at");
        return;
    };
    let before = page_scroll(d).0;
    let x = block.x + 40.;
    let from = block.y + block.h / 2.;
    d.mouse_down(pt(x, from));
    d.settle();
    for step in 1..=6 {
        d.mouse_move(pt(x, from + (778. - from) * step as f32 / 6.));
    }
    let start = Instant::now();
    let mut low = true;
    while start.elapsed().as_secs_f64() < 1.0 {
        d.mouse_move(pt(x, if low { 777. } else { 779. }));
        run_loop(d, 0.05);
        low = !low;
    }
    let after = page_scroll(d).0;
    d.mouse_up(pt(x, 779.));
    println!("PROBE G autoscroll: held at the bottom of the window for a second, offset {before:.0} -> {after:.0}");
    check(after > before + 50., "G: selecting past the end of the window does not scroll");
}

/// E: the block's handle goes away as the pointer crosses from the text to it.
fn e_grip(d: &mut Driver) {
    if !pick(d, "Plain") {
        println!("PROBE E grip: the sidebar has no Plain");
        check(false, "E: there was nothing to look at");
        return;
    }
    top(d);
    run_loop(d, 0.3);
    let Some(block) = text_frames(d, "Plain 2 ").into_iter().next() else {
        println!("PROBE E grip: the window has no Plain 2");
        check(false, "E: there was nothing to look at");
        return;
    };
    let middle = block.middle();
    d.move_to(middle.x, middle.y);
    let grip = frame_with(d, "Move or change this block");
    let says = match grip {
        Some(grip) => format!("there, {}×{} at ({:.0}, {:.0})", grip.w, grip.h, grip.x, grip.y),
        None => "not in the tree".to_owned(),
    };
    println!("PROBE E grip: over Plain 2 the handle is {says}");
    check(grip.is_some(), "E: there is no handle");
    let Some(grip) = grip else {
        return;
    };
    let y = grip.y + grip.h / 2.;
    let finish = grip.x + grip.w / 2.;
    let mut x = block.x + 5.;
    let mut gone = None;
    while x >= finish {
        d.move_to(x, y);
        if frame_with(d, "Move or change this block").is_none() {
            gone = Some(x - block.x);
            break;
        }
        x -= 1.;
    }
    check(gone.is_none(), "E: the handle goes away on the way to it");
    match gone {
        Some(at) => println!("PROBE E grip: stepping left along the handle's line, it leaves the tree at x {at:.0} from the text's left edge"),
        None => println!(
            "PROBE E grip: stepping left to the handle's middle (x {:.0} from the text's left edge) it is still there",
            finish - block.x
        ),
    }
}

/// J: closing a tab that isn't the one shown jumps to another page.
fn j_tab_close(d: &mut Driver) {
    if !pick(d, "Tabs A") {
        println!("PROBE J tab-close: the sidebar has no Tabs A");
        check(false, "J: there was nothing to look at");
        return;
    }
    run_loop(d, 0.3);
    for name in ["Tabs B", "Tabs C"] {
        d.key("cmd-t");
        d.type_text(name);
        d.key("enter");
        run_loop(d, 0.3);
    }
    let bodies = |tree: &str| {
        ["Body of A", "Body of B", "Body of C"]
            .into_iter()
            .filter(|body| tree.contains(&format!("text \"{body}\"")))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let tree = d.tree(None);
    println!("PROBE J tab-close: three tabs open on {}", bodies(&tree));
    quire_coffee::drive::close_tab(d.cx(), 0);
    d.settle();
    run_loop(d, 0.2);
    let tree = d.tree(None);
    println!(
        "PROBE J tab-close: after closing the first tab, {} is shown",
        bodies(&tree)
    );
    check(bodies(&tree) == "Body of C", "J: closing a tab goes to another page");
}

/// D: an idle window draws frames of its own.
fn d_idle(d: &mut Driver) {
    if !pick(d, "Plain") {
        println!("PROBE D idle: the sidebar has no Plain");
        check(false, "D: there was nothing to look at");
        return;
    }
    top(d);
    run_loop(d, 1.0);
    // Nothing was clicked in the text: a caret that breathes would draw frames of its own.
    let caret = frame_with(d, "#caret").is_some();
    let before = d.frames_drawn();
    let (frames, settled) = run_loop_timed(d, 10.0);
    println!(
        "PROBE D idle: 10 s with no input drew {frames} frames (frames_drawn {before} -> {}, caret up {caret}), {:.0} ms of it in settle",
        d.frames_drawn(),
        settled * 1000.
    );
    check(frames <= 20, "D: a window that nobody touches is drawn over and over");
}

/// L: how long a keystroke and a hover take on a page of 3000 paragraphs.
fn l_latency(d: &mut Driver) {
    let count = big();
    println!("PROBE L latency: wrote Big.md with {count} paragraphs of 80 characters");
    // The folder is looked at every two seconds; the new note has to be in the sidebar first.
    run_loop(d, 3.0);
    let rows = quire_coffee::drive::rows(d.cx());
    println!("PROBE L latency: the sidebar lists Big {}", rows.iter().any(|row| row == "Big"));
    if !pick(d, "Big") {
        println!("PROBE L latency: the sidebar has no Big");
        check(false, "L: there was nothing to look at");
        return;
    }
    run_loop(d, 0.5);
    let Some(block) = text_frames(d, "Big 1 ").into_iter().next() else {
        println!("PROBE L latency: the page has no Big 1");
        check(false, "L: there was nothing to look at");
        return;
    };
    let at = pt(block.x + 40., block.y + block.h / 2.);
    d.click(at.x, at.y);
    run_loop(d, 0.2);
    let mut typing = Vec::new();
    for _ in 0..30 {
        let start = Instant::now();
        d.type_text("a");
        typing.push(start.elapsed().as_secs_f64() * 1000.);
    }
    let targets = text_frames(d, "Big ");
    if targets.is_empty() {
        println!("PROBE L latency: the window has no paragraph to move over");
        check(false, "L: there was nothing to look at");
        return;
    }
    let mut moving = Vec::new();
    for step in 0..60 {
        let frame = targets[step % targets.len()];
        let at = pt(frame.x + 20., frame.y + frame.h / 2.);
        let start = Instant::now();
        d.move_to(at.x, at.y);
        moving.push(start.elapsed().as_secs_f64() * 1000.);
    }
    let (typing_median, typing_most) = (median(&mut typing), largest(&typing));
    let (moving_median, moving_most) = (median(&mut moving), largest(&moving));
    println!(
        "PROBE L latency: a keystroke {typing_median:.1} ms median, {typing_most:.1} ms most; a hover {moving_median:.1} ms median, {moving_most:.1} ms most"
    );
    // Far above what it takes, as this may run beside other things.
    check(typing_median < 25., "L: typing on a long page is slow");
}

/// H: the page's serif font is asked for by a family the system may not have.
fn h_fonts(_d: &mut Driver) {
    let york = coffee::text_advance("Hamburgefonstiv", 34., 400, Font::family(".AppleSystemUIFontSerif"));
    let system = coffee::text_advance("Hamburgefonstiv", 34., 400, Font::SYSTEM);
    let missing = coffee::text_advance("Hamburgefonstiv", 34., 400, Font::family("NoSuchFontAtAll"));
    let main = MainThreadMarker::new().expect("the scenario runs on the main thread");
    let families = NSFontManager::sharedFontManager(main).availableFontFamilies();
    let installed = families.iter().any(|name| name.to_string() == ".AppleSystemUIFontSerif");
    println!(
        "PROBE H fonts: Hamburgefonstiv at 34 pt is {york:.2} wide in New York, {system:.2} in the system font, {missing:.2} in NoSuchFontAtAll; NSFontManager lists New York {installed}"
    );
    check(york != system && york != missing, "H: the serif font is not there");
}

/// K: tab in the last cell of a table adds no row.
fn k_table_tab(d: &mut Driver) {
    if !pick(d, "Table") {
        println!("PROBE K table-tab: the sidebar has no Table");
        check(false, "K: there was nothing to look at");
        return;
    }
    run_loop(d, 0.3);
    let before = table_rows();
    let Some(cell) = text_frame(d, "b") else {
        println!("PROBE K table-tab: the page has no cell b (Table.md has {before} rows)");
        check(false, "K: there was nothing to look at");
        return;
    };
    let at = cell.middle();
    d.click(at.x, at.y);
    run_loop(d, 0.2);
    d.key("tab");
    run_loop(d, 0.8);
    println!("PROBE K table-tab: Table.md had {before} rows, tab in the last cell left {}", table_rows());
    check(table_rows() == before + 1, "K: Tab in the last cell does not add a row");
}

/// M: `@` offers no dates and `[[` offers no pages.
fn m_mentions(d: &mut Driver) {
    if !pick(d, "Save") {
        println!("PROBE M mentions: the sidebar has no Save");
        check(false, "M: there was nothing to look at");
        return;
    }
    run_loop(d, 0.3);
    let Some(block) = block_frame(d) else {
        println!("PROBE M mentions: the page has no block of text");
        check(false, "M: there was nothing to look at");
        return;
    };
    let at = pt(block.x + 40., block.y + block.h / 2.);
    d.click(at.x, at.y);
    run_loop(d, 0.2);
    d.key("cmd-down");
    run_loop(d, 0.1);
    d.type_text(" @");
    run_loop(d, 0.2);
    let tree = d.tree(None);
    println!(
        "PROBE M mentions: after \"@\" the tree offers a date list {}",
        tree.contains("Today") || tree.contains("Tomorrow")
    );
    check(tree.contains("Today") || tree.contains("Tomorrow"), "M: there are no dates for @");
    d.type_text(" [[");
    run_loop(d, 0.2);
    let tree = d.tree(None);
    let popup = tree.lines().any(|line| {
        says_of(line).is_some_and(|says| says == "Links") && frame_of(line).is_some_and(|frame| frame.x > 260.)
    });
    println!("PROBE M mentions: after \"[[\" a page list is up {popup}");
    check(popup, "M: there are no pages for [[");
}

fn main() {
    // SAFETY: nothing else runs yet.
    unsafe { std::env::set_var("QUIRE_COFFEE_HOME", home().join("App")) };
    fs::create_dir_all(notes()).unwrap();
    fs::create_dir_all(home().join("App")).unwrap();
    write_fixtures();
    let memory = format!(r#"{{"folder": {:?}}}"#, notes());
    fs::write(home().join("App/window.json"), memory).unwrap();
    coffee::run_test(quire_coffee::start, |cx| {
        let window = cx.windows()[0];
        cx.activate_window(window);
        let mut d = cx.driver(window);
        d.settle();
        // The probes that matter most first, so a broken one still leaves the rest of the lines.
        // `QUIRE_PROBES` names those to run by their letters, or all of them do.
        let probes: [(char, fn(&mut Driver)); 13] = [
            ('I', i_failed_save),
            ('A', a_blank),
            ('B', b_links),
            ('C', c_caret),
            ('F', f_line_delete),
            ('G', g_autoscroll),
            ('E', e_grip),
            ('J', j_tab_close),
            ('D', d_idle),
            ('L', l_latency),
            ('H', h_fonts),
            ('K', k_table_tab),
            ('M', m_mentions),
        ];
        let wanted = std::env::var("QUIRE_PROBES").ok();
        for (letter, probe) in probes {
            if wanted.as_ref().is_none_or(|wanted| wanted.contains(letter)) {
                probe(&mut d);
            }
        }
        let _ = fs::set_permissions(notes(), fs::Permissions::from_mode(0o755));
        fs::remove_dir_all(home()).ok();
        let wrong = WRONG.lock().unwrap();
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    })
}
