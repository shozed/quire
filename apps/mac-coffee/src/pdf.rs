//! A page as a PDF, set from its HTML by WebKit.
//!
//! This follows `apps/mac/src/pdf.rs`, which waits in the way of GPUI.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use coffee::{Cx, Entity, Timer};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, ProtocolObject};
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSApplication, NSPaperOrientation, NSPrintInfo,
    NSPrintJobSavingURL, NSPrintOperation, NSPrintSaveJob,
};
use objc2_core_foundation::{CGPoint, CGRect};
use objc2_foundation::{NSCopying, NSObject, NSObjectProtocol, NSString, NSURL};
use objc2_web_kit::{WKWebView, WKWebViewConfiguration};

use crate::sheet::Sheet;

/// Around the text, in points.
const MARGIN: f64 = 54.;
/// Pictures from elsewhere may never come.
const PATIENCE: Duration = Duration::from_secs(30);
const PAUSE: Duration = Duration::from_millis(30);

type Then = Box<dyn FnOnce(Result<(), String>, &mut Cx)>;

define_class!(
    /// Hears that a print is over, on whichever thread AppKit says so. It holds the number of the print.
    // SAFETY: `NSObject` asks nothing of those that build on it, and this does not implement `Drop`.
    #[unsafe(super(NSObject))]
    #[ivars = u64]
    struct Printed;

    unsafe impl NSObjectProtocol for Printed {}

    impl Printed {
        #[unsafe(method(printed:success:context:))]
        fn printed(&self, _: &NSPrintOperation, success: Bool, _: *mut std::ffi::c_void) {
            finish(*self.ivars(), success.as_bool());
        }
    }
);

impl Printed {
    fn new(number: u64) -> Retained<Self> {
        let this = Self::alloc().set_ivars(number);
        // SAFETY: this is what `NSObject` starts with.
        unsafe { msg_send![super(this), init] }
    }
}

/// One that is being made. It is there until it is done.
struct Print {
    /// Which one it is, for the thread that says it is done.
    number: u64,
    web: Retained<WKWebView>,
    info: Retained<NSPrintInfo>,
    sheet: CGRect,
    to: PathBuf,
    begun: Instant,
    clock: Option<Timer>,
    /// What has to be there while it prints.
    held: Option<(Retained<NSPrintOperation>, Retained<Printed>)>,
    then: Option<Then>,
}

thread_local! {
    /// So that it is not let go of while WebKit is at it.
    static GOING: RefCell<Vec<(u64, Entity<Print>)>> = const { RefCell::new(Vec::new()) };
    static MADE: Cell<u64> = const { Cell::new(0) };
}

/// Writes HTML to a PDF file, and says how that went.
pub fn write(html: &str, on: Sheet, to: PathBuf, cx: &mut Cx, then: impl FnOnce(Result<(), String>, &mut Cx) + 'static) {
    let Some(main) = MainThreadMarker::new() else {
        return then(Err("this is not the main thread".into()), cx);
    };
    let info = NSPrintInfo::sharedPrintInfo().copy();
    info.setPaperSize(on.paper().size());
    info.setOrientation(match on.landscape {
        true => NSPaperOrientation::Landscape,
        false => NSPaperOrientation::Portrait,
    });
    info.setTopMargin(MARGIN);
    info.setBottomMargin(MARGIN);
    info.setLeftMargin(MARGIN);
    info.setRightMargin(MARGIN);
    info.setHorizontallyCentered(false);
    info.setVerticallyCentered(false);
    // SAFETY: these are constants, and the key is one for an address.
    unsafe {
        info.setJobDisposition(NSPrintSaveJob);
        let url = NSURL::fileURLWithPath(&NSString::from_str(&to.to_string_lossy()));
        let key = ProtocolObject::<dyn NSCopying>::from_ref(NSPrintJobSavingURL);
        let _: () = msg_send![&info.dictionary(), setObject: &*url, forKey: key];
    }
    let sheet = CGRect::new(CGPoint::ZERO, info.paperSize());
    // SAFETY: all of this is on the main thread.
    let web = unsafe {
        let configuration = WKWebViewConfiguration::new(main);
        configuration.defaultWebpagePreferences().setAllowsContentJavaScript(false);
        WKWebView::initWithFrame_configuration(WKWebView::alloc(main), sheet, &configuration)
    };
    // Paper is white, also at night.
    web.setAppearance(NSAppearance::appearanceNamed(unsafe { NSAppearanceNameAqua }).as_deref());
    unsafe { web.loadHTMLString_baseURL(&NSString::from_str(html), None) };
    let number = MADE.replace(MADE.get() + 1);
    let print = cx.new(Print {
        number,
        web,
        info,
        sheet,
        to,
        begun: Instant::now(),
        clock: None,
        held: None,
        then: Some(Box::new(then)),
    });
    GOING.with_borrow_mut(|going| going.push((number, print)));
    let clock = cx.every(PAUSE, &print, |this: &mut Print, _| this.look());
    print.update(cx, |this, _| this.clock = Some(clock));
}

impl Print {
    fn look(&mut self) {
        if unsafe { self.web.isLoading() } {
            if self.begun.elapsed() < PATIENCE {
                return;
            }
            unsafe { self.web.stopLoading() };
        }
        self.clock = None;
        self.print();
    }

    fn print(&mut self) {
        let number = self.number;
        let Some(main) = MainThreadMarker::new() else {
            return;
        };
        let app = NSApplication::sharedApplication(main);
        let window = app.mainWindow().or_else(|| app.keyWindow()).or_else(|| app.windows().firstObject());
        let Some(window) = window else {
            return finish(number, false);
        };
        let printed = Printed::new(number);
        let operation = unsafe { self.web.printOperationWithPrintInfo(&self.info) };
        operation.setShowsPrintPanel(false);
        operation.setShowsProgressPanel(false);
        // Without a size of its own, the view that prints makes empty sheets.
        if let Some(view) = operation.view() {
            view.setFrame(self.sheet);
        }
        let target: &AnyObject = &printed;
        // WebKit draws in another process, and so cannot be waited for by `runOperation`.
        // SAFETY: the method takes what the documentation says it is called with.
        unsafe {
            operation.runOperationModalForWindow_delegate_didRunSelector_contextInfo(
                &window,
                Some(target),
                Some(sel!(printed:success:context:)),
                std::ptr::null_mut(),
            );
        }
        self.held = Some((operation, printed));
    }
}

/// AppKit says so on a thread of its own, so that only a number can come along.
fn finish(number: u64, success: bool) {
    coffee::post(move |cx| {
        let print = GOING.with_borrow_mut(|going| {
            let at = going.iter().position(|(other, _)| *other == number)?;
            Some(going.remove(at).1)
        });
        let Some(print) = print else {
            return;
        };
        let (then, there) = print.update(cx, |this, _| (this.then.take(), this.to.exists()));
        cx.release(print);
        if let Some(then) = then {
            then(if success && there { Ok(()) } else { Err("the PDF could not be written".into()) }, cx);
        }
    });
}
