//! A page as a PDF, set from its HTML by WebKit.

use std::cell::Cell;
use std::path::Path;
use std::time::Duration;

use futures::channel::oneshot;
use gpui::AsyncApp;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSApplication,
    NSPaperOrientation, NSPrintInfo, NSPrintJobSavingURL, NSPrintOperation, NSPrintSaveJob,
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

struct Told {
    told: Cell<Option<oneshot::Sender<bool>>>,
}

define_class!(
    // SAFETY: `NSObject` asks nothing of those that build on it, and this does not implement `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Told]
    struct Printed;

    unsafe impl NSObjectProtocol for Printed {}

    impl Printed {
        #[unsafe(method(printed:success:context:))]
        fn printed(&self, _: &NSPrintOperation, success: Bool, _: *mut std::ffi::c_void) {
            if let Some(told) = self.ivars().told.take() {
                told.send(success.as_bool()).ok();
            }
        }
    }
);

impl Printed {
    fn new(told: oneshot::Sender<bool>, main: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(main).set_ivars(Told {
            told: Cell::new(Some(told)),
        });
        // SAFETY: this is what `NSObject` starts with.
        unsafe { msg_send![super(this), init] }
    }
}

/// Writes HTML to a PDF file. This takes a moment, in which the window cannot be used.
pub async fn write(html: &str, on: Sheet, to: &Path, cx: &AsyncApp) -> Result<(), String> {
    let main = MainThreadMarker::new().ok_or("this is not the main thread")?;
    let app = NSApplication::sharedApplication(main);
    let window = app
        .mainWindow()
        .or_else(|| app.keyWindow())
        .ok_or("there is no window")?;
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
        configuration
            .defaultWebpagePreferences()
            .setAllowsContentJavaScript(false);
        WKWebView::initWithFrame_configuration(WKWebView::alloc(main), sheet, &configuration)
    };
    // Paper is white, also at night.
    web.setAppearance(NSAppearance::appearanceNamed(unsafe { NSAppearanceNameAqua }).as_deref());
    unsafe { web.loadHTMLString_baseURL(&NSString::from_str(html), None) };
    let mut waited = Duration::ZERO;
    while unsafe { web.isLoading() } {
        if waited > PATIENCE {
            unsafe { web.stopLoading() };
            break;
        }
        cx.background_executor().timer(PAUSE).await;
        waited += PAUSE;
    }

    let (told, done) = oneshot::channel();
    let printed = Printed::new(told, main);
    let operation = unsafe { web.printOperationWithPrintInfo(&info) };
    operation.setShowsPrintPanel(false);
    operation.setShowsProgressPanel(false);
    // Without a size of its own, the view that prints makes empty sheets.
    if let Some(view) = operation.view() {
        view.setFrame(sheet);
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
    let success = done.await.unwrap_or(false);
    // They are needed up to here.
    drop((operation, web, printed));
    if success && to.exists() {
        Ok(())
    } else {
        Err("the PDF could not be written".into())
    }
}
