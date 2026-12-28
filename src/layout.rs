//! Rozmieszczenie dwóch osobnych paneli: u góry nagłówek i okna wybranego programu,
//! pod nim pasek programów. Oba mają wspólny układ współrzędnych, w pikselach ekranu.

#[derive(Clone, Copy, PartialEq)]
pub enum Panel {
    Windows,
    Apps,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    /// Powiększa (lub przy ujemnej wartości zmniejsza) prostokąt z każdej strony.
    pub fn grow(&self, d: f32) -> Rect {
        Rect { x: self.x - d, y: self.y - d, w: self.w + 2.0 * d, h: self.h + 2.0 * d }
    }
}

/// Stałe części układu, liczone raz na sesję.
#[derive(Clone, Debug)]
pub struct Layout {
    pub scale: f32,
    pub width: f32,
    /// Największy obszar, jaki może zająć górny panel. Sam panel dopasowuje się do okien.
    pub area: Rect,
    /// Panel z programami.
    pub dock: Rect,
    cell: f32,
    preview_h: f32,
    hints: bool,
}

/// Okno wybranego programu: całe pole z podpisem i sam podgląd.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    pub cell: Rect,
    pub image: Rect,
}

/// Górny panel dla konkretnego programu.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Stage {
    pub panel: Rect,
    pub head: Rect,
    pub footer: Rect,
    pub cells: Vec<Cell>,
}

/// Promień narożników, taki jak w doku rustyfiles.
const RADIUS: f32 = 24.0;
const SHADOW: f32 = 30.0;
const PAD: f32 = 22.0;
const TOP: f32 = 14.0;
const HEAD: f32 = 34.0;
const SPACE: f32 = 12.0;
const GAP: f32 = 20.0;
const CAPTION: f32 = 34.0;
const DOCK_H: f32 = 104.0;
const DOCK_PAD: f32 = 8.0;
/// Odstęp między panelami, w którym widać pulpit.
const SPLIT: f32 = 14.0;
const CELL: f32 = 104.0;
const FOOTER: f32 = 26.0;
/// Najmniejsza szerokość pola okna i całego panelu, żeby podpis i tytuł były czytelne.
const MIN_CELL: f32 = 120.0;
const MIN_PANEL: f32 = 340.0;

impl Layout {
    pub fn new(apps: usize, max_w: f32, max_h: f32, scale: f32, size: u32, hints: bool) -> Self {
        let s = |v: f32| v * scale;
        let count = apps.max(1) as f32;
        let preview_h = s([205.0, 275.0, 370.0][size.min(2) as usize]);
        let cell = s(CELL).min((max_w - s(DOCK_PAD * 2.0)) / count).floor();
        let dock_w = (cell * count + s(DOCK_PAD * 2.0)).ceil();
        let dock_h = s(DOCK_H).ceil();

        let area_w = max_w.min(preview_h * 5.6 + s(PAD * 2.0)).floor();
        let chrome = s(TOP * 2.0 + HEAD + SPACE) + if hints { s(FOOTER) } else { 0.0 };
        let area_h = (preview_h * 1.8 + s(CAPTION * 2.0 + GAP) + chrome).min(max_h - dock_h - s(SPLIT)).floor();
        let width = area_w.max(dock_w);
        let area = Rect { x: ((width - area_w) / 2.0).floor(), y: 0.0, w: area_w, h: area_h };
        let dock = Rect { x: ((width - dock_w) / 2.0).floor(), y: area_h + s(SPLIT).round(), w: dock_w, h: dock_h };
        Self { scale, width, area, dock, cell, preview_h, hints }
    }

    /// Okno systemowe panelu: większe od szkła, bo mieści jeszcze jego cień.
    pub fn window(&self, panel: Panel) -> Rect {
        let r = if panel == Panel::Windows { self.area } else { self.dock };
        // Pasek ma najmniejszą szerokość także wtedy, gdy otwarty jest tylko jeden program.
        let r = if panel == Panel::Apps && self.dock_for(0).w > r.w { self.dock_for(0) } else { r };
        r.grow((SHADOW * self.scale).round())
    }

    pub fn radius(&self) -> f32 {
        RADIUS * self.scale
    }

    /// Pionowe położenie zwykłego panelu z jednym rzędem okien: górna krawędź i wysokość razem z paskiem.
    pub fn usual(&self) -> (f32, f32) {
        let s = |v: f32| v * self.scale;
        let footer = if self.hints { s(FOOTER) } else { 0.0 };
        let panel = (self.preview_h + s(CAPTION + TOP * 2.0 + HEAD + SPACE) + footer).min(self.area.h);
        let top = self.area.h - panel;
        (top, self.dock.y + self.dock.h - top)
    }

    /// Pasek programów dopasowany do ich liczby, np. podczas wyszukiwania.
    pub fn dock_for(&self, count: usize) -> Rect {
        // Najmniejsza szerokość mieści napis o braku wyników.
        let w = (self.cell * count as f32 + 2.0 * DOCK_PAD * self.scale).max(230.0 * self.scale).ceil().min(self.width);
        let center = self.dock.x + self.dock.w / 2.0;
        Rect { x: (center - w / 2.0).round(), w, ..self.dock }
    }

    /// Pole programu na dolnym pasku.
    pub fn app(&self, i: usize, count: usize) -> Rect {
        let p = DOCK_PAD * self.scale;
        let left = self.dock.x + (self.dock.w - self.cell * count as f32) / 2.0;
        Rect { x: (left + i as f32 * self.cell).round(), y: self.dock.y + p, w: self.cell, h: self.dock.h - 2.0 * p }
    }

    /// Ikona w polu programu; przy bardzo wielu programach maleje, a nazwy znikają.
    pub fn app_icon(&self, app: Rect) -> Rect {
        let side = (44.0 * self.scale).min(app.w * 0.7).round();
        let top = if self.names_fit() { 5.0 * self.scale } else { (app.h - side) / 2.0 };
        Rect { x: (app.x + (app.w - side) / 2.0).round(), y: (app.y + top).round(), w: side, h: side }
    }

    pub fn names_fit(&self) -> bool {
        self.cell >= 72.0 * self.scale
    }

    /// Układa okna o podanych rozmiarach w wyśrodkowanych rzędach i dopasowuje do nich panel.
    /// Panel stoi zawsze tuż nad paskiem programów i rośnie w górę.
    pub fn stage(&self, sizes: &[(f32, f32)]) -> Stage {
        let s = |v: f32| v * self.scale;
        let (gap, caption, footer_h) = (s(GAP), s(CAPTION), if self.hints { s(FOOTER) } else { 0.0 });
        let max_w = self.area.w - s(PAD * 2.0);
        let max_h = self.area.h - s(TOP * 2.0 + HEAD + SPACE) - footer_h;

        // Zmniejszamy wysokość podglądu, aż wszystkie rzędy się zmieszczą.
        let mut h = self.preview_h;
        let rows = loop {
            let rows = flow(sizes, h, max_w, gap, s(MIN_CELL).min(h * 1.2));
            let tall: f32 = rows.iter().map(|r| r.height + caption).sum::<f32>() + gap * (rows.len().max(1) - 1) as f32;
            if tall <= max_h || h < 8.0 {
                break rows;
            }
            h *= 0.95;
        };

        let inner_w = rows.iter().map(|r| r.width).fold(s(MIN_PANEL).min(max_w), f32::max).ceil();
        let inner_h = (rows.iter().map(|r| r.height + caption).sum::<f32>() + gap * (rows.len().max(1) - 1) as f32).ceil();
        let w = inner_w + s(PAD * 2.0);
        let height = (inner_h + s(TOP * 2.0 + HEAD + SPACE) + footer_h).ceil();
        let panel =
            Rect { x: (self.area.x + (self.area.w - w) / 2.0).round(), y: self.area.y + self.area.h - height, w, h: height };
        let head = Rect { x: panel.x + s(PAD), y: panel.y + s(TOP), w: inner_w, h: s(HEAD) };

        let mut cells = Vec::with_capacity(sizes.len());
        let mut y = head.y + head.h + s(SPACE);
        for row in &rows {
            let mut x = head.x + (inner_w - row.width) / 2.0;
            for &(cell_w, iw, ih) in &row.items {
                let cell = Rect { x: x.round(), y: y.round(), w: cell_w, h: row.height + caption };
                // Podglądy stoją na wspólnej linii, tuż nad podpisami.
                let image = Rect {
                    x: (x + (cell_w - iw) / 2.0).round(),
                    y: (y + row.height - ih).round(),
                    w: iw.round(),
                    h: ih.round(),
                };
                cells.push(Cell { cell, image });
                x += cell_w + gap;
            }
            y += row.height + caption + gap;
        }
        let footer = Rect { x: head.x, y: panel.y + panel.h - s(TOP * 0.6) - footer_h, w: inner_w, h: footer_h };
        Stage { panel, head, footer, cells }
    }

    pub fn caption(&self, cell: Rect) -> Rect {
        let h = CAPTION * self.scale;
        let top = 8.0 * self.scale;
        Rect { y: cell.y + cell.h - h + top, h: h - top, ..cell }
    }

    /// Przycisk zamykania w podpisie okna.
    pub fn close(&self, cell: Rect) -> Rect {
        let c = self.caption(cell);
        Rect { x: c.x + c.w - c.h, y: c.y, w: c.h, h: c.h }
    }
}

struct Row {
    /// Szerokość pola oraz szerokość i wysokość podglądu.
    items: Vec<(f32, f32, f32)>,
    width: f32,
    height: f32,
}

/// Dzieli okna na rzędy przy danej wysokości podglądu, z zachowaniem proporcji i bez powiększania.
fn flow(sizes: &[(f32, f32)], h: f32, max_w: f32, gap: f32, min_cell: f32) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    for &(sw, sh) in sizes {
        let (sw, sh) = if sw > 0.0 && sh > 0.0 { (sw, sh) } else { (1.3 * h, h) };
        let k = (h / sh).min(h * 2.2 / sw).min(max_w / sw).min(1.0);
        let (iw, ih) = (sw * k, sh * k);
        let cell = iw.max(min_cell);
        match rows.last_mut() {
            Some(r) if r.width + gap + cell <= max_w => {
                r.width += gap + cell;
                r.height = r.height.max(ih);
                r.items.push((cell, iw, ih));
            }
            _ => rows.push(Row { items: vec![(cell, iw, ih)], width: cell, height: ih }),
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZES: [(f32, f32); 6] =
        [(2560.0, 1400.0), (700.0, 450.0), (500.0, 900.0), (3840.0, 500.0), (90.0, 60.0), (0.0, 0.0)];

    #[test]
    fn wszystko_miesci_sie_na_ekranie() {
        for (w, h, scale) in
            [(1920.0, 1040.0, 1.0), (2560.0, 1400.0, 1.25), (1366.0, 728.0, 1.0), (1080.0, 1880.0, 1.0), (1920.0, 1020.0, 1.5)]
        {
            for size in 0..3 {
                for apps in [1, 2, 8, 15, 30] {
                    let l = Layout::new(apps, w * 0.9, h * 0.9, scale, size, true);
                    assert!(l.width <= w * 0.9 + 1.0 && l.dock.y + l.dock.h <= h * 0.9 + 1.0, "{l:?}");
                    assert!(l.area.y + l.area.h < l.dock.y);
                    let last = l.app(apps - 1, apps);
                    assert!(l.app(0, apps).x >= l.dock.x && last.x + last.w <= l.dock.x + l.dock.w + 1.0);
                    for count in [0, 1, 2, 3, 5, 9, 25] {
                        let sizes: Vec<_> = (0..count).map(|i| SIZES[i % SIZES.len()]).collect();
                        let st = l.stage(&sizes);
                        let info = format!("{count} okien, {w}x{h}, rozmiar {size}: {st:?}");
                        let p = st.panel;
                        assert!(p.x >= l.area.x - 1.0 && p.x + p.w <= l.area.x + l.area.w + 1.0 && p.y >= -1.0, "{info}");
                        assert_eq!(st.cells.len(), count);
                        for c in &st.cells {
                            assert!(c.cell.x >= p.x && c.cell.x + c.cell.w <= p.x + p.w, "{info}");
                            assert!(c.cell.y >= st.head.y + st.head.h && c.cell.y + c.cell.h <= p.y + p.h, "{info}");
                            assert!(c.image.w >= 1.0 && c.image.h >= 1.0, "{info}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn panel_jest_tak_szeroki_jak_okna() {
        let l = Layout::new(8, 2300.0, 1250.0, 1.0, 1, false);
        let one = l.stage(&[(1000.0, 600.0)]);
        assert_eq!(one.panel.w, (1000.0f32 * 275.0 / 600.0).ceil() + 2.0 * PAD);
        let three = l.stage(&[(1000.0, 600.0); 3]);
        assert!(three.panel.w > 2.5 * one.panel.w && three.panel.h == one.panel.h);
        // Oba stoją tuż nad paskiem.
        assert_eq!(one.panel.y + one.panel.h, three.panel.y + three.panel.h);
        assert_eq!(l.stage(&[(200.0, 100.0)]).cells[0].image.w, 200.0);
    }
}
