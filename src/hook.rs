//! Globalne przechwytywanie klawiatury.
//!
//! Działa we własnym wątku, żeby rysowanie nigdy nie spowalniało pisania. Każde
//! przytrzymanie Alt+Tab to osobna sesja z numerem (0 = brak sesji). O zdarzeniach
//! okno dowiaduje się przez komunikaty `MSG_*`.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::SeqCst};
use std::sync::mpsc;
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// wparam: id sesji, lparam: bit 0 = okna tego samego programu, bit 1 = wstecz
pub const MSG_START: u32 = WM_APP + 1;
/// wparam: id sesji, lparam: klawisz | Shift << 8 | powtórzenie << 9
pub const MSG_KEY: u32 = WM_APP + 2;
/// wparam: id sesji
pub const MSG_COMMIT: u32 = WM_APP + 3;
const MSG_REINSTALL: u32 = WM_APP + 9;

/// Znacznik zdarzeń klawiatury wysłanych przez nas samych.
const MARK: usize = 0x4C41_5431;

pub static ENABLED: AtomicBool = AtomicBool::new(true);
pub static SAME_APP: AtomicBool = AtomicBool::new(true);
static ACTIVE: AtomicU32 = AtomicU32::new(0);
static LAST_ID: AtomicU32 = AtomicU32::new(0);
static TARGET: AtomicIsize = AtomicIsize::new(0);
static THREAD: AtomicU32 = AtomicU32::new(0);

thread_local! {
    static MACHINE: RefCell<Machine> = RefCell::new(Machine::new());
}

#[derive(Debug, PartialEq, Clone, Copy)]
enum Out {
    Pass,
    Swallow,
    Start { same_app: bool },
    Key { repeat: bool },
    Commit,
}

struct Input {
    vk: u16,
    /// Czas zdarzenia w milisekundach.
    time: u32,
    down: bool,
    alt: bool,
    ctrl_or_win: bool,
    session: bool,
    enabled: bool,
    same_app: bool,
}

/// Decyduje, co zrobić z klawiszem. Bez wywołań systemowych, żeby dało się to testować.
struct Machine {
    /// Klawisze, których wciśnięcie zatrzymaliśmy (z czasem), więc puszczenie też musimy.
    swallowed: [Option<u32>; 256],
}

impl Machine {
    const fn new() -> Self {
        Self { swallowed: [None; 256] }
    }

    fn step(&mut self, i: &Input) -> Out {
        let slot = (i.vk & 0xFF) as usize;
        if !i.down {
            if i.session && is_alt(i.vk) {
                return Out::Commit;
            }
            return if self.swallowed[slot].take().is_some() { Out::Swallow } else { Out::Pass };
        }
        if i.session {
            if passes_through(i.vk) {
                return Out::Pass;
            }
            let repeat = self.still_held(i);
            self.swallowed[slot] = Some(i.time);
            return Out::Key { repeat };
        }
        let same_app = i.vk == VK_OEM_3.0;
        let combo = i.enabled && i.alt && !i.ctrl_or_win && (i.vk == VK_TAB.0 || (same_app && i.same_app));
        if self.still_held(i) {
            self.swallowed[slot] = Some(i.time);
            return Out::Swallow; // nadal trzymany po zakończonej sesji
        }
        if !combo {
            self.swallowed[slot] = None;
            return Out::Pass;
        }
        self.swallowed[slot] = Some(i.time);
        Out::Start { same_app }
    }

    /// Czy to powtórzenie od przytrzymania. Przy oknie administratora nie widzimy puszczenia
    /// klawisza, dlatego starsze wciśnięcie (dłuższe niż największe opóźnienie powtarzania) się nie liczy.
    fn still_held(&self, i: &Input) -> bool {
        self.swallowed[(i.vk & 0xFF) as usize].is_some_and(|t| i.time.wrapping_sub(t) < 1100)
    }
}

fn is_alt(vk: u16) -> bool {
    vk == VK_MENU.0 || vk == VK_LMENU.0 || vk == VK_RMENU.0
}

/// Klawisze działające normalnie także podczas przełączania: modyfikatory, multimedia, Print Screen.
fn passes_through(vk: u16) -> bool {
    matches!(vk, 0x10..=0x12 | 0xA0..=0xA5 | 0x5B | 0x5C | 0x14 | 0x2C | 0xAD..=0xB7)
}

pub fn key_down(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(vk.0 as i32) < 0 }
}

/// Kończy sesję z poziomu okna. Nie rusza nowszej sesji.
pub fn end(id: u32) {
    let _ = ACTIVE.compare_exchange(id, 0, SeqCst, SeqCst);
}

/// Wysyła nieużywany klawisz. Dzięki temu samo puszczenie Alt nie otwiera menu programu,
/// Alt+Shift nie zmienia układu klawiatury, a Windows pozwala nam przełączyć okno.
pub fn send_dummy_key() {
    let ev = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: VIRTUAL_KEY(0xE8), wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: MARK },
        },
    };
    unsafe {
        SendInput(&[ev(KEYBD_EVENT_FLAGS(0)), ev(KEYEVENTF_KEYUP)], size_of::<INPUT>() as i32);
    }
}

/// Zakłada przechwytywanie od nowa, np. po odblokowaniu komputera.
pub fn reinstall() {
    unsafe {
        let _ = PostThreadMessageW(THREAD.load(SeqCst), MSG_REINSTALL, WPARAM(0), LPARAM(0));
    }
}

/// Uruchamia wątek klawiatury. Zwraca false, gdy Windows odmówił.
pub fn start(window: HWND) -> bool {
    TARGET.store(window.0 as isize, SeqCst);
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || unsafe {
        THREAD.store(GetCurrentThreadId(), SeqCst);
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        let mut hook = install();
        let _ = tx.send(hook.is_some());
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message == MSG_REINSTALL {
                if let Some(h) = hook.take() {
                    let _ = UnhookWindowsHookEx(h);
                }
                MACHINE.with(|m| *m.borrow_mut() = Machine::new());
                hook = install();
            } else {
                DispatchMessageW(&msg);
            }
        }
    });
    rx.recv().unwrap_or(false)
}

unsafe fn install() -> Option<HHOOK> {
    unsafe {
        let module = GetModuleHandleW(None).ok()?;
        SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), Some(module.into()), 0).ok()
    }
}

fn post(msg: u32, id: u32, lparam: isize) {
    let hwnd = HWND(TARGET.load(SeqCst) as *mut _);
    unsafe {
        let _ = PostMessageW(Some(hwnd), msg, WPARAM(id as usize), LPARAM(lparam));
    }
}

unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let k = unsafe { *(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let down = matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        if k.dwExtraInfo != MARK && handle(&k, down) {
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// Zwraca true, gdy klawisz ma nie trafić do innych programów.
fn handle(k: &KBDLLHOOKSTRUCT, down: bool) -> bool {
    let id = ACTIVE.load(SeqCst);
    let vk = k.vkCode as u16;
    let input = Input {
        vk,
        time: k.time,
        down,
        alt: k.flags.contains(LLKHF_ALTDOWN),
        ctrl_or_win: key_down(VK_CONTROL) || key_down(VK_LWIN) || key_down(VK_RWIN),
        session: id != 0,
        enabled: ENABLED.load(SeqCst),
        same_app: SAME_APP.load(SeqCst),
    };
    // Wynik wyliczamy przed wysłaniem klawisza, bo SendInput wywołuje tę funkcję ponownie.
    let out = MACHINE.with(|m| m.borrow_mut().step(&input));
    let shift = key_down(VK_SHIFT) as isize;
    match out {
        Out::Pass => false,
        Out::Swallow => true,
        Out::Start { same_app } => {
            let new = LAST_ID.fetch_add(1, SeqCst).wrapping_add(1).max(1);
            ACTIVE.store(new, SeqCst);
            send_dummy_key();
            post(MSG_START, new, same_app as isize | shift << 1);
            true
        }
        Out::Key { repeat } => {
            send_dummy_key();
            post(MSG_KEY, id, vk as isize | shift << 8 | (repeat as isize) << 9);
            true
        }
        Out::Commit => {
            send_dummy_key();
            if ACTIVE.compare_exchange(id, 0, SeqCst, SeqCst).is_ok() {
                post(MSG_COMMIT, id, 0);
            }
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(vk: VIRTUAL_KEY, down: bool, session: bool) -> Input {
        Input { vk: vk.0, time: 0, down, alt: true, ctrl_or_win: false, session, enabled: true, same_app: true }
    }

    #[test]
    fn alt_tab_rozpoczyna_i_puszczenie_alt_konczy() {
        let mut m = Machine::new();
        assert_eq!(m.step(&ev(VK_TAB, true, false)), Out::Start { same_app: false });
        assert_eq!(m.step(&ev(VK_TAB, false, true)), Out::Swallow);
        assert_eq!(m.step(&ev(VK_TAB, true, true)), Out::Key { repeat: false });
        assert_eq!(m.step(&ev(VK_TAB, true, true)), Out::Key { repeat: true });
        assert_eq!(m.step(&ev(VK_LMENU, false, true)), Out::Commit);
    }

    #[test]
    fn klawisz_trzymany_po_sesji_nie_trafia_do_programu() {
        let mut m = Machine::new();
        m.step(&ev(VK_TAB, true, false));
        m.step(&ev(VK_LMENU, false, true));
        assert_eq!(m.step(&Input { alt: false, ..ev(VK_TAB, true, false) }), Out::Swallow);
        assert_eq!(m.step(&ev(VK_TAB, false, false)), Out::Swallow);
        assert_eq!(m.step(&Input { alt: false, ..ev(VK_TAB, true, false) }), Out::Pass);
    }

    #[test]
    fn niewidziane_puszczenie_nie_gubi_pozniejszego_klawisza() {
        let mut m = Machine::new();
        m.step(&ev(VK_TAB, true, false));
        m.step(&ev(VK_LMENU, false, true));
        assert_eq!(m.step(&Input { time: 5000, ..ev(VK_TAB, true, false) }), Out::Start { same_app: false });
        m.step(&ev(VK_RETURN, true, true));
        assert_eq!(m.step(&Input { time: 9000, alt: false, ..ev(VK_RETURN, true, false) }), Out::Pass);
        assert_eq!(m.step(&Input { time: 9050, alt: false, ..ev(VK_RETURN, false, false) }), Out::Pass);
    }

    #[test]
    fn inne_skroty_przechodza_bez_zmian() {
        let mut m = Machine::new();
        assert_eq!(m.step(&Input { ctrl_or_win: true, ..ev(VK_TAB, true, false) }), Out::Pass); // AltGr+Tab
        assert_eq!(m.step(&Input { alt: false, ..ev(VK_TAB, true, false) }), Out::Pass);
        assert_eq!(m.step(&Input { enabled: false, ..ev(VK_TAB, true, false) }), Out::Pass);
        assert_eq!(m.step(&Input { same_app: false, ..ev(VK_OEM_3, true, false) }), Out::Pass);
        assert_eq!(m.step(&ev(VK_LMENU, false, false)), Out::Pass);
        assert_eq!(m.step(&ev(VK_LSHIFT, true, true)), Out::Pass);
    }
}
