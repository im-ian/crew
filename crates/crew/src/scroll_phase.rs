//! Tell the window when fingers land on a trackpad and lift (macOS).
//!
//! A page only hears `wheel`, which does not say either, and keeps coming
//! while the scroll coasts. AppKit's scroll events do: `phase` follows the
//! fingers and `momentumPhase` the coasting. The webview's `scrollWheel:`
//! reads the two, hands the event on untouched, and tells that webview's page
//! only when one of them turns. A mouse wheel has neither, so it says nothing.

/// Whether a webview reports them. False everywhere but a hooked macOS window.
pub fn hooked() -> bool {
    #[cfg(target_os = "macos")]
    return mac::hooked();
    #[cfg(not(target_os = "macos"))]
    false
}

#[cfg(target_os = "macos")]
pub use mac::install;

/// `NSEventPhase` bits.
#[cfg(any(target_os = "macos", test))]
mod phase {
    pub const BEGAN: usize = 1;
    pub const ENDED: usize = 8;
    pub const CANCELLED: usize = 16;
}

/// What the page is told about one scroll event, and whether before the webview
/// handles it: a start goes ahead of its own `wheel`, an end after the last.
#[cfg(any(target_os = "macos", test))]
fn notice(fingers: usize, coasting: usize) -> Option<(&'static str, bool)> {
    use phase::{BEGAN, CANCELLED, ENDED};
    match (fingers, coasting) {
        (BEGAN, _) => Some(("begin", true)),
        (ENDED, _) => Some(("end", false)),
        (CANCELLED, _) => Some(("cancel", false)),
        (_, BEGAN) => Some(("momentum-begin", true)),
        (_, ENDED | CANCELLED) => Some(("momentum-end", false)),
        _ => None,
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, OnceLock};

    use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
    use objc2::{msg_send, sel};

    type Say = Box<dyn Fn(&'static str) + Send>;

    /// The views that report, and how each tells its own page.
    static VIEWS: Mutex<Vec<(usize, Say)>> = Mutex::new(Vec::new());
    /// The `scrollWheel:` each hooked class had.
    static ORIGINALS: OnceLock<Mutex<Vec<(usize, Imp)>>> = OnceLock::new();
    static HOOKED: AtomicBool = AtomicBool::new(false);

    pub fn hooked() -> bool {
        HOOKED.load(Ordering::Relaxed)
    }

    /// Hook the main window's webview. A failure leaves the app as it was.
    pub fn install(app: &tauri::App) {
        use tauri::Manager;
        let Some(window) = app.get_webview_window("main") else {
            return;
        };
        let page = window.clone();
        let hooked = window.with_webview(move |webview| {
            let say: Say = Box::new(move |notice| {
                let _ = page.eval(format!(
                    "window.dispatchEvent(new CustomEvent('crew-scroll-phase',{{detail:'{notice}'}}))"
                ));
            });
            if let Err(err) = unsafe { watch(webview.inner().cast(), say) } {
                eprintln!("crew: {err}");
            }
        });
        if let Err(err) = hooked {
            eprintln!("crew: scroll phases: {err}");
        }
    }

    /// Report `view`'s scroll phases through `say`.
    ///
    /// # Safety
    /// `view` is a live object whose class answers `scrollWheel:`.
    unsafe fn watch(view: *mut AnyObject, say: Say) -> Result<(), String> {
        let Some(object) = (unsafe { view.as_ref() }) else {
            return Err("scroll phases: there is no webview".into());
        };
        unsafe { hook(object.class())? };
        if let Ok(mut views) = VIEWS.lock() {
            views.push((view as usize, say));
        }
        HOOKED.store(true, Ordering::Relaxed);
        Ok(())
    }

    fn originals() -> &'static Mutex<Vec<(usize, Imp)>> {
        ORIGINALS.get_or_init(|| Mutex::new(Vec::new()))
    }

    /// Put ours on `class`, keeping what it did to call it each time.
    unsafe fn hook(class: &AnyClass) -> Result<(), String> {
        let sel = sel!(scrollWheel:);
        let key = std::ptr::from_ref(class) as usize;
        let mut originals = originals().lock().map_err(|_| "scroll phases: lock".to_string())?;
        if originals.iter().any(|(hooked, _)| *hooked == key) {
            return Ok(());
        }
        let our: Imp = unsafe {
            std::mem::transmute::<unsafe extern "C-unwind" fn(*mut c_void, Sel, *mut c_void), Imp>(scroll_wheel)
        };
        // A method the class defines itself is swapped; an inherited one is
        // left to its owner, and this class alone gets an override.
        if let Some(method) = class.instance_methods().iter().find(|method| method.name() == sel) {
            originals.push((key, method.implementation()));
            unsafe { method.set_implementation(our) };
            return Ok(());
        }
        let Some(inherited) = class.instance_method(sel) else {
            return Err("scroll phases: the webview has no scrollWheel:".into());
        };
        originals.push((key, inherited.implementation()));
        let added = unsafe {
            objc2::ffi::class_addMethod(std::ptr::from_ref(class).cast_mut(), sel, our, c"v@:@".as_ptr())
        };
        if added.as_bool() {
            Ok(())
        } else {
            originals.pop();
            Err("scroll phases: could not override scrollWheel:".into())
        }
    }

    /// The hooked implementation behind `class`, or behind the class it was
    /// made from (AppKit may swap a view's class for a subclass of it).
    fn original(mut class: Option<&AnyClass>) -> Option<Imp> {
        let originals = originals().lock().ok()?;
        while let Some(at) = class {
            let key = std::ptr::from_ref(at) as usize;
            if let Some((_, imp)) = originals.iter().find(|(hooked, _)| *hooked == key) {
                return Some(*imp);
            }
            class = at.superclass();
        }
        None
    }

    fn tell(view: usize, notice: &'static str) {
        if let Ok(views) = VIEWS.lock() {
            for (_, say) in views.iter().filter(|(of, _)| *of == view) {
                say(notice);
            }
        }
    }

    unsafe extern "C-unwind" fn scroll_wheel(this: *mut c_void, cmd: Sel, event: *mut c_void) {
        let said = (unsafe { event.cast::<AnyObject>().as_ref() }).and_then(|event| {
            let fingers: usize = unsafe { msg_send![event, phase] };
            let coasting: usize = unsafe { msg_send![event, momentumPhase] };
            super::notice(fingers, coasting)
        });
        if let Some((notice, true)) = said {
            tell(this as usize, notice);
        }
        let class = (unsafe { this.cast::<AnyObject>().as_ref() }).map(AnyObject::class);
        if let Some(original) = original(class) {
            let call: unsafe extern "C-unwind" fn(*mut c_void, Sel, *mut c_void) =
                unsafe { std::mem::transmute(original) };
            unsafe { call(this, cmd, event) };
        }
        if let Some((notice, false)) = said {
            tell(this as usize, notice);
        }
    }

    #[cfg(test)]
    mod tests {
        use std::sync::Arc;

        use objc2::rc::Retained;
        use objc2::runtime::{ClassBuilder, NSObject};
        use objc2::ClassType;

        use super::*;

        /// What the classes under test saw: each event the original got.
        static HANDED_ON: Mutex<Vec<usize>> = Mutex::new(Vec::new());
        /// The phases the stand-in event answers.
        static PHASES: Mutex<(usize, usize)> = Mutex::new((0, 0));

        extern "C-unwind" fn base_scroll(_: &AnyObject, _: Sel, event: *mut AnyObject) {
            HANDED_ON.lock().unwrap().push(event as usize);
        }
        extern "C-unwind" fn event_phase(_: &AnyObject, _: Sel) -> usize {
            PHASES.lock().unwrap().0
        }
        extern "C-unwind" fn event_momentum(_: &AnyObject, _: Sel) -> usize {
            PHASES.lock().unwrap().1
        }

        fn new_of(class: &AnyClass) -> Retained<AnyObject> {
            unsafe { msg_send![class, new] }
        }

        /// A view that inherits `scrollWheel:`, as the webview does, and an
        /// event that answers the two phases. No AppKit window is made.
        #[test]
        fn a_hooked_view_hands_every_event_on_and_says_only_the_turns() {
            let mut base = ClassBuilder::new(c"CrewScrollBase", NSObject::class()).unwrap();
            unsafe { base.add_method(sel!(scrollWheel:), base_scroll as extern "C-unwind" fn(_, _, _)) };
            let base = base.register();
            let view_class = ClassBuilder::new(c"CrewScrollView", base).unwrap().register();
            let mut event = ClassBuilder::new(c"CrewScrollEvent", NSObject::class()).unwrap();
            unsafe {
                event.add_method(sel!(phase), event_phase as extern "C-unwind" fn(_, _) -> _);
                event.add_method(sel!(momentumPhase), event_momentum as extern "C-unwind" fn(_, _) -> _);
            }
            let event = new_of(event.register());
            let view = new_of(view_class);
            let other = new_of(view_class);

            let heard = Arc::new(Mutex::new(Vec::new()));
            let into = heard.clone();
            let ptr = Retained::as_ptr(&view).cast_mut();
            unsafe { watch(ptr, Box::new(move |notice| into.lock().unwrap().push(notice))) }.unwrap();
            assert!(hooked());
            // Hooking the class again keeps the one original.
            unsafe { hook(view_class) }.unwrap();

            let scroll = |view: &AnyObject, fingers, coasting| {
                *PHASES.lock().unwrap() = (fingers, coasting);
                let _: () = unsafe { msg_send![view, scrollWheel: &*event] };
            };
            // Began, changed, changed, ended, then coasting; a mouse wheel last.
            for (fingers, coasting) in [(1, 0), (4, 0), (4, 0), (8, 0), (0, 1), (0, 4), (0, 8), (0, 0)] {
                scroll(&view, fingers, coasting);
            }
            // Another view of the same class has its own page: not told here.
            scroll(&other, 1, 0);

            assert_eq!(*heard.lock().unwrap(), ["begin", "end", "momentum-begin", "momentum-end"]);
            assert_eq!(HANDED_ON.lock().unwrap().len(), 9);
            assert!(HANDED_ON.lock().unwrap().iter().all(|seen| *seen == Retained::as_ptr(&event) as usize));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::notice;

    #[test]
    fn a_start_is_told_before_the_event_and_an_end_after() {
        assert_eq!(notice(1, 0), Some(("begin", true)));
        assert_eq!(notice(8, 0), Some(("end", false)));
        assert_eq!(notice(16, 0), Some(("cancel", false)));
        assert_eq!(notice(0, 1), Some(("momentum-begin", true)));
        assert_eq!(notice(0, 8), Some(("momentum-end", false)));
        assert_eq!(notice(0, 16), Some(("momentum-end", false)));
        // Moving, resting, fingers that may scroll, a mouse wheel.
        for quiet in [(4, 0), (2, 0), (32, 0), (0, 4), (0, 0)] {
            assert_eq!(notice(quiet.0, quiet.1), None, "{quiet:?}");
        }
    }
}
