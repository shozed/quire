//! Picks a date, with an end and a time if it has them, and with what goes with the day a row is due by.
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
use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAccessibility, NSBox, NSBoxType, NSButton, NSColor, NSControl, NSControlSize, NSControlStateValueOff,
    NSControlStateValueOn, NSDatePicker, NSDatePickerElementFlags, NSDatePickerStyle, NSEvent, NSMenuItem,
    NSPopUpButton, NSSwitch, NSTextField, NSView,
};
use objc2_foundation::{NSRect, NSSize, NSString};
use quire_core::date::{DateRange, Remind, Repeat, Stamp};

use crate::calendar::{local, moment};
use crate::ink::rect;
use crate::menu::Menu;
use crate::option_list::resize;
use crate::timing::{self, Timing};

/// The way people write a day here, and not the way files have it.
pub fn stamp_as_typed(stamp: Stamp) -> String {
    let day = stamp.date.format("%d/%m/%Y");
    match stamp.time {
        Some(time) => format!("{day} {}", time.format("%H:%M")),
        None => day.to_string(),
    }
}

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

/// With another day as its end, which cannot be before its start.
fn ended(range: DateRange, date: NaiveDate) -> DateRange {
    let end = Stamp { date, ..range.end.unwrap_or(range.start) };
    DateRange { end: Some(end.max(range.start)), ..range }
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
    view.begin();
    Some(DatePicker { popover, view })
}

impl DatePicker {
    /// What there is now, which may not have been told of yet.
    pub fn range(&self) -> Option<DateRange> {
        self.view.ivars().range.get()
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
    field: Option<Retained<DateField>>,
    menu: Option<Retained<NSPopUpButton>>,
}

struct Parts {
    date: Line,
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
    /// Whether it has the keys. AppKit goes through the controls by itself before that.
    begun: Cell<bool>,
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

        /// A click that only opens the calendar tells of this as well. Without a date, that takes the one
        /// shown, as a click on the same in the calendar would tell of nothing.
        #[unsafe(method(quireField:))]
        fn field_changed(&self, field: &DateField) {
            let Some(parts) = self.ivars().parts.get() else {
                return;
            };
            let is = |line: &Line| line.field.as_ref().is_some_and(|own| std::ptr::eq(&raw const **own, field));
            let (range, now) = (self.range(), local(&field.dateValue()));
            self.pick(Some(if is(&parts.date) {
                range.moved_to(now.date())
            } else if is(&parts.end) {
                ended(range, now.date())
            } else {
                timed(range, now.time(), is(&parts.until))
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
            let time = self.ivars().parts.get().and_then(|parts| parts.time.field.as_ref());
            if let (Some(time), Some(window), Some(_)) = (time, self.window(), range.start.time) {
                window.makeFirstResponder(Some(time));
            }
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

);

define_class!(
    /// A date or a time, one part of which is changed at a time.
    #[unsafe(super(NSDatePicker))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuireDateField"]
    #[ivars = Weak<Picker>]
    struct DateField;

    impl DateField {
        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            const RETURN: u16 = 36;
            const ENTER: u16 = 76;
            const ESCAPE: u16 = 53;
            match (event.keyCode(), self.ivars().load()) {
                (RETURN | ENTER, Some(picker)) => picker.enter(),
                (ESCAPE, Some(picker)) => picker.tell(DateEvent::Cancelled),
                _ => unsafe { msg_send![super(self), keyDown: event] },
            }
        }
    }
);

struct EdgeIvars {
    picker: Weak<Picker>,
    forward: bool,
}

define_class!(
    /// Nothing to be seen. As the keys come here, they go on to the next cell.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuireDateEdge"]
    #[ivars = EdgeIvars]
    struct Edge;

    impl Edge {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        #[unsafe(method(canBecomeKeyView))]
        fn can_become_key_view(&self) -> bool {
            true
        }

        #[unsafe(method(becomeFirstResponder))]
        fn become_first_responder(&self) -> bool {
            let picker = self.ivars().picker.load();
            if let Some(picker) = picker.filter(|picker| picker.ivars().begun.get()) {
                picker.tell(DateEvent::Tabbed(self.ivars().forward));
            }
            true
        }
    }
);

impl Edge {
    fn new(picker: &Retained<Picker>, forward: bool) -> Retained<Self> {
        let ivars = EdgeIvars { picker: Weak::from_retained(picker), forward };
        let this = Self::alloc(picker.mtm()).set_ivars(ivars);
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        this.setAccessibilityHidden(true);
        picker.addSubview(&this);
        this
    }
}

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
        Self { name: label, switch: None, field: None, menu: None }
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

    /// A day, which opens a calendar when it is clicked, or a time.
    fn field(mut self, view: &Retained<Picker>, parts: NSDatePickerElementFlags) -> Self {
        let field = DateField::alloc(view.mtm()).set_ivars(Weak::from_retained(view));
        let field: Retained<DateField> = unsafe { msg_send![super(field), initWithFrame: NSRect::ZERO] };
        field.setDatePickerStyle(NSDatePickerStyle::TextFieldAndStepper);
        field.setDatePickerElements(parts);
        field.setPresentsCalendarOverlay(parts == NSDatePickerElementFlags::YearMonthDay);
        self.add(view, &field, sel!(quireField:));
        self.field = Some(field);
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
        if let Some(field) = &self.field {
            // Beside a switch, it is there only while that is on.
            let on = self.switch.as_ref().is_none_or(|switch| switch.state() == NSControlStateValueOn);
            put(field, None, shown && on);
        }
        if shown { top + LINE } else { top }
    }

    /// What there is to go through with Tab.
    fn stops(&self) -> impl Iterator<Item = &NSView> {
        let field = self.field.as_deref().map(|field| -> &NSView { field });
        let switch = self.switch.as_deref().map(|switch| -> &NSView { switch });
        let menu = self.menu.as_deref().map(|menu| -> &NSView { menu });
        [field, switch, menu].into_iter().flatten()
    }
}

impl Picker {
    fn new(main: MainThreadMarker, due: Option<Due>, tell: (AsyncWindowContext, Tell)) -> Retained<Self> {
        let this = Self::alloc(main).set_ivars(Ivars {
            parts: OnceCell::new(),
            range: Cell::default(),
            due: Cell::new(due),
            begun: Cell::default(),
            tell,
        });
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        let target: &AnyObject = this.as_ref();

        let (day, clock) = (NSDatePickerElementFlags::YearMonthDay, NSDatePickerElementFlags::HourMinute);
        let date = Line::new(&this, "Date").field(&this, day);
        let end = Line::new(&this, "End Date").switch(&this, sel!(quireEnd:)).field(&this, day);
        let time = Line::new(&this, "Time").switch(&this, sel!(quireTimed:)).field(&this, clock);
        let until = Line::new(&this, "End Time").field(&this, clock);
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

        let lines = [&date, &end, &time, &until, &remind, &repeat].into_iter();
        let (before, after) = (Edge::new(&this, false), Edge::new(&this, true));
        let stops = lines.flat_map(Line::stops).chain([clear.as_ref(), after.as_ref()]);
        let mut from: &NSView = &before;
        for to in stops {
            // SAFETY: All of them are in the same view, and go with it.
            unsafe { from.setNextKeyView(Some(to)) };
            from = to;
        }

        let parts = Parts { date, end, time, until, rule, remind, repeat, clear };
        this.ivars().parts.set(parts).ok();
        this
    }

    /// Now that it is in a window, where a switch is less wide than before.
    fn begin(&self) {
        self.arrange();
        let date = self.ivars().parts.get().and_then(|parts| parts.date.field.as_ref());
        if let (Some(date), Some(window)) = (date, self.window()) {
            window.makeFirstResponder(Some(date));
            self.ivars().begun.set(true);
        }
    }

    /// Takes the date shown, also if there was none before.
    fn enter(&self) {
        // What is only half typed counts as well, and is told of on leaving it.
        if let Some(window) = self.window() {
            window.makeFirstResponder(None);
        }
        if self.ivars().range.get().is_none() {
            self.pick(Some(self.range()));
        }
        self.tell(DateEvent::Entered);
    }

    /// The date there is to change. Without one, it is today.
    fn range(&self) -> DateRange {
        self.ivars().range.get().unwrap_or(DateRange::on(Stamp::today()))
    }

    fn pick(&self, range: Option<DateRange>) {
        self.show(range);
        let height = self.arrange();
        resize(self, WIDTH, height);
        self.tell(DateEvent::Picked);
    }

    fn show(&self, range: Option<DateRange>) {
        self.ivars().range.set(range);
        let Some(parts) = self.ivars().parts.get() else {
            return;
        };
        let shown = self.range();
        let (start, end) = (shown.start, shown.end);
        // Without a date, that of today is only what there would be.
        let ink = if range.is_some() { NSColor::controlTextColor() } else { NSColor::tertiaryLabelColor() };
        if let Some(field) = &parts.date.field {
            field.setTextColor(&ink);
        }
        for (line, stamp) in [(&parts.date, Some(start)), (&parts.end, end)] {
            if let (Some(field), Some(stamp)) = (&line.field, stamp) {
                // What is being typed into it stays as it is.
                if local(&field.dateValue()).date() != stamp.date {
                    // At noon, no change of the clocks leads to another day.
                    field.setDateValue(&moment(stamp.date.and_time(NaiveTime::MIN) + TimeDelta::hours(12)));
                }
            }
        }

        if let Some(switch) = &parts.end.switch {
            state(switch, end.is_some());
        }
        if let Some(switch) = &parts.time.switch {
            state(switch, start.time.is_some());
        }
        for (line, stamp) in [(&parts.time, Some(start)), (&parts.until, end)] {
            if let (Some(field), Some(time)) = (&line.field, stamp.and_then(|stamp| stamp.time))
                && local(&field.dateValue()).time() != time
            {
                field.setDateValue(&moment(start.date.and_time(time)));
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

    /// Puts everything where it belongs, and says how high that is together.
    fn arrange(&self) -> f64 {
        let Some(parts) = self.ivars().parts.get() else {
            return 0.;
        };
        let range = self.range();
        let mut top = parts.date.place(MARGIN, 0., true);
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

    fn range(text: &str) -> DateRange {
        DateRange::parse(text).unwrap()
    }

    #[test]
    fn a_time_is_added_to_both_ends_and_taken_from_both() {
        for (plain, timed) in [
            ("2026-03-01", "2026-03-01T09:00"),
            ("2026-03-01/2026-03-04", "2026-03-01T09:00/2026-03-04T09:00"),
        ] {
            let with = time_toggled(range(plain));
            assert_eq!(with.to_string(), timed);
            assert_eq!(time_toggled(with).to_string(), plain);
        }
    }

    #[test]
    fn an_end_is_never_before_the_start() {
        let to = |text: &str, day: u32| {
            ended(range(text), NaiveDate::from_ymd_opt(2026, 3, day).unwrap()).to_string()
        };
        assert_eq!(to("2026-03-02/2026-03-04", 9), "2026-03-02/2026-03-09");
        assert_eq!(to("2026-03-02/2026-03-04", 1), "2026-03-02/2026-03-02");
        assert_eq!(to("2026-03-02T18:00/2026-03-04T09:00", 2), "2026-03-02T18:00/2026-03-02T18:00");
    }

    #[test]
    fn an_end_comes_a_day_later_and_goes_again() {
        let with = end_toggled(range("2026-03-31T18:00"));
        assert_eq!(with.to_string(), "2026-03-31T18:00/2026-04-01T18:00");
        assert_eq!(end_toggled(with).to_string(), "2026-03-31T18:00");
    }

    #[test]
    fn within_a_day_no_end_comes_before_its_start() {
        let day = range("2026-03-01T09:00/2026-03-01T10:00");
        let at = |hour| NaiveTime::from_hms_opt(hour, 0, 0).unwrap();
        for (hour, at_end, wanted) in [
            (12, false, "2026-03-01T12:00/2026-03-01T12:00"),
            (8, true, "2026-03-01T08:00/2026-03-01T08:00"),
            (11, true, "2026-03-01T09:00/2026-03-01T11:00"),
        ] {
            assert_eq!(timed(day, at(hour), at_end).to_string(), wanted);
        }
    }
}
