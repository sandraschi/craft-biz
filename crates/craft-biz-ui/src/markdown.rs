//! A small Markdown renderer for help text and project docs.
//!
//! Written for the Help Center (CRAFT_MENU_BAR_STANDARD 2B.2) because the general-purpose
//! viewer it replaces could not do what help text needs: table cells that wrap instead of
//! being cut off at the right edge, bold in a real bold face, inline code on the text
//! baseline, and a line height of at least 1.4. It covers what `HELP.md`, `README.md` and the
//! docs use: headings, paragraphs, bullet and numbered lists (nested), bold, italic, strike,
//! inline code, code blocks, block quotes, rules, links and tables. Images and raw HTML show
//! as plain text.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use egui::text::{LayoutJob, TextFormat};
use egui::{Align, Color32, FontFamily, FontId, Galley, Sense, Stroke, Ui, Vec2};
use pulldown_cmark::{Alignment, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use crate::theme::{bold, inline_code};

/// Line height as a multiple of the font size (2B.2 rule 2: at least 1.4).
const LINE_HEIGHT: f32 = 1.45;
/// Indent of one list level, in points.
const LIST_INDENT: f32 = 22.0;
/// Space inside a table cell, left/right and top/bottom.
const CELL_PAD: Vec2 = Vec2::new(8.0, 5.0);
/// A table column never gets narrower than this, even when the pane is tiny.
const MIN_COL: f32 = 48.0;

/// One run of text with its inline style.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: Option<String>,
}

/// A run of styled text: a paragraph, a heading, a table cell.
pub type Inline = Vec<Span>;

/// A block of a Markdown document.
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Heading(u8, Inline),
    Paragraph(Inline),
    List {
        start: Option<u64>,
        items: Vec<Vec<Block>>,
    },
    Code(String),
    Quote(Vec<Block>),
    Rule,
    Table {
        align: Vec<Alignment>,
        header: Vec<Inline>,
        rows: Vec<Vec<Inline>>,
    },
}

/// Parses Markdown into blocks.
pub fn parse(md: &str) -> Vec<Block> {
    let opts = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut p = BlockParser::default();
    for ev in Parser::new_ext(md, opts) {
        p.event(ev);
    }
    p.finish()
}

/// Containers that are open while parsing.
enum Frame {
    Root(Vec<Block>),
    Quote(Vec<Block>),
    List {
        start: Option<u64>,
        items: Vec<Vec<Block>>,
    },
    Item(Vec<Block>),
}

impl Frame {
    fn blocks(&mut self) -> Option<&mut Vec<Block>> {
        match self {
            Frame::Root(b) | Frame::Quote(b) | Frame::Item(b) => Some(b),
            Frame::List { .. } => None,
        }
    }
}

/// Where inline text goes while it is being collected.
enum Leaf {
    None,
    Heading(u8),
    Paragraph,
    Code,
    Cell,
}

struct BlockParser {
    stack: Vec<Frame>,
    leaf: Leaf,
    inline: Inline,
    code: String,
    bold: u32,
    italic: u32,
    strike: u32,
    link: Vec<String>,
    // Table under construction.
    table_align: Vec<Alignment>,
    table_header: Vec<Inline>,
    table_rows: Vec<Vec<Inline>>,
    table_row: Vec<Inline>,
    in_head: bool,
}

impl Default for BlockParser {
    fn default() -> Self {
        Self {
            stack: vec![Frame::Root(Vec::new())],
            leaf: Leaf::None,
            inline: Vec::new(),
            code: String::new(),
            bold: 0,
            italic: 0,
            strike: 0,
            link: Vec::new(),
            table_align: Vec::new(),
            table_header: Vec::new(),
            table_rows: Vec::new(),
            table_row: Vec::new(),
            in_head: false,
        }
    }
}

impl BlockParser {
    fn push_block(&mut self, b: Block) {
        // A tight list item has no paragraph around its text; text and nested blocks land
        // straight in the item.
        for f in self.stack.iter_mut().rev() {
            if let Some(blocks) = f.blocks() {
                blocks.push(b);
                return;
            }
        }
    }

    fn text(&mut self, t: &str, code: bool) {
        if matches!(self.leaf, Leaf::Code) {
            self.code.push_str(t);
            return;
        }
        if matches!(self.leaf, Leaf::None) {
            // Text directly in a tight list item: an implicit paragraph.
            self.leaf = Leaf::Paragraph;
        }
        let span = Span {
            text: t.to_string(),
            bold: self.bold > 0,
            italic: self.italic > 0,
            strike: self.strike > 0,
            code,
            link: self.link.last().cloned(),
        };
        match self.inline.last_mut() {
            Some(last)
                if !code
                    && !last.code
                    && last.bold == span.bold
                    && last.italic == span.italic
                    && last.strike == span.strike
                    && last.link == span.link =>
            {
                last.text.push_str(t);
            }
            _ => self.inline.push(span),
        }
    }

    /// Ends an implicit paragraph (text in a tight list item) before a new block starts.
    fn close_implicit(&mut self) {
        if matches!(self.leaf, Leaf::Paragraph) && !self.inline.is_empty() {
            let inline = std::mem::take(&mut self.inline);
            self.push_block(Block::Paragraph(inline));
            self.leaf = Leaf::None;
        }
    }

    fn event(&mut self, ev: Event<'_>) {
        match ev {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(t) => self.text(&t, false),
            Event::Code(t) => self.text(&t, true),
            Event::InlineMath(t) | Event::DisplayMath(t) => self.text(&t, true),
            Event::Html(t) | Event::InlineHtml(t) => {
                if matches!(self.leaf, Leaf::Code) {
                    self.code.push_str(&t);
                } else {
                    self.text(t.trim_end_matches('\n'), false);
                }
            }
            Event::SoftBreak => self.text(" ", false),
            Event::HardBreak => self.text("\n", false),
            Event::Rule => {
                self.close_implicit();
                self.push_block(Block::Rule);
            }
            Event::TaskListMarker(done) => self.text(if done { "[x] " } else { "[ ] " }, false),
            Event::FootnoteReference(t) => self.text(&format!("[{t}]"), false),
        }
    }

    fn start(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Paragraph => {
                self.close_implicit();
                self.leaf = Leaf::Paragraph;
            }
            Tag::Heading { level, .. } => {
                self.close_implicit();
                self.leaf = Leaf::Heading(heading_level(level));
            }
            Tag::CodeBlock(_) => {
                self.close_implicit();
                self.leaf = Leaf::Code;
                self.code.clear();
            }
            Tag::BlockQuote(_) => {
                self.close_implicit();
                self.stack.push(Frame::Quote(Vec::new()));
            }
            Tag::List(start) => {
                self.close_implicit();
                self.stack.push(Frame::List {
                    start,
                    items: Vec::new(),
                });
            }
            Tag::Item => self.stack.push(Frame::Item(Vec::new())),
            Tag::Table(align) => {
                self.close_implicit();
                self.table_align = align;
                self.table_header.clear();
                self.table_rows.clear();
            }
            Tag::TableHead => {
                self.in_head = true;
                self.table_row.clear();
            }
            Tag::TableRow => self.table_row.clear(),
            Tag::TableCell => {
                self.leaf = Leaf::Cell;
                self.inline.clear();
            }
            Tag::Strong => self.bold += 1,
            Tag::Emphasis => self.italic += 1,
            Tag::Strikethrough => self.strike += 1,
            Tag::Link { dest_url, .. } => self.link.push(dest_url.to_string()),
            // An image shows its alt text in italics (a README badge reads "License: MIT").
            Tag::Image { .. } => self.italic += 1,
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => {
                let inline = std::mem::take(&mut self.inline);
                if !inline.is_empty() {
                    self.push_block(Block::Paragraph(inline));
                }
                self.leaf = Leaf::None;
            }
            TagEnd::Heading(_) => {
                let level = match self.leaf {
                    Leaf::Heading(l) => l,
                    _ => 6,
                };
                let inline = std::mem::take(&mut self.inline);
                self.push_block(Block::Heading(level, inline));
                self.leaf = Leaf::None;
            }
            TagEnd::CodeBlock => {
                let code = std::mem::take(&mut self.code);
                self.push_block(Block::Code(code.trim_end_matches('\n').to_string()));
                self.leaf = Leaf::None;
            }
            TagEnd::BlockQuote(_) => {
                self.close_implicit();
                if let Some(Frame::Quote(blocks)) = self.stack.pop() {
                    self.push_block(Block::Quote(blocks));
                }
            }
            TagEnd::Item => {
                self.close_implicit();
                if let Some(Frame::Item(blocks)) = self.stack.pop() {
                    if let Some(Frame::List { items, .. }) = self.stack.last_mut() {
                        items.push(blocks);
                    }
                }
            }
            TagEnd::List(_) => {
                self.close_implicit();
                if let Some(Frame::List { start, items }) = self.stack.pop() {
                    self.push_block(Block::List { start, items });
                }
            }
            TagEnd::TableCell => {
                let cell = std::mem::take(&mut self.inline);
                self.table_row.push(cell);
                self.leaf = Leaf::None;
            }
            TagEnd::TableHead => {
                self.table_header = std::mem::take(&mut self.table_row);
                self.in_head = false;
            }
            TagEnd::TableRow => {
                let row = std::mem::take(&mut self.table_row);
                self.table_rows.push(row);
            }
            TagEnd::Table => {
                let b = Block::Table {
                    align: std::mem::take(&mut self.table_align),
                    header: std::mem::take(&mut self.table_header),
                    rows: std::mem::take(&mut self.table_rows),
                };
                self.push_block(b);
            }
            TagEnd::Strong => self.bold = self.bold.saturating_sub(1),
            TagEnd::Emphasis => self.italic = self.italic.saturating_sub(1),
            TagEnd::Strikethrough => self.strike = self.strike.saturating_sub(1),
            TagEnd::Link => {
                self.link.pop();
            }
            TagEnd::Image => {
                self.italic = self.italic.saturating_sub(1);
                self.text(" ", false);
            }
            _ => {}
        }
    }

    fn finish(mut self) -> Vec<Block> {
        self.close_implicit();
        while self.stack.len() > 1 {
            // Unbalanced input cannot happen with pulldown-cmark; fold anything left over.
            match self.stack.pop() {
                Some(Frame::Quote(b)) | Some(Frame::Item(b)) => {
                    for x in b {
                        self.push_block(x);
                    }
                }
                Some(Frame::List { start, items }) => self.push_block(Block::List { start, items }),
                _ => {}
            }
        }
        match self.stack.pop() {
            Some(Frame::Root(b)) => b,
            _ => Vec::new(),
        }
    }
}

fn heading_level(l: HeadingLevel) -> u8 {
    match l {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

/// Parsed documents, so a long README is not parsed again on every frame.
#[derive(Default)]
pub struct MarkdownCache {
    docs: HashMap<u64, Arc<Vec<Block>>>,
}

impl MarkdownCache {
    pub fn blocks(&mut self, md: &str) -> Arc<Vec<Block>> {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        md.hash(&mut h);
        let key = h.finish();
        if self.docs.len() > 64 {
            self.docs.clear();
        }
        self.docs
            .entry(key)
            .or_insert_with(|| Arc::new(parse(md)))
            .clone()
    }
}

/// Text sizes and colours for one render, taken from the current style.
struct Look {
    body: f32,
    mono: f32,
    text: Color32,
    strong: Color32,
    weak: Color32,
    link: Color32,
    code_bg: Color32,
    rule: Color32,
    stripe: Color32,
    head_bg: Color32,
    /// Bold face, or the text face when the app did not install the suite fonts.
    bold: FontFamily,
    /// Monospace on the text baseline, or plain monospace without the suite fonts.
    code: FontFamily,
}

impl Look {
    fn of(ui: &Ui) -> Self {
        let v = ui.visuals();
        let body = egui::TextStyle::Body.resolve(ui.style()).size;
        let mono = egui::TextStyle::Monospace.resolve(ui.style()).size;
        let (has_bold, has_code) = ui.fonts(|f| {
            let fam = &f.definitions().families;
            (fam.contains_key(&bold()), fam.contains_key(&inline_code()))
        });
        Self {
            bold: if has_bold {
                bold()
            } else {
                FontFamily::Proportional
            },
            code: if has_code {
                inline_code()
            } else {
                FontFamily::Monospace
            },
            body,
            mono,
            text: v.text_color(),
            strong: v.strong_text_color(),
            weak: v.weak_text_color(),
            link: v.hyperlink_color,
            code_bg: v.code_bg_color,
            rule: v.widgets.noninteractive.bg_stroke.color,
            stripe: v.faint_bg_color,
            head_bg: v.extreme_bg_color,
        }
    }

    fn heading_size(&self, level: u8) -> f32 {
        match level {
            1 => self.body * 1.6,
            2 => self.body * 1.35,
            3 => self.body * 1.15,
            _ => self.body,
        }
    }
}

/// Builds the layout job for a run of inline text.
fn inline_job(spans: &[Span], look: &Look, size: f32, force_bold: bool, wrap: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap;
    for s in spans {
        let is_bold = force_bold || s.bold;
        let mut f = TextFormat {
            font_id: if s.code {
                // Inline code a little smaller than the text around it (a heading's code is
                // heading-sized), in the face that sits on the text baseline.
                FontId::new(size * 0.9, look.code.clone())
            } else if is_bold {
                FontId::new(size, look.bold.clone())
            } else {
                FontId::proportional(size)
            },
            color: if s.link.is_some() {
                look.link
            } else if is_bold {
                look.strong
            } else {
                look.text
            },
            italics: s.italic,
            line_height: Some(size * LINE_HEIGHT),
            valign: Align::Center,
            ..Default::default()
        };
        if s.code {
            f.background = look.code_bg;
        }
        if s.link.is_some() {
            f.underline = Stroke::new(1.0, look.link);
        }
        if s.strike {
            f.strikethrough = Stroke::new(1.0, f.color);
        }
        job.append(&s.text, 0.0, f);
    }
    job
}

/// The link under `pos` in a laid-out paragraph, if any.
fn link_at(galley: &Galley, spans: &[Span], local: egui::Pos2) -> Option<String> {
    if !galley.rect.contains(local) {
        return None;
    }
    let idx = galley.cursor_from_pos(local.to_vec2()).index.0;
    let mut start = 0;
    for s in spans {
        let n = s.text.chars().count();
        if idx >= start && idx < start + n {
            return s.link.clone();
        }
        start += n;
    }
    None
}

/// Opens web and mail links; relative links (to files in the repo) have nowhere to go.
fn openable(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://") || url.starts_with("mailto:")
}

/// One paragraph or heading: a selectable label, with clickable web links.
fn inline_ui(ui: &mut Ui, spans: &[Span], look: &Look, size: f32, force_bold: bool) {
    let job = inline_job(spans, look, size, force_bold, ui.available_width());
    let has_links = spans
        .iter()
        .any(|s| s.link.as_deref().is_some_and(openable));
    let label = egui::Label::new(job).selectable(true);
    let (pos, galley, resp) = label.layout_in_ui(ui);
    let resp = if has_links {
        resp.interact(Sense::click())
    } else {
        resp
    };
    let plain: String = spans.iter().map(|s| s.text.as_str()).collect();
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &plain));
    ui.painter().galley(pos, galley.clone(), look.text);
    if has_links {
        if let Some(p) = resp.hover_pos() {
            let local = (p - pos).to_pos2();
            if let Some(url) = link_at(&galley, spans, local).filter(|u| openable(u)) {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                if resp.clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                }
            }
        }
    }
}

/// Renders a document into `ui`. Text keeps to a reading column of `prose_width`; tables
/// and code blocks may use the whole available width, since they read across.
pub fn show(ui: &mut Ui, cache: &mut MarkdownCache, md: &str, prose_width: f32) {
    let blocks = cache.blocks(md);
    let look = Look::of(ui);
    let full = ui.available_width();
    ui.vertical(|ui| {
        for b in blocks.iter() {
            let wide = matches!(b, Block::Table { .. } | Block::Code(_));
            let w = if wide { full } else { prose_width.min(full) };
            ui.allocate_ui_with_layout(
                Vec2::new(w, 0.0),
                egui::Layout::top_down(Align::Min),
                |ui| {
                    ui.set_max_width(w);
                    block_ui(ui, b, &look);
                },
            );
        }
    });
}

fn blocks_ui(ui: &mut Ui, blocks: &[Block], look: &Look) {
    for b in blocks {
        block_ui(ui, b, look);
    }
}

fn block_ui(ui: &mut Ui, b: &Block, look: &Look) {
    match b {
        Block::Heading(level, spans) => {
            ui.add_space(if *level <= 2 { 10.0 } else { 6.0 });
            inline_ui(ui, spans, look, look.heading_size(*level), true);
            if *level <= 2 {
                let r = ui.available_rect_before_wrap();
                ui.painter()
                    .hline(r.x_range(), r.top() - 2.0, Stroke::new(1.0, look.rule));
            }
        }
        Block::Paragraph(spans) => inline_ui(ui, spans, look, look.body, false),
        Block::List { start, items } => list_ui(ui, *start, items, look),
        Block::Code(text) => code_ui(ui, text, look),
        Block::Quote(inner) => quote_ui(ui, inner, look),
        Block::Rule => {
            ui.add_space(4.0);
            ui.separator();
            ui.add_space(4.0);
        }
        Block::Table {
            align,
            header,
            rows,
        } => table_ui(ui, align, header, rows, look),
    }
}

fn list_ui(ui: &mut Ui, start: Option<u64>, items: &[Vec<Block>], look: &Look) {
    let marker_w = LIST_INDENT;
    for (i, item) in items.iter().enumerate() {
        ui.horizontal_top(|ui| {
            let marker = match start {
                Some(n) => format!("{}.", n + i as u64),
                None => "\u{2022}".to_string(),
            };
            let (rect, _) = ui
                .allocate_exact_size(Vec2::new(marker_w, look.body * LINE_HEIGHT), Sense::hover());
            ui.painter().text(
                rect.right_center() - Vec2::new(6.0, 0.0),
                egui::Align2::RIGHT_CENTER,
                marker,
                FontId::proportional(look.body),
                look.text,
            );
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                blocks_ui(ui, item, look);
            });
        });
    }
}

fn code_ui(ui: &mut Ui, text: &str, look: &Look) {
    egui::Frame::new()
        .fill(look.code_bg)
        .corner_radius(4.0)
        .inner_margin(egui::Margin::same(8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::horizontal()
                .id_salt(("md_code", text.len(), text.get(..text.len().min(32))))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let mut job = LayoutJob::single_section(
                        text.to_string(),
                        TextFormat {
                            font_id: FontId::monospace(look.mono),
                            color: look.text,
                            line_height: Some(look.mono * 1.35),
                            ..Default::default()
                        },
                    );
                    job.wrap.max_width = f32::INFINITY;
                    ui.add(egui::Label::new(job).selectable(true).extend());
                });
        });
}

fn quote_ui(ui: &mut Ui, inner: &[Block], look: &Look) {
    let resp = egui::Frame::new()
        .inner_margin(egui::Margin {
            left: 12,
            right: 0,
            top: 2,
            bottom: 2,
        })
        .show(ui, |ui| {
            blocks_ui(ui, inner, look);
        });
    let r = resp.response.rect;
    ui.painter()
        .vline(r.left() + 3.0, r.y_range(), Stroke::new(3.0, look.weak));
}

/// Column widths for a table: each column gets at least what its longest word needs, the
/// rest of the width goes to columns in proportion to how much more they would like. When
/// everything fits on one line, columns keep their natural width.
pub fn column_widths(natural: &[f32], minimum: &[f32], available: f32) -> Vec<f32> {
    let n = natural.len();
    if n == 0 {
        return Vec::new();
    }
    let min: Vec<f32> = minimum
        .iter()
        .zip(natural)
        .map(|(m, nat)| m.min(*nat).max(MIN_COL.min(*nat)))
        .collect();
    let total_nat: f32 = natural.iter().sum();
    if total_nat <= available {
        return natural.to_vec();
    }
    let total_min: f32 = min.iter().sum();
    if total_min >= available {
        // Not even the longest words fit: share the width evenly-ish by need, never below
        // the floor, and let the table be wider than the pane (it scrolls then).
        return min;
    }
    let spare = available - total_min;
    let want: Vec<f32> = natural
        .iter()
        .zip(&min)
        .map(|(n, m)| (n - m).max(0.0))
        .collect();
    let total_want: f32 = want.iter().sum();
    min.iter()
        .zip(&want)
        .map(|(m, w)| {
            if total_want > 0.0 {
                m + spare * w / total_want
            } else {
                m + spare / n as f32
            }
        })
        .collect()
}

/// Width of the widest word in a cell, in its own style: a column never gets narrower,
/// so words are not split in the middle ("Comma" / "nd").
fn longest_word(ui: &mut Ui, spans: &[Span], look: &Look, force_bold: bool) -> f32 {
    let mut widest = 0.0f32;
    for s in spans {
        for word in s.text.split_whitespace() {
            let one = [Span {
                text: word.to_string(),
                ..s.clone()
            }];
            let g = ui.fonts_mut(|f| {
                f.layout_job(inline_job(&one, look, look.body, force_bold, f32::INFINITY))
            });
            widest = widest.max(g.size().x);
        }
    }
    widest
}

fn table_ui(
    ui: &mut Ui,
    align: &[Alignment],
    header: &[Inline],
    rows: &[Vec<Inline>],
    look: &Look,
) {
    let ncols = header
        .len()
        .max(rows.iter().map(Vec::len).max().unwrap_or(0));
    if ncols == 0 {
        return;
    }
    let cell = |r: &[Inline], c: usize| -> Inline { r.get(c).cloned().unwrap_or_default() };
    let all_rows: Vec<(bool, Vec<Inline>)> = std::iter::once((true, header.to_vec()))
        .filter(|(_, h)| !h.is_empty())
        .chain(rows.iter().map(|r| (false, r.clone())))
        .collect();

    // Natural (one line) and minimum (longest word) width of every column. A very long token
    // (a path, a Rust module path) may still break, or one column would push the table wider
    // than the pane.
    let avail = ui.available_width();
    let word_cap = (avail * 0.4).max(MIN_COL);
    let mut natural = vec![0.0f32; ncols];
    let mut minimum = vec![0.0f32; ncols];
    for (is_head, r) in &all_rows {
        for (c, (nat, min)) in natural.iter_mut().zip(minimum.iter_mut()).enumerate() {
            let spans = cell(r, c);
            let one_line = ui.fonts_mut(|f| {
                f.layout_job(inline_job(&spans, look, look.body, *is_head, f32::INFINITY))
            });
            *nat = nat.max(one_line.size().x + 2.0 * CELL_PAD.x);
            *min =
                min.max(longest_word(ui, &spans, look, *is_head).min(word_cap) + 2.0 * CELL_PAD.x);
        }
    }
    let widths = column_widths(&natural, &minimum, avail);
    let table_w: f32 = widths.iter().sum();

    let draw = |ui: &mut Ui| {
        let left = ui.cursor().left();
        for (ri, (is_head, r)) in all_rows.iter().enumerate() {
            let galleys: Vec<Arc<Galley>> = (0..ncols)
                .map(|c| {
                    let job = inline_job(
                        &cell(r, c),
                        look,
                        look.body,
                        *is_head,
                        (widths[c] - 2.0 * CELL_PAD.x).max(1.0),
                    );
                    ui.fonts_mut(|f| f.layout_job(job))
                })
                .collect();
            let h = galleys
                .iter()
                .map(|g| g.size().y)
                .fold(look.body * LINE_HEIGHT, f32::max)
                + 2.0 * CELL_PAD.y;
            let (rect, _) = ui.allocate_exact_size(Vec2::new(table_w, h), Sense::hover());
            let painter = ui.painter();
            if *is_head {
                painter.rect_filled(rect, 0.0, look.head_bg);
            } else if ri % 2 == 0 {
                painter.rect_filled(rect, 0.0, look.stripe);
            }
            let mut x = left;
            for (c, g) in galleys.iter().enumerate() {
                let w = widths[c];
                let inner = w - 2.0 * CELL_PAD.x;
                let dx = match align.get(c) {
                    Some(Alignment::Right) => inner - g.size().x,
                    Some(Alignment::Center) => (inner - g.size().x) / 2.0,
                    _ => 0.0,
                };
                painter.galley(
                    egui::pos2(x + CELL_PAD.x + dx.max(0.0), rect.top() + CELL_PAD.y),
                    g.clone(),
                    look.text,
                );
                x += w;
                if c + 1 < ncols {
                    painter.vline(x, rect.y_range(), Stroke::new(1.0, look.rule));
                }
            }
            painter.hline(
                rect.x_range(),
                rect.bottom(),
                Stroke::new(if *is_head { 1.5 } else { 1.0 }, look.rule),
            );
        }
    };

    let outer = egui::Frame::new()
        .stroke(Stroke::new(1.0, look.rule))
        .corner_radius(3.0);
    if table_w <= avail + 0.5 {
        outer.show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            draw(ui);
        });
    } else {
        // Only when even the longest words do not fit: scroll sideways, never cut off.
        egui::ScrollArea::horizontal()
            .id_salt(("md_table", rows.len(), ncols, table_w as i32))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                outer.show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    draw(ui);
                });
            });
    }
    ui.add_space(2.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_of(spans: &Inline) -> String {
        spans.iter().map(|s| s.text.as_str()).collect()
    }

    #[test]
    fn parses_bold_code_and_links_into_spans() {
        let b = parse("Run **this** with `cmd --x` and see [docs](https://example.com).");
        let Some(Block::Paragraph(spans)) = b.first() else {
            unreachable!("not a paragraph: {b:?}")
        };
        assert!(spans.iter().any(|s| s.bold && s.text == "this"));
        assert!(spans.iter().any(|s| s.code && s.text == "cmd --x"));
        assert!(spans
            .iter()
            .any(|s| s.link.as_deref() == Some("https://example.com") && s.text == "docs"));
    }

    #[test]
    fn parses_tables_with_header_and_rows() {
        let b = parse("| A | B |\n|---|---:|\n| one | `two` |\n| three | four |\n");
        let Some(Block::Table {
            align,
            header,
            rows,
        }) = b.first()
        else {
            unreachable!("not a table: {b:?}")
        };
        assert_eq!(header.len(), 2);
        assert_eq!(text_of(&header[1]), "B");
        assert_eq!(rows.len(), 2);
        assert!(rows[0][1][0].code);
        assert_eq!(align[1], Alignment::Right);
    }

    #[test]
    fn parses_nested_and_numbered_lists() {
        let b = parse("1. First\n   - inner\n2. Second\n");
        let Some(Block::List { start, items }) = b.first() else {
            unreachable!("not a list: {b:?}")
        };
        assert_eq!(*start, Some(1));
        assert_eq!(items.len(), 2);
        assert!(matches!(items[0][1], Block::List { start: None, .. }));
    }

    #[test]
    fn keeps_code_blocks_verbatim() {
        let b = parse("```powershell\ntool run --json\n  indented\n```\n");
        assert_eq!(b[0], Block::Code("tool run --json\n  indented".into()));
    }

    #[test]
    fn natural_widths_are_kept_when_they_fit() {
        assert_eq!(
            column_widths(&[100.0, 200.0], &[50.0, 60.0], 500.0),
            vec![100.0, 200.0]
        );
    }

    #[test]
    fn a_wide_table_shrinks_to_the_pane_and_no_column_drops_below_its_longest_word() {
        let w = column_widths(&[300.0, 900.0, 600.0], &[80.0, 120.0, 90.0], 700.0);
        let total: f32 = w.iter().sum();
        assert!((total - 700.0).abs() < 0.5, "{w:?}");
        assert!(w[0] >= 80.0 && w[1] >= 120.0 && w[2] >= 90.0, "{w:?}");
        // The column that wants most gets most.
        assert!(w[1] > w[2] && w[2] > w[0], "{w:?}");
    }

    #[test]
    fn words_wider_than_the_pane_keep_their_width() {
        let w = column_widths(&[400.0, 400.0], &[300.0, 300.0], 400.0);
        assert_eq!(w, vec![300.0, 300.0]);
    }
}
