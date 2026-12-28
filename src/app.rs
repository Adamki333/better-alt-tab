//! Logika przełącznika: otwieranie, wybór, wyszukiwanie i przełączanie okien.

use std::sync::atomic::Ordering::SeqCst;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Result};

use rf_glass::{GlassOptions, GlassState, Shadow};

use crate::layout::{Layout, Panel, Rect};
use crate::render::{AppView, Frame, Hit, Renderer, WindowView};
use crate::settings::{self, Material, Settings, Theme};
use crate::winlist::{Item, Tracker, hwnd, matches, normalize};
use crate::{hook, icons, tray};

const TIMER_SHOW: usize = 1;
const TIMER_WATCH: usize = 2;
const TIMER_REVEAL: usize = 3;
/// Najdłuższe czekanie na szkło. Pierwsze otwarcie uruchamia silnik i trwa dłużej niż następne.
const GLASS_WAIT: Duration = Duration::from_millis(180);
/// Krótkie Alt+Tab przełącza od razu, bez pokazywania okna.
const SHOW_DELAY_MS: u32 = 110;
const WATCH_MS: u32 = 60;

struct Entry {
    item: Item,
    thumb: Option<isize>,
    /// Rozmiar okna; zera oznaczają brak podglądu.
    size: (f32, f32),
}

/// Okna jednego programu, od ostatnio używanego.
struct Group {
    key: String,
    name: String,
    windows: Vec<usize>,
}

struct Session {
    id: u32,
    entries: Vec<Entry>,
    /// Programy z oknami pasującymi do wyszukiwania.
    groups: Vec<Group>,
    app: usize,
    window: usize,
    query: String,
    /// Istnieje dopiero, gdy przełącznik jest na ekranie.
    layout: Option<Layout>,
    theme: Theme,
    highlight: Rect,
    /// Obecny kształt górnego panelu.
    panel: Rect,
    glass: bool,
    shown_at: Instant,
    /// Czy minęła chwila odróżniająca szybkie Alt+Tab od przytrzymania.
    wanted: bool,
    revealed: bool,
    /// Obecny kształt paska programów.
    dock: Rect,
    /// Kiedy pokazały się okna bieżącego programu (dla animacji wejścia).
    entered: Instant,
    last_frame: Option<Instant>,
    cursor: POINT,
    mouse_moved: bool,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    alt_up_ticks: u32,
    wheel: i32,
}

pub struct App {
    /// Panel z oknami; odbiera też komunikaty i liczniki czasu.
    window: HWND,
    /// Panel z programami.
    dock: HWND,
    renderer: Renderer,
    pub tracker: Tracker,
    pub settings: Settings,
    pub tray_icon: HICON,
    loader: Sender<Item>,
    session: Option<Session>,
    animate: bool,
    /// Ile klatek szkła miał każdy panel w chwili otwarcia.
    presented: [u64; 2],
}

impl App {
    pub fn new(window: HWND, dock: HWND) -> Result<Self> {
        let settings = Settings::load();
        hook::SAME_APP.store(settings.same_app, SeqCst);
        let mut app = Self {
            window,
            dock,
            renderer: Renderer::new()?,
            tracker: Tracker::default(),
            settings,
            tray_icon: tray::make_icon(),
            loader: icons::start(window),
            session: None,
            animate: true,
            presented: [0; 2],
        };
        // Ikony i nazwy wczytujemy z góry, żeby pierwsze otwarcie było natychmiastowe.
        for item in app.tracker.list(None).0 {
            let _ = app.loader.send(item);
        }
        Ok(app)
    }

    // --- początek i koniec sesji ---

    pub fn start(&mut self, id: u32, same_app: bool, back: bool) {
        self.close();
        let front = unsafe { GetForegroundWindow() };
        let monitor = unsafe { MonitorFromWindow(front, MONITOR_DEFAULTTOPRIMARY) };
        let (items, first_is_front) = self.tracker.list(self.settings.this_monitor_only.then_some(monitor));
        if items.is_empty() {
            hook::end(id);
            return;
        }
        self.renderer.retain_icons(|h| unsafe { IsWindow(Some(hwnd(h))) }.as_bool(), |k| items.iter().any(|i| i.key == k));
        for item in &items {
            let _ = self.loader.send(item.clone());
        }
        let entries: Vec<Entry> = items.into_iter().map(|item| Entry { item, thumb: None, size: (0.0, 0.0) }).collect();
        let groups = group(&entries, "");
        // Alt+Tab wybiera poprzedni program, a Alt+` poprzednie okno tego samego programu.
        let (mut app, mut window) = (0, 0);
        let first = groups[0].windows.len();
        if same_app {
            window = if back { first - 1 } else { (first_is_front && first > 1) as usize };
        } else if back {
            app = groups.len() - 1;
        } else if first_is_front && groups.len() > 1 {
            app = 1;
        } else if first_is_front && first > 1 {
            window = 1; // otwarty jest tylko jeden program
        }
        self.session = Some(Session {
            id,
            entries,
            groups,
            app,
            window,
            query: String::new(),
            layout: None,
            theme: Theme::current(),
            highlight: Rect::default(),
            panel: Rect::default(),
            glass: false,
            shown_at: Instant::now(),
            wanted: false,
            revealed: false,
            dock: Rect::default(),
            entered: Instant::now(),
            last_frame: None,
            cursor: POINT::default(),
            mouse_moved: false,
            hover: None,
            pressed: None,
            alt_up_ticks: 0,
            wheel: 0,
        });
        unsafe {
            SetTimer(Some(self.window), TIMER_SHOW, SHOW_DELAY_MS, None);
            SetTimer(Some(self.window), TIMER_WATCH, WATCH_MS, None);
        }
        // Szkło zaczyna się rysować od razu, więc po krótkiej chwili nie trzeba już na nie czekać.
        self.prepare();
    }

    /// Chowa przełącznik bez zmiany okna.
    pub fn close(&mut self) {
        let Some(s) = self.session.take() else { return };
        hook::end(s.id);
        unsafe {
            let _ = KillTimer(Some(self.window), TIMER_SHOW);
            let _ = KillTimer(Some(self.window), TIMER_WATCH);
            let _ = KillTimer(Some(self.window), TIMER_REVEAL);
        }
        set_cloak(self.window, true);
        set_cloak(self.dock, true);
        // Samo ukrycie w kompozytorze nie wystarcza: po zamknięciu aktywnego programu Windows mógłby
        // wybrać nasze niewidoczne okno jako następne.
        unsafe {
            let _ = ShowWindow(self.window, SW_HIDE);
            let _ = ShowWindow(self.dock, SW_HIDE);
        }
        for thumb in s.entries.iter().filter_map(|e| e.thumb) {
            unsafe {
                let _ = DwmUnregisterThumbnail(thumb);
            }
        }
    }

    pub fn commit(&mut self, id: u32) {
        if self.session.as_ref().is_some_and(|s| s.id == id) {
            self.switch();
        }
    }

    fn switch(&mut self) {
        let target = self.session.as_ref().and_then(|s| s.current()).map(|e| e.item.hwnd);
        self.close();
        if let Some(h) = target {
            activate(hwnd(h));
            self.tracker.touch(h);
        }
    }

    // --- pokazywanie ---

    /// Pokazuje przełącznik, gdy tylko będzie gotowy.
    fn show(&mut self) {
        if let Some(s) = self.session.as_mut() {
            s.wanted = true;
        }
        unsafe {
            let _ = KillTimer(Some(self.window), TIMER_SHOW);
        }
        self.reveal();
    }

    /// Układa oba panele i zaczyna rysować szkło, ale niczego jeszcze nie pokazuje.
    fn prepare(&mut self) {
        let panels = self.panels();
        let Some(s) = self.session.as_mut() else { return };
        unsafe {
            let monitor = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY);
            let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(monitor, &mut info);
            let area = info.rcWork;
            let (mut dpi, mut dpi_y) = (96, 96);
            let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
            let (w, h) = ((area.right - area.left) as f32, (area.bottom - area.top) as f32);
            let apps = group(&s.entries, "").len();
            let layout = Layout::new(apps, w * 0.92, h * 0.92, dpi as f32 / 96.0, self.settings.size, self.settings.hints);

            // Środek ekranu wypada w połowie zwykłego panelu z paskiem; wyższe panele rosną w górę.
            let (top, usual) = layout.usual();
            let x = area.left + ((w - layout.width) / 2.0) as i32;
            let y = area.top + (((h - usual) / 2.0 - top).max(h * 0.02)) as i32;
            for (window, panel) in panels {
                let r = layout.window(panel);
                set_cloak(window, true);
                let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
                let (px, py) = (x + r.x as i32, y + r.y as i32);
                let _ = SetWindowPos(window, Some(HWND_TOPMOST), px, py, r.w as i32, r.h as i32, SWP_NOACTIVATE);
            }

            for e in &mut s.entries {
                if !e.item.minimized {
                    e.thumb = DwmRegisterThumbnail(self.window, hwnd(e.item.hwnd)).ok();
                    let size = e.thumb.and_then(|t| DwmQueryThumbnailSourceSize(t).ok()).unwrap_or_default();
                    e.size = (size.cx as f32, size.cy as f32);
                }
            }
            s.highlight = layout.app(s.app, s.groups.len());
            s.panel = layout.stage(&s.sizes()).panel;
            s.dock = layout.dock_for(s.groups.len());
            s.entered = Instant::now();
            s.layout = Some(layout);

            let mut on = BOOL::from(true);
            let _ = SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                Some(&mut on as *mut _ as *mut _),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            );
            self.animate = on.as_bool();
        }
        self.attach_glass();
    }

    fn panels(&self) -> [(HWND, Panel); 2] {
        [(self.dock, Panel::Apps), (self.window, Panel::Windows)]
    }

    // --- szkło ---

    fn attach_glass(&mut self) {
        let panels = self.panels();
        let Some(s) = self.session.as_mut() else { return };
        s.glass = s.theme.material == Material::Glass;
        s.shown_at = Instant::now();
        if !s.glass {
            return panels.iter().for_each(|p| rf_glass::detach(p.0.0 as isize));
        }
        rf_glass::set_look(s.theme.glass);
        for (window, panel) in panels {
            let h = window.0 as isize;
            rf_glass::set_opening(h, true); // szkło ma się narysować, zanim odsłonimy okno
            let Some(options) = s.glass_options(panel) else { continue };
            self.presented[panel as usize] = rf_glass::present_seq(h);
            // Po błędzie próbujemy od nowa przy każdym otwarciu, np. gdy sterownik już wstał.
            if matches!(rf_glass::state(h), GlassState::Failed(_)) {
                rf_glass::detach(h);
            }
            rf_glass::attach_with(h, options);
            rf_glass::shown(h);
        }
    }

    /// Odsłania okna, gdy szkło jest już narysowane, a najpóźniej po krótkiej chwili.
    fn reveal(&mut self) {
        let Some(s) = self.session.as_mut() else { return };
        if s.layout.is_none() || s.revealed || !s.wanted {
            return;
        }
        let handles = [(self.dock, Panel::Apps), (self.window, Panel::Windows)].map(|(w, p)| (w.0 as isize, p));
        let failed = handles.iter().any(|&(h, _)| matches!(rf_glass::state(h), GlassState::Failed(_)));
        let ready = handles.iter().all(|&(h, p)| rf_glass::present_seq(h) != self.presented[p as usize]);
        if s.glass && !failed && !ready && s.shown_at.elapsed() < GLASS_WAIT {
            unsafe {
                SetTimer(Some(self.window), TIMER_REVEAL, 10, None);
            }
            return;
        }
        // Gdy szkło nie działa, malujemy zwykłe tło.
        s.glass = s.glass && handles.iter().all(|&(h, _)| rf_glass::state(h) == GlassState::Running);
        s.revealed = true;
        let _ = unsafe { GetCursorPos(&mut s.cursor) };
        s.entered = Instant::now();
        unsafe {
            let _ = KillTimer(Some(self.window), TIMER_REVEAL);
        }
        self.paint();
        for (window, _) in self.panels() {
            set_cloak(window, false);
            rf_glass::set_opening(window.0 as isize, false);
        }
    }

    pub fn paint(&mut self) {
        let Some(s) = self.session.as_mut() else { return };
        let Some(layout) = s.layout.clone() else { return };
        if !s.revealed {
            return;
        }

        // Podświetlenie dojeżdża płynnie do wybranego programu.
        let goal = layout.app(s.app, s.groups.len());
        let now = Instant::now();
        let dt = s.last_frame.map_or(0.008, |t| (now - t).as_secs_f32().min(0.05));
        let k = if self.animate { 1.0 - (-dt / 0.035).exp() } else { 1.0 };
        let x = s.highlight.x + (goal.x - s.highlight.x) * k;
        s.highlight = Rect { x: if (goal.x - x).abs() < 0.5 { goal.x } else { x }, ..goal };

        // Okna programu wysuwają się znad paska i pojawiają stopniowo.
        let t = if self.animate { (s.entered.elapsed().as_secs_f32() / 0.16).min(1.0) } else { 1.0 };
        let eased = 1.0 - (1.0 - t).powi(3);
        let rise = ((1.0 - eased) * 18.0 * layout.scale).round();

        // Górny panel płynnie dopasowuje się do okien programu.
        let stage = layout.stage(&s.sizes());
        let ease = |a: f32, b: f32| if (b - a).abs() < 0.5 { b } else { a + (b - a) * k };
        let (from, to) = (s.panel, stage.panel);
        let bottom = to.y + to.h;
        let h = ease(from.h, to.h);
        s.panel = Rect { x: ease(from.x, to.x), y: bottom - h, w: ease(from.w, to.w), h };
        let reshaped = s.panel != from;
        let (dock_from, dock_to) = (s.dock, layout.dock_for(s.groups.len()));
        s.dock = Rect { x: ease(dock_from.x, dock_to.x), w: ease(dock_from.w, dock_to.w), ..dock_to };
        let dock_reshaped = s.dock != dock_from;
        let moving = s.highlight != goal || t < 1.0 || s.panel != to || s.dock != dock_to;
        s.last_frame = moving.then_some(now);

        let empty = Vec::new();
        let shown = s.groups.get(s.app).map_or(&empty, |g| &g.windows);
        let mut windows = Vec::with_capacity(shown.len());
        for (&n, &cell) in shown.iter().zip(&stage.cells) {
            let e = &s.entries[n];
            let mut at = cell;
            at.image.y += rise;
            windows.push(WindowView { title: &e.item.title, at, live: e.thumb.is_some() });
        }

        // Podglądy pozostałych programów są ukryte.
        for (n, e) in s.entries.iter().enumerate() {
            let Some(thumb) = e.thumb else { continue };
            let mut p = DWM_THUMBNAIL_PROPERTIES { dwFlags: DWM_TNP_VISIBLE, ..Default::default() };
            if let Some(i) = shown.iter().position(|&x| x == n) {
                let r = windows[i].at.image; // DWM liczy położenie od rogu panelu
                let corner = layout.window(Panel::Windows);
                let r = Rect { x: r.x - corner.x, y: r.y - corner.y, ..r };
                p.dwFlags |= DWM_TNP_RECTDESTINATION | DWM_TNP_OPACITY;
                p.fVisible = true.into();
                p.opacity = (eased * 255.0) as u8;
                p.rcDestination =
                    RECT { left: r.x as i32, top: r.y as i32, right: (r.x + r.w) as i32, bottom: (r.y + r.h) as i32 };
            }
            unsafe {
                let _ = DwmUpdateThumbnailProperties(thumb, &p);
            }
        }

        let apps = s.groups.iter().map(|g| AppView {
            key: &g.key,
            name: &g.name,
            hwnd: s.entries[g.windows[0]].item.hwnd,
            windows: g.windows.len(),
        });
        let frame = Frame {
            layout: &layout,
            stage: &stage,
            panel: s.panel,
            dock: s.dock,
            glass: s.glass,
            theme: s.theme.clone(),
            apps: apps.collect(),
            windows,
            app: s.app,
            window: s.window,
            highlight: s.highlight,
            hover: s.hover,
            query: &s.query,
            hints: self.settings.hints,
        };
        for (changed, window, panel) in [(reshaped, self.window, Panel::Windows), (dock_reshaped, self.dock, Panel::Apps)] {
            if let Some(options) = s.glass_options(panel).filter(|_| changed) {
                rf_glass::set_options(window.0 as isize, options);
            }
        }
        for (window, panel) in [(self.dock, Panel::Apps), (self.window, Panel::Windows)] {
            if self.renderer.draw(window, panel, &frame).is_err() {
                let _ = self.renderer.draw(window, panel, &frame);
            }
        }
        if moving {
            self.redraw();
        }
    }

    fn redraw(&self) {
        unsafe {
            let _ = InvalidateRect(Some(self.window), None, false);
        }
    }

    // --- klawiatura ---

    pub fn key(&mut self, id: u32, vk: u16, shift: bool, repeat: bool) {
        if self.session.as_ref().is_none_or(|s| s.id != id) {
            return;
        }
        self.show();
        let Some(s) = self.session.as_mut() else { return };
        s.hover = None;
        let key = VIRTUAL_KEY(vk);
        match key {
            VK_TAB => s.step_app(if shift { -1 } else { 1 }, !repeat),
            VK_OEM_3 => s.step_window(if shift { -1 } else { 1 }, !repeat),
            VK_RIGHT => s.step_app(1, !repeat),
            VK_LEFT => s.step_app(-1, !repeat),
            VK_DOWN => s.step_window(1, !repeat),
            VK_UP => s.step_window(-1, !repeat),
            VK_HOME => s.select_app(0),
            VK_END => s.select_app(s.groups.len().saturating_sub(1)),
            VK_ESCAPE if !repeat => return self.close(),
            VK_RETURN if !repeat => return self.switch(),
            VK_DELETE if !repeat => {
                let window = s.window;
                return self.close_window(window);
            }
            VK_BACK => {
                if s.query.pop().is_some() {
                    self.filter();
                }
            }
            _ => {
                let typed = match vk {
                    0x30..=0x39 => Some((b'0' + (vk - 0x30) as u8) as char),
                    0x60..=0x69 => Some((b'0' + (vk - 0x60) as u8) as char),
                    0x41..=0x5A => Some((b'a' + (vk - 0x41) as u8) as char),
                    0x20 if !s.query.is_empty() => Some(' '),
                    _ => None,
                };
                match typed {
                    // Cyfra bez wyszukiwania wybiera program o tym numerze.
                    Some(c @ '1'..='9') if s.query.is_empty() => {
                        let i = c as usize - '1' as usize;
                        if i < s.groups.len() {
                            s.select_app(i);
                            return self.switch();
                        }
                    }
                    Some(c) if s.query.len() < 40 => {
                        s.query.push(c);
                        self.filter();
                    }
                    _ => {}
                }
            }
        }
        self.redraw();
    }

    /// Układa programy od nowa po zmianie wyszukiwania i wybiera pierwszy z nich.
    fn filter(&mut self) {
        let Some(s) = self.session.as_mut() else { return };
        s.groups = group(&s.entries, &normalize(&s.query));
        s.hover = None;
        s.pressed = None;
        s.app = usize::MAX; // wymusza animację wejścia
        s.select_app(0);
        if let Some(l) = &s.layout {
            s.highlight = l.app(0, s.groups.len());
        }
        self.redraw();
    }

    // --- mysz ---

    fn hit(&self, on: HWND, x: i32, y: i32) -> Option<Hit> {
        let s = self.session.as_ref()?;
        let l = s.layout.as_ref()?;
        let panel = l.window(if on == self.dock { Panel::Apps } else { Panel::Windows });
        let inside = |r: Rect| r.contains(x as f32 + panel.x, y as f32 + panel.y);
        if on == self.dock {
            return (0..s.groups.len()).find(|&i| inside(l.app(i, s.groups.len()))).map(Hit::App);
        }
        let cells = l.stage(&s.sizes()).cells;
        let i = cells.iter().position(|c| inside(c.cell))?;
        Some(if inside(l.close(cells[i].cell)) { Hit::Close(i) } else { Hit::Window(i) })
    }

    pub fn mouse_move(&mut self, on: HWND, x: i32, y: i32) {
        let hit = self.hit(on, x, y);
        let Some(s) = self.session.as_mut().filter(|s| s.revealed) else { return };
        // Kursor leżący pod otwieranym oknem nie może sam zmienić wyboru.
        if !s.mouse_moved {
            let mut p = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut p);
            }
            if (p.x - s.cursor.x).abs() + (p.y - s.cursor.y).abs() < 4 {
                return;
            }
            s.mouse_moved = true;
        }
        if s.hover != hit {
            s.hover = hit;
            match hit {
                Some(Hit::App(i)) => s.select_app(i),
                Some(Hit::Window(i) | Hit::Close(i)) => s.window = i,
                None => {}
            }
            self.redraw();
        }
    }

    pub fn mouse_down(&mut self, on: HWND, x: i32, y: i32) {
        let hit = self.hit(on, x, y);
        if let Some(s) = self.session.as_mut() {
            s.pressed = hit;
        }
    }

    pub fn mouse_up(&mut self, on: HWND, x: i32, y: i32, middle: bool) {
        let hit = self.hit(on, x, y);
        let Some(s) = self.session.as_mut() else { return };
        let pressed = s.pressed.take();
        match hit.filter(|_| hit == pressed) {
            Some(Hit::Close(i)) => self.close_window(i),
            Some(Hit::Window(i)) if middle => self.close_window(i),
            Some(Hit::Window(i)) => {
                s.window = i;
                self.switch();
            }
            Some(Hit::App(i)) if !middle => {
                s.select_app(i);
                self.switch();
            }
            _ => {}
        }
    }

    /// Jeden krok na pełny ząbek kółka; gładziki wysyłają wiele małych ruchów.
    pub fn wheel(&mut self, delta: i32) {
        if let Some(s) = self.session.as_mut() {
            s.wheel += delta;
            let steps = s.wheel / 120;
            if steps != 0 {
                s.wheel -= steps * 120;
                s.hover = None;
                s.step_app(-steps as isize, true);
                self.redraw();
            }
        }
    }

    // --- pozostałe ---

    /// Prosi okno o zamknięcie. Znika z listy dopiero, gdy naprawdę się zamknie.
    fn close_window(&mut self, i: usize) {
        if let Some(e) = self.session.as_ref().and_then(|s| s.entry(i)) {
            unsafe {
                let _ = PostMessageW(Some(hwnd(e.item.hwnd)), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0));
            }
        }
    }

    pub fn timer(&mut self, id: usize) {
        match id {
            TIMER_SHOW => self.show(),
            TIMER_WATCH => self.watch(),
            TIMER_REVEAL => self.reveal(),
            _ => {}
        }
    }

    /// Pilnuje sesji: usuwa zamknięte okna i kończy ją, gdy puszczenie Alt nas ominęło
    /// (np. przez ekran blokady).
    fn watch(&mut self) {
        let Some(s) = self.session.as_mut() else { return };
        s.alt_up_ticks = if hook::key_down(VK_MENU) { 0 } else { s.alt_up_ticks + 1 };
        if s.alt_up_ticks >= 3 {
            return self.close();
        }
        // Szkło uruchomiło się dopiero po pokazaniu okna, np. przy pierwszym użyciu.
        let glass_runs = [self.window, self.dock].iter().all(|w| rf_glass::state(w.0 as isize) == GlassState::Running);
        if s.revealed && !s.glass && s.theme.material == Material::Glass && glass_runs {
            s.glass = true;
            unsafe {
                let _ = InvalidateRect(Some(self.window), None, false);
            }
        }
        let gone = |e: &Entry| unsafe { !IsWindowVisible(hwnd(e.item.hwnd)).as_bool() };
        if !s.entries.iter().any(gone) {
            return;
        }
        let selected = s.groups.get(s.app).map(|g| g.key.clone());
        let chosen = s.current().map(|e| e.item.hwnd);
        let window = s.window;
        let app = s.app;
        s.entries.retain(|e| {
            let dead = gone(e);
            if let (true, Some(t)) = (dead, e.thumb) {
                unsafe {
                    let _ = DwmUnregisterThumbnail(t);
                }
            }
            !dead
        });
        if s.entries.is_empty() {
            return self.close();
        }
        // Zostajemy przy tym samym programie, a gdy zniknął, przy sąsiednim.
        s.groups = group(&s.entries, &normalize(&s.query));
        s.hover = None;
        s.pressed = None;
        let last = s.groups.len().saturating_sub(1);
        let same = selected.and_then(|key| s.groups.iter().position(|g| g.key == key));
        s.app = same.unwrap_or(app.min(last));
        s.window = match (same, s.groups.get(s.app)) {
            (Some(_), Some(g)) => {
                let kept = g.windows.iter().position(|&n| Some(s.entries[n].item.hwnd) == chosen);
                kept.unwrap_or(window.min(g.windows.len() - 1))
            }
            _ => 0,
        };
        if let Some(l) = &s.layout {
            s.highlight = l.app(s.app, s.groups.len());
        }
        self.redraw();
    }

    pub fn icons_ready(&mut self) {
        for l in icons::take_ready() {
            self.renderer.set_icons(l.hwnd, l.key, l.small, l.big);
        }
        self.redraw();
    }

    pub fn foreground_changed(&mut self, h: HWND) {
        self.tracker.touch(h.0 as isize);
    }

    /// Wykonuje polecenie z menu. Zwraca true, gdy trzeba zakończyć program.
    pub fn command(&mut self, cmd: usize) -> bool {
        let s = &mut self.settings;
        match cmd {
            tray::CMD_ENABLED => {
                hook::ENABLED.fetch_xor(true, SeqCst);
            }
            tray::CMD_AUTOSTART => settings::set_autostart(!settings::autostart()),
            tray::CMD_HINTS => s.hints = !s.hints,
            tray::CMD_MONITOR => s.this_monitor_only = !s.this_monitor_only,
            tray::CMD_SAME_APP => {
                s.same_app = !s.same_app;
                hook::SAME_APP.store(s.same_app, SeqCst);
            }
            tray::CMD_QUIT => return true,
            c if (tray::CMD_SIZE..tray::CMD_SIZE + 3).contains(&c) => s.size = (c - tray::CMD_SIZE) as u32,
            _ => return false,
        }
        s.save();
        false
    }
}

impl Session {
    /// Kształt szkła panelu wewnątrz jego okna.
    fn glass_options(&self, panel: Panel) -> Option<GlassOptions> {
        let l = self.layout.as_ref()?;
        let window = l.window(panel);
        let r = if panel == Panel::Windows { self.panel } else { self.dock };
        Some(GlassOptions {
            radius_px: Some(l.radius()),
            cut_corners: true,
            shape: Some([r.x - window.x, r.y - window.y, r.w, r.h]),
            shadow: Some(Shadow::SOFT),
            ..GlassOptions::window(self.theme.dark)
        })
    }

    /// Rozmiary okien wybranego programu.
    fn sizes(&self) -> Vec<(f32, f32)> {
        self.groups.get(self.app).map_or(Vec::new(), |g| g.windows.iter().map(|&n| self.entries[n].size).collect())
    }

    fn current(&self) -> Option<&Entry> {
        self.entry(self.window)
    }

    /// Okno wybranego programu o danym numerze.
    fn entry(&self, i: usize) -> Option<&Entry> {
        self.groups.get(self.app)?.windows.get(i).map(|&n| &self.entries[n])
    }

    fn select_app(&mut self, i: usize) {
        if i != self.app {
            self.app = i;
            self.window = 0;
            self.entered = Instant::now();
        }
    }

    fn step_app(&mut self, by: isize, wrap: bool) {
        if let Some(i) = step(self.app, by, self.groups.len(), wrap) {
            self.select_app(i);
        }
    }

    fn step_window(&mut self, by: isize, wrap: bool) {
        let count = self.groups.get(self.app).map_or(0, |g| g.windows.len());
        if let Some(i) = step(self.window, by, count, wrap) {
            self.window = i;
        }
    }
}

/// Przesuwa wybór. Przytrzymany klawisz zatrzymuje się na końcu listy zamiast krążyć.
fn step(from: usize, by: isize, count: usize, wrap: bool) -> Option<usize> {
    let n = count as isize;
    let next = from as isize + by;
    (n > 0).then(|| if wrap { next.rem_euclid(n) } else { next.clamp(0, n - 1) } as usize)
}

/// Łączy okna w programy. Kolejność wynika z ostatnio używanego okna każdego programu.
fn group(entries: &[Entry], query: &str) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for (n, e) in entries.iter().enumerate().filter(|(_, e)| matches(&e.item.search, query)) {
        match groups.iter_mut().find(|g| g.key == e.item.key) {
            Some(g) => g.windows.push(n),
            None => {
                let name = if e.item.app.is_empty() { &e.item.title } else { &e.item.app };
                groups.push(Group { key: e.item.key.clone(), name: name.clone(), windows: vec![n] });
            }
        }
    }
    groups
}

/// Ukrywa okno na poziomie kompozytora. Dzięki temu pojawia się od razu z gotową zawartością.
pub fn set_cloak(window: HWND, hidden: bool) {
    let v = hidden as i32;
    unsafe {
        let _ = DwmSetWindowAttribute(window, DWMWA_CLOAK, &v as *const _ as *const _, 4);
    }
}

fn activate(h: HWND) {
    unsafe {
        // Jeśli okno ma otwarte okienko dialogowe, to ono ma dostać klawiaturę.
        let popup = GetLastActivePopup(h);
        let blocked = !IsWindowEnabled(h).as_bool();
        let target = if blocked && !popup.is_invalid() && IsWindowVisible(popup).as_bool() { popup } else { h };
        hook::send_dummy_key();
        if IsIconic(h).as_bool() {
            SwitchToThisWindow(h, true);
        } else if !SetForegroundWindow(target).as_bool() {
            SwitchToThisWindow(target, true);
        }
    }
}

