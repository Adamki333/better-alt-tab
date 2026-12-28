//! Lista okien do przełączania: które pokazać, w jakiej kolejności i jak je nazwać.

use std::collections::HashMap;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::{HMONITOR, MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, PWSTR, w};

#[derive(Clone)]
pub struct Item {
    pub hwnd: isize,
    pub title: String,
    pub app: String,
    /// Rozpoznaje program: ścieżka pliku, a dla aplikacji ze Sklepu nazwa okna.
    pub key: String,
    pub exe: String,
    pub store_app: bool,
    pub minimized: bool,
    /// Tekst do wyszukiwania: małe litery bez polskich znaków.
    pub search: String,
}

pub fn hwnd(h: isize) -> HWND {
    HWND(h as *mut _)
}

/// Pamięta kolejność używania okien i nazwy programów.
#[derive(Default)]
pub struct Tracker {
    recent: Vec<isize>,
    names: HashMap<String, String>,
}

impl Tracker {
    /// Zapisuje, że okno zostało właśnie użyte.
    pub fn touch(&mut self, h: isize) {
        let owner = unsafe { GetAncestor(hwnd(h), GA_ROOTOWNER) }.0 as isize;
        for x in [owner, h] {
            if x != 0 {
                self.recent.retain(|&r| r != x);
                self.recent.insert(0, x);
            }
        }
        self.recent.truncate(400);
    }

    /// Zwraca okna od ostatnio używanego oraz informację, czy pierwsze z nich jest teraz aktywne.
    pub fn list(&mut self, monitor: Option<HMONITOR>) -> (Vec<Item>, bool) {
        let mut handles: Vec<isize> = Vec::new();
        unsafe {
            let _ = EnumWindows(Some(collect), LPARAM(&mut handles as *mut _ as isize));
        }
        let me = std::process::id();
        handles.retain(|&h| is_switchable(hwnd(h), me));
        if let Some(m) = monitor {
            handles.retain(|&h| unsafe { MonitorFromWindow(hwnd(h), MONITOR_DEFAULTTONEAREST) } == m);
        }

        let front = unsafe { GetForegroundWindow() };
        let front_owner = unsafe { GetAncestor(front, GA_ROOTOWNER) };
        let is_front = |h: isize| !front.is_invalid() && (hwnd(h) == front || hwnd(h) == front_owner);
        // Sortowanie jest stabilne, więc nieznane okna zachowują kolejność z pulpitu.
        handles.sort_by_key(|&h| {
            let rank = self.recent.iter().position(|&r| r == h).unwrap_or(usize::MAX);
            (hwnd(h) != front, !is_front(h), rank)
        });
        let first_is_front = handles.first().is_some_and(|&h| is_front(h));
        (handles.into_iter().map(|h| self.describe(h)).collect(), first_is_front)
    }

    fn describe(&mut self, h: isize) -> Item {
        let raw = text(hwnd(h));
        let exe = exe_path(hwnd(h));
        let store_app = class(hwnd(h)) == "ApplicationFrameWindow";
        let app = if store_app { String::new() } else { self.app_name(&exe) };
        let title = clean_title(&raw, &app);
        // Aplikacje ze Sklepu mają wspólną ramkę, a właściwy program jest w oknie wewnątrz niej.
        let key = if store_app {
            let inner = unsafe { FindWindowExW(Some(hwnd(h)), None, w!("Windows.UI.Core.CoreWindow"), None) };
            inner.ok().map(exe_path).filter(|p| !p.is_empty()).unwrap_or_else(|| format!("sklep:{raw}")).to_lowercase()
        } else {
            exe.to_lowercase()
        };
        let search = normalize(&format!("{raw} {app}"));
        Item { hwnd: h, title, app, key, exe, store_app, minimized: unsafe { IsIconic(hwnd(h)) }.as_bool(), search }
    }

    fn app_name(&mut self, exe: &str) -> String {
        if exe.is_empty() {
            return String::new();
        }
        self.names
            .entry(exe.to_string())
            .or_insert_with(|| {
                file_description(exe).filter(|s| !s.trim().is_empty()).unwrap_or_else(|| {
                    std::path::Path::new(exe).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
                })
            })
            .clone()
    }
}

unsafe extern "system" fn collect(h: HWND, l: LPARAM) -> BOOL {
    unsafe { (*(l.0 as *mut Vec<isize>)).push(h.0 as isize) };
    true.into()
}

/// Te same zasady, którymi kieruje się pasek zadań i systemowe Alt+Tab.
fn is_switchable(h: HWND, me: u32) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() || GetWindowTextLengthW(h) == 0 {
            return false;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid == me {
            return false;
        }
        let ex = WINDOW_EX_STYLE(GetWindowLongPtrW(h, GWL_EXSTYLE) as u32);
        if !ex.contains(WS_EX_APPWINDOW) {
            if ex.contains(WS_EX_TOOLWINDOW) || ex.contains(WS_EX_NOACTIVATE) {
                return false;
            }
            if let Ok(owner) = GetWindow(h, GW_OWNER) {
                let mut r = RECT::default();
                let real = GetWindowRect(owner, &mut r).is_ok() && r.right > r.left && r.bottom > r.top;
                if real && IsWindowVisible(owner).as_bool() {
                    return false;
                }
            }
        }
        // Ukryte przez system: uśpione aplikacje ze Sklepu i okna z innych pulpitów.
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
        if cloaked != 0 || !GetPropW(h, w!("ITaskList_Deleted")).is_invalid() {
            return false;
        }
        !matches!(class(h).as_str(), "Progman" | "WorkerW" | "Windows.UI.Core.CoreWindow")
    }
}

pub fn text(h: HWND) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { GetWindowTextW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize]).trim().to_string()
}

fn class(h: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn exe_path(h: HWND) -> String {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(process);
        if ok { String::from_utf16_lossy(&buf[..len as usize]) } else { String::new() }
    }
}

/// Opis programu z jego pliku, np. "Google Chrome" zamiast "chrome.exe".
fn file_description(exe: &str) -> Option<String> {
    unsafe {
        let path = HSTRING::from(exe);
        let size = GetFileVersionInfoSizeW(&path, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&path, None, size, data.as_mut_ptr() as *mut _).ok()?;
        let query = |name: &str| -> Option<(*const u16, u32)> {
            let mut p = std::ptr::null_mut();
            let mut len = 0u32;
            let found = VerQueryValueW(data.as_ptr() as *const _, &HSTRING::from(name), &mut p, &mut len);
            (found.as_bool() && !p.is_null() && len > 0).then_some((p as *const u16, len))
        };
        let (lang, bytes) = query(r"\VarFileInfo\Translation")?;
        if bytes < 4 {
            return None;
        }
        let (a, b) = (lang.read_unaligned(), lang.add(1).read_unaligned());
        let (s, len) = query(&format!(r"\StringFileInfo\{a:04x}{b:04x}\FileDescription"))?;
        let chars = std::slice::from_raw_parts(s, len as usize);
        Some(String::from_utf16_lossy(chars).trim_end_matches('\0').trim().to_string())
    }
}

/// Usuwa z końca tytułu nazwę programu, bo i tak pokazujemy ją osobno.
fn clean_title(title: &str, app: &str) -> String {
    if !app.is_empty() {
        for sep in [" - ", " – ", " — "] {
            if let Some(short) = title.strip_suffix(app).and_then(|t| t.strip_suffix(sep)) {
                if !short.trim().is_empty() {
                    return short.trim().to_string();
                }
            }
        }
    }
    title.to_string()
}

/// Małe litery bez polskich znaków, żeby "zolw" znajdowało "Żółw".
pub fn normalize(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| match c {
            'ą' => 'a',
            'ć' => 'c',
            'ę' => 'e',
            'ł' => 'l',
            'ń' => 'n',
            'ó' => 'o',
            'ś' => 's',
            'ź' | 'ż' => 'z',
            c => c,
        })
        .collect()
}

/// Czy tekst zawiera wszystkie wpisane słowa, w dowolnej kolejności.
pub fn matches(search: &str, query: &str) -> bool {
    query.split_whitespace().all(|word| search.contains(word))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wyszukiwanie_ignoruje_polskie_znaki_i_kolejnosc() {
        let s = normalize("Żółta Łódź – Notatnik");
        assert!(matches(&s, "zolta"));
        assert!(matches(&s, "notat lodz"));
        assert!(matches(&s, ""));
        assert!(!matches(&s, "chrome"));
    }

    #[test]
    fn tytul_bez_powtorzonej_nazwy_programu() {
        assert_eq!(clean_title("Poczta - Google Chrome", "Google Chrome"), "Poczta");
        assert_eq!(clean_title("Google Chrome", "Google Chrome"), "Google Chrome");
        assert_eq!(clean_title("Raport", ""), "Raport");
    }
}

