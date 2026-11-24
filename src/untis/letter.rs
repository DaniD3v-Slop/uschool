//! The Entschuldigung PDF (German, A4; AI-written). It is signed afterwards with ID Austria, so the end of the
//! page stays empty. Helvetica is one of the PDF base fonts: nothing is embedded, text is WinAnsi.

use jiff::civil::Date;
use pdf_writer::{Content, Finish, Name, Pdf, Rect, Ref, Str, TextStr};

use super::{
    DayView,
    model::{format_date, format_day, format_range, format_units},
};

const PAGE: (f32, f32) = (595.276, 841.89);
const MARGIN: f32 = 56.0;
const WIDTH: f32 = PAGE.0 - 2.0 * MARGIN;
const BOTTOM: f32 = PAGE.1 - MARGIN;
const COLUMNS: [f32; 4] = [0.22, 0.22, 0.20, 0.36];
const PAD: f32 = 5.0;
const GAP: f32 = 6.0;

#[derive(Clone, Copy)]
struct Style {
    bold: bool,
    size: f32,
    leading: f32,
    gray: bool,
}

const BASE: Style = Style { bold: false, size: 10.5, leading: 14.7, gray: false };
const BOLD: Style = Style { bold: true, ..BASE };
const TITLE: Style = Style { bold: true, size: 16.0, leading: 22.4, gray: false };
const HEAD: Style = Style { bold: true, size: 9.5, leading: 13.3, gray: false };
const SMALL: Style = Style { bold: false, size: 9.0, leading: 12.6, gray: true };

/// Glyph widths (1/1000 em) of WinAnsi codes 32 to 255, from Adobe's Helvetica AFM files.
#[rustfmt::skip]
const HELVETICA: [u16; 224] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556, 556, 556, 556, 556,
    556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833,
    722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556,
    556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334,
    260, 334, 584, 0, 556, 0, 222, 556, 333, 1000, 556, 556, 333, 1000, 667, 333, 1000, 0, 611, 0, 0, 222, 222, 333,
    333, 350, 556, 1000, 333, 1000, 500, 333, 944, 0, 500, 667, 278, 333, 556, 556, 556, 556, 260, 556, 333, 737, 370,
    556, 584, 333, 737, 333, 400, 584, 333, 333, 333, 556, 537, 278, 333, 333, 365, 556, 834, 834, 834, 611, 667, 667,
    667, 667, 667, 667, 1000, 722, 667, 667, 667, 667, 278, 278, 278, 278, 722, 722, 778, 778, 778, 778, 778, 584, 778,
    722, 722, 722, 722, 667, 667, 611, 556, 556, 556, 556, 556, 556, 889, 500, 556, 556, 556, 556, 278, 278, 278, 278,
    556, 556, 556, 556, 556, 556, 556, 584, 611, 556, 556, 556, 556, 500, 556, 500,
];

#[rustfmt::skip]
const HELVETICA_BOLD: [u16; 224] = [
    278, 333, 474, 556, 556, 889, 722, 238, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556, 556, 556, 556, 556,
    556, 556, 556, 333, 333, 584, 584, 584, 611, 975, 722, 722, 722, 722, 667, 611, 778, 722, 278, 556, 722, 611, 833,
    722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 333, 278, 333, 584, 556, 333, 556, 611, 556, 611,
    556, 333, 611, 611, 278, 278, 556, 278, 889, 611, 611, 611, 611, 389, 556, 333, 611, 556, 778, 556, 556, 500, 389,
    280, 389, 584, 0, 556, 0, 278, 556, 500, 1000, 556, 556, 333, 1000, 667, 333, 1000, 0, 611, 0, 0, 278, 278, 500,
    500, 350, 556, 1000, 333, 1000, 556, 333, 944, 0, 500, 667, 278, 333, 556, 556, 556, 556, 280, 556, 333, 737, 370,
    556, 584, 333, 737, 333, 400, 584, 333, 333, 333, 611, 556, 278, 333, 333, 365, 556, 834, 834, 834, 611, 722, 722,
    722, 722, 722, 722, 1000, 722, 667, 667, 667, 667, 278, 278, 278, 278, 722, 722, 778, 778, 778, 778, 778, 584, 778,
    722, 722, 722, 722, 667, 667, 611, 556, 556, 556, 556, 556, 556, 889, 556, 556, 556, 556, 556, 278, 278, 278, 278,
    611, 611, 611, 611, 611, 611, 611, 584, 611, 611, 611, 611, 611, 556, 611, 556,
];

/// The WinAnsi code of `c`; characters outside it print as `?`.
fn winansi(c: char) -> u8 {
    const SPECIAL: [(char, u8); 27] = [
        ('€', 128),
        ('‚', 130),
        ('ƒ', 131),
        ('„', 132),
        ('…', 133),
        ('†', 134),
        ('‡', 135),
        ('ˆ', 136),
        ('‰', 137),
        ('Š', 138),
        ('‹', 139),
        ('Œ', 140),
        ('Ž', 142),
        ('‘', 145),
        ('’', 146),
        ('“', 147),
        ('”', 148),
        ('•', 149),
        ('–', 150),
        ('—', 151),
        ('˜', 152),
        ('™', 153),
        ('š', 154),
        ('›', 155),
        ('œ', 156),
        ('ž', 158),
        ('Ÿ', 159),
    ];
    match c {
        ' '..='~' | '\u{a0}'..='\u{ff}' => c as u8,
        _ => SPECIAL.iter().find(|s| s.0 == c).map_or(b'?', |s| s.1),
    }
}

fn width(text: &str, style: Style) -> f32 {
    let table = if style.bold { &HELVETICA_BOLD } else { &HELVETICA };
    let units: u32 = text.chars().map(|c| u32::from(table[usize::from(winansi(c) - 32)])).sum();
    units as f32 * style.size / 1000.0
}

struct Line {
    text: String,
    style: Style,
}

/// `text` broken into lines of at most `max` points; newlines break, too long words are cut.
fn wrap(text: &str, style: Style, max: f32) -> Vec<Line> {
    let mut lines = vec![];
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split(|c: char| c.is_whitespace()).filter(|w| !w.is_empty()) {
            let joined = if line.is_empty() { word.to_owned() } else { format!("{line} {word}") };
            if width(&joined, style) <= max {
                line = joined;
                continue;
            }
            if !line.is_empty() {
                lines.push(Line { text: std::mem::take(&mut line), style });
            }
            for c in word.chars() {
                if !line.is_empty() && width(&format!("{line}{c}"), style) > max {
                    lines.push(Line { text: std::mem::take(&mut line), style });
                }
                line.push(c);
            }
        }
        lines.push(Line { text: line, style });
    }
    lines
}

fn height(lines: &[Line]) -> f32 {
    lines.iter().map(|l| l.style.leading).sum()
}

/// Lays out the pages top-down; `y` is the distance from the top of the page.
struct Writer {
    pages: Vec<Content>,
    y: f32,
}

impl Writer {
    fn page(&mut self) -> &mut Content {
        self.pages.last_mut().expect("a page")
    }

    fn new_page(&mut self) {
        self.pages.push(Content::new());
        self.y = MARGIN;
    }

    fn text(&mut self, x: f32, top: f32, line: &Line) {
        let baseline = PAGE.1 - top - (line.style.leading + line.style.size * 0.7) / 2.0;
        let bytes: Vec<u8> = line.text.chars().map(|c| if c.is_control() { b' ' } else { winansi(c) }).collect();
        let gray = if line.style.gray { 0.267 } else { 0.0 };
        let font = Name(if line.style.bold { b"F2" } else { b"F1" });
        let page = self.page();
        page.set_fill_rgb(gray, gray, gray);
        page.begin_text().set_font(font, line.style.size).next_line(x, baseline).show(Str(&bytes)).end_text();
    }

    /// Lines from `top` down; returns the height used.
    fn lines(&mut self, x: f32, top: f32, lines: &[Line]) -> f32 {
        let mut y = top;
        for line in lines {
            self.text(x, y, line);
            y += line.style.leading;
        }
        y - top
    }

    fn paragraph(&mut self, lines: &[Line]) {
        let y = self.y;
        self.y += self.lines(MARGIN, y, lines);
    }

    fn rule(&mut self, top: f32, width: f32, gray: f32) {
        let y = PAGE.1 - top;
        let page = self.page();
        page.set_line_width(width).set_stroke_rgb(gray, gray, gray);
        page.move_to(MARGIN, y).line_to(MARGIN + WIDTH, y).stroke();
    }

    /// One table row with its cells side by side and a line below.
    fn row(&mut self, cells: &[Vec<Line>]) {
        let mut x = MARGIN;
        let mut tallest: f32 = 0.0;
        for (cell, share) in cells.iter().zip(COLUMNS) {
            tallest = tallest.max(self.lines(x, self.y + PAD, cell));
            x += WIDTH * share;
        }
        self.y += tallest + 2.0 * PAD;
        self.rule(self.y, 0.5, 0.733);
    }
}

fn cell_width(column: usize) -> f32 {
    WIDTH * COLUMNS[column] - if column + 1 < COLUMNS.len() { GAP } else { 0.0 }
}

fn header_row() -> Vec<Vec<Line>> {
    ["Datum", "Uhrzeit", "Stunden", "Grund"].iter().map(|h| vec![Line { text: (*h).into(), style: HEAD }]).collect()
}

fn day_row(day: &DayView) -> Vec<Vec<Line>> {
    let (mut times, mut units) = (vec![], vec![]);
    for a in &day.absences {
        times.extend(wrap(&format_range(a.start, a.end), BASE, cell_width(1)));
        if a.late {
            times.extend(wrap(&format!("Verspätung, {} Min.", a.late_minutes), SMALL, cell_width(1)));
        } else if a.late_minutes > 0 {
            times.extend(wrap(&format!("davon {} Min. Verspätung", a.late_minutes), SMALL, cell_width(1)));
        }
        let listed = format_units(&a.units);
        units.extend(wrap(if listed.is_empty() { "-" } else { &listed }, BASE, cell_width(2)));
    }
    vec![wrap(&format_day(day.date), BASE, cell_width(0)), times, units, wrap(day.reason.trim(), BASE, cell_width(3))]
}

fn row_height(cells: &[Vec<Line>]) -> f32 {
    cells.iter().map(|c| height(c)).fold(0.0, f32::max) + 2.0 * PAD
}

pub fn render(name: &str, klasse: &str, place: &str, today: Date, days: &[DayView]) -> Vec<u8> {
    let mut w = Writer { pages: vec![], y: 0.0 };
    w.new_page();

    let left = [Line { text: name.into(), style: BOLD }, Line { text: format!("Klasse {klasse}"), style: BASE }];
    let dated = if place.is_empty() { "Am".to_owned() } else { format!("{place}, am") };
    let right = Line { text: format!("{dated} {}", format_date(today)), style: BASE };
    w.text(MARGIN + WIDTH - width(&right.text, BASE), w.y, &right);
    w.paragraph(&left);

    w.y += 36.0;
    w.paragraph(&[Line { text: "Entschuldigung".into(), style: TITLE }]);
    w.y += 12.0;
    let many = if days.len() > 1 { "an den folgenden Tagen" } else { "am folgenden Tag" };
    w.paragraph(&wrap(&format!("Hiermit entschuldige ich mein Fernbleiben vom Unterricht {many}:"), BASE, WIDTH));
    w.y += 14.0;

    // The header row repeats on every page; a row taller than a page continues on the next.
    let header = || {
        let h = header_row();
        move |w: &mut Writer| {
            w.rule(w.y, 1.0, 0.6);
            w.row(&h);
        }
    };
    header()(&mut w);
    let mut rows_on_page = false;
    for day in days {
        let mut cells = day_row(day);
        while row_height(&cells) > BOTTOM - w.y {
            if rows_on_page {
                w.new_page();
                header()(&mut w);
                rows_on_page = false;
                continue;
            }
            let room = BOTTOM - w.y - 2.0 * PAD;
            let mut rest = vec![];
            for cell in &mut cells {
                let mut used = 0.0;
                let fit = cell.iter().take_while(|l| {
                    used += l.style.leading;
                    used <= room
                });
                let n = fit.count().max(1).min(cell.len());
                rest.push(cell.split_off(n));
            }
            w.row(&cells);
            w.new_page();
            header()(&mut w);
            cells = rest;
        }
        w.row(&cells);
        rows_on_page = true;
    }

    // The closing with room for the ID Austria signature block, never split from each other.
    let closing = 28.0 + BASE.leading + 4.0 + BASE.leading + 140.0;
    if w.y + closing > BOTTOM {
        w.new_page();
    }
    w.y += 28.0;
    w.paragraph(&[Line { text: "Mit freundlichen Grüßen".into(), style: BASE }]);
    w.y += 4.0;
    w.paragraph(&wrap(name, BASE, WIDTH));

    finish(w.pages, name)
}

fn finish(pages: Vec<Content>, name: &str) -> Vec<u8> {
    let (catalog, tree, regular, bold, info) = (Ref::new(1), Ref::new(2), Ref::new(3), Ref::new(4), Ref::new(5));
    let ids: Vec<(Ref, Ref)> = (0..pages.len() as i32).map(|i| (Ref::new(6 + 2 * i), Ref::new(7 + 2 * i))).collect();

    let mut pdf = Pdf::new();
    pdf.catalog(catalog).pages(tree).lang(TextStr("de-AT"));
    pdf.pages(tree).kids(ids.iter().map(|p| p.0)).count(ids.len() as i32);
    for (font, base) in [(regular, "Helvetica"), (bold, "Helvetica-Bold")] {
        pdf.type1_font(font).base_font(Name(base.as_bytes())).encoding_predefined(Name(b"WinAnsiEncoding"));
    }
    let title = format!("Entschuldigung {name}");
    pdf.document_info(info).title(TextStr(&title)).author(TextStr(name));

    for ((page_id, content_id), content) in ids.into_iter().zip(pages) {
        let mut page = pdf.page(page_id);
        page.media_box(Rect::new(0.0, 0.0, PAGE.0, PAGE.1)).parent(tree).contents(content_id);
        page.resources().fonts().pair(Name(b"F1"), regular).pair(Name(b"F2"), bold);
        page.finish();
        pdf.stream(content_id, &content.finish());
    }
    pdf.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_follow_the_afm() {
        // "Hello World" in Helvetica is 5167 units.
        assert!((width("Hello World", Style { size: 1000.0, ..BASE }) - 5167.0).abs() < 0.01);
        assert_eq!(winansi('ß'), 223);
        assert_eq!(winansi('€'), 128);
        assert_eq!(winansi('✓'), b'?');
    }

    #[test]
    fn long_words_and_newlines_wrap() {
        let lines = wrap("Arzt\nsehr lange Begründung", BASE, 60.0);
        assert!(lines.len() >= 3 && lines[0].text == "Arzt");
        assert!(lines.iter().all(|l| width(&l.text, BASE) <= 60.0));
        let cut = wrap(&"x".repeat(200), BASE, 50.0);
        assert!(cut.len() > 1 && cut.iter().map(|l| l.text.len()).sum::<usize>() == 200);
    }
}
