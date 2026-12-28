//! Lepszy Alt+Tab: czytelny przełącznik okien dla Windows.
#![windows_subsystem = "windows"]

mod app;
mod hook;
mod icons;
mod layout;
mod render;
mod settings;
mod tray;
mod winlist;

use std::cell::RefCell;
use std::sync::OnceLock;
use std::sync::atomic::Ordering::SeqCst;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, PAINTSTRUCT};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::RemoteDesktop::{NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

use app::App;

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}
static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();

/// Wywołuje funkcję na aplikacji. Gdy jest już zajęta (Windows wywołał nas ponownie
/// w trakcie obsługi innego komunikatu), nic nie robi i zwraca None.
fn with_app<T>(f: impl FnOnce(&mut App) -> T) -> Option<T> {
    APP.with(|a| a.try_borrow_mut().ok()?.as_mut().map(f))
}

fn main() {
    if let Err(e) = run() {
        render::error_box(&format!("Nie udało się uruchomić programu.\n\n{e}"));
    }
}

fn run() -> windows::core::Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _mutex = CreateMutexW(None, false, w!("Local\\LepszyAltTab"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Ok(()); // już działa
        }
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let _ = TASKBAR_CREATED.set(tray::taskbar_created());

        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            lpszClassName: w!("LepszyAltTab"),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        RegisterClassW(&class);
        let panel = |name| {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP,
                class.lpszClassName,
                name,
                WS_POPUP,
                0,
                0,
                10,
                10,
                None,
                None,
                Some(instance),
                None,
            )
        };
        let window = panel(w!("Lepszy Alt+Tab"))?;
        let dock = panel(w!("Lepszy Alt+Tab: programy"))?;
        app::set_cloak(window, true);
        app::set_cloak(dock, true);

        let app = App::new(window, dock)?;
        let icon = app.tray_icon;
        APP.with(|a| *a.borrow_mut() = Some(app));

        SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT);
        let _ = WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION);
        if !hook::start(window) {
            render::error_box("Windows nie pozwolił przechwycić klawiatury.");
            return Ok(());
        }
        tray::add(window, icon, settings::first_run());

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            DispatchMessageW(&msg);
        }
        tray::remove(window);
        // Kartę graficzną zwalniamy sami: gdy robi to dopiero system przy wyjściu, program kończy się błędem.
        APP.with(|a| a.borrow_mut().take());
    }
    Ok(())
}

unsafe extern "system" fn on_foreground(_: HWINEVENTHOOK, _: u32, h: HWND, _: i32, _: i32, _: u32, _: u32) {
    with_app(|a| a.foreground_changed(h));
}

fn point(l: LPARAM) -> (i32, i32) {
    ((l.0 & 0xFFFF) as i16 as i32, ((l.0 >> 16) & 0xFFFF) as i16 as i32)
}

unsafe extern "system" fn wndproc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let (x, y) = point(l);
    let id = w.0 as u32;
    match msg {
        hook::MSG_START => {
            with_app(|a| a.start(id, l.0 & 1 != 0, l.0 & 2 != 0));
        }
        hook::MSG_KEY => {
            with_app(|a| a.key(id, (l.0 & 0xFF) as u16, l.0 & 0x100 != 0, l.0 & 0x200 != 0));
        }
        hook::MSG_COMMIT => {
            with_app(|a| a.commit(id));
        }
        icons::MSG_ICONS => {
            with_app(|a| a.icons_ready());
        }
        tray::MSG_TRAY => {
            if matches!(l.0 as u32, WM_RBUTTONUP | WM_LBUTTONUP) {
                // Menu działa we własnej pętli, więc aplikacja nie może być wtedy zajęta.
                if let Some(s) = with_app(|a| a.settings) {
                    let cmd = tray::menu(window, &s, hook::ENABLED.load(SeqCst));
                    if with_app(|a| a.command(cmd)) == Some(true) {
                        unsafe { PostQuitMessage(0) };
                    }
                }
            }
        }
        WM_TIMER => {
            with_app(|a| a.timer(w.0));
        }
        WM_PAINT => unsafe {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(window, &mut ps);
            let _ = EndPaint(window, &ps);
            with_app(|a| a.paint());
        },
        // Alt+F4 tuż po użyciu menu trafia do nas przypadkiem. Inne prośby o zamknięcie spełniamy.
        WM_CLOSE => unsafe {
            if GetForegroundWindow() != window {
                let _ = DestroyWindow(window);
            }
        },
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        WM_ERASEBKGND => return LRESULT(1),
        WM_DPICHANGED => {} // rozmiar ustawiamy sami przy każdym otwarciu
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            with_app(|a| a.mouse_move(window, x, y));
        }
        WM_LBUTTONDOWN | WM_MBUTTONDOWN => {
            with_app(|a| a.mouse_down(window, x, y));
        }
        WM_LBUTTONUP | WM_MBUTTONUP => {
            with_app(|a| a.mouse_up(window, x, y, msg == WM_MBUTTONUP));
        }
        WM_MOUSEWHEEL => {
            with_app(|a| a.wheel((w.0 >> 16) as i16 as i32));
        }
        WM_WTSSESSION_CHANGE => {
            with_app(|a| a.close());
            if matches!(w.0 as u32, WTS_SESSION_UNLOCK | WTS_CONSOLE_CONNECT | WTS_REMOTE_CONNECT) {
                hook::reinstall();
            }
        }
        m if TASKBAR_CREATED.get() == Some(&m) => {
            if let Some(icon) = with_app(|a| a.tray_icon) {
                tray::add(window, icon, false);
            }
        }
        _ => return unsafe { DefWindowProcW(window, msg, w, l) },
    }
    LRESULT(0)
}
