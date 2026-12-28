//! Ikona obok zegara i menu z ustawieniami.

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

use crate::settings::{Settings, autostart};

pub const MSG_TRAY: u32 = WM_APP + 4;

pub const CMD_ENABLED: usize = 1;
pub const CMD_AUTOSTART: usize = 2;
pub const CMD_HINTS: usize = 3;
pub const CMD_MONITOR: usize = 4;
pub const CMD_SAME_APP: usize = 5;
pub const CMD_QUIT: usize = 6;
pub const CMD_SIZE: usize = 10; // 10, 11, 12

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1, ..Default::default() }
}

fn put(target: &mut [u16], text: &str) {
    let max = target.len() - 1;
    for (slot, unit) in target[..max].iter_mut().zip(text.encode_utf16()) {
        *slot = unit;
    }
}

pub fn add(hwnd: HWND, icon: HICON, welcome: bool) {
    let mut d = data(hwnd);
    d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    d.uCallbackMessage = MSG_TRAY;
    d.hIcon = icon;
    put(&mut d.szTip, "Lepszy Alt+Tab");
    if welcome {
        d.uFlags |= NIF_INFO;
        d.dwInfoFlags = NIIF_INFO;
        put(&mut d.szInfoTitle, "Lepszy Alt+Tab działa");
        put(&mut d.szInfo, "Naciśnij Alt+Tab, aby wypróbować. Ustawienia są pod prawym przyciskiem na tej ikonie.");
    }
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &d);
    }
}

pub fn remove(hwnd: HWND) {
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &data(hwnd));
    }
}

/// Pokazuje menu i zwraca wybrane polecenie (0 = nic).
pub fn menu(hwnd: HWND, s: &Settings, enabled: bool) -> usize {
    unsafe {
        let (Ok(menu), Ok(sizes)) = (CreatePopupMenu(), CreatePopupMenu()) else { return 0 };
        let item = |m: HMENU, id: usize, on: bool, text: PCWSTR| {
            let _ = AppendMenuW(m, if on { MF_CHECKED } else { MF_STRING }, id, text);
        };
        let line = || {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        };
        for (i, text) in [w!("Małe"), w!("Średnie"), w!("Duże")].into_iter().enumerate() {
            item(sizes, CMD_SIZE + i, s.size as usize == i, text);
        }
        item(menu, CMD_ENABLED, enabled, w!("Włączony"));
        item(menu, CMD_AUTOSTART, autostart(), w!("Uruchamiaj razem z Windows"));
        line();
        let _ = AppendMenuW(menu, MF_POPUP, sizes.0 as usize, w!("Wielkość podglądów"));
        item(menu, CMD_MONITOR, s.this_monitor_only, w!("Tylko okna z bieżącego monitora"));
        item(menu, CMD_SAME_APP, s.same_app, w!("Alt+` przełącza okna tego samego programu"));
        item(menu, CMD_HINTS, s.hints, w!("Pokazuj podpowiedzi klawiszy"));
        line();
        item(menu, CMD_QUIT, false, w!("Zakończ"));

        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let _ = SetForegroundWindow(hwnd); // bez tego menu nie zamyka się po kliknięciu obok
        let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, p.x, p.y, None, hwnd, None);
        let _ = DestroyMenu(menu);
        picked.0 as usize
    }
}

/// Rysuje ikonę programu: dwa nachodzące na siebie okna.
pub fn make_icon() -> HICON {
    const N: i32 = 32;
    // Pokrycie piksela zaokrąglonym prostokątem, z wygładzoną krawędzią.
    let cover = |x: f32, y: f32, l: f32, t: f32, r: f32, b: f32| {
        let radius = 4.0;
        let dx = (l + radius - x).max(x - (r - radius)).max(0.0);
        let dy = (t + radius - y).max(y - (b - radius)).max(0.0);
        (radius - dx.hypot(dy) + 0.5).clamp(0.0, 1.0)
    };
    let mut pixels = vec![0u8; (N * N * 4) as usize];
    for y in 0..N {
        for x in 0..N {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let back = cover(fx, fy, 2.0, 3.0, 22.0, 20.0);
            let gap = cover(fx, fy, 7.0, 9.0, 32.0, 31.0);
            let front = cover(fx, fy, 9.0, 11.0, 30.0, 29.0);
            let a = (back * (1.0 - gap)).max(front);
            let c = if front > 0.0 { (255.0, 170.0, 76.0) } else { (190.0, 160.0, 140.0) }; // B, G, R
            let i = ((y * N + x) * 4) as usize;
            pixels[i..i + 4].copy_from_slice(&[c.0 as u8, c.1 as u8, c.2 as u8, (a * 255.0) as u8]);
        }
    }
    let mask = vec![0u8; (N * N / 8) as usize];
    unsafe {
        let info = ICONINFO {
            fIcon: true.into(),
            hbmMask: CreateBitmap(N, N, 1, 1, Some(mask.as_ptr() as *const _)),
            hbmColor: CreateBitmap(N, N, 1, 32, Some(pixels.as_ptr() as *const _)),
            ..Default::default()
        };
        let icon = CreateIconIndirect(&info).unwrap_or_default();
        let _ = DeleteObject(info.hbmMask.into());
        let _ = DeleteObject(info.hbmColor.into());
        icon
    }
}

/// Komunikat Windows wysyłany po restarcie paska zadań. Ikonę trzeba wtedy dodać ponownie.
pub fn taskbar_created() -> u32 {
    unsafe { RegisterWindowMessageW(&HSTRING::from("TaskbarCreated")) }
}
