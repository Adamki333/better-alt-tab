//! Rysowanie przełącznika przez Direct2D na przezroczystych powierzchniach DirectComposition.
//! Szkło pod spodem rysuje biblioteka rf-glass, a podglądy okien na wierzchu Windows (DWM).

use std::collections::HashMap;
use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::{HSTRING, Interface, Result, w};
use windows_numerics::Matrix3x2;

use crate::icons::Pixels;
use crate::layout::{Cell, Layout, Panel, Rect, Stage};
use crate::settings::{Rgba, Theme};

struct Fonts {
    scale: f32,
    family: String,
    head: IDWriteTextFormat,
    caption: IDWriteTextFormat,
    name: IDWriteTextFormat,
    badge: IDWriteTextFormat,
}

pub struct Renderer {
    dwrite: IDWriteFactory,
    gpu: Option<Gpu>,
    fonts: Option<Fonts>,
    small: HashMap<isize, Pixels>,
    big: HashMap<String, Pixels>,
}

/// Karta graficzna: urządzenia, powierzchnie obu paneli i wczytane ikony.
struct Gpu {
    d3d: ID3D11Device,
    comp: IDCompositionDevice,
    ctx: ID2D1DeviceContext,
    surfaces: [Option<Surface>; 2],
    small: HashMap<isize, ID2D1Bitmap1>,
    big: HashMap<String, ID2D1Bitmap1>,
}

struct Surface {
    swap: IDXGISwapChain1,
    size: (u32, u32),
    /// Trzymane, bo bez nich obraz znika z okna.
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
}

impl Gpu {
    fn new() -> Result<Self> {
        unsafe {
            let create = |driver| -> Result<ID3D11Device> {
                let mut device = None;
                let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
                D3D11CreateDevice(None, driver, HMODULE::default(), flags, None, D3D11_SDK_VERSION, Some(&mut device), None, None)?;
                device.ok_or_else(windows::core::Error::from_thread)
            };
            // Bez karty graficznej (np. pulpit zdalny) rysuje procesor.
            let d3d = create(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| create(D3D_DRIVER_TYPE_WARP))?;
            let dxgi: IDXGIDevice = d3d.cast()?;
            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let ctx = factory.CreateDevice(&dxgi)?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            ctx.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let comp = DCompositionCreateDevice(&dxgi)?;
            Ok(Self { d3d, comp, ctx, surfaces: [None, None], small: HashMap::new(), big: HashMap::new() })
        }
    }

    /// Powierzchnia panelu o danym rozmiarze.
    fn surface(&mut self, hwnd: HWND, panel: Panel, size: (u32, u32)) -> Result<IDXGISwapChain1> {
        unsafe {
            let slot = &mut self.surfaces[panel as usize];
            if let Some(s) = slot {
                if s.size != size {
                    s.swap.ResizeBuffers(0, size.0, size.1, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?;
                    s.size = size;
                }
                return Ok(s.swap.clone());
            }
            let factory: IDXGIFactory2 = self.d3d.cast::<IDXGIDevice>()?.GetAdapter()?.GetParent()?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: size.0,
                Height: size.1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                ..Default::default()
            };
            let swap = factory.CreateSwapChainForComposition(&self.d3d, &desc, None)?;
            // Szkło zajmuje dolną warstwę tego samego okna, my górną.
            let target = self.comp.CreateTargetForHwnd(hwnd, true)?;
            let visual = self.comp.CreateVisual()?;
            visual.SetContent(&swap)?;
            target.SetRoot(&visual)?;
            self.comp.Commit()?;
            *slot = Some(Surface { swap: swap.clone(), size, _target: target, _visual: visual });
            Ok(swap)
        }
    }
}

/// Program na dolnym pasku.
pub struct AppView<'a> {
    pub key: &'a str,
    pub name: &'a str,
    /// Okno, z którego bierzemy ikonę, gdy program nie ma własnej.
    pub hwnd: isize,
    pub windows: usize,
}

/// Okno wybranego programu.
pub struct WindowView<'a> {
    pub title: &'a str,
    /// Pole okna i miejsce, które zajmuje podgląd.
    pub at: Cell,
    /// Czy podgląd na żywo rysuje Windows (inaczej pokazujemy dużą ikonę).
    pub live: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    App(usize),
    Window(usize),
    Close(usize),
}

/// Wszystko, co jest potrzebne do narysowania jednej klatki.
pub struct Frame<'a> {
    pub layout: &'a Layout,
    pub stage: &'a Stage,
    /// Obecny kształt górnego panelu; podczas zmiany programu płynnie się zmienia.
    pub panel: Rect,
    pub dock: Rect,
    /// Czy pod panelami jest szkło. Bez niego malujemy zwykłe tło.
    pub glass: bool,
    pub theme: Theme,
    pub apps: Vec<AppView<'a>>,
    pub windows: Vec<WindowView<'a>>,
    pub app: usize,
    pub window: usize,
    /// Położenie przesuwającego się podświetlenia programu.
    pub highlight: Rect,
    pub hover: Option<Hit>,
    pub query: &'a str,
    pub hints: bool,
}

impl Renderer {
    pub fn new() -> Result<Self> {
        unsafe {
            Ok(Self {
                dwrite: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
                gpu: None,
                fonts: None,
                small: HashMap::new(),
                big: HashMap::new(),
            })
        }
    }

    pub fn set_icons(&mut self, hwnd: isize, key: String, small: Option<Pixels>, big: Option<Pixels>) {
        if let Some(p) = small {
            self.small.insert(hwnd, p);
            self.gpu.iter_mut().for_each(|g| drop(g.small.remove(&hwnd)));
        }
        if let Some(p) = big {
            self.gpu.iter_mut().for_each(|g| drop(g.big.remove(&key)));
            self.big.insert(key, p);
        }
    }

    /// Zapomina ikony okien, których już nie ma.
    pub fn retain_icons(&mut self, alive: impl Fn(isize) -> bool, used: impl Fn(&str) -> bool) {
        self.small.retain(|&h, _| alive(h));
        if let Some(g) = &mut self.gpu {
            g.small.retain(|&h, _| alive(h));
            g.big.retain(|k, _| used(k));
        }
        self.big.retain(|k, _| used(k));
    }

    fn make_fonts(&self, scale: f32, family: &str) -> Result<Fonts> {
        let make = |size: f32, weight, align, paragraph| -> Result<IDWriteTextFormat> {
            unsafe {
                let f = self.dwrite.CreateTextFormat(
                    &HSTRING::from(family),
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size * scale,
                    w!("pl-PL"),
                )?;
                f.SetTextAlignment(align)?;
                f.SetParagraphAlignment(paragraph)?;
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                let dots = self.dwrite.CreateEllipsisTrimmingSign(&f)?;
                let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
                f.SetTrimming(&trim, &dots)?;
                Ok(f)
            }
        };
        let center = DWRITE_TEXT_ALIGNMENT_CENTER;
        let middle = DWRITE_PARAGRAPH_ALIGNMENT_CENTER;
        Ok(Fonts {
            scale,
            family: family.to_string(),
            head: make(18.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, center, middle)?,
            caption: make(13.0, DWRITE_FONT_WEIGHT_NORMAL, center, middle)?,
            name: make(12.0, DWRITE_FONT_WEIGHT_NORMAL, center, middle)?,
            badge: make(11.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, center, middle)?,
        })
    }

    pub fn draw(&mut self, hwnd: HWND, panel: Panel, frame: &Frame) -> Result<()> {
        let scale = frame.layout.scale * frame.theme.text_scale;
        if self.fonts.as_ref().is_none_or(|f| f.scale != scale || f.family != frame.theme.font) {
            self.fonts = Some(self.make_fonts(scale, &frame.theme.font)?);
        }
        if self.gpu.is_none() {
            self.gpu = Some(Gpu::new()?);
        }
        let result = self.draw_on(hwnd, panel, frame);
        if result.is_err() {
            self.gpu = None; // np. po restarcie sterownika karty graficznej
        }
        result
    }

    fn draw_on(&mut self, hwnd: HWND, panel: Panel, frame: &Frame) -> Result<()> {
        let Some(gpu) = &mut self.gpu else { return Ok(()) };
        let area = frame.layout.window(panel);
        let swap = gpu.surface(hwnd, panel, (area.w as u32, area.h as u32))?;
        let ctx = gpu.ctx.clone();
        unsafe {
            let buffer: IDXGISurface = swap.GetBuffer(0)?;
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: PIXELS,
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            };
            let bitmap = ctx.CreateBitmapFromDxgiSurface(&buffer, Some(&props))?;
            ctx.SetTarget(&bitmap);
            ctx.BeginDraw();
            let drawn = self.paint(&ctx, panel, frame);
            let ended = ctx.EndDraw(None, None);
            ctx.SetTarget(None);
            drawn.and(ended)?;
            // Na odświeżenie ekranu czeka tylko jeden panel, inaczej animacja byłaby dwa razy wolniejsza.
            swap.Present((panel == Panel::Windows) as u32, DXGI_PRESENT(0)).ok()
        }
    }

    unsafe fn paint(&mut self, rt: &ID2D1DeviceContext, panel: Panel, f: &Frame) -> Result<()> {
        unsafe {
            let brush = |c: Rgba, a: f32| rt.CreateSolidColorBrush(&color(c, a), None);
            let t = &f.theme;
            let (text, dim, accent) = (brush(t.text, 1.0)?, brush((t.text.0, t.text.1, t.text.2, 0.82), 1.0)?, brush(t.accent, 1.0)?);
            let (dock, active, on_accent) = (brush(t.strip, 1.0)?, brush(t.selected, 1.6)?, brush(t.on_accent, 1.0)?);
            let l = f.layout;
            let s = |v: f32| v * l.scale;

            // Panele mają wspólne współrzędne, więc każdy przesuwa rysunek do rogu swojego okna.
            let window = l.window(panel);
            rt.Clear(None);
            rt.SetTransform(&Matrix3x2::translation(-window.x, -window.y));
            // Na szkle kładziemy cienką warstwę koloru okna, żeby tekst był czytelny na każdym tle. Bez szkła: pełne tło.
            let wash = if f.glass { 0.38 } else { 0.97 };
            let shape = if panel == Panel::Windows { f.panel } else { f.dock };
            rt.FillRoundedRectangle(&rounded(shape, l.radius()), &brush((t.back.0, t.back.1, t.back.2, wash), 1.0)?);

            let Self { fonts, small, big, gpu, .. } = self;
            let Some(Gpu { small: small_bmp, big: big_bmp, .. }) = gpu else { return Ok(()) };
            let Some(fonts) = fonts.as_ref() else { return Ok(()) };
            let write = |string: &str, font: &IDWriteTextFormat, r: Rect, b: &ID2D1SolidColorBrush| {
                let units: Vec<u16> = string.encode_utf16().collect();
                let options = D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT;
                rt.DrawText(&units, font, &rect(r), b, options, DWRITE_MEASURING_MODE_NATURAL);
            };
            let mut icon = |app: &AppView, r: Rect| {
                let key = app.key.to_string();
                if let Some(b) = bitmap(rt, big, big_bmp, &key).or_else(|| bitmap(rt, small, small_bmp, &app.hwnd)) {
                    image(rt, &b, r);
                }
            };

            if panel == Panel::Apps {
                // Pasek programów.
                if f.apps.is_empty() {
                    write("Brak pasujących okien", &fonts.caption, f.dock, &text);
                } else {
                    rt.FillRoundedRectangle(&rounded(f.highlight, s(12.0)), &active);
                }
                for (i, app) in f.apps.iter().enumerate() {
                    let cell = l.app(i, f.apps.len());
                    let r = l.app_icon(cell);
                    icon(app, r);
                    if l.names_fit() {
                        let top = r.y + r.h + s(4.0);
                        let name = Rect { x: cell.x + s(6.0), y: top, w: cell.w - s(12.0), h: s(17.0) };
                        write(app.name, &fonts.name, name, if i == f.app { &text } else { &dim });
                    }
                    // Znacznik jak w doku rustyfiles: kropka, a pod wybranym programem szersza kreska.
                    let (w, h) = (if i == f.app { s(16.0) } else { s(4.0) }, s(4.0));
                    let mark = Rect { x: cell.x + (cell.w - w) / 2.0, y: cell.y + cell.h - s(7.0), w, h };
                    rt.FillRoundedRectangle(&rounded(mark, h / 2.0), if i == f.app { &accent } else { &dim });
                    if app.windows > 1 {
                        let count = app.windows.to_string();
                        let h = s(18.0);
                        let w = h.max(s(9.0) * count.len() as f32 + s(6.0));
                        let badge = Rect { x: r.x + r.w - w * 0.55, y: r.y - s(4.0), w, h };
                        rt.FillRoundedRectangle(&rounded(badge, h / 2.0), &accent);
                        write(&count, &fonts.badge, badge, &on_accent);
                    }
                }
                return Ok(());
            }

            // Nagłówek: pełny tytuł wybranego okna albo wpisywany tekst.
            if !f.query.is_empty() {
                write(&format!("Szukaj:  {}", f.query), &fonts.head, f.stage.head, &text);
            } else if let Some(w) = f.windows.get(f.window) {
                write(w.title, &fonts.head, f.stage.head, &text);
            }

            // Okna wybranego programu.
            for (i, w) in f.windows.iter().enumerate() {
                if !w.live {
                    rt.FillRoundedRectangle(&rounded(w.at.image, s(10.0)), &dock);
                    if let Some(app) = f.apps.get(f.app) {
                        let side = s(72.0).min(w.at.image.h * 0.6);
                        let (x, y) = (w.at.image.x + (w.at.image.w - side) / 2.0, w.at.image.y + (w.at.image.h - side) / 2.0);
                        icon(app, Rect { x, y, w: side, h: side });
                    }
                }
                let chosen = i == f.window && f.windows.len() > 1;
                if chosen {
                    rt.DrawRoundedRectangle(&rounded(w.at.image.grow(s(4.0)), s(11.0)), &accent, s(2.5), None);
                }
                let hovered = matches!(f.hover, Some(Hit::Window(n) | Hit::Close(n)) if n == i);
                let caption = l.caption(w.at.cell);
                let side = if hovered { caption.h + s(4.0) } else { 0.0 };
                let label = Rect { x: caption.x + side, w: (caption.w - 2.0 * side).max(1.0), ..caption };
                match (f.windows.len() > 1, w.live) {
                    (true, true) => write(w.title, &fonts.caption, label, if chosen { &text } else { &dim }),
                    (true, false) => write(&format!("{}  (zminimalizowane)", w.title), &fonts.caption, label, &dim),
                    (false, false) => write("Zminimalizowane", &fonts.caption, label, &dim),
                    (false, true) => {}
                }
                if hovered {
                    let close = l.close(w.at.cell);
                    rt.FillRoundedRectangle(&rounded(close, close.h / 2.0), &active);
                    write("\u{2715}", &fonts.badge, close, &text);
                }
            }

            if f.hints {
                let hint = "Tab  program     `  okno     Pisz, aby szukać     Del  zamknij     Esc  anuluj";
                write(hint, &fonts.name, f.stage.footer, &dim);
            }
            Ok(())
        }
    }
}

const PIXELS: D2D1_PIXEL_FORMAT =
    D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED };

/// Zwraca gotową do rysowania ikonę, w razie potrzeby tworząc ją z zapamiętanych pikseli.
fn bitmap<K: std::hash::Hash + Eq + Clone>(
    rt: &ID2D1DeviceContext,
    source: &HashMap<K, Pixels>,
    cache: &mut HashMap<K, ID2D1Bitmap1>,
    key: &K,
) -> Option<ID2D1Bitmap1> {
    if let Some(b) = cache.get(key) {
        return Some(b.clone());
    }
    let p = source.get(key)?;
    let props = D2D1_BITMAP_PROPERTIES1 { pixelFormat: PIXELS, dpiX: 96.0, dpiY: 96.0, ..Default::default() };
    let size = D2D_SIZE_U { width: p.width, height: p.height };
    let b = unsafe { rt.CreateBitmap(size, Some(p.data.as_ptr() as *const _), p.width * 4, &props) }.ok()?;
    cache.insert(key.clone(), b.clone());
    Some(b)
}

fn image(rt: &ID2D1DeviceContext, b: &ID2D1Bitmap1, r: Rect) {
    unsafe { rt.DrawBitmap(b, Some(&rect(r)), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None) }
}

fn color(c: Rgba, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: c.0, g: c.1, b: c.2, a: c.3 * a }
}

fn rect(r: Rect) -> D2D_RECT_F {
    D2D_RECT_F { left: r.x, top: r.y, right: r.x + r.w, bottom: r.y + r.h }
}

fn rounded(r: Rect, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect: rect(r), radiusX: radius, radiusY: radius }
}

/// Komunikat o błędzie, np. gdy nie da się podłączyć do klawiatury.
pub fn error_box(message: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
    unsafe {
        MessageBoxW(None, &HSTRING::from(message), w!("Lepszy Alt+Tab"), MB_ICONERROR);
    }
}
