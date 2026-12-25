//! Picks a date: typed, or from the calendar of the system, with an end and a time if it has them, and
//! with what goes with the day a row is due by.
//!
//! A popover of AppKit with its own controls, so it may reach out of the window it belongs to.

use std::cell::{Cell, OnceCell};
use std::rc::Rc;

use chrono::{Days, NaiveDate, NaiveTime, TimeDelta};
use gpui::{App, AsyncWindowContext, Window, px, size};
use native_gpui::{
    CheckState, MenuEntry, NativePopover, PopoverBehavior, PopoverOptions, SurfaceAnchor, SurfaceEdge,
    present_popover,
};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAccessibility, NSBeep, NSBox, NSBoxType, NSButton, NSControl, NSControlSize, NSControlStateValueOff,
    NSControlStateValueOn, NSControlTextEditingDelegate, NSDatePicker, NSDatePickerElementFlags,
    NSDatePickerMode, NSDatePickerStyle, NSEvent, NSFocusRingType, NSMenuItem, NSPopUpButton, NSSwitch,
    NSTextField, NSTextFieldDelegate, NSTextView, NSView,
};
use objc2_foundation::{NSNotification, NSRect, NSSize, NSString};
use quire_core::date::{DateRange, Remind, Repeat, Stamp};

use crate::calendar::{local, moment};
use crate::ink::rect;
use crate::menu::Menu;
use crate::option_list::resize;
use crate::timing::{self, Timing};

// ---------------------------------------------------------------- typed dates

/// Reads a day or a range as people type them.
pub fn read(text: &str) -> Option<DateRange> {
    let today = Stamp::today().date;
    let relative = |text: &str| {
        let text = text.trim().to_lowercase();
        // “Tomorrow 18:00” has a time as other days may.
        let with_time = || {
            let (day, time) = text.rsplit_once(' ')?;
            let time = NaiveTime::parse_from_str(time, "%H:%M").ok()?;
            Some(Stamp { time: Some(time), ..Stamp::parse_relative(day, today)? })
        };
        Stamp::parse_relative(&text, today).or_else(with_time)
    };
    let stamp = |text: &str| relative(text).or_else(|| Stamp::parse_typed(text));
    if let Some(day) = stamp(text) {
        return Some(DateRange::on(day));
    }
    // A slash may also be within a day, so each is tried as what is between two.
    let (start, end) = ["→", " to ", "/"].into_iter().find_map(|between| {
        text.match_indices(between)
            .find_map(|(at, _)| Some((stamp(&text[..at])?, stamp(&text[at + between.len()..])?)))
    })?;
    (end >= start).then_some(DateRange {
        start,
        end: Some(end),
    })
}

/// The way people write a day here, and not the way files have it.
pub fn stamp_as_typed(stamp: Stamp) -> String {
    let day = stamp.date.format("%d/%m/%Y");
    match stamp.time {
        Some(time) => format!("{day} {}", time.format("%H:%M")),
        None => day.to_string(),
    }
}

pub fn as_typed(range: DateRange) -> String {
    match range.end {
        Some(end) => format!("{} → {}", stamp_as_typed(range.start), stamp_as_typed(end)),
        None => stamp_as_typed(range.start),
    }
}

// ---------------------------------------------------------------- changing them

/// Gives both ends of a range a time, or takes it away from them if the first has one.
fn time_toggled(range: DateRange) -> DateRange {
    let time = match range.start.time {
        Some(_) => None,
        None => NaiveTime::from_hms_opt(9, 0, 0),
    };
    DateRange {
        start: Stamp { time, ..range.start },
        end: range.end.map(|end| Stamp { time, ..end }),
    }
}

/// Gives it an end on the day after, or takes that away.
fn end_toggled(range: DateRange) -> DateRange {
    let end = match range.end {
        Some(_) => None,
        None => Some(Stamp { date: range.start.date + Days::new(1), ..range.start }),
    };
    DateRange { end, ..range }
}

/// What a click on a day makes of a range. If it has an end, a click no earlier than its start
/// moves that.
fn day_picked(range: Option<DateRange>, date: NaiveDate) -> DateRange {
    match range {
        Some(DateRange { start, end: Some(end) }) if date >= start.date => {
            DateRange { start, end: Some(Stamp { date, ..end }.max(start)) }
        }
        Some(DateRange { start, end }) => DateRange { start: Stamp { date, ..start }, end },
        None => DateRange::on(Stamp::day(date)),
    }
}

/// What dragging from one day to another makes of it.
fn days_picked(range: Option<DateRange>, from: NaiveDate, to: NaiveDate) -> DateRange {
    let time = range.and_then(|range| range.start.time);
    let until = range.and_then(|range| range.end).map_or(time, |end| end.time);
    DateRange { start: Stamp { date: from, time }, end: Some(Stamp { date: to, time: until }) }
}

/// With another time at its start or its end. Within one day, neither may pass the other.
fn timed(range: DateRange, time: NaiveTime, at_end: bool) -> DateRange {
    let set = |stamp: Stamp| Stamp { time: Some(time), ..stamp };
    let mut range = range;
    if at_end {
        range.end = range.end.map(set);
        range.start = range.end.map_or(range.start, |end| range.start.min(end));
    } else {
        range.start = set(range.start);
        range.end = range.end.map(|end| end.max(range.start));
    }
    range
}

// ---------------------------------------------------------------- the popover

/// What else there is to say about the day a row is due by.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Due {
    pub remind: Option<Remind>,
    pub repeat: Option<Repeat>,
    /// Whether the row can be done, and so come round again.
    pub doable: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum DateEvent {
    /// Another date was picked. One that is only typed is not told of before it is done.
    Picked,
    Timing(Timing),
    /// Return was pressed.
    Entered,
    Tabbed(bool),
    Cancelled,
    /// There was a click beside it, which has its own thing to do.
    Left,
}

const WIDTH: f64 = 256.;
const MARGIN: f64 = 14.;
const WITHIN: f64 = WIDTH - 2. * MARGIN;
const LINE: f64 = 28.;
const GAP: f64 = 8.;
/// Pop-up buttons, one above the other.
const MENU: f64 = 152.;
/// How much larger the calendar is than by itself, which is as small as in a menu bar. With this, its
/// text is as large as that around it.
const LARGER: f64 = 1.3;

/// Closes with it.
pub struct DatePicker {
    popover: NativePopover,
    view: Retained<Picker>,
}

impl Drop for DatePicker {
    fn drop(&mut self) {
        self.popover.close();
    }
}

type Tell = Rc<dyn Fn(DateEvent, &mut Window, &mut App)>;

/// Opens it beside `anchor`. Whoever asked keeps it for as long as it is to be there.
pub fn open(
    anchor: &SurfaceAnchor,
    range: Option<DateRange>,
    due: Option<Due>,
    window: &mut Window,
    cx: &mut App,
    tell: impl Fn(DateEvent, &mut Window, &mut App) + 'static,
) -> Option<DatePicker> {
    let tell: Tell = Rc::new(tell);
    let main = MainThreadMarker::new()?;
    let view = Picker::new(main, due, (window.to_async(cx), tell.clone()));
    view.write(range);
    view.show(range);
    let options = PopoverOptions {
        size: size(px(WIDTH as f32), px(view.arrange() as f32)),
        edge: SurfaceEdge::Below,
        behavior: PopoverBehavior::Transient,
        animates: true,
    };
    let content = Retained::into_super(view.clone());
    let popover = present_popover(window, cx, anchor, options, |_, _| content)?;
    let popover = popover.on_close(window, cx, move |window, cx| {
        tell(DateEvent::Left, window, cx);
    });
    view.focus();
    Some(DatePicker { popover, view })
}

impl DatePicker {
    pub fn typed(&self) -> String {
        self.view.typed()
    }

    /// What goes with the date has changed.
    pub fn show_due(&self, due: Option<Due>) {
        if self.view.ivars().due.replace(due) != due {
            self.view.show(self.view.ivars().range.get());
        }
    }
}

/// A name, and what there is to set beside it.
struct Line {
    name: Retained<NSTextField>,
    switch: Option<Retained<NSSwitch>>,
    time: Option<Retained<NSDatePicker>>,
    menu: Option<Retained<NSPopUpButton>>,
}

struct Parts {
    field: Retained<NSTextField>,
    /// Shows the calendar larger than it is.
    glass: Retained<NSView>,
    days: Retained<NSDatePicker>,
    end: Line,
    time: Line,
    until: Line,
    rule: Retained<NSBox>,
    remind: Line,
    repeat: Line,
    clear: Retained<NSButton>,
}

struct Ivars {
    parts: OnceCell<Parts>,
    range: Cell<Option<DateRange>>,
    due: Cell<Option<Due>>,
    tell: (AsyncWindowContext, Tell),
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuireDatePicker"]
    #[ivars = Ivars]
    struct Picker;

    impl Picker {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(quireDay:))]
        fn day_clicked(&self, days: &NSDatePicker) {
            // It tells of each step of a drag, of which only the last is meant.
            if NSEvent::pressedMouseButtons() & 1 != 0 {
                return;
            }
            let from = local(&days.dateValue());
            let to = from + TimeDelta::seconds(days.timeInterval().round() as i64);
            let old = self.ivars().range.get();
            self.pick(Some(if to.date() > from.date() {
                days_picked(old, from.date(), to.date())
            } else {
                day_picked(old, from.date())
            }));
        }

        #[unsafe(method(quireEnd:))]
        fn end_switched(&self, _: &NSSwitch) {
            self.pick(Some(end_toggled(self.range())));
        }

        #[unsafe(method(quireTimed:))]
        fn time_switched(&self, _: &NSSwitch) {
            let range = time_toggled(self.range());
            self.pick(Some(range));
            // The time is only a first guess, so another can be typed at once.
            let time = self.ivars().parts.get().and_then(|parts| parts.time.time.as_ref());
            if let (Some(time), Some(window), Some(_)) = (time, self.window(), range.start.time) {
                window.makeFirstResponder(Some(time));
            }
        }

        #[unsafe(method(quireTime:))]
        fn time_changed(&self, picker: &NSDatePicker) {
            let until = self.ivars().parts.get().and_then(|parts| parts.until.time.as_ref());
            let at_end = until.is_some_and(|until| **until == *picker);
            self.pick(Some(timed(self.range(), local(&picker.dateValue()).time(), at_end)));
        }

        #[unsafe(method(quireRemind:))]
        fn remind_picked(&self, menu: &NSPopUpButton) {
            if let Some(menus) = self.menus() {
                self.tell_of(menu, &menus.0);
            }
        }

        #[unsafe(method(quireRepeat:))]
        fn repeat_picked(&self, menu: &NSPopUpButton) {
            if let Some(menus) = self.menus() {
                self.tell_of(menu, &menus.1);
            }
        }

        #[unsafe(method(quireClear:))]
        fn clear(&self, _: &NSButton) {
            self.pick(None);
        }
    }

    unsafe impl NSObjectProtocol for Picker {}

    unsafe impl NSControlTextEditingDelegate for Picker {
        #[unsafe(method(controlTextDidChange:))]
        fn text_changed(&self, _: &NSNotification) {
            let typed = self.typed();
            let range = read(&typed);
            // Half a date leaves the calendar where it is.
            if range.is_some() || typed.is_empty() {
                self.show(range);
                self.fit();
            }
        }

        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn do_command(&self, _: &NSControl, _: &NSTextView, command: Sel) -> bool {
            let event = Self::event_of(command);
            match event {
                // What cannot be read stays there to be put right, as it would be lost otherwise.
                Some(DateEvent::Entered | DateEvent::Tabbed(_)) if !self.is_readable() => NSBeep(),
                Some(event) => self.tell(event),
                None => {}
            }
            event.is_some()
        }
    }

    unsafe impl NSTextFieldDelegate for Picker {}
);

/// Fills a pop-up button with the rows of a menu.
fn fill(button: &NSPopUpButton, entries: &[MenuEntry]) {
    let Some(menu) = button.menu() else {
        return;
    };
    let main = button.mtm();
    menu.removeAllItems();
    for (index, entry) in entries.iter().enumerate() {
        let MenuEntry::Item { title, checked, .. } = entry else {
            menu.addItem(&NSMenuItem::separatorItem(main));
            continue;
        };
        let item = NSMenuItem::new(main);
        item.setTitle(&NSString::from_str(title));
        menu.addItem(&item);
        if *checked == CheckState::On {
            button.selectItemAtIndex(index as isize);
        }
    }
}

fn state(switch: &NSSwitch, on: bool) {
    let to = if on { NSControlStateValueOn } else { NSControlStateValueOff };
    if switch.state() != to {
        switch.setState(to);
    }
}

impl Line {
    fn new(view: &Picker, name: &str) -> Self {
        let label = NSTextField::labelWithString(&NSString::from_str(name), view.mtm());
        view.addSubview(&label);
        Self { name: label, switch: None, time: None, menu: None }
    }

    /// Lets VoiceOver say what a control is for.
    fn add(&self, view: &Picker, control: &NSControl, action: Sel) {
        // SAFETY: The methods take the control that calls them, which points back weakly.
        unsafe {
            control.setTarget(Some(view.as_ref()));
            control.setAction(Some(action));
        }
        control.setAccessibilityLabel(Some(&self.name.stringValue()));
        view.addSubview(control);
    }

    fn switch(mut self, view: &Picker, action: Sel) -> Self {
        let switch = NSSwitch::new(view.mtm());
        switch.setControlSize(NSControlSize::Small);
        self.add(view, &switch, action);
        self.switch = Some(switch);
        self
    }

    fn time(mut self, view: &Picker) -> Self {
        let time = NSDatePicker::new(view.mtm());
        time.setDatePickerStyle(NSDatePickerStyle::TextFieldAndStepper);
        time.setDatePickerElements(NSDatePickerElementFlags::HourMinute);
        self.add(view, &time, sel!(quireTime:));
        self.time = Some(time);
        self
    }

    fn menu(mut self, view: &Picker, action: Sel) -> Self {
        let menu = NSPopUpButton::new(view.mtm());
        self.add(view, &menu, action);
        self.menu = Some(menu);
        self
    }

    /// Puts it at `top` with some room left at its end, and says where the next one goes.
    fn place(&self, top: f64, room: f64, shown: bool) -> f64 {
        self.name.setHidden(!shown);
        let name = self.name.fittingSize();
        let middle = |height: f64| top + ((LINE - height) / 2.).round();
        self.name.setFrame(rect(MARGIN, middle(name.height), name.width, name.height));
        let mut right = WIDTH - MARGIN - room;
        let mut put = |control: &NSControl, width: Option<f64>, shown: bool| {
            control.setHidden(!shown);
            if shown {
                let own = control.fittingSize();
                let (width, height) = (width.unwrap_or(own.width), own.height);
                control.setFrame(rect(right - width, middle(height), width, height));
                right -= width + GAP;
            }
        };
        if let Some(switch) = &self.switch {
            put(switch, None, shown);
        }
        if let Some(menu) = &self.menu {
            put(menu, Some(MENU), shown);
        }
        if let Some(time) = &self.time {
            // Beside a switch, it is there only while that is on.
            let on = self.switch.as_ref().is_none_or(|switch| switch.state() == NSControlStateValueOn);
            put(time, None, shown && on);
        }
        if shown { top + LINE } else { top }
    }
}

impl Picker {
    fn new(main: MainThreadMarker, due: Option<Due>, tell: (AsyncWindowContext, Tell)) -> Retained<Self> {
        let this = Self::alloc(main).set_ivars(Ivars {
            parts: OnceCell::new(),
            range: Cell::default(),
            due: Cell::new(due),
            tell,
        });
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        let target: &AnyObject = this.as_ref();

        let field = NSTextField::textFieldWithString(&NSString::new(), main);
        field.setPlaceholderString(Some(&NSString::from_str("31/01/2026, or “tomorrow”")));
        // SAFETY: Both only point back weakly.
        unsafe { field.setDelegate(Some(ProtocolObject::from_ref(&*this))) };
        this.addSubview(&field);

        let days = NSDatePicker::new(main);
        days.setDatePickerStyle(NSDatePickerStyle::ClockAndCalendar);
        days.setDatePickerElements(NSDatePickerElementFlags::YearMonthDay);
        days.setBordered(false);
        days.setDrawsBackground(false);
        days.setFocusRingType(NSFocusRingType::None);
        unsafe {
            days.setTarget(Some(target));
            days.setAction(Some(sel!(quireDay:)));
        }
        let glass = NSView::new(main);
        glass.addSubview(&days);
        this.addSubview(&glass);

        let end = Line::new(&this, "End Date").switch(&this, sel!(quireEnd:));
        let time = Line::new(&this, "Time").switch(&this, sel!(quireTimed:)).time(&this);
        let until = Line::new(&this, "End Time").time(&this);
        let rule = NSBox::new(main);
        rule.setBoxType(NSBoxType::Separator);
        this.addSubview(&rule);
        let remind = Line::new(&this, "Remind Me").menu(&this, sel!(quireRemind:));
        let repeat = Line::new(&this, "Repeat").menu(&this, sel!(quireRepeat:));

        let clear = unsafe {
            let title = NSString::from_str("Clear");
            NSButton::buttonWithTitle_target_action(&title, Some(target), Some(sel!(quireClear:)), main)
        };
        this.addSubview(&clear);

        let parts = Parts { field, glass, days, end, time, until, rule, remind, repeat, clear };
        this.ivars().parts.set(parts).ok();
        this
    }

    /// What a key in the field means here, unless it is the field's own.
    fn event_of(command: Sel) -> Option<DateEvent> {
        let events = [
            (sel!(insertNewline:), DateEvent::Entered),
            (sel!(insertTab:), DateEvent::Tabbed(true)),
            (sel!(insertBacktab:), DateEvent::Tabbed(false)),
            (sel!(cancelOperation:), DateEvent::Cancelled),
        ];
        events.into_iter().find(|(name, _)| *name == command).map(|(_, event)| event)
    }

    fn focus(&self) {
        if let (Some(parts), Some(window)) = (self.ivars().parts.get(), self.window()) {
            window.makeFirstResponder(Some(&parts.field));
        }
    }

    fn typed(&self) -> String {
        let field = self.ivars().parts.get().map(|parts| parts.field.stringValue().to_string());
        field.unwrap_or_default().trim().to_owned()
    }

    fn is_readable(&self) -> bool {
        let typed = self.typed();
        typed.is_empty() || read(&typed).is_some()
    }

    /// The date there is to change. Without one, it is today.
    fn range(&self) -> DateRange {
        self.ivars().range.get().unwrap_or(DateRange::on(Stamp::today()))
    }

    /// Takes a date that was not typed.
    fn pick(&self, range: Option<DateRange>) {
        self.write(range);
        self.show(range);
        self.fit();
        self.tell(DateEvent::Picked);
    }

    fn write(&self, range: Option<DateRange>) {
        if let Some(parts) = self.ivars().parts.get() {
            let text = range.map(as_typed).unwrap_or_default();
            parts.field.setStringValue(&NSString::from_str(&text));
        }
    }

    /// Has all but the field show a date.
    fn show(&self, range: Option<DateRange>) {
        self.ivars().range.set(range);
        let Some(parts) = self.ivars().parts.get() else {
            return;
        };
        let shown = self.range();
        let (start, end) = (shown.start, shown.end);
        let mode = if end.is_some() { NSDatePickerMode::Range } else { NSDatePickerMode::Single };
        if parts.days.datePickerMode() != mode {
            parts.days.setDatePickerMode(mode);
        }
        // At noon, no change of the clocks leads to another day.
        let noon = |date: NaiveDate| moment(date.and_time(NaiveTime::MIN) + TimeDelta::hours(12));
        let first = noon(start.date);
        let long = end.map_or(0., |end| noon(end.date).timeIntervalSinceDate(&first));
        // Setting it again would go back to its month from another that is looked at.
        if local(&parts.days.dateValue()).date() != start.date || parts.days.timeInterval() != long {
            parts.days.setDateValue(&first);
            parts.days.setTimeInterval(long);
        }

        if let Some(switch) = &parts.end.switch {
            state(switch, end.is_some());
        }
        if let Some(switch) = &parts.time.switch {
            state(switch, start.time.is_some());
        }
        let ends = [(&parts.time, Some(start)), (&parts.until, end)];
        for (line, stamp) in ends {
            if let (Some(picker), Some(time)) = (&line.time, stamp.and_then(|stamp| stamp.time)) {
                // What is typed into it stays as it is.
                if local(&picker.dateValue()).time() != time {
                    picker.setDateValue(&moment(shown.start.date.and_time(time)));
                }
            }
        }
        if let Some((remind, repeat)) = self.menus() {
            for (line, menu) in [(&parts.remind, remind), (&parts.repeat, repeat)] {
                if let Some(button) = &line.menu {
                    fill(button, &menu.entries);
                }
            }
        }
        parts.clear.setEnabled(range.is_some());
    }

    /// Those of what goes with the day.
    fn menus(&self) -> Option<(Menu<Timing>, Menu<Timing>)> {
        let due = self.ivars().due.get()?;
        let timed = self.range().start.time.is_some();
        let remind = timing::remind_menu(due.remind, timed, |timing| timing);
        Some((remind, timing::repeat_menu(due.repeat, |timing| timing)))
    }

    fn tell_of(&self, button: &NSPopUpButton, menu: &Menu<Timing>) {
        let picked = usize::try_from(button.indexOfSelectedItem()).ok();
        if let Some(Some(timing)) = picked.and_then(|picked| menu.picks.get(picked)) {
            self.tell(DateEvent::Timing(*timing));
        }
    }

    fn fit(&self) {
        let height = self.arrange();
        resize(self, WIDTH, height);
    }

    /// Puts everything where it belongs, and says how high that is together.
    fn arrange(&self) -> f64 {
        let Some(parts) = self.ivars().parts.get() else {
            return 0.;
        };
        let range = self.range();
        let mut top = MARGIN;
        let high = parts.field.fittingSize().height;
        parts.field.setFrame(rect(MARGIN, top, WITHIN, high));
        top += high + GAP;

        let own = parts.days.fittingSize();
        parts.days.setFrame(rect(0., 0., own.width, own.height));
        let (wide, high) = ((own.width * LARGER).round(), (own.height * LARGER).round());
        parts.glass.setFrame(rect(((WIDTH - wide) / 2.).round(), top, wide, high));
        parts.glass.setBoundsSize(own);
        top += high + GAP / 2.;

        top = parts.end.place(top, 0., true);
        top = parts.time.place(top, 0., true);
        // The two times are below one another, and the first has a switch beside it.
        let switch = parts.time.switch.as_ref().map_or(0., |switch| switch.fittingSize().width + GAP);
        top = parts.until.place(top, switch, range.end.is_some() && range.start.time.is_some());

        let due = self.ivars().due.get();
        parts.rule.setHidden(due.is_none());
        if due.is_some() {
            parts.rule.setFrame(rect(MARGIN, top + GAP / 2., WITHIN, 1.));
            top += GAP + 1.;
        }
        top = parts.remind.place(top, 0., due.is_some());
        top = parts.repeat.place(top, 0., due.is_some_and(|due| due.doable));

        let NSSize { width, height } = parts.clear.fittingSize();
        parts.clear.setFrame(rect(WIDTH - MARGIN - width, top + GAP, width, height));
        top + GAP + height + MARGIN
    }

    fn tell(&self, event: DateEvent) {
        let (cx, tell) = self.ivars().tell.clone();
        // AppKit is still in the middle of what led here.
        cx.spawn(async move |cx| {
            cx.update(|window, cx| tell(event, window, cx)).ok();
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> NaiveDate {
        read(text).unwrap().start.date
    }

    #[test]
    fn days_and_ranges_are_read_as_people_type_them() {
        let range = read("2026-03-01 → 2026-03-04").unwrap();
        assert_eq!(as_typed(range), "01/03/2026 → 04/03/2026");
        assert!(read("2026-03-04 → 2026-03-01").is_none());
        for text in [
            "2026-03-01/2026-03-04",
            "20260301/20260304",
            "01/03/2026/04/03/2026",
            "1/3/2026 to 4/3/2026",
            "01032026 → 2026-03-04",
        ] {
            assert_eq!(read(text), Some(range), "{text}");
        }
        assert_eq!(as_typed(read("01/03/2026").unwrap()), "01/03/2026");
    }

    #[test]
    fn near_days_have_names_and_may_have_a_time() {
        let today = Stamp::today().date;
        let tomorrow = Stamp::day(today + Days::new(1));
        assert_eq!(read(" Tomorrow "), Some(DateRange::on(tomorrow)));
        let evening = Stamp { time: NaiveTime::from_hms_opt(18, 0, 0), ..tomorrow };
        assert_eq!(read("tomorrow 18:00"), Some(DateRange::on(evening)));
        let range = DateRange { start: Stamp::day(today), end: Some(evening) };
        assert_eq!(read("today to tomorrow 18:00"), Some(range));
        assert_eq!(read("tomorrow evening"), None);
    }

    #[test]
    fn a_time_is_added_to_both_ends_and_taken_from_both() {
        for (plain, timed) in [
            ("01/03/2026", "01/03/2026 09:00"),
            ("01/03/2026 → 04/03/2026", "01/03/2026 09:00 → 04/03/2026 09:00"),
        ] {
            let with = time_toggled(read(plain).unwrap());
            assert_eq!(as_typed(with), timed);
            // What the field shows is read back as the same.
            assert_eq!(read(timed), Some(with));
            assert_eq!(as_typed(time_toggled(with)), plain);
        }
    }

    #[test]
    fn a_click_moves_the_end_or_the_start() {
        let picked = |range: &str, date: &str| as_typed(day_picked(read(range), day(date)));
        assert_eq!(picked("", "05/03/2026"), "05/03/2026");
        assert_eq!(picked("01/03/2026 18:00", "05/03/2026"), "05/03/2026 18:00");
        let range = "02/03/2026 → 04/03/2026";
        assert_eq!(picked(range, "09/03/2026"), "02/03/2026 → 09/03/2026");
        assert_eq!(picked(range, "02/03/2026"), "02/03/2026 → 02/03/2026");
        assert_eq!(picked(range, "01/03/2026"), "01/03/2026 → 04/03/2026");
        let drawn = days_picked(read("01/03/2026 18:00"), day("05/03/2026"), day("07/03/2026"));
        assert_eq!(as_typed(drawn), "05/03/2026 18:00 → 07/03/2026 18:00");
    }

    #[test]
    fn an_end_comes_a_day_later_and_goes_again() {
        let with = end_toggled(read("31/03/2026 18:00").unwrap());
        assert_eq!(as_typed(with), "31/03/2026 18:00 → 01/04/2026 18:00");
        assert_eq!(as_typed(end_toggled(with)), "31/03/2026 18:00");
    }

    #[test]
    fn within_a_day_no_end_comes_before_its_start() {
        let range = read("01/03/2026 09:00 → 01/03/2026 10:00").unwrap();
        let at = |hour| NaiveTime::from_hms_opt(hour, 0, 0).unwrap();
        assert_eq!(as_typed(timed(range, at(12), false)), "01/03/2026 12:00 → 01/03/2026 12:00");
        assert_eq!(as_typed(timed(range, at(8), true)), "01/03/2026 08:00 → 01/03/2026 08:00");
        assert_eq!(as_typed(timed(range, at(11), true)), "01/03/2026 09:00 → 01/03/2026 11:00");
    }
}
