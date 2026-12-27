//! Draws the social media cards as SVG and rasterises them to JPEG.
//!
//! usvg shapes and joins Arabic script, but it always lays a line out left to
//! right and never wraps. `Page` adds what is missing: line breaking by measured
//! width, right to left lines, and shrinking text until it fits.

use std::{
    collections::HashMap,
    fmt::Write,
    sync::{Mutex, PoisonError},
};

use image::{ExtendedColorType, ImageEncoder, codecs::jpeg::JpegEncoder};
use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg::{Font, FontData, FontKey, FontResolver, Group, Node, Options, Resolvers, Text, Tree},
};

use crate::features::{
    job_processor::{app::ports::PortError, domain::Category},
    social::{
        app::ports::CardRenderer,
        domain::{Card, CardJob, CardSize},
    },
};

pub const INK: &str = "#14120E";
/// Just visible on `INK`.
const FAINT: &str = "#262219";
pub const WHITE: &str = "#FFFFFF";
/// The colour of every card that is not about one profession.
pub const YELLOW: &str = "#FFC814";
const ORANGE: &str = "#FF7A45";
const GREEN: &str = "#35D07F";
const BLUE: &str = "#5CB8FF";
const PINK: &str = "#FF9CC8";

pub const REGULAR: u16 = 400;
pub const MEDIUM: u16 = 500;
pub const BOLD: u16 = 700;
pub const BLACK: u16 = 900;

const JPEG_QUALITY: u8 = 92;
/// Far more than a card can show, so huge input costs nothing.
const MAX_CHARS: usize = 4000;
const MAX_CACHED_WIDTHS: usize = 20_000;
const ON_TELEGRAM: &str = "لە تێلیگرام";
/// Widths are measured once at this size and scaled.
const MEASURE_SIZE: f32 = 100.0;

pub fn accent(category: Category) -> &'static str {
    match category {
        Category::Accounting | Category::Sales | Category::Management | Category::Legal => YELLOW,
        Category::Marketing | Category::Restaurant | Category::Hotel | Category::Labor => ORANGE,
        Category::Medical | Category::Driver | Category::Logistics | Category::NGO => GREEN,
        Category::Engineering
        | Category::IT
        | Category::Technician
        | Category::Security
        | Category::Admin => BLUE,
        Category::Design
        | Category::HR
        | Category::CustomerService
        | Category::Teaching
        | Category::Beauty => PINK,
    }
}

pub fn kurdish_digits(n: usize) -> String {
    n.to_string()
        .bytes()
        .filter_map(|b| char::from_u32(0x0660 + u32::from(b - b'0')))
        .collect()
}

struct EmbeddedFonts;

static FONT_FILES: [&[u8]; 4] = [
    include_bytes!("../../../../assets/fonts/Vazirmatn-Regular.ttf"),
    include_bytes!("../../../../assets/fonts/Vazirmatn-Medium.ttf"),
    include_bytes!("../../../../assets/fonts/Vazirmatn-Bold.ttf"),
    include_bytes!("../../../../assets/fonts/Vazirmatn-Black.ttf"),
];

impl FontResolver for EmbeddedFonts {
    fn select_font(&self, font: &Font) -> Option<FontKey> {
        Some(FontKey(match font.weight() {
            0..=450 => 0,
            451..=600 => 1,
            601..=800 => 2,
            _ => 3,
        }))
    }

    fn select_fallback(&self, _: char, _: &Font, _: &[FontKey]) -> Option<FontKey> {
        None
    }

    fn load(&self, key: FontKey) -> Option<FontData> {
        let file = FONT_FILES.get(usize::try_from(key.0).ok()?)?;
        Some(FontData::new(*file, 0))
    }
}

fn parse_svg(svg: &str) -> Result<Tree, PortError> {
    let resolvers = Resolvers {
        font: &EmbeddedFonts,
        ..Resolvers::default()
    };
    Ok(Tree::from_str(svg, &Options::default(), &resolvers)?)
}

pub struct SvgCardRenderer {
    channel: String,
    widths: Mutex<HashMap<(u16, String), f32>>,
    /// Whether the font has a glyph for a character.
    glyphs: Mutex<HashMap<char, bool>>,
}

impl SvgCardRenderer {
    /// `channel` is the public username, with or without `@`.
    pub fn new(channel: &str) -> Result<Self, PortError> {
        let channel = channel.trim().trim_start_matches('@').to_string();
        if channel.is_empty() {
            return Err("the channel username is empty".into());
        }
        Ok(Self {
            channel,
            widths: Mutex::default(),
            glyphs: Mutex::default(),
        })
    }

    pub fn channel_link(&self) -> String {
        format!("t.me/{}", self.channel)
    }

    /// Runs `paint` on an empty page with the given background and returns a JPEG.
    pub fn draw(
        &self,
        size: CardSize,
        background: &str,
        paint: impl FnOnce(&mut Page),
    ) -> Result<Vec<u8>, PortError> {
        rasterise(&self.svg(size, background, paint), size)
    }

    fn svg(&self, size: CardSize, background: &str, paint: impl FnOnce(&mut Page)) -> String {
        let (width, height) = size.pixels();
        let mut page = Page {
            renderer: self,
            size,
            area: Area::of(size),
            svg: format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" font-family="Vazirmatn">"#
            ),
        };
        page.rect(0.0, 0.0, width as f32, height as f32, background);
        paint(&mut page);
        page.svg + "</svg>"
    }

    fn card_svg(&self, card: &Card, size: CardSize) -> String {
        match card {
            Card::Digest {
                category,
                total,
                jobs,
            } => self.svg(size, accent(*category), |page| {
                draw_digest(page, *category, *total, jobs)
            }),
            Card::Text { headline, body } => {
                self.svg(size, YELLOW, |page| draw_text_card(page, headline, body))
            }
            Card::FollowUs => self.svg(size, YELLOW, draw_follow_us),
        }
    }

    /// Lays each string out on its own and passes the ones that produced glyphs to `visit`.
    fn shape(&self, weight: u16, strings: &[String], mut visit: impl FnMut(usize, &Text)) {
        let mut svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9" font-weight="{weight}" font-size="{MEASURE_SIZE}">"#
        );
        for (i, string) in strings.iter().enumerate() {
            let _ = write!(svg, r#"<text id="t{i}">{}</text>"#, escape(string));
        }
        svg.push_str("</svg>");
        match parse_svg(&svg) {
            Ok(tree) => each_text(tree.root(), &mut |text| {
                if let Ok(i) = text.id().trim_start_matches('t').parse() {
                    visit(i, text);
                }
            }),
            Err(e) => log::error!("could not measure card text: {e}"),
        }
    }

    /// Widths at `MEASURE_SIZE`.
    fn measure(&self, weight: u16, strings: &[String]) -> Vec<f32> {
        let mut cache = self.widths.lock().unwrap_or_else(PoisonError::into_inner);
        if cache.len() > MAX_CACHED_WIDTHS {
            cache.clear();
        }
        let missing: Vec<String> = strings
            .iter()
            .filter(|s| !cache.contains_key(&(weight, s.to_string())))
            .cloned()
            .collect();
        if !missing.is_empty() {
            for string in &missing {
                cache.insert((weight, string.clone()), 0.0);
            }
            self.shape(weight, &missing, |i, text| {
                cache.insert((weight, missing[i].clone()), text.bounding_box().width());
            });
        }
        strings
            .iter()
            .map(|s| cache.get(&(weight, s.clone())).copied().unwrap_or(0.0))
            .collect()
    }

    fn space_width(&self, weight: u16) -> f32 {
        let widths = self.measure(weight, &["n n".to_string(), "n".to_string()]);
        widths[0] - 2.0 * widths[1]
    }

    /// Drops emoji and anything else the font cannot draw, and tidies whitespace.
    /// Line breaks are kept.
    fn clean(&self, text: &str) -> String {
        let mut chars: Vec<char> = Vec::new();
        for c in text.chars().take(MAX_CHARS) {
            match c {
                '\n' => chars.push(c),
                // Zero width non-joiner: Kurdish spelling needs it.
                '\u{200C}' => chars.push(c),
                c if c.is_whitespace() => chars.push(' '),
                c if c.is_control() || is_invisible(c) => {}
                c => chars.push(plain_letter(c)),
            }
        }

        let mut glyphs = self.glyphs.lock().unwrap_or_else(PoisonError::into_inner);
        let mut unknown: Vec<String> = chars
            .iter()
            .filter(|c| !c.is_whitespace() && **c != '\u{200C}' && !glyphs.contains_key(c))
            .map(char::to_string)
            .collect();
        unknown.sort_unstable();
        unknown.dedup();
        if !unknown.is_empty() {
            let mut found = vec![false; unknown.len()];
            self.shape(REGULAR, &unknown, |i, text| {
                found[i] = text
                    .layouted()
                    .iter()
                    .flat_map(|span| &span.positioned_glyphs)
                    .all(|glyph| glyph.id.0 != 0);
            });
            for (string, found) in unknown.iter().zip(found) {
                glyphs.extend(string.chars().map(|c| (c, found)));
            }
        }
        chars.retain(|c| {
            c.is_whitespace() || *c == '\u{200C}' || glyphs.get(c).copied().unwrap_or(false)
        });

        let text: String = chars.into_iter().collect();
        let lines: Vec<String> = text
            .lines()
            .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
            .collect();
        lines.join("\n").trim().to_string()
    }

    fn clean_line(&self, text: &str) -> String {
        self.clean(&text.replace(['\n', '\r'], " "))
    }
}

impl CardRenderer for SvgCardRenderer {
    fn render(&self, card: &Card, size: CardSize) -> Result<Vec<u8>, PortError> {
        rasterise(&self.card_svg(card, size), size)
    }
}

fn rasterise(svg: &str, size: CardSize) -> Result<Vec<u8>, PortError> {
    let (width, height) = size.pixels();
    let tree = parse_svg(svg)?;
    let mut pixmap = Pixmap::new(width, height).ok_or("could not allocate the card image")?;
    resvg::render(&tree, Transform::identity(), &mut pixmap.as_mut());

    // The background covers the whole page, so every pixel is opaque.
    let rgb: Vec<u8> = pixmap
        .data()
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|[r, g, b, _]| [*r, *g, *b])
        .collect();
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, JPEG_QUALITY).write_image(
        &rgb,
        width,
        height,
        ExtendedColorType::Rgb8,
    )?;
    Ok(jpeg)
}

fn each_text(group: &Group, visit: &mut impl FnMut(&Text)) {
    for node in group.children() {
        match node {
            Node::Group(group) => each_text(group, visit),
            Node::Text(text) => visit(text),
            _ => {}
        }
    }
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

/// Direction marks, joiners and emoji modifiers. They have no shape of their own,
/// and stray direction marks would undo the layout.
fn is_invisible(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{061C}' | '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}'
        | '\u{2060}'..='\u{206F}' | '\u{20E3}' | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}'
        | '\u{FFF0}'..='\u{FFFF}' | '\u{E0000}'..='\u{E0FFF}')
}

/// Telegram posts often fake bold text with mathematical letters. Turns them back
/// into ordinary ones.
fn plain_letter(c: char) -> char {
    let code = c as u32;
    let ascii = match code {
        0x1D400..=0x1D6A3 => match (code - 0x1D400) % 52 {
            i @ 0..=25 => u32::from(b'A') + i,
            i => u32::from(b'a') + i - 26,
        },
        0x1D7CE..=0x1D7FF => u32::from(b'0') + (code - 0x1D7CE) % 10,
        _ => return c,
    };
    char::from_u32(ascii).unwrap_or(c)
}

fn is_arabic_digit(c: char) -> bool {
    matches!(c, '٠'..='٩' | '۰'..='۹')
}

fn is_arabic_letter(c: char) -> bool {
    c.is_alphabetic() && matches!(c, '\u{0600}'..='\u{08FF}' | '\u{FB50}'..='\u{FEFC}')
}

#[derive(Clone, Copy, PartialEq)]
enum Script {
    Arabic,
    Latin,
    /// Only digits, in the Arabic form.
    ArabicNumber,
    /// Only punctuation.
    Neutral,
}

fn script(token: &str) -> Script {
    if token.chars().any(is_arabic_letter) {
        Script::Arabic
    } else if token.chars().any(char::is_alphabetic) || token.contains(|c: char| c.is_ascii_digit())
    {
        Script::Latin
    } else if token.contains(is_arabic_digit) {
        Script::ArabicNumber
    } else {
        Script::Neutral
    }
}

const ISOLATE_LTR: char = '\u{2066}';
const ISOLATE_RTL: char = '\u{2067}';
const ISOLATE_END: char = '\u{2069}';

/// Adds the direction marks for one line. In a right to left line, English names,
/// phone numbers and tags are isolated: otherwise "0750 123 4567" comes out as
/// "4567 123 0750" and "#Sales" as "Sales#".
fn mark_direction(line: &str, rtl: bool) -> String {
    if !rtl {
        return format!("{ISOLATE_LTR}{line}{ISOLATE_END}");
    }
    let tokens: Vec<&str> = line.split(' ').collect();
    let mut parts: Vec<String> = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let kind = script(tokens[i]);
        if matches!(kind, Script::Arabic | Script::Neutral) {
            parts.push(tokens[i].to_string());
            i += 1;
            continue;
        }
        let mut end = i + 1;
        for (j, token) in tokens.iter().enumerate().skip(i + 1) {
            match script(token) {
                same if same == kind => end = j + 1,
                Script::Neutral if kind == Script::Latin => {}
                _ => break,
            }
        }
        parts.push(isolate_ltr(&tokens[i..end].join(" ")));
        i = end;
    }
    format!("{ISOLATE_RTL}{}{ISOLATE_END}", parts.join(" "))
}

/// Punctuation around the run belongs to the sentence, so it stays outside.
fn isolate_ltr(run: &str) -> String {
    let count = |c| run.matches(c).count();
    let (opened, closed) = (count('('), count(')'));
    let start = run.trim_start_matches(|c| "،؛«\"'".contains(c) || (c == '(' && opened > closed));
    let start = if opened == closed && start.starts_with('(') && start.ends_with(')') {
        &start[1..]
    } else {
        start
    };
    let unwrapped = opened == closed && start.len() < run.len() && start.ends_with(')');
    let core = start.trim_end_matches(|c| {
        ".,:;!?،؛؟»\"'-–—…".contains(c) || (c == ')' && (closed > opened || unwrapped))
    });
    let before = &run[..run.len() - start.len()];
    let after = &start[core.len()..];
    format!("{before}{ISOLATE_LTR}{core}{ISOLATE_END}{after}")
}

/// Splits a paragraph into pieces a line may break between. Parts of one phone
/// number or range stay together.
fn units(paragraph: &str) -> Vec<String> {
    let numeric = |token: &str| {
        token
            .chars()
            .all(|c| c.is_ascii_digit() || is_arabic_digit(c) || "+-–()/.,:$%".contains(c))
    };
    let mut units: Vec<String> = Vec::new();
    for token in paragraph.split(' ').filter(|t| !t.is_empty()) {
        match units.last_mut() {
            Some(last)
                if numeric(token)
                    && last.split(' ').all(numeric)
                    && last.chars().count() + token.chars().count() < 20 =>
            {
                last.push(' ');
                last.push_str(token);
            }
            _ => units.push(token.to_string()),
        }
    }
    units
}

/// The part of the page that no app covers with its own buttons.
#[derive(Debug, Clone, Copy)]
pub struct Area {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    /// Where the footer starts.
    pub bottom: f32,
}

impl Area {
    const FOOTER: f32 = 124.0;

    fn of(size: CardSize) -> Self {
        match size {
            CardSize::Feed => Area {
                left: 68.0,
                right: 1012.0,
                top: 64.0,
                bottom: 1350.0 - Self::FOOTER,
            },
            // TikTok and Reels cover the bottom 380 px and the right 140 px.
            CardSize::Tall => Area {
                left: 68.0,
                right: 936.0,
                top: 200.0,
                bottom: 1540.0 - Self::FOOTER,
            },
        }
    }

    pub fn width(&self) -> f32 {
        self.right - self.left
    }

    pub fn height(&self) -> f32 {
        self.bottom - self.top
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Side {
    Right,
    Left,
}

/// How a block of text may be fitted into its space.
#[derive(Clone, Copy)]
pub struct Fit {
    pub weight: u16,
    pub width: f32,
    pub height: f32,
    pub max_size: f32,
    /// Below this the text is cut with an ellipsis instead.
    pub min_size: f32,
    pub max_lines: usize,
    /// Line height as a multiple of the font size.
    pub leading: f32,
    /// Makes the lines of a heading about equally long.
    pub balance: bool,
}

#[derive(Debug, Clone)]
struct Line {
    text: String,
    rtl: bool,
    /// Extra space above, as a multiple of the line height.
    gap: f32,
}

/// Text that has been broken into lines at a size where it fits.
#[derive(Debug, Clone)]
pub struct Block {
    lines: Vec<Line>,
    weight: u16,
    leading: f32,
    pub size: f32,
}

impl Block {
    pub fn height(&self) -> f32 {
        height_of(&self.lines, self.size * self.leading)
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }
}

fn height_of(lines: &[Line], line_height: f32) -> f32 {
    lines.iter().map(|l| (1.0 + l.gap) * line_height).sum()
}

struct Paragraph {
    units: Vec<String>,
    /// At `MEASURE_SIZE`.
    widths: Vec<f32>,
    rtl: bool,
    gap: f32,
}

pub struct Page<'a> {
    renderer: &'a SvgCardRenderer,
    svg: String,
    pub size: CardSize,
    pub area: Area,
}

impl Page<'_> {
    pub const RULE: f32 = 6.0;

    pub fn width(&self) -> f32 {
        self.size.pixels().0 as f32
    }

    pub fn height(&self) -> f32 {
        self.size.pixels().1 as f32
    }

    pub fn channel_link(&self) -> String {
        self.renderer.channel_link()
    }

    pub fn rect(&mut self, x: f32, y: f32, width: f32, height: f32, fill: &str) {
        let _ = write!(
            self.svg,
            r#"<rect x="{x}" y="{y}" width="{width}" height="{height}" fill="{fill}"/>"#
        );
    }

    pub fn circle(&mut self, x: f32, y: f32, radius: f32, stroke: &str, stroke_width: f32) {
        let _ = write!(
            self.svg,
            r#"<circle cx="{x}" cy="{y}" r="{radius}" fill="none" stroke="{stroke}" stroke-width="{stroke_width}"/>"#
        );
    }

    /// A thick line across the text column.
    pub fn rule(&mut self, y: f32) {
        self.rect(self.area.left, y, self.area.width(), Self::RULE, INK);
    }

    /// The large hashtag sign every card is built around. It stands on a rule at
    /// `floor` and runs off the left edge.
    pub fn hash(&mut self, floor: f32, size: f32, fill: &str) {
        let x = match self.size {
            CardSize::Feed => size * 0.27,
            CardSize::Tall => size * 0.2,
        };
        let y = floor - size / 2.0;
        let half = size / 2.0;
        let (offset, bar, lean) = (size * 0.19, size * 0.17, size * 0.11);
        for side in [-1.0, 1.0] {
            let centre = x + side * offset;
            let _ = write!(
                self.svg,
                r#"<path fill="{fill}" d="M{} {}h{bar}L{} {}h-{bar}z"/>"#,
                centre + lean - bar / 2.0,
                y - half,
                centre - lean + bar / 2.0,
                y + half,
            );
            let top = y + side * offset - bar / 2.0;
            self.rect(x - half, top, size, bar, fill);
        }
    }

    pub fn text_width(&self, text: &str, weight: u16, size: f32) -> f32 {
        self.renderer.measure(weight, &[text.to_string()])[0] * size / MEASURE_SIZE
    }

    /// One line, drawn as it is. `x` is the edge named by `side`.
    pub fn line(
        &mut self,
        text: &str,
        weight: u16,
        size: f32,
        fill: &str,
        (x, baseline): (f32, f32),
        side: Side,
    ) {
        if text.is_empty() {
            return;
        }
        let anchor = match side {
            Side::Right => "end",
            Side::Left => "start",
        };
        let rtl = text.contains(is_arabic_letter);
        let _ = write!(
            self.svg,
            r#"<text x="{x}" y="{baseline}" font-weight="{weight}" font-size="{size}" fill="{fill}" text-anchor="{anchor}">{}</text>"#,
            escape(&mark_direction(text, rtl))
        );
    }

    /// Breaks `text` into lines at the largest size that fits.
    pub fn fit(&self, text: &str, fit: Fit) -> Block {
        let paragraphs = self.paragraphs(text, fit.weight);
        let space = self.renderer.space_width(fit.weight);
        let mut size = fit.max_size;
        loop {
            let last_try = size <= fit.min_size;
            let scale = size / MEASURE_SIZE;
            let limit = fit.width / scale;
            let mut whole = true;
            let mut lines = Vec::new();
            for paragraph in &paragraphs {
                let broken = self.break_lines(paragraph, space, limit, last_try, fit.weight);
                let Some(broken) = broken else {
                    whole = false;
                    break;
                };
                lines.extend(broken);
            }

            let line_height = size * fit.leading;
            let fits = |lines: &[Line]| {
                lines.len() <= fit.max_lines && height_of(lines, line_height) <= fit.height
            };
            whole = whole && fits(&lines);
            if whole || last_try {
                if !whole {
                    while !lines.is_empty() && !fits(&lines) {
                        lines.pop();
                    }
                    if let Some(last) = lines.last_mut() {
                        last.text = self.with_ellipsis(&last.text, fit.weight, limit);
                    }
                }
                if whole && fit.balance {
                    lines = paragraphs
                        .iter()
                        .flat_map(|p| self.balance(p, space, limit, fit.weight))
                        .collect();
                }
                return Block {
                    lines,
                    weight: fit.weight,
                    leading: fit.leading,
                    size,
                };
            }
            size = (size * 0.96).max(fit.min_size);
        }
    }

    /// Draws a block right-aligned and returns the y where it ends.
    pub fn block(&mut self, block: &Block, right: f32, top: f32, fill: &str) -> f32 {
        let line_height = block.size * block.leading;
        let mut y = top;
        for line in &block.lines {
            y += line.gap * line_height;
            let baseline = y + line_height / 2.0 + block.size * 0.27;
            let _ = write!(
                self.svg,
                r#"<text x="{right}" y="{baseline}" font-weight="{}" font-size="{}" fill="{fill}" text-anchor="end">{}</text>"#,
                block.weight,
                block.size,
                escape(&mark_direction(&line.text, line.rtl))
            );
            y += line_height;
        }
        y
    }

    /// Text cut to one line of at most `width`.
    pub fn cut(&self, text: &str, weight: u16, size: f32, width: f32) -> String {
        let text = self.renderer.clean_line(text);
        if self.text_width(&text, weight, size) <= width {
            return text;
        }
        self.with_ellipsis(&text, weight, width * MEASURE_SIZE / size)
    }

    /// The black base with the channel address. `note` is shown on the other side.
    pub fn footer(&mut self, note: &str, colour: &str) {
        const SIZE: f32 = 48.0;
        let area = self.area;
        self.base(area.bottom);
        let baseline = area.bottom + Area::FOOTER / 2.0 + 16.0;

        let note = self.cut(note, BOLD, 42.0, area.width() * 0.5);
        self.line(
            &note,
            BOLD,
            42.0,
            WHITE,
            (area.right, baseline),
            Side::Right,
        );

        let room = area.width() - self.text_width(&note, BOLD, 42.0) - 40.0;
        let link = self.channel_link();
        let size = SIZE * (room / self.text_width(&link, BOLD, SIZE)).min(1.0);
        self.line(&link, BOLD, size, colour, (area.left, baseline), Side::Left);
    }

    /// Fills everything below `y`. On tall cards this also sits behind the app's
    /// own white text and buttons.
    fn base(&mut self, y: f32) {
        self.rect(0.0, y, self.width(), self.height() - y, INK);
        if self.size == CardSize::Tall {
            let top = self.area.bottom + Area::FOOTER + 20.0;
            self.hash(top + 540.0, 540.0, FAINT);
        }
    }

    /// A large heading standing on a rule, with a second line of thought below it.
    pub fn poster(&mut self, heading: &str, below: &str) {
        let area = self.area;
        let below = self.fit(
            below,
            Fit {
                weight: BOLD,
                width: area.width(),
                height: area.height() * 0.34,
                max_size: 92.0,
                min_size: 50.0,
                max_lines: 4,
                leading: 1.38,
                balance: true,
            },
        );
        let rule = if below.is_empty() {
            area.bottom - 60.0
        } else {
            area.bottom - below.height() - 100.0
        };
        let heading = self.fit(
            heading,
            Fit {
                weight: BLACK,
                width: area.width(),
                height: rule - area.top - 48.0,
                max_size: 236.0,
                min_size: 70.0,
                max_lines: 6,
                leading: 1.2,
                balance: true,
            },
        );
        self.hash(rule, 860.0, WHITE);
        self.rule(rule);
        self.block(&heading, area.right, rule - 48.0 - heading.height(), INK);
        self.block(&below, area.right, rule + 40.0, INK);
    }

    fn paragraphs(&self, text: &str, weight: u16) -> Vec<Paragraph> {
        let text = self.renderer.clean(text);
        let mut paragraphs = Vec::new();
        let mut blank = false;
        for line in text.lines() {
            let units = units(line);
            if units.is_empty() {
                blank = true;
                continue;
            }
            let gap = match (paragraphs.is_empty(), blank) {
                (true, _) => 0.0,
                (_, true) => 0.55,
                _ => 0.12,
            };
            blank = false;
            paragraphs.push(Paragraph {
                widths: self.renderer.measure(weight, &units),
                rtl: line.contains(is_arabic_letter),
                units,
                gap,
            });
        }
        paragraphs
    }

    /// Fills lines up to `limit`. Returns `None` when a word is too wide, unless
    /// `force` allows cutting it.
    fn break_lines(
        &self,
        paragraph: &Paragraph,
        space: f32,
        limit: f32,
        force: bool,
        weight: u16,
    ) -> Option<Vec<Line>> {
        let mut lines: Vec<String> = Vec::new();
        let mut used = 0.0;
        for (unit, &width) in paragraph.units.iter().zip(&paragraph.widths) {
            match lines.last_mut() {
                Some(line) if used + space + width <= limit => {
                    line.push(' ');
                    line.push_str(unit);
                    used += space + width;
                }
                _ if width <= limit => {
                    lines.push(unit.clone());
                    used = width;
                }
                // Links are too long for any size, so they may always be cut.
                _ if force || unit.chars().count() > 24 => {
                    let mut rest = unit.as_str();
                    while !rest.is_empty() {
                        let head = self.longest_prefix(rest, weight, limit);
                        lines.push(head.to_string());
                        used = self.renderer.measure(weight, &[head.to_string()])[0];
                        rest = &rest[head.len()..];
                    }
                }
                _ => return None,
            }
        }
        Some(
            lines
                .into_iter()
                .enumerate()
                .map(|(i, text)| Line {
                    text,
                    rtl: paragraph.rtl,
                    gap: if i == 0 { paragraph.gap } else { 0.0 },
                })
                .collect(),
        )
    }

    /// Finds the narrowest width that gives the same number of lines.
    fn balance(&self, paragraph: &Paragraph, space: f32, limit: f32, weight: u16) -> Vec<Line> {
        let widest = self.break_lines(paragraph, space, limit, true, weight);
        let mut best = widest.unwrap_or_default();
        if best.len() < 2 {
            return best;
        }
        let (mut low, mut high) = (limit * 0.4, limit);
        for _ in 0..8 {
            let middle = (low + high) / 2.0;
            match self.break_lines(paragraph, space, middle, false, weight) {
                Some(lines) if lines.len() == best.len() => {
                    best = lines;
                    high = middle;
                }
                _ => low = middle,
            }
        }
        best
    }

    /// The longest start of `text` that fits, but at least one character.
    fn longest_prefix<'t>(&self, text: &'t str, weight: u16, limit: f32) -> &'t str {
        let ends: Vec<usize> = text.char_indices().map(|(i, c)| i + c.len_utf8()).collect();
        let (mut low, mut high) = (1, ends.len());
        while low < high {
            let middle = (low + high).div_ceil(2);
            let width = self
                .renderer
                .measure(weight, &[text[..ends[middle - 1]].to_string()])[0];
            if width <= limit {
                low = middle;
            } else {
                high = middle - 1;
            }
        }
        ends.get(low - 1).map_or(text, |end| &text[..*end])
    }

    /// Drops words from the end until `text…` fits.
    fn with_ellipsis(&self, text: &str, weight: u16, limit: f32) -> String {
        let trim = |s: &str| {
            s.trim_end_matches(|c: char| c == ' ' || ".,،؛:;-–(".contains(c))
                .to_string()
                + "…"
        };
        // Start from what fits, so a very long text is not measured word by word.
        let head = self.longest_prefix(text, weight, limit);
        let mut words: Vec<&str> = head.split(' ').collect();
        let cut_inside_word = head.len() < text.len() && !text[head.len()..].starts_with(' ');
        if cut_inside_word && words.len() > 1 {
            words.pop();
        }
        while words.len() > 1 {
            let candidate = trim(&words.join(" "));
            if self
                .renderer
                .measure(weight, std::slice::from_ref(&candidate))[0]
                <= limit
            {
                return candidate;
            }
            words.pop();
        }
        let ellipsis = self.renderer.measure(weight, &["…".to_string()])[0];
        trim(self.longest_prefix(words[0], weight, limit - ellipsis))
    }
}

fn draw_digest(page: &mut Page, category: Category, total: usize, jobs: &[CardJob]) {
    let area = page.area;
    let shown: Vec<ShownJob> = jobs
        .iter()
        .filter_map(|job| ShownJob::new(page, job))
        .take(Card::JOBS_PER_CARD)
        .collect();
    let total = total.max(shown.len());

    let rule = area.top + 412.0;
    page.hash(rule, 560.0, WHITE);
    page.rule(rule);

    // The number is as tall as the two words beside it.
    let mut x = area.right;
    if total > 0 {
        let number = kurdish_digits(total);
        page.line(
            &number,
            BLACK,
            230.0,
            INK,
            (x, area.top + 152.0),
            Side::Right,
        );
        x -= page.text_width(&number, BLACK, 230.0) + 26.0;
    }
    page.line(
        "هەلی کاری",
        BLACK,
        68.0,
        INK,
        (x, area.top + 66.0),
        Side::Right,
    );
    page.line(
        "ئەمڕۆ",
        BLACK,
        68.0,
        INK,
        (x, area.top + 146.0),
        Side::Right,
    );

    let name = page.fit(
        category.kurdish(),
        Fit {
            weight: BLACK,
            width: area.width(),
            height: 230.0,
            max_size: 176.0,
            min_size: 60.0,
            max_lines: 1,
            leading: 1.3,
            balance: false,
        },
    );
    let middle = area.top + 293.0;
    page.block(&name, area.right, middle - name.height() / 2.0, INK);

    match shown.as_slice() {
        [job] => draw_single_job(page, job, rule),
        jobs => draw_jobs(page, jobs, rule),
    }

    let more = total - shown.len();
    let note = if more > 0 && !shown.is_empty() {
        format!("{} کاری تر لە تێلیگرام", kurdish_digits(more))
    } else {
        ON_TELEGRAM.to_string()
    };
    page.footer(&note, accent(category));
}

/// A job with its text cleaned, so the layout knows which fields are really there.
struct ShownJob {
    title: String,
    company: String,
    city: String,
    salary: String,
}

impl ShownJob {
    fn new(page: &Page, job: &CardJob) -> Option<Self> {
        let clean = |text: &str| page.renderer.clean_line(text);
        let optional = |text: &Option<String>| text.as_deref().map(clean).unwrap_or_default();
        let (title, company) = match (clean(&job.title), optional(&job.company)) {
            (title, company) if title.is_empty() => (company, String::new()),
            both => both,
        };
        (!title.is_empty()).then(|| Self {
            title,
            company,
            city: optional(&job.city),
            salary: optional(&job.salary),
        })
    }

    fn has_details(&self) -> bool {
        !(self.company.is_empty() && self.city.is_empty() && self.salary.is_empty())
    }
}

/// A job on its own gets the whole space, with each detail on its own line.
fn draw_single_job(page: &mut Page, job: &ShownJob, top: f32) {
    let area = page.area;
    let details = [
        (&job.company, MEDIUM, 58.0),
        (&job.city, BLACK, 76.0),
        (&job.salary, BLACK, 76.0),
    ];
    let height = |size: f32| size * 1.4;
    let details_height: f32 = details
        .iter()
        .filter(|(text, ..)| !text.is_empty())
        .map(|(_, _, size)| height(*size))
        .sum();
    let title = page.fit(
        &job.title,
        Fit {
            weight: BLACK,
            width: area.width(),
            height: area.bottom - top - details_height - 110.0,
            max_size: 150.0,
            min_size: 60.0,
            max_lines: 5,
            leading: 1.28,
            balance: true,
        },
    );
    page.block(&title, area.right, top + 40.0, INK);
    let mut y = area.bottom - 34.0 - details_height;
    for (text, weight, size) in details {
        if text.is_empty() {
            continue;
        }
        let text = page.cut(text, weight, size, area.width());
        page.line(
            &text,
            weight,
            size,
            INK,
            (area.right, y + size),
            Side::Right,
        );
        y += height(size);
    }
}

fn draw_jobs(page: &mut Page, jobs: &[ShownJob], top: f32) {
    let area = page.area;
    if jobs.is_empty() {
        return;
    }
    let row = (area.bottom - 14.0 - top) / jobs.len() as f32;
    let (max_size, details_size, padding) = match jobs.len() {
        2 => (92.0, 50.0, 30.0),
        3 => (72.0, 44.0, 20.0),
        4 => (60.0, 42.0, 10.0),
        _ => (56.0, 40.0, 4.0),
    };
    let details_height = |job: &ShownJob| {
        if job.has_details() {
            details_size * 1.4
        } else {
            0.0
        }
    };
    let fit = |job: &ShownJob, max_size: f32| {
        page.fit(
            &job.title,
            Fit {
                weight: BLACK,
                width: area.width(),
                height: row - Page::RULE - 2.0 * padding - details_height(job),
                max_size,
                min_size: 48.0,
                max_lines: 4,
                leading: 1.3,
                balance: true,
            },
        )
    };
    // One size for all titles, so no job looks more important than another.
    let size = jobs
        .iter()
        .map(|job| fit(job, max_size).size)
        .fold(max_size, f32::min);
    let titles: Vec<Block> = jobs.iter().map(|job| fit(job, size)).collect();

    for (i, (job, title)) in jobs.iter().zip(&titles).enumerate() {
        let y = top + row * i as f32;
        page.rule(y);
        let content = title.height() + details_height(job);
        let start = y + Page::RULE + (row - Page::RULE - content) / 2.0;
        let end = page.block(title, area.right, start, INK);
        draw_details(page, job, details_size, end + details_size * 0.98);
    }
}

/// City and company on the right, salary on the left.
fn draw_details(page: &mut Page, job: &ShownJob, size: f32, baseline: f32) {
    let area = page.area;
    let salary = page.cut(&job.salary, BOLD, size, area.width() * 0.45);
    page.line(&salary, BOLD, size, INK, (area.left, baseline), Side::Left);

    let mut room = area.width();
    if !salary.is_empty() {
        room -= page.text_width(&salary, BOLD, size) + size;
    }
    let mut x = area.right;
    if !job.city.is_empty() {
        let city = page.cut(&job.city, BOLD, size, room.min(area.width() * 0.4));
        page.line(&city, BOLD, size, INK, (x, baseline), Side::Right);
        let used = page.text_width(&city, BOLD, size) + size * 0.6;
        x -= used;
        room -= used;
    }
    if !job.company.is_empty() && room > size * 3.0 {
        let company = page.cut(&job.company, REGULAR, size, room);
        page.line(&company, REGULAR, size, INK, (x, baseline), Side::Right);
    }
}

fn draw_text_card(page: &mut Page, headline: &str, body: &str) {
    let area = page.area;
    let body = body.trim();
    if page.renderer.clean(body).is_empty() {
        page.poster(headline, "");
        page.footer(ON_TELEGRAM, YELLOW);
        return;
    }

    let title = page.fit(
        headline,
        Fit {
            weight: BLACK,
            width: area.width(),
            height: area.height() * 0.45,
            max_size: 150.0,
            min_size: 66.0,
            max_lines: 5,
            leading: 1.25,
            balance: true,
        },
    );
    let rule = area.top + title.height().max(150.0) + 24.0;
    page.hash(rule, 620.0, WHITE);
    page.rule(rule);
    page.block(&title, area.right, area.top, INK);

    let top = rule + 34.0;
    let text = page.fit(
        body,
        Fit {
            weight: MEDIUM,
            width: area.width(),
            height: area.bottom - top - 24.0,
            max_size: 68.0,
            min_size: 40.0,
            max_lines: usize::MAX,
            leading: 1.48,
            balance: false,
        },
    );
    page.block(&text, area.right, top, INK);
    page.footer(ON_TELEGRAM, YELLOW);
}

fn draw_follow_us(page: &mut Page) {
    let area = page.area;
    // The address is the point of this slide, so the black base is much taller.
    let base = area.top + area.height() * 0.62;
    let heading = page.fit(
        "هەموو کارەکان لە تێلیگرامن",
        Fit {
            weight: BLACK,
            width: area.width(),
            height: base - area.top - 20.0,
            max_size: 210.0,
            min_size: 80.0,
            max_lines: 3,
            leading: 1.2,
            balance: true,
        },
    );
    page.hash(base, 860.0, WHITE);
    page.block(&heading, area.right, base - 40.0 - heading.height(), INK);
    page.base(base);

    let middle = (base + area.bottom + Area::FOOTER) / 2.0;
    page.line(
        "ئێستا بەشداری بکە",
        BOLD,
        72.0,
        WHITE,
        (area.right, middle - 50.0),
        Side::Right,
    );
    let link = page.channel_link();
    let size = (160.0 * area.width() / page.text_width(&link, BLACK, 160.0)).min(160.0);
    page.line(
        &link,
        BLACK,
        size,
        YELLOW,
        (area.left, middle + 100.0),
        Side::Left,
    );
}

#[cfg(test)]
mod tests {
    use std::sync::LazyLock;

    use super::*;

    /// Shared, so the tests reuse each other's measured widths.
    static RENDERER: LazyLock<SvgCardRenderer> =
        LazyLock::new(|| SvgCardRenderer::new("CHANNEL").unwrap());

    fn job(title: &str, company: &str, city: &str, salary: &str) -> CardJob {
        let some = |s: &str| (!s.is_empty()).then(|| s.to_string());
        CardJob {
            title: title.into(),
            company: some(company),
            city: some(city),
            salary: some(salary),
        }
    }

    fn samples() -> Vec<(&'static str, Card)> {
        let jobs = [
            job("ژمێریار", "Company A", "هەولێر", "$700 - $900"),
            job(
                "Senior Accountant (Erbil)",
                "کۆمپانیای نموونەیی",
                "هەولێر",
                "",
            ),
            job(
                "یاریدەدەری ژمێریار بۆ کۆگای گەورە و فرۆشگا",
                "",
                "سلێمانی",
                "750,000 IQD",
            ),
            job("وردبینی دارایی (Internal Auditor)", "", "", ""),
            job(
                "سەرپەرشتیاری بەشی ژمێریاری و وردبینی ناوخۆیی و ڕاپۆرتی دارایی کۆمپانیا لە هەردوو شار",
                "A Very Long Example Company Name For Trading And General Contracting",
                "سلێمانی",
                "بەپێی ئەزموون و لێهاتوویی دیاری دەکرێت",
            ),
        ];
        let digest = |category, total, n: usize| Card::Digest {
            category,
            total,
            jobs: jobs.iter().take(n).cloned().collect(),
        };
        let long = "سڵاو هاوڕێیان، ئەمە تاقیکردنەوەی دەقێکی درێژە بۆ ئەوەی بزانین ڕیزبەندی و قەبارەی پیتەکان چۆنن. ".repeat(14);
        vec![
            ("digest5", digest(Category::Accounting, 12, 5)),
            ("digest3", digest(Category::IT, 3, 3)),
            ("digest2", digest(Category::CustomerService, 2, 2)),
            ("digest1", digest(Category::Driver, 1, 1)),
            ("digest4", digest(Category::Restaurant, 4, 4)),
            ("text", Card::Text {
                headline: "چۆن سیڤییەکی باش بنووسیت؟".into(),
                body: "١. تەنها یەک لاپەڕە بەس بێت.\n٢. ژمارەی مۆبایلەکەت بنووسە: 0750 123 4567\n٣. بەرنامەکان بە ناو بنووسە، وەک Excel و QuickBooks.\n\nبە PDF بینێرە، نەک وێنە.".into(),
            }),
            ("text_long", Card::Text { headline: "دەقێکی درێژ".into(), body: long }),
            ("follow", Card::FollowUs),
        ]
    }

    fn assert_jpeg(jpeg: &[u8], size: CardSize) {
        let format = image::guess_format(jpeg).unwrap();
        assert_eq!(format, image::ImageFormat::Jpeg);
        let decoded = image::load_from_memory(jpeg).unwrap();
        assert_eq!((decoded.width(), decoded.height()), size.pixels());
    }

    /// Where the ink of each text is, with its content.
    fn text_boxes(svg: &str) -> Vec<(String, resvg::usvg::Rect)> {
        let mut boxes = Vec::new();
        each_text(parse_svg(svg).unwrap().root(), &mut |text| {
            let content: String = text.chunks().iter().map(|c| c.text()).collect();
            boxes.extend(
                text.flattened()
                    .abs_bounding_box()
                    .map(|ink| (content, ink)),
            );
        });
        boxes
    }

    /// Nothing leaves the safe area, and no two texts cover each other.
    fn assert_layout(renderer: &SvgCardRenderer, card: &Card, size: CardSize) {
        let area = Area::of(size);
        let boxes = text_boxes(&renderer.card_svg(card, size));
        for (i, (text, a)) in boxes.iter().enumerate() {
            let inside = a.left() >= area.left - 12.0
                && a.right() <= area.right + 12.0
                && a.top() >= area.top - 20.0
                && a.bottom() <= area.bottom + Area::FOOTER;
            assert!(inside, "{size:?}: {text:?} is outside at {a:?}");
            for (other, b) in &boxes[i + 1..] {
                let across = a.right().min(b.right()) - a.left().max(b.left());
                let down = a.bottom().min(b.bottom()) - a.top().max(b.top());
                // Marks above and below letters may reach into the next line a little.
                let slack = a.height().min(b.height()) * 0.25;
                assert!(
                    across <= 0.0 || down <= slack,
                    "{size:?}: {text:?} covers {other:?}"
                );
            }
        }
    }

    fn awkward_cards() -> Vec<Card> {
        let huge = "کارمەندی فرۆشتن ".repeat(2000);
        let word = "وشەیەکیزۆردرێژ".repeat(60);
        let markup = "<b>R&D</b> \"Lead\" 'x' ]]> &amp; <!-- ";
        let titles = [
            "",
            "😀🎉",
            "ژ",
            &huge,
            &word,
            markup,
            "A\u{0}B\u{202E}C\u{FFFF}",
        ];
        let mut cards = Vec::new();
        for title in titles {
            for other in ["", title] {
                for count in [0, 1, 2, 5, 8] {
                    cards.push(Card::Digest {
                        category: Category::CustomerService,
                        total: count * 40,
                        jobs: vec![job(title, other, other, other); count],
                    });
                }
                cards.push(Card::Text {
                    headline: title.into(),
                    body: other.into(),
                });
                cards.push(Card::Text {
                    headline: other.into(),
                    body: title.into(),
                });
            }
        }
        cards.push(Card::Text {
            headline: "\n\n".into(),
            body: "دێڕ\n\n\n".repeat(300),
        });
        cards
    }

    #[test]
    fn cards_are_jpegs_of_the_right_size() {
        let renderer = &*RENDERER;
        let empty = Card::Digest {
            category: Category::IT,
            total: 0,
            jobs: vec![],
        };
        for size in [CardSize::Feed, CardSize::Tall] {
            assert_jpeg(&renderer.render(&Card::FollowUs, size).unwrap(), size);
            assert_jpeg(&renderer.render(&empty, size).unwrap(), size);
        }
    }

    #[test]
    fn text_stays_in_place_whatever_the_input() {
        let renderer = &*RENDERER;
        let cards = samples().into_iter().map(|(_, card)| card);
        for card in cards.chain(awkward_cards()) {
            for size in [CardSize::Feed, CardSize::Tall] {
                assert_layout(renderer, &card, size);
            }
        }
    }

    #[test]
    fn every_profession_and_the_longest_username_fit() {
        let renderer = SvgCardRenderer::new("@kurdistan_jobs_by_profession_123").unwrap();
        for category in Category::ALL {
            let card = Card::Digest {
                category,
                total: 188,
                jobs: vec![job("ژمێریار", "", "هەولێر", ""); 5],
            };
            assert_layout(&renderer, &card, CardSize::Feed);
            assert_layout(&renderer, &card, CardSize::Tall);
        }
        assert_layout(&renderer, &Card::FollowUs, CardSize::Feed);
        assert_layout(&renderer, &Card::FollowUs, CardSize::Tall);
    }

    #[test]
    fn username_is_required() {
        assert!(SvgCardRenderer::new(" @ ").is_err());
        let renderer = SvgCardRenderer::new("@jobs").unwrap();
        assert_eq!(renderer.channel_link(), "t.me/jobs");
    }

    #[test]
    fn clean_drops_what_the_font_cannot_draw() {
        let renderer = &*RENDERER;
        assert_eq!(
            renderer.clean("🔥 کار 🔥  لە\tهەولێر 👨‍💻\n\n📞 1️⃣"),
            "کار لە هەولێر\n\n1"
        );
        assert_eq!(renderer.clean("𝗦𝗮𝗹𝗲𝘀 𝟮𝟬"), "Sales 20");
        assert_eq!(renderer.clean("ێ ۆ ڵ ڕ ڤ ە ژ گ چ پ"), "ێ ۆ ڵ ڕ ڤ ە ژ گ چ پ");
        assert_eq!(renderer.clean("R&D <x>"), "R&D <x>");
    }

    #[test]
    fn english_and_numbers_keep_their_order_in_kurdish_lines() {
        // [ and ] stand for the isolating marks.
        let marked = |line: &str| {
            mark_direction(line, true)
                .replace([ISOLATE_LTR, ISOLATE_RTL], "[")
                .replace(ISOLATE_END, "]")
        };
        assert_eq!(
            marked("پەیوەندی: 0750 123 4567"),
            "[پەیوەندی: [0750 123 4567]]"
        );
        assert_eq!(marked("کلیک لە #Sales بکە."), "[کلیک لە [#Sales] بکە.]");
        assert_eq!(marked("وەک Excel و Word."), "[وەک [Excel] و [Word].]");
        assert_eq!(
            marked("وردبین (Internal Auditor)"),
            "[وردبین ([Internal Auditor])]"
        );
        assert_eq!(
            marked("مووچە $500 - $700، هەولێر"),
            "[مووچە [$500 - $700]، هەولێر]"
        );
        assert_eq!(
            marked("کار Accountant (Erbil)"),
            "[کار [Accountant (Erbil)]]"
        );
        assert_eq!(marked("٠٧٥٠ ١٢٣"), "[[٠٧٥٠ ١٢٣]]");
    }

    #[test]
    fn phone_numbers_are_not_split_between_lines() {
        assert_eq!(
            units("تەلەفۆن 0750 123 4567 یان"),
            ["تەلەفۆن", "0750 123 4567", "یان"]
        );
    }

    /// `CARD_PREVIEW_DIR=/tmp/cards cargo test previews -- --ignored`
    #[test]
    #[ignore = "writes images to look at"]
    fn write_previews() {
        let dir = std::env::var("CARD_PREVIEW_DIR").expect("CARD_PREVIEW_DIR");
        let renderer = &*RENDERER;
        for (name, card) in samples() {
            for size in [CardSize::Feed, CardSize::Tall] {
                let jpeg = renderer.render(&card, size).unwrap();
                std::fs::write(format!("{dir}/{name}_{size:?}.jpg"), jpeg).unwrap();
            }
        }
    }
}
