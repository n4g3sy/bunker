use gpui::{
    App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div, prelude::FluentBuilder, px,
};

/// Text over several lines, cut with an ellipsis, in the type of what holds it.
///
/// GPUI cannot wrap a script that reads from right to left: it keeps a few letters of the text and drops the others.
/// Such a text is cut here into lines of whole words, which GPUI then draws well one by one.
#[derive(IntoElement)]
pub struct Paragraph {
    text: SharedString,
    width: f32,
    lines: Option<usize>,
}

impl Paragraph {
    pub fn new(text: impl Into<SharedString>, width: f32) -> Self {
        Self { text: text.into(), width, lines: None }
    }

    pub fn lines(mut self, most: usize) -> Self {
        self.lines = Some(most);
        self
    }
}

impl RenderOnce for Paragraph {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let base = div().w(px(self.width));
        if !self.text.chars().any(right_to_left) {
            return base.when_some(self.lines, |d, n| d.line_clamp(n).text_ellipsis()).child(self.text);
        }
        let style = window.text_style();
        let size = style.font_size.to_pixels(window.rem_size()).into();
        let measure = |text: &str| crate::controls::text_width(&text.to_owned().into(), style.font(), size, window);
        let lines = wrap(&self.text, self.width, self.lines.unwrap_or(usize::MAX), measure);
        base.children(lines.into_iter().map(|line| {
            // Cutting a line also cuts the foot of its letters: only the one that is too long pays for it.
            let long = measure(&line) > self.width;
            div().whitespace_nowrap().when(long, |d| d.truncate()).child(line)
        }))
    }
}

/// Hebrew, Arabic and the scripts written like them.
fn right_to_left(c: char) -> bool {
    matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}' | '\u{10800}'..='\u{10fff}' | '\u{1e800}'..='\u{1efff}')
}

/// Lines of whole words. What is left over goes to the last one, which is cut when it is drawn.
fn wrap(text: &str, width: f32, most: usize, measure: impl Fn(&str) -> f32) -> Vec<String> {
    let space = measure(" ");
    let mut lines: Vec<String> = Vec::new();
    for part in text.lines() {
        let mut used = f32::INFINITY;
        for word in part.split_whitespace() {
            let w = measure(word);
            let full = lines.len() >= most;
            match lines.last_mut() {
                Some(line) if used + space + w <= width || full => {
                    line.push(' ');
                    line.push_str(word);
                    used += space + w;
                }
                _ => {
                    lines.push(word.to_owned());
                    used = w;
                }
            }
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::wrap;

    #[test]
    fn a_line_holds_whole_words_and_the_last_one_the_rest() {
        let measure = |text: &str| text.chars().count() as f32;
        assert_eq!(wrap("aa bb cc dd", 5., 9, measure), ["aa bb", "cc dd"]);
        assert_eq!(wrap("aa bb cc dd ee", 5., 2, measure), ["aa bb", "cc dd ee"]);
        assert_eq!(wrap("longer aa", 5., 9, measure), ["longer", "aa"]);
        assert_eq!(wrap("a\nb", 5., 9, measure), ["a", "b"]);
        assert!(wrap("  ", 5., 3, measure).is_empty());
    }
}
