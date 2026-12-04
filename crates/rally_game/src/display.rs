//! PC window modes: a window, windowed fullscreen (a borderless window covering the monitor the
//! game is on: instant Alt+Tab, overlays and other windows behave) and fullscreen (macroquad's).
//! Phones are always fullscreen and never get here.
//!
//! On Windows the borderless mode is done here with winapi (miniquad's fullscreen always covers
//! the primary monitor and doesn't remember the window). Elsewhere it falls back to macroquad's
//! fullscreen. Switching modes takes a few frames: macroquad applies its fullscreen requests in
//! its event loop, so we leave one mode, wait, then enter the next.
//!
//! F11 or Alt+Enter toggles between a window and windowed fullscreen (and saves the choice).
use macroquad::prelude::*;
use std::cell::Cell;

pub const WINDOW: usize = 0;
pub const BORDERLESS: usize = 1;
pub const FULLSCREEN: usize = 2;
pub const NAMES: [&str; 3] = ["Window", "Windowed fullscreen", "Fullscreen"];

#[derive(Clone, Copy)]
struct State {
    /// The mode the window is in now
    current: usize,
    /// The mode asked for, if it isn't the current one yet
    target: Option<usize>,
    /// Frames to wait before the next step (macroquad applying a change)
    wait: u32,
}

thread_local! {
    static STATE: Cell<State> = const { Cell::new(State { current: WINDOW, target: None, wait: 0 }) };
}

/// At startup: the window was created in `mode` (fullscreen) or as a window
pub fn start(mode: usize) {
    if crate::platform::MOBILE {
        return;
    }
    let current = if mode == FULLSCREEN { FULLSCREEN } else { WINDOW };
    // give the window a couple of frames to appear before restyling it
    STATE.with(|s| s.set(State { current, target: (mode != current).then_some(mode), wait: 2 }));
}

/// Switch to `mode` (applied over the next frames)
pub fn request(mode: usize) {
    if crate::platform::MOBILE {
        return;
    }
    STATE.with(|s| {
        let mut st = s.get();
        st.target = (mode != st.current || st.target.is_some()).then_some(mode.min(NAMES.len() - 1));
        s.set(st);
    });
}

/// Every frame: the hotkey, and the next step of a mode change
pub fn frame() {
    if crate::platform::MOBILE {
        return;
    }
    let alt = is_key_down(KeyCode::LeftAlt) || is_key_down(KeyCode::RightAlt);
    if is_key_pressed(KeyCode::F11) || (alt && is_key_pressed(KeyCode::Enter)) {
        let now = STATE.with(|s| s.get().target.unwrap_or(s.get().current));
        let next = if now == WINDOW { BORDERLESS } else { WINDOW };
        crate::settings::update(|s| s.display = next);
        crate::settings::save();
        request(next);
    }
    STATE.with(|s| {
        let mut st = s.get();
        let Some(target) = st.target else { return };
        if st.wait > 0 {
            st.wait -= 1;
            s.set(st);
            return;
        }
        if target == st.current {
            st.target = None;
        } else if st.current == FULLSCREEN {
            // out of macroquad's fullscreen first, then (frames later) into the target
            set_fullscreen(false);
            st.current = WINDOW;
            st.wait = 4;
        } else if st.current == BORDERLESS {
            borderless(false);
            st.current = WINDOW;
            st.wait = 2;
        } else if target == FULLSCREEN {
            set_fullscreen(true);
            st.current = FULLSCREEN;
            st.target = None;
        } else {
            borderless(true);
            st.current = BORDERLESS;
            st.target = None;
        }
        s.set(st);
    });
}

#[cfg(windows)]
fn borderless(on: bool) {
    if on {
        if !win::enter() {
            set_fullscreen(true);
        }
    } else if !win::leave() {
        set_fullscreen(false);
    }
}

#[cfg(not(windows))]
fn borderless(on: bool) {
    set_fullscreen(on);
}

#[cfg(windows)]
mod win {
    use std::cell::Cell;
    use std::ptr::null_mut;
    use winapi::shared::minwindef::{BOOL, FALSE, LPARAM, TRUE};
    use winapi::shared::windef::HWND;
    use winapi::um::processthreadsapi::GetCurrentThreadId;
    use winapi::um::winuser::*;

    thread_local! {
        /// The window's style and placement before going borderless
        static SAVED: Cell<Option<(isize, WINDOWPLACEMENT)>> = const { Cell::new(None) };
    }

    /// The game's window (miniquad's, created on this thread)
    fn hwnd() -> Option<HWND> {
        unsafe extern "system" fn found(h: HWND, out: LPARAM) -> BOOL {
            let mut name = [0u16; 32];
            // SAFETY: `name` is a valid buffer of the length passed; `out` points at the HWND
            // in `hwnd()`, alive for the whole EnumThreadWindows call
            unsafe {
                let n = GetClassNameW(h, name.as_mut_ptr(), name.len() as i32).max(0) as usize;
                if String::from_utf16_lossy(&name[..n]) == "MINIQUADAPP" {
                    *(out as *mut HWND) = h;
                    return FALSE;
                }
            }
            TRUE
        }
        let mut h: HWND = null_mut();
        unsafe {
            EnumThreadWindows(GetCurrentThreadId(), Some(found), &mut h as *mut HWND as LPARAM);
        }
        (!h.is_null()).then_some(h)
    }

    /// Borderless over the monitor the window is on
    pub fn enter() -> bool {
        let Some(h) = hwnd() else { return false };
        unsafe {
            let style = GetWindowLongPtrW(h, GWL_STYLE);
            let mut wp: WINDOWPLACEMENT = std::mem::zeroed();
            wp.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
            if GetWindowPlacement(h, &mut wp) == 0 {
                return false;
            }
            let mut mi: MONITORINFO = std::mem::zeroed();
            mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi) == 0 {
                return false;
            }
            SAVED.with(|s| s.set(Some((style, wp))));
            let popup = (style as u32 & !WS_OVERLAPPEDWINDOW) | WS_POPUP | WS_VISIBLE;
            SetWindowLongPtrW(h, GWL_STYLE, popup as isize);
            let r = mi.rcMonitor;
            SetWindowPos(h, HWND_TOP, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_FRAMECHANGED | SWP_NOOWNERZORDER | SWP_SHOWWINDOW);
        }
        true
    }

    /// Back to the window it was (size, position, maximised)
    pub fn leave() -> bool {
        let Some(h) = hwnd() else { return false };
        let Some((style, wp)) = SAVED.with(|s| s.take()) else { return false };
        unsafe {
            SetWindowLongPtrW(h, GWL_STYLE, style);
            SetWindowPlacement(h, &wp);
            SetWindowPos(h, null_mut(), 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_SHOWWINDOW);
        }
        true
    }
}
