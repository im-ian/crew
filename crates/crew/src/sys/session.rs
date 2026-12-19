//! The end of the user's Windows session: signing out, restarting, shutting
//! down.
//!
//! A process that has loaded user32 (the Tauri binary the daemon runs from
//! has) is not sent the console's CTRL_LOGOFF and CTRL_SHUTDOWN events.
//! Windows tells it through its top-level windows instead, with
//! `WM_QUERYENDSESSION` and then `WM_ENDSESSION`, and ends the process once
//! the window has answered the second. So the daemon keeps one window that
//! is never shown. A message-only window (`HWND_MESSAGE`) would not do: it
//! is not sent broadcasts, and these are broadcasts. It is a tool window,
//! so even shown it would be in neither the taskbar nor Alt+Tab; it never is.
//!
//! Without it the daemon was ended mid-run at every sign-out: no last save
//! of the chats, no bot stopped, and `crew.pid` left behind.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use tokio::sync::Notify;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, RegisterClassW, TranslateMessage, MSG,
    WM_ENDSESSION, WM_QUERYENDSESSION, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};

/// The longest the window holds the end of the session while the daemon
/// winds down. The process ending is what usually ends the wait; past this,
/// Windows ends it as it is.
const ENDING_WAIT: Duration = Duration::from_secs(20);

/// Notified once when the session ends.
fn ending() -> &'static Notify {
    static ENDING: OnceLock<Notify> = OnceLock::new();
    ENDING.get_or_init(Notify::new)
}

/// The daemon has finished winding down.
static DONE: AtomicBool = AtomicBool::new(false);

/// The window, once it is made. For tests.
static WINDOW: AtomicUsize = AtomicUsize::new(0);

/// Notified when the session ends. The first call makes the window, on a
/// thread of its own that answers its messages.
pub fn listen() -> &'static Notify {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        let made = std::thread::Builder::new().name("crew-session-end".into()).spawn(run);
        if let Err(err) = made {
            eprintln!("[crew] could not listen for the end of the session: {err}");
        }
    });
    ending()
}

/// The daemon has wound down: the window lets the session end now.
pub fn finished() {
    DONE.store(true, Ordering::SeqCst);
}

fn run() {
    let class: Vec<u16> = "CrewSessionEnd\0".encode_utf16().collect();
    // SAFETY: the class name lives as long as this thread, which owns the
    // window and answers its messages until the process ends.
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        if RegisterClassW(&wc) == 0 {
            eprintln!("[crew] could not listen for the end of the session: {}", std::io::Error::last_os_error());
            return;
        }
        // Not WS_VISIBLE, and never shown.
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class.as_ptr(),
            class.as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        );
        if window.is_null() {
            eprintln!("[crew] could not listen for the end of the session: {}", std::io::Error::last_os_error());
            return;
        }
        WINDOW.store(window as usize, Ordering::SeqCst);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe extern "system" fn window_proc(window: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        // The session may end: nothing here holds it.
        WM_QUERYENDSESSION => 1,
        // It ends (`wparam` 0: it was called off). Windows ends the process
        // once this returns, so it waits while the daemon saves and stops
        // its bots, as it does on SIGTERM.
        WM_ENDSESSION => {
            if wparam != 0 {
                ending().notify_one();
                let until = Instant::now() + ENDING_WAIT;
                while !DONE.load(Ordering::SeqCst) && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
            0
        }
        // SAFETY: the arguments are the ones Windows passed in.
        _ => unsafe { DefWindowProcW(window, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, IsWindowVisible, PostMessageW, SendMessageW, GWL_EXSTYLE, WS_EX_APPWINDOW,
    };

    /// The window is never shown, and stays out of the taskbar and Alt+Tab.
    /// It lets the session end, says nothing when the end is called off,
    /// and says it once the session ends.
    #[test]
    fn the_end_of_the_session_is_heard_and_nothing_is_shown() {
        let ending = listen();
        let until = Instant::now() + Duration::from_secs(10);
        while WINDOW.load(Ordering::SeqCst) == 0 {
            assert!(Instant::now() < until, "no window was made");
            std::thread::sleep(Duration::from_millis(20));
        }
        let window = WINDOW.load(Ordering::SeqCst) as HWND;
        let rt = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
        // SAFETY: the window is alive; its thread answers these.
        unsafe {
            assert_eq!(IsWindowVisible(window), 0, "the window is shown");
            let ex = GetWindowLongPtrW(window, GWL_EXSTYLE) as u32;
            assert_ne!(ex & WS_EX_TOOLWINDOW, 0, "not a tool window: it would be in Alt+Tab");
            assert_eq!(ex & WS_EX_APPWINDOW, 0, "an app window is in the taskbar");
            assert_eq!(SendMessageW(window, WM_QUERYENDSESSION, 0, 0), 1, "it held the session");
            SendMessageW(window, WM_ENDSESSION, 0, 0);
        }
        let called_off = rt.block_on(async { tokio::time::timeout(Duration::from_millis(300), ending.notified()).await });
        assert!(called_off.is_err(), "an end called off was taken for the end");
        // SAFETY: as above. Posted: the window holds the end until `finished`.
        unsafe {
            assert_ne!(PostMessageW(window, WM_ENDSESSION, 1, 0), 0);
        }
        let ended = rt.block_on(async { tokio::time::timeout(Duration::from_secs(10), ending.notified()).await });
        assert!(ended.is_ok(), "the end of the session was not heard");
        finished();
    }
}
