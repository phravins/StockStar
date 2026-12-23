use krilla::text::{Font, GlyphId, KrillaGlyph};
use skrifa::{
    FontRef, MetadataProvider,
    instance::{LocationRef, Size},
};

const REGULAR: &[u8] = include_bytes!("../../fonts/IBMPlexSans-Regular.ttf");
const BOLD: &[u8] = include_bytes!("../../fonts/IBMPlexSans-SemiBold.ttf");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Weight {
    Regular,
    Bold,
}

/// One weight of the font. All its digits have the same width, so numbers that
/// end at the same place have their digits below each other.
pub struct Face {
    pub font: Font,
    data: FontRef<'static>,
}

pub struct Fonts {
    regular: Face,
    bold: Face,
}

impl Fonts {
    pub fn load() -> Option<Self> {
        let face = |bytes: &'static [u8]| {
            Some(Face {
                font: Font::new(bytes.into(), 0)?,
                data: FontRef::new(bytes).ok()?,
            })
        };
        Some(Self {
            regular: face(REGULAR)?,
            bold: face(BOLD)?,
        })
    }

    pub fn face(&self, weight: Weight) -> &Face {
        match weight {
            Weight::Regular => &self.regular,
            Weight::Bold => &self.bold,
        }
    }

    pub fn width(&self, text: &str, size: f32, weight: Weight) -> f32 {
        let (_, glyphs) = self.face(weight).lay_out(text);
        glyphs.iter().map(|glyph| glyph.x_advance).sum::<f32>() * size
    }

    /// The size at which text fits, which is `size` if it is not too long.
    pub fn fitting(&self, text: &str, size: f32, weight: Weight, width: f32) -> f32 {
        size * (width / self.width(text, size, weight)).min(1.0)
    }

    /// Breaks text into lines that fit. A word that is too long for a line is
    /// broken where the line ends.
    pub fn wrap(&self, text: &str, size: f32, weight: Weight, width: f32) -> Vec<String> {
        let fits = |line: &str| self.width(line, size, weight) <= width;
        let mut lines = vec![String::new()];
        for word in text.split_whitespace() {
            let line = lines.last().map_or("", String::as_str);
            let longer = if line.is_empty() {
                word.to_owned()
            } else {
                format!("{line} {word}")
            };
            if fits(&longer) {
                lines.pop();
                lines.push(longer);
                continue;
            }
            if line.is_empty() {
                lines.pop();
            }
            let mut rest = String::new();
            for letter in word.chars() {
                rest.push(letter);
                if !fits(&rest) && rest.chars().count() > 1 {
                    rest.pop();
                    lines.push(std::mem::replace(&mut rest, letter.to_string()));
                }
            }
            lines.push(rest);
        }
        lines
    }
}

impl Face {
    /// Gives the text that can be drawn and its glyphs. A letter that the font
    /// does not have becomes a question mark.
    pub fn lay_out(&self, text: &str) -> (String, Vec<KrillaGlyph>) {
        let (letters, size) = (self.data.charmap(), Size::new(1.0));
        let widths = self.data.glyph_metrics(size, LocationRef::default());
        let mut drawn = String::with_capacity(text.len());
        let mut glyphs = Vec::with_capacity(text.len());
        for letter in text.chars() {
            let known = letters.map(letter).map(|glyph| (letter, glyph));
            let Some((letter, glyph)) = known.or_else(|| Some(('?', letters.map('?')?))) else {
                continue;
            };
            let start = drawn.len();
            drawn.push(letter);
            glyphs.push(KrillaGlyph::new(
                GlyphId::new(glyph.to_u32()),
                widths.advance_width(glyph).unwrap_or_default(),
                0.0,
                0.0,
                0.0,
                start..drawn.len(),
                None,
            ));
        }
        (drawn, glyphs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digits_are_equally_wide_and_the_rupee_sign_exists() {
        let fonts = Fonts::load().unwrap();
        for weight in [Weight::Regular, Weight::Bold] {
            let one = fonts.width("1", 10.0, weight);
            for digit in '0'..='9' {
                assert_eq!(fonts.width(&digit.to_string(), 10.0, weight), one);
            }
            assert_eq!(fonts.face(weight).lay_out("₹ 5").0, "₹ 5");
        }
        assert_eq!(fonts.face(Weight::Bold).lay_out("日").0, "?");
    }

    #[test]
    fn lines_break_at_words_and_nothing_is_lost() {
        let fonts = Fonts::load().unwrap();
        let text =
            "the close of 1017.35 is on a wrong scale INDAS_104853_1093217_25042024070812_WEB.xml";
        let lines = fonts.wrap(text, 8.5, Weight::Regular, 80.0);
        assert!(lines.len() > 3, "{lines:?}");
        for line in &lines {
            assert!(fonts.width(line, 8.5, Weight::Regular) <= 80.0, "{line}");
        }
        let letters = |text: &str| text.replace(' ', "");
        assert_eq!(letters(&lines.concat()), letters(text));
        assert_eq!(fonts.wrap("", 8.5, Weight::Regular, 80.0), [""]);
    }
}
