//! Drives the app from a script and has it take pictures of its own window, to check how it looks
//! and works. Only built with the `snapshot` feature.

use std::time::Duration;

use gpui::{
    AnyWindowHandle, App, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, PlatformInput, Point, ScrollDelta, ScrollWheelEvent, Window, point, px,
};
use objc2::AllocAnyThread;
use objc2::MainThreadMarker;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSApplication, NSBitmapImageFileType, NSBitmapImageRep, NSEvent, NSEventModifierFlags,
    NSEventType, NSSegmentedControl, NSSplitViewController,
};
use objc2_foundation::{NSArray, NSDictionary, NSPoint, NSRect, NSSize, NSString};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGWindowListCreateImage(
        bounds: NSRect,
        options: u32,
        window: u32,
        image: u32,
    ) -> *mut objc2_core_graphics::CGImage;
}

fn take(window: &Window, path: &str) {
    let host = native_gpui::chrome_host(window);
    let Some(number) = host.window().map(|window| window.windowNumber()) else {
        return;
    };
    // An infinite origin asks for the window's own bounds.
    let bounds = NSRect::new(
        NSPoint::new(f64::INFINITY, f64::INFINITY),
        NSSize::new(0., 0.),
    );
    let image = unsafe { CGWindowListCreateImage(bounds, 1 << 3, number as u32, 1) };
    let Some(image) = (unsafe { image.as_ref() }) else {
        eprintln!("no picture of the window");
        return;
    };
    let bitmap = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), image);
    let png: Option<Retained<_>> = unsafe {
        bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    };
    if let Some(png) = png {
        png.writeToFile_atomically(&NSString::from_str(path), true);
        eprintln!("wrote {path}");
    }
}

fn place(x: &str, y: &str) -> Point<Pixels> {
    point(
        px(x.parse().unwrap_or_default()),
        px(y.parse().unwrap_or_default()),
    )
}

fn press(at: Point<Pixels>, count: usize, shift: bool, window: &mut Window, cx: &mut App) {
    let modifiers = Modifiers {
        shift,
        ..Modifiers::default()
    };
    window.dispatch_event(
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers,
            click_count: count,
            first_mouse: false,
        }),
        cx,
    );
}

fn hover(at: Point<Pixels>, held: bool, window: &mut Window, cx: &mut App) {
    window.dispatch_event(
        PlatformInput::MouseMove(MouseMoveEvent {
            position: at,
            pressed_button: held.then_some(MouseButton::Left),
            modifiers: Modifiers::default(),
        }),
        cx,
    );
}

fn release(at: Point<Pixels>, count: usize, window: &mut Window, cx: &mut App) {
    window.dispatch_event(
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count: count,
        }),
        cx,
    );
}

/// Presses keys a moment from now, by when a menu opened by the next step is waiting for them.
fn menu_keys(keys: Vec<String>) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(1500));
        for key in keys {
            let (code, letter) = match key.as_str() {
                "down" => (125, "\u{f701}"),
                "up" => (126, "\u{f700}"),
                "right" => (124, "\u{f703}"),
                "return" => (36, "\r"),
                _ => (53, "\u{1b}"),
            };
            for kind in [NSEventType::KeyDown, NSEventType::KeyUp] {
                let letter = NSString::from_str(letter);
                let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                    kind,
                    NSPoint::new(0., 0.),
                    NSEventModifierFlags::empty(),
                    0.,
                    0,
                    None,
                    &letter,
                    &letter,
                    false,
                    code,
                );
                if let Some(event) = event {
                    // Posting is the one thing AppKit allows from any thread.
                    let app = unsafe {
                        NSApplication::sharedApplication(MainThreadMarker::new_unchecked())
                    };
                    app.postEvent_atStart(&event, false);
                }
            }
            std::thread::sleep(Duration::from_millis(300));
        }
    });
}

/// Gives a mouse event to the AppKit view that is there, for what GPUI does not draw, such as the
/// toolbar. Goes around the window, which would take the first click only to become active.
fn native(kind: NSEventType, at: Point<Pixels>, window: &Window) {
    let host = native_gpui::chrome_host(window);
    let Some(own) = host.window() else {
        return;
    };
    let place = NSPoint::new(at.x.into(), own.frame().size.height - f64::from(at.y));
    let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        kind,
        place,
        NSEventModifierFlags::empty(),
        0.,
        own.windowNumber(),
        None,
        0,
        1,
        1.,
    );
    let frame = own
        .contentView()
        .and_then(|content| unsafe { content.superview() });
    let hit = frame.and_then(|frame| frame.hitTest(place));
    let (Some(event), Some(hit)) = (event, hit) else {
        return eprintln!("nothing is there");
    };
    eprintln!("{kind:?} for {}", hit.class().name().to_string_lossy());
    // GPUI has its own steps, and is not to be called while it runs this one.
    if hit.class().name().to_string_lossy().starts_with("GPUI") {
        return;
    }
    match kind {
        NSEventType::LeftMouseDown => hit.mouseDown(&event),
        NSEventType::LeftMouseDragged => hit.mouseDragged(&event),
        NSEventType::LeftMouseUp => hit.mouseUp(&event),
        _ => hit.mouseMoved(&event),
    }
}

fn step(line: &str, window: &mut Window, cx: &mut App) {
    let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
    let parts: Vec<&str> = rest.split_whitespace().collect();
    match (word, parts.as_slice()) {
        ("snap", [path]) => take(window, path),
        ("key", keys) => {
            for key in keys {
                match Keystroke::parse(key) {
                    Ok(key) => drop(window.dispatch_keystroke(key, cx)),
                    Err(error) => eprintln!("{error}"),
                }
            }
        }
        ("type", _) => {
            for c in rest.chars() {
                let key = Keystroke {
                    key: if c == ' ' {
                        "space".into()
                    } else {
                        c.to_string()
                    },
                    key_char: Some(c.to_string()),
                    ..Keystroke::default()
                };
                window.dispatch_keystroke(key, cx);
            }
        }
        ("click" | "double" | "shift-click", [x, y]) => {
            let at = place(x, y);
            let count = if word == "double" { 2 } else { 1 };
            hover(at, false, window, cx);
            press(at, count, word == "shift-click", window, cx);
            release(at, count, window, cx);
        }
        ("right-click", [x, y]) => {
            hover(place(x, y), false, window, cx);
            window.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Right,
                    position: place(x, y),
                    modifiers: Modifiers::default(),
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
        }
        ("hover", [x, y]) => hover(place(x, y), false, window, cx),
        ("press", [x, y]) => {
            hover(place(x, y), false, window, cx);
            press(place(x, y), 1, false, window, cx);
        }
        ("drag", [x, y]) => hover(place(x, y), true, window, cx),
        ("release", [x, y]) => release(place(x, y), 1, window, cx),
        ("scroll" | "swipe", [x, y, by]) => {
            let by = place(by, by);
            window.dispatch_event(
                PlatformInput::ScrollWheel(ScrollWheelEvent {
                    position: place(x, y),
                    // A swipe goes sideways.
                    delta: ScrollDelta::Pixels(if word == "swipe" {
                        point(by.x, px(0.))
                    } else {
                        point(px(0.), by.y)
                    }),
                    ..ScrollWheelEvent::default()
                }),
                cx,
            );
        }
        ("tap", [x, y]) => {
            native(NSEventType::LeftMouseDown, place(x, y), window);
            native(NSEventType::LeftMouseUp, place(x, y), window);
        }
        ("grab", [x, y]) => native(NSEventType::LeftMouseDown, place(x, y), window),
        ("pull", [x, y]) => native(NSEventType::LeftMouseDragged, place(x, y), window),
        ("drop", [x, y]) => native(NSEventType::LeftMouseUp, place(x, y), window),
        ("over", [x, y]) => native(NSEventType::MouseMoved, place(x, y), window),
        ("size", [width, height]) => {
            let at = place(width, height);
            window.resize(gpui::size(at.x, at.y));
        }
        ("sidebar", _) => {
            let host = native_gpui::chrome_host(window);
            let split = host.window().and_then(|own| own.contentViewController());
            let split = split.and_then(|split| split.downcast::<NSSplitViewController>().ok());
            if let Some(split) = split {
                unsafe { split.toggleSidebar(None) };
            }
        }
        // Such a control follows the real mouse, so a click cannot be made up for it.
        ("segment", [id, index]) => {
            let view = native_gpui::toolbar_item_view(window, id);
            let control = view.and_then(|view| view.downcast::<NSSegmentedControl>().ok());
            // Pressed as VoiceOver does it.
            let segments = control
                .as_ref()
                .and_then(|control| control.cell())
                .and_then(|cell| {
                    let segments: Option<Retained<NSArray<AnyObject>>> =
                        unsafe { msg_send![&cell, accessibilityChildren] };
                    segments
                });
            let index = index.parse().unwrap_or_default();
            let segment = segments
                .filter(|all| index < all.count())
                .map(|all| all.objectAtIndex(index));
            match segment {
                Some(segment) => {
                    let done: bool = unsafe { msg_send![&segment, accessibilityPerformPress] };
                    let selected = control.map(|control| control.selectedSegment());
                    eprintln!("pressed {index}: {done}, selected after {selected:?}");
                }
                None => eprintln!("there is no segment {index}"),
            }
        }
        ("toolbar", _) => eprintln!("{}", native_gpui::toolbar_description(window)),
        ("menu", keys) => menu_keys(keys.iter().map(|key| (*key).to_owned()).collect()),
        ("do", [name]) => match cx.build_action(name, None) {
            Ok(action) => window.dispatch_action(action, cx),
            Err(error) => eprintln!("{error}"),
        },
        ("light" | "dark", _) => {
            let name = if word == "light" {
                "NSAppearanceNameAqua"
            } else {
                "NSAppearanceNameDarkAqua"
            };
            let look = objc2_app_kit::NSAppearance::appearanceNamed(&NSString::from_str(name));
            if let Some(main) = MainThreadMarker::new() {
                NSApplication::sharedApplication(main).setAppearance(look.as_deref());
            }
        }
        ("quit", _) => cx.quit(),
        _ => eprintln!("what is `{line}`?"),
    }
}

/// Runs the script that `QUIRE_SCRIPT` names, one line at a time.
pub fn run(window: AnyWindowHandle, cx: &mut App) {
    let Some(script) = std::env::var_os("QUIRE_SCRIPT") else {
        return;
    };
    let script = std::fs::read_to_string(script).unwrap_or_default();
    cx.spawn(async move |cx| {
        let wait =
            |cx: &gpui::AsyncApp, ms| cx.background_executor().timer(Duration::from_millis(ms));
        wait(cx, 1500).await;
        for line in script.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(ms) = line.strip_prefix("wait ") {
                wait(cx, ms.parse().unwrap_or(500)).await;
                continue;
            }
            window
                .update(cx, |_, window, cx| step(line, window, cx))
                .ok();
            wait(cx, 90).await;
        }
    })
    .detach();
}
