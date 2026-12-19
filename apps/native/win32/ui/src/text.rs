//! Text measurement and line layout. Every Anybase face is Paper Mono, so
//! advances are almost always the same per character; the backend still
//! reports each one (fallback fonts for CJK or emoji are wider), and the
//! layout here is what both the renderer and hit testing use.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;

/// Paper Mono's line box (hhea ascender 955 + descender 245 per 1000 em).
pub const LINE_HEIGHT: f32 = 1.2;
/// The baseline below the top of the line box, in em.
pub const ASCENT: f32 = 0.955;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Font {
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
}

impl Font {
    pub const fn regular(size: f32) -> Self {
        Font {
            size,
            bold: false,
            italic: false,
        }
    }

    pub const fn bold(size: f32) -> Self {
        Font {
            size,
            bold: true,
            italic: false,
        }
    }

    pub const fn italics(mut self) -> Self {
        self.italic = true;
        self
    }

    pub fn line_height(&self) -> f32 {
        self.size * LINE_HEIGHT
    }
}

/// What a renderer knows about glyphs: the advance of `ch` in `font`, in DIPs.
pub trait FontBackend {
    fn advance(&self, ch: char, font: Font) -> f32;
}

/// A fixed-pitch stand-in for tests: Paper Mono's 0.606 em everywhere and
/// 1 em for wide (CJK and emoji) characters.
pub struct MonoMetrics;

impl FontBackend for MonoMetrics {
    fn advance(&self, ch: char, font: Font) -> f32 {
        let wide = matches!(ch as u32, 0x1100..=0x115F | 0x2E80..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 | 0x1F300..=0x1FAFF);
        if ch == '\n' {
            0.0
        } else if wide {
            font.size
        } else {
            font.size * 0.606
        }
    }
}

struct AsciiTable {
    advances: [f32; 128],
    ellipsis: f32,
}

const MAX_NON_ASCII_CACHE: usize = 8_192;

pub struct Fonts {
    backend: Box<dyn FontBackend>,
    /// Small flat table (~6–12 distinct font sizes/styles in the UI) so ASCII
    /// advance lookups avoid double HashMap hashing on every call.
    ascii: RefCell<Vec<((u32, u8), Box<AsciiTable>)>>,
    cache: RefCell<HashMap<(char, u32, u8), f32>>,
}

/// One laid-out line: its byte range in the source and its width.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub range: Range<usize>,
    pub width: f32,
}

impl Fonts {
    pub fn new(backend: Box<dyn FontBackend>) -> Self {
        Fonts {
            backend,
            ascii: RefCell::new(Vec::new()),
            cache: RefCell::default(),
        }
    }

    #[inline]
    fn font_key(font: Font) -> (u32, u8) {
        (
            font.size.to_bits(),
            font.bold as u8 | (font.italic as u8) << 1,
        )
    }

    fn ascii_index(&self, font: Font) -> usize {
        let key = Self::font_key(font);
        let mut ascii = self.ascii.borrow_mut();
        if let Some(pos) = ascii.iter().position(|(k, _)| *k == key) {
            return pos;
        }
        let mut advances = [-1.0; 128];
        advances[b'\n' as usize] = 0.0;
        advances[b'\r' as usize] = 0.0;
        let space = self.backend.advance(' ', font);
        advances[b' ' as usize] = space;
        advances[b'\t' as usize] = space * 4.0;
        let ellipsis = self.backend.advance('…', font);
        let pos = ascii.len();
        ascii.push((key, Box::new(AsciiTable { advances, ellipsis })));
        pos
    }

    #[inline]
    fn non_ascii_advance(&self, ch: char, font: Font) -> f32 {
        let fkey = Self::font_key(font);
        let key = (ch, fkey.0, fkey.1);
        if let Some(w) = self.cache.borrow().get(&key) {
            return *w;
        }
        let w = self.backend.advance(ch, font);
        let mut cache = self.cache.borrow_mut();
        if cache.len() >= MAX_NON_ASCII_CACHE {
            cache.clear();
        }
        cache.insert(key, w);
        w
    }

    #[inline]
    fn advance_with_table(&self, ch: char, font: Font, table: &mut AsciiTable) -> f32 {
        let code = ch as u32;
        if code < 128 {
            let slot = &mut table.advances[code as usize];
            if *slot >= 0.0 {
                return *slot;
            }
            let w = self.backend.advance(ch, font);
            *slot = w;
            return w;
        }
        self.non_ascii_advance(ch, font)
    }

    pub fn advance(&self, ch: char, font: Font) -> f32 {
        if ch == '\n' || ch == '\r' {
            return 0.0;
        }
        let code = ch as u32;
        if code < 128 {
            let idx = self.ascii_index(font);
            let mut ascii = self.ascii.borrow_mut();
            let table = &mut ascii[idx].1;
            return self.advance_with_table(ch, font, table);
        }
        self.non_ascii_advance(ch, font)
    }

    pub fn width(&self, text: &str, font: Font) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        let idx = self.ascii_index(font);
        let mut ascii = self.ascii.borrow_mut();
        let table = &mut ascii[idx].1;
        let mut sum = 0.0;
        for c in text.chars() {
            sum += self.advance_with_table(c, font, table);
        }
        sum
    }

    /// Returns `(start_byte, end_byte, start_x)` for the substring of `line`
    /// overlapping the horizontal interval `[min_x, max_x]`, stopping once
    /// `x >= max_x` so very long lines are windowed before shaping.
    pub fn visible_range(
        &self,
        line: &str,
        font: Font,
        min_x: f32,
        max_x: f32,
    ) -> (usize, usize, f32) {
        if line.is_empty() || max_x <= 0.0 || max_x <= min_x {
            return (0, 0, 0.0);
        }
        let idx = self.ascii_index(font);
        let mut ascii = self.ascii.borrow_mut();
        let table = &mut ascii[idx].1;
        let mut x = 0.0;
        let mut start = 0;
        let mut start_x = 0.0;
        let mut end = line.len();
        for (idx, c) in line.char_indices() {
            if x >= max_x {
                end = idx;
                break;
            }
            let w = self.advance_with_table(c, font, table);
            if x + w <= min_x {
                start = idx + c.len_utf8();
                start_x = x + w;
            }
            x += w;
        }
        (start.min(end), end, start_x)
    }

    /// `text` cut to fit `max_width` with a trailing ellipsis, its measured
    /// width, and whether it was cut. Newlines end the line. Runs in a single
    /// pass without scanning past `max_width`.
    pub fn truncate_with_width<'a>(
        &self,
        text: &'a str,
        font: Font,
        max_width: f32,
    ) -> (std::borrow::Cow<'a, str>, f32, bool) {
        let line = text.split('\n').next().unwrap_or("");
        let has_newline = line.len() < text.len();
        let idx = self.ascii_index(font);
        let mut ascii = self.ascii.borrow_mut();
        let table = &mut ascii[idx].1;
        let ellipsis = table.ellipsis;
        let mut used = 0.0;
        let mut fit_end = 0;
        let mut fit_width = 0.0;
        let mut overflowed = false;
        for (idx, c) in line.char_indices() {
            let w = self.advance_with_table(c, font, table);
            if used + w + ellipsis <= max_width {
                fit_end = idx + c.len_utf8();
                fit_width = used + w;
            }
            if used + w > max_width {
                overflowed = true;
                break;
            }
            used += w;
        }
        if !has_newline && !overflowed {
            return (std::borrow::Cow::Borrowed(line), used, false);
        }
        let mut out = String::with_capacity(fit_end + '…'.len_utf8());
        out.push_str(&line[..fit_end]);
        out.push('…');
        (std::borrow::Cow::Owned(out), fit_width + ellipsis, true)
    }

    /// `text` cut to fit `max_width` with a trailing ellipsis, and whether
    /// it was cut. Newlines end the line.
    pub fn truncate(&self, text: &str, font: Font, max_width: f32) -> (String, bool) {
        let (out, _, cut) = self.truncate_with_width(text, font, max_width);
        (out.into_owned(), cut)
    }

    /// Word-wrapped lines of `text` no wider than `max_width` (a word longer
    /// than the line breaks anywhere). `\n` always breaks.
    pub fn wrap(&self, text: &str, font: Font, max_width: f32) -> Vec<Line> {
        let mut lines = Vec::new();
        let mut start = 0;
        for paragraph in text.split('\n') {
            let base = start;
            self.wrap_paragraph(paragraph, base, font, max_width, &mut lines);
            start = base + paragraph.len() + 1;
        }
        lines
    }

    fn wrap_paragraph(
        &self,
        text: &str,
        base: usize,
        font: Font,
        max_width: f32,
        out: &mut Vec<Line>,
    ) {
        if text.is_empty() {
            out.push(Line {
                range: base..base,
                width: 0.0,
            });
            return;
        }
        let idx = self.ascii_index(font);
        let mut ascii = self.ascii.borrow_mut();
        let table = &mut ascii[idx].1;
        let mut line_start = 0;
        let mut width = 0.0;
        // The last break opportunity: byte offset after a space, and the
        // line width up to (and excluding) that space.
        let mut last_break: Option<(usize, f32)> = None;
        let mut offset = 0;
        while offset < text.len() {
            let c = text[offset..].chars().next().expect("valid char boundary");
            let clen = c.len_utf8();
            let w = self.advance_with_table(c, font, table);
            if c == ' ' {
                last_break = Some((offset + clen, width));
                width += w;
                offset += clen;
                continue;
            }
            if width + w > max_width && offset > line_start {
                match last_break.take() {
                    Some((at, line_width)) if at > line_start => {
                        out.push(Line {
                            range: base + line_start..base + at - 1,
                            width: line_width,
                        });
                        line_start = at;
                        // Re-measure from the break to this character.
                        width = text[at..offset]
                            .chars()
                            .map(|c| self.advance_with_table(c, font, table))
                            .sum();
                    }
                    _ => {
                        out.push(Line {
                            range: base + line_start..base + offset,
                            width,
                        });
                        line_start = offset;
                        width = 0.0;
                    }
                }
                continue;
            }
            width += w;
            offset += clen;
        }
        out.push(Line {
            range: base + line_start..base + text.len(),
            width,
        });
    }

    /// The x offset of every char boundary in `line`, starting with 0.
    pub fn positions(&self, line: &str, font: Font) -> Vec<f32> {
        let mut out = Vec::with_capacity(line.len() + 1);
        let mut x = 0.0;
        out.push(0.0);
        if line.is_empty() {
            return out;
        }
        let idx = self.ascii_index(font);
        let mut ascii = self.ascii.borrow_mut();
        let table = &mut ascii[idx].1;
        for c in line.chars() {
            x += self.advance_with_table(c, font, table);
            out.push(x);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fonts() -> Fonts {
        Fonts::new(Box::new(MonoMetrics))
    }

    #[test]
    fn truncation_keeps_whole_characters_and_reports_cuts() {
        let f = fonts();
        let font = Font::regular(10.0);
        // 6.06 px per character: room for five.
        assert_eq!(f.truncate("abc", font, 30.5), ("abc".into(), false));
        let (text, cut) = f.truncate("abcdefghij", font, 30.5);
        assert!(cut);
        assert_eq!(text, "abcd…");
        assert!(f.width(&text, font) <= 30.5);
        // A second line counts as cut even when the first fits.
        assert_eq!(f.truncate("ab\ncd", font, 100.0), ("ab…".into(), true));
    }

    #[test]
    fn wrapping_breaks_at_spaces_then_anywhere() {
        let f = fonts();
        let font = Font::regular(10.0);
        let text = "hello world foo";
        // 7 characters per line (42.0 px).
        let lines = f.wrap(text, font, 45.0);
        let parts: Vec<&str> = lines.iter().map(|l| &text[l.range.clone()]).collect();
        assert_eq!(parts, ["hello", "world", "foo"]);
        let text = "abcdefghijklmnop";
        let lines = f.wrap(text, font, 45.0);
        let parts: Vec<&str> = lines.iter().map(|l| &text[l.range.clone()]).collect();
        assert_eq!(parts, ["abcdefg", "hijklmn", "op"]);
        let text = "a\n\nb";
        let lines = f.wrap(text, font, 45.0);
        let parts: Vec<&str> = lines.iter().map(|l| &text[l.range.clone()]).collect();
        assert_eq!(parts, ["a", "", "b"]);
    }
}
