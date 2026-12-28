//! Wczytywanie ikon w osobnym wątku. Zawieszony program nie może przez to zablokować przełącznika.

use std::sync::Mutex;
use std::sync::mpsc::{Sender, channel};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{DeleteObject, HPALETTE};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Result};

use crate::winlist::{Item, hwnd};

/// Okno dostaje ten komunikat, gdy w `take_ready` czekają nowe ikony.
pub const MSG_ICONS: u32 = WM_APP + 5;

/// Obraz w formacie BGRA z przemnożoną przezroczystością.
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

pub struct Loaded {
    pub hwnd: isize,
    pub key: String,
    pub small: Option<Pixels>,
    pub big: Option<Pixels>,
}

static READY: Mutex<Vec<Loaded>> = Mutex::new(Vec::new());

pub fn take_ready() -> Vec<Loaded> {
    READY.lock().map(|mut r| std::mem::take(&mut *r)).unwrap_or_default()
}

/// Uruchamia wątek ikon. Do zwróconego kanału wysyła się okna, dla których trzeba je wczytać.
pub fn start(window: HWND) -> Sender<Item> {
    let (tx, rx) = channel::<Item>();
    let target = window.0 as isize;
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let Ok(wic) = CoCreateInstance::<_, IWICImagingFactory>(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) else {
            return;
        };
        for item in rx {
            let loaded = load(&wic, &item);
            if let Ok(mut r) = READY.lock() {
                r.push(loaded);
            }
            let _ = PostMessageW(Some(hwnd(target)), MSG_ICONS, WPARAM(0), LPARAM(0));
        }
    });
    tx
}

fn load(wic: &IWICImagingFactory, item: &Item) -> Loaded {
    let h = hwnd(item.hwnd);
    let shell_path = if item.store_app { app_id(h).map(|id| format!("shell:AppsFolder\\{id}")) } else { Some(item.exe.clone()) };
    let from_shell = |size| shell_path.as_ref().filter(|p| !p.is_empty()).and_then(|p| shell_icon(wic, p, size).ok());
    let small = window_icon(h).and_then(|i| from_hicon(wic, i).ok()).or_else(|| from_shell(48));
    let big = from_shell(96).or_else(|| window_icon(h).and_then(|i| from_hicon(wic, i).ok()));
    Loaded { hwnd: item.hwnd, key: item.key.clone(), small, big }
}

/// Ikona podana przez samo okno. Uchwyt należy do tamtego programu, więc go nie zwalniamy.
fn window_icon(h: HWND) -> Option<HICON> {
    unsafe {
        for kind in [ICON_BIG, ICON_SMALL2] {
            let mut result = 0usize;
            let ok = SendMessageTimeoutW(h, WM_GETICON, WPARAM(kind as usize), LPARAM(0), SMTO_ABORTIFHUNG, 200, Some(&mut result));
            if ok.0 != 0 && result != 0 {
                return Some(HICON(result as *mut _));
            }
        }
        for index in [GCLP_HICON, GCLP_HICONSM] {
            let v = GetClassLongPtrW(h, index);
            if v != 0 {
                return Some(HICON(v as *mut _));
            }
        }
        None
    }
}

fn app_id(h: HWND) -> Option<String> {
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(h).ok()?;
        let value = store.GetValue(&PKEY_AppUserModel_ID).ok()?;
        let s = PropVariantToStringAlloc(&value).ok()?;
        let id = s.to_string().ok();
        CoTaskMemFree(Some(s.0 as *const _));
        id.filter(|i| !i.is_empty())
    }
}

fn shell_icon(wic: &IWICImagingFactory, path: &str, size: i32) -> Result<Pixels> {
    unsafe {
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
        let bitmap = item.GetImage(SIZE { cx: size, cy: size }, SIIGBF_ICONONLY)?;
        let result = wic
            .CreateBitmapFromHBITMAP(bitmap, HPALETTE::default(), WICBitmapUsePremultipliedAlpha)
            .and_then(|b| pixels(wic, &b));
        let _ = DeleteObject(bitmap.into());
        result
    }
}

fn from_hicon(wic: &IWICImagingFactory, icon: HICON) -> Result<Pixels> {
    unsafe { pixels(wic, &wic.CreateBitmapFromHICON(icon)?) }
}

fn pixels(wic: &IWICImagingFactory, source: &IWICBitmap) -> Result<Pixels> {
    unsafe {
        let conv = wic.CreateFormatConverter()?;
        conv.Initialize(source, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let (mut width, mut height) = (0, 0);
        conv.GetSize(&mut width, &mut height)?;
        let mut data = vec![0u8; (width * height * 4) as usize];
        conv.CopyPixels(std::ptr::null(), width * 4, &mut data)?;
        Ok(Pixels { width, height, data })
    }
}
