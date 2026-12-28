//! Ustawienia trzymane w rejestrze użytkownika oraz odczyt motywu Windows.

use rf_glass::LookParams;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::*;
use windows::core::{HSTRING, PCWSTR, w};

const KEY: PCWSTR = w!(r"Software\LepszyAltTab");
const RUN_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const RUN_NAME: PCWSTR = w!("LepszyAltTab");

#[derive(Clone, Copy)]
pub struct Settings {
    /// 0 = małe, 1 = średnie, 2 = duże
    pub size: u32,
    pub hints: bool,
    pub this_monitor_only: bool,
    pub same_app: bool,
}

impl Settings {
    pub fn load() -> Self {
        let flag = |name, default| read(KEY, name).map_or(default, |v| v != 0);
        Self {
            size: read(KEY, w!("Rozmiar")).unwrap_or(1).min(2),
            hints: flag(w!("Podpowiedzi"), false),
            this_monitor_only: flag(w!("TylkoTenMonitor"), false),
            same_app: flag(w!("TenSamProgram"), true),
        }
    }

    pub fn save(&self) {
        write(w!("Rozmiar"), self.size);
        write(w!("Podpowiedzi"), self.hints as u32);
        write(w!("TylkoTenMonitor"), self.this_monitor_only as u32);
        write(w!("TenSamProgram"), self.same_app as u32);
    }
}

/// Zwraca true tylko przy pierwszym uruchomieniu na tym koncie.
pub fn first_run() -> bool {
    let first = read(KEY, w!("Uruchomiono")).is_none();
    if first {
        write(w!("Uruchomiono"), 1);
    }
    first
}

fn read(key: PCWSTR, name: PCWSTR) -> Option<u32> {
    let mut value = 0u32;
    let mut size = 4u32;
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key, name, RRF_RT_REG_DWORD, None, Some(&mut value as *mut _ as *mut _), Some(&mut size))
    };
    (r == ERROR_SUCCESS).then_some(value)
}

fn write(name: PCWSTR, value: u32) {
    unsafe {
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, KEY, name, REG_DWORD.0, Some(&value as *const _ as *const _), 4);
    }
}

fn run_command() -> Option<HSTRING> {
    let exe = std::env::current_exe().ok()?;
    Some(HSTRING::from(format!("\"{}\"", exe.display())))
}

/// Czy ten właśnie plik uruchamia się razem z Windows.
pub fn autostart() -> bool {
    let mut buf = [0u16; 1024];
    let mut size = size_of_val(&buf) as u32;
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_NAME, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut size))
    };
    if r != ERROR_SUCCESS {
        return false;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    run_command().is_some_and(|c| c.to_string_lossy().eq_ignore_ascii_case(&String::from_utf16_lossy(&buf[..len])))
}

pub fn set_autostart(on: bool) {
    unsafe {
        if !on {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_NAME);
        } else if let Some(cmd) = run_command() {
            let bytes = (cmd.len() as u32 + 1) * 2;
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_NAME, REG_SZ.0, Some(cmd.as_ptr() as *const _), bytes);
        }
    }
}

/// Kolor z kryciem: czerwony, zielony, niebieski, krycie (od 0 do 1).
pub type Rgba = (f32, f32, f32, f32);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Material {
    Glass,
    Solid,
}

/// Wygląd przełącznika. Gdy na komputerze jest rustyfiles, przejmujemy jego wygląd z pliku
/// `look.json`, który udostępnia innym programom. Inaczej idziemy za motywem Windows.
#[derive(Clone, PartialEq, Debug)]
pub struct Theme {
    pub dark: bool,
    pub material: Material,
    pub glass: LookParams,
    pub font: String,
    /// Wielkość tekstu względem zwykłej (1.0).
    pub text_scale: f32,
    pub back: Rgba,
    /// Tło paska programów i kafelka bez podglądu.
    pub strip: Rgba,
    pub selected: Rgba,
    pub text: Rgba,
    pub dim: Rgba,
    pub accent: Rgba,
    /// Tekst na tle w kolorze akcentu.
    pub on_accent: Rgba,
}

impl Theme {
    pub fn current() -> Self {
        let file = std::env::var_os("LOCALAPPDATA").map(|d| std::path::Path::new(&d).join(r"rustyfiles-addons\look.json"));
        file.and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| Self::from_look(&t)).unwrap_or_else(Self::windows)
    }

    /// Opis formatu: docs/addons.md w repozytorium rustyfiles. Obsługujemy wersję 1.
    fn from_look(json: &str) -> Option<Self> {
        if field(json, "version")? != "1" {
            return None;
        }
        let color = |name| field(json, name).and_then(parse_color);
        // Dok rustyfiles jest szklany także przy Mica i akrylu, więc tylko pełne tło wyłącza szkło.
        let material = if field(json, "material")? == "solid" { Material::Solid } else { Material::Glass };
        // Własne wartości szkła są w pliku tylko wtedy, gdy ktoś je wybrał. Inaczej domyślne z rustyfiles.
        let look = |name, default| field(json, name).and_then(|v| v.parse().ok()).unwrap_or(default);
        let d = LookParams::DEFAULT;
        let glass = LookParams {
            frost: look("frost", d.frost),
            tint: look("tint", d.tint),
            refraction: look("refraction", d.refraction),
            saturation: look("saturation", d.saturation),
        };
        let percent = field(json, "text_percent").and_then(|p| p.parse::<f32>().ok()).unwrap_or(100.0);
        Some(Self {
            dark: field(json, "theme")? != "light",
            material,
            font: field(json, "font").filter(|f| !f.is_empty()).unwrap_or("Segoe UI").to_string(),
            text_scale: (percent / 100.0).clamp(0.8, 1.3),
            back: color("window")?,
            glass,
            strip: color("hover")?,
            selected: color("selection")?,
            text: color("text")?,
            dim: color("text_secondary")?,
            accent: color("accent")?,
            on_accent: color("accent_text")?,
        })
    }

    fn windows() -> Self {
        let light = read(w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"), w!("AppsUseLightTheme")) == Some(1);
        let raw = read(w!(r"Software\Microsoft\Windows\DWM"), w!("AccentColor")).unwrap_or(0xFFD4_7800);
        let channel = |shift: u32| ((raw >> shift) & 0xFF) as f32 / 255.0;
        let ink = if light { 0.0 } else { 1.0 };
        Self {
            dark: !light,
            material: Material::Glass,
            glass: LookParams::DEFAULT,
            font: "Segoe UI".to_string(),
            text_scale: 1.0,
            back: if light { (0.95, 0.95, 0.96, 0.78) } else { (0.1, 0.1, 0.11, 0.72) },
            strip: (ink, ink, ink, 0.06),
            selected: (ink, ink, ink, 0.1),
            text: (ink, ink, ink, 0.94),
            dim: (ink, ink, ink, 0.7),
            accent: readable((channel(0), channel(8), channel(16), 1.0), !light),
            on_accent: (1.0 - ink, 1.0 - ink, 1.0 - ink, 0.9),
        }
    }
}

/// Wartość prostego pola JSON (tekst lub liczba). Plik ma stały, płaski układ,
/// więc nie potrzebujemy do niego całej biblioteki.
fn field<'a>(json: &'a str, name: &str) -> Option<&'a str> {
    let key = format!("\"{name}\"");
    let after = json.match_indices(&key).find_map(|(i, _)| json[i + key.len()..].trim_start().strip_prefix(':'))?.trim_start();
    match after.strip_prefix('"') {
        Some(text) => text.split('"').next(),
        None => after.split([',', '}', '\n']).next().map(str::trim),
    }
}

/// `#RRGGBB` albo `#RRGGBBAA`.
fn parse_color(s: &str) -> Option<Rgba> {
    let hex = s.strip_prefix('#')?;
    let v = u32::from_str_radix(hex, 16).ok()?;
    let v = match hex.len() {
        6 => v << 8 | 0xFF,
        8 => v,
        _ => return None,
    };
    let c = |shift: u32| ((v >> shift) & 0xFF) as f32 / 255.0;
    Some((c(24), c(16), c(8), c(0)))
}

/// Rozjaśnia lub przyciemnia akcent, aż będzie widoczny na tle okna.
fn readable(mut c: Rgba, dark: bool) -> Rgba {
    let toward = if dark { 1.0 } else { 0.0 };
    for _ in 0..12 {
        let lum = 0.2126 * c.0 + 0.7152 * c.1 + 0.0722 * c.2;
        if (dark && lum >= 0.5) || (!dark && lum <= 0.45) {
            break;
        }
        let mix = |v: f32| v + (toward - v) * 0.12;
        c = (mix(c.0), mix(c.1), mix(c.2), c.3);
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOOK: &str = r##"{ "version": 1, "theme": "dark", "theme_setting": "system", "accent": "#4CC2FF",
        "font": "Segoe UI Variable Text", "text_percent": 110, "material": "mica", "glass": null,
        "colors": { "window": "#20202066", "text": "#FFFFFFF0", "text_secondary": "#FFFFFFB3", "accent": "#4CC2FF",
        "accent_text": "#000000E6", "hover": "#FFFFFF0F", "selection": "#FFFFFF16" } }"##;

    #[test]
    fn wyglad_z_rustyfiles() {
        let t = Theme::from_look(LOOK).unwrap();
        assert!(t.dark && t.material == Material::Glass && t.glass == LookParams::DEFAULT && t.font == "Segoe UI Variable Text" && t.text_scale == 1.1);
        assert_eq!(t.back, parse_color("#20202066").unwrap());
        assert_eq!(t.accent, (76.0 / 255.0, 194.0 / 255.0, 1.0, 1.0));
        assert!(Theme::from_look(&LOOK.replace("mica", "solid")).unwrap().material == Material::Solid);
        let own = LOOK.replace("null", r#"{ "frost": 20, "tint": 30, "refraction": 40, "saturation": 50 }"#);
        assert_eq!(Theme::from_look(&own).unwrap().glass, LookParams { frost: 20.0, tint: 30.0, refraction: 40.0, saturation: 50.0 });
        assert!(!Theme::from_look(&LOOK.replace("\"dark\"", "\"light\"")).unwrap().dark);
    }

    #[test]
    fn nieznany_lub_uszkodzony_plik_nie_jest_uzywany() {
        assert!(Theme::from_look("").is_none());
        assert!(Theme::from_look(&LOOK[..120]).is_none());
        assert!(Theme::from_look(&LOOK.replace("\"version\": 1", "\"version\": 2")).is_none());
        assert!(Theme::from_look(&LOOK.replace("#FFFFFF16", "szary")).is_none());
    }
}
