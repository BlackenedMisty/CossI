// SPDX-License-Identifier: MPL-2.0

//! A line-virtualised code editor with a real line-number gutter.
//!
//! iced's text editor keeps its scroll offset private, so a synced gutter is
//! impossible on top of it. This editor owns its scroll: only visible rows are
//! rendered, which keeps the gutter exact and large files cheap.

use cosmic::Element;
use cosmic::iced::keyboard;
use cosmic::iced::{Color, Length};
use cosmic::widget;

use crate::app::Message;

const TAB: &str = "    ";

pub struct Buffer {
    pub lines: Vec<String>,
    pub cursor: (usize, usize),
    pub anchor: Option<(usize, usize)>,
    undo: Vec<Vec<String>>,
    redo: Vec<Vec<String>>,
}

#[derive(Default)]
pub struct EditorState {
    pub scroll: usize,
    pub focused: bool,
    pub hover: Option<(usize, f32, f32)>,
}

impl Buffer {
    pub fn from_text(text: &str) -> Self {
        let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
        if lines.is_empty() {
            lines.push(String::new());
        }
        Self {
            lines,
            cursor: (0, 0),
            anchor: None,
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    fn snapshot(&mut self) {
        self.undo.push(self.lines.clone());
        if self.undo.len() > 100 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn clamp_cursor(&mut self) {
        let (line, col) = self.cursor;
        let line = line.min(self.lines.len().saturating_sub(1));
        let col = col.min(self.lines[line].chars().count());
        self.cursor = (line, col);
    }

    pub fn insert_char(&mut self, character: char) {
        self.snapshot();
        let (line, col) = self.cursor;
        let byte = char_to_byte(&self.lines[line], col);
        self.lines[line].insert(byte, character);
        self.cursor.1 += 1;
    }

    pub fn insert_newline(&mut self) {
        self.snapshot();
        let (line, col) = self.cursor;
        let byte = char_to_byte(&self.lines[line], col);
        let rest = self.lines[line].split_off(byte);
        let indent: String = self.lines[line]
            .chars()
            .take_while(|character| *character == ' ')
            .collect();
        self.lines.insert(line + 1, format!("{indent}{rest}"));
        self.cursor = (line + 1, indent.chars().count());
    }

    pub fn backspace(&mut self) {
        let (line, col) = self.cursor;
        if col == 0 {
            if line == 0 {
                return;
            }
            self.snapshot();
            let current = self.lines.remove(line);
            let previous_len = self.lines[line - 1].chars().count();
            self.lines[line - 1].push_str(&current);
            self.cursor = (line - 1, previous_len);
        } else {
            self.snapshot();
            let byte = char_to_byte(&self.lines[line], col - 1);
            self.lines[line].remove(byte);
            self.cursor.1 -= 1;
        }
    }

    pub fn delete(&mut self) {
        let (line, col) = self.cursor;
        let length = self.lines[line].chars().count();
        if col >= length {
            if line + 1 >= self.lines.len() {
                return;
            }
            self.snapshot();
            let next = self.lines.remove(line + 1);
            self.lines[line].push_str(&next);
        } else {
            self.snapshot();
            let byte = char_to_byte(&self.lines[line], col);
            self.lines[line].remove(byte);
        }
    }

    pub fn indent(&mut self) {
        self.snapshot();
        let (line, _) = self.cursor;
        self.lines[line].insert_str(0, TAB);
        self.cursor.1 += TAB.len();
    }

    pub fn move_up(&mut self, select: bool) {
        self.begin_selection(select);
        if self.cursor.0 > 0 {
            self.cursor.0 -= 1;
        }
        self.clamp_cursor();
    }

    pub fn move_down(&mut self, select: bool) {
        self.begin_selection(select);
        if self.cursor.0 + 1 < self.lines.len() {
            self.cursor.0 += 1;
        }
        self.clamp_cursor();
    }

    pub fn move_left(&mut self, select: bool) {
        self.begin_selection(select);
        if self.cursor.1 > 0 {
            self.cursor.1 -= 1;
        } else if self.cursor.0 > 0 {
            self.cursor.0 -= 1;
            self.cursor.1 = self.lines[self.cursor.0].chars().count();
        }
    }

    pub fn move_right(&mut self, select: bool) {
        self.begin_selection(select);
        let length = self.lines[self.cursor.0].chars().count();
        if self.cursor.1 < length {
            self.cursor.1 += 1;
        } else if self.cursor.0 + 1 < self.lines.len() {
            self.cursor.0 += 1;
            self.cursor.1 = 0;
        }
    }

    pub fn move_home(&mut self, select: bool) {
        self.begin_selection(select);
        self.cursor.1 = 0;
    }

    pub fn move_end(&mut self, select: bool) {
        self.begin_selection(select);
        self.cursor.1 = self.lines[self.cursor.0].chars().count();
    }

    pub fn page_up(&mut self, rows: usize, select: bool) {
        self.begin_selection(select);
        self.cursor.0 = self.cursor.0.saturating_sub(rows.max(1));
        self.clamp_cursor();
    }

    pub fn page_down(&mut self, rows: usize, select: bool) {
        self.begin_selection(select);
        self.cursor.0 = (self.cursor.0 + rows.max(1)).min(self.lines.len() - 1);
        self.clamp_cursor();
    }

    fn begin_selection(&mut self, select: bool) {
        if select {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
        } else {
            self.anchor = None;
        }
    }

    pub fn select_all(&mut self) {
        self.anchor = Some((0, 0));
        let last = self.lines.len() - 1;
        self.cursor = (last, self.lines[last].chars().count());
    }

    pub fn selection_text(&self) -> Option<String> {
        let (start, end) = self.selection_range()?;
        let mut out = String::new();
        for line in start.0..=end.0 {
            let text = &self.lines[line];
            let chars: Vec<char> = text.chars().collect();
            let from = if line == start.0 { start.1 } else { 0 };
            let to = if line == end.0 {
                end.1.min(chars.len())
            } else {
                chars.len()
            };
            if from < to {
                out.extend(&chars[from..to]);
            }
            if line != end.0 {
                out.push('\n');
            }
        }
        Some(out)
    }

    fn selection_range(&self) -> Option<((usize, usize), (usize, usize))> {
        let anchor = self.anchor?;
        if anchor == self.cursor {
            return None;
        }
        Some(if anchor <= self.cursor {
            (anchor, self.cursor)
        } else {
            (self.cursor, anchor)
        })
    }

    pub fn undo(&mut self) {
        if let Some(previous) = self.undo.pop() {
            self.redo.push(self.lines.clone());
            self.lines = previous;
            self.clamp_cursor();
        }
    }

    pub fn redo(&mut self) {
        if let Some(next) = self.redo.pop() {
            self.undo.push(self.lines.clone());
            self.lines = next;
            self.clamp_cursor();
        }
    }

    pub fn replace_first(&mut self, find: &str, replace: &str) -> usize {
        let text = self.text();
        if !text.contains(find) {
            return 0;
        }
        self.snapshot();
        let updated = text.replacen(find, replace, 1);
        self.lines = updated.lines().map(str::to_string).collect();
        if self.lines.is_empty() {
            self.lines.push(String::new());
        }
        self.anchor = None;
        self.clamp_cursor();
        1
    }

    pub fn replace_all(&mut self, find: &str, replace: &str) -> usize {
        let text = self.text();
        let count = text.matches(find).count();
        if count > 0 {
            self.snapshot();
            let updated = text.replace(find, replace);
            self.lines = updated.lines().map(str::to_string).collect();
            if self.lines.is_empty() {
                self.lines.push(String::new());
            }
            self.anchor = None;
            self.clamp_cursor();
        }
        count
    }

    pub fn goto_line(&mut self, line: usize) {
        let last = self.lines.len() - 1;
        self.cursor = (line.saturating_sub(1).min(last), 0);
        self.anchor = None;
    }

    pub fn click(&mut self, line: usize, column: usize) {
        let line = line.min(self.lines.len() - 1);
        let column = column.min(self.lines[line].chars().count());
        self.cursor = (line, column);
        self.anchor = None;
    }
}

fn char_to_byte(text: &str, column: usize) -> usize {
    text.char_indices()
        .nth(column)
        .map(|(index, _)| index)
        .unwrap_or(text.len())
}

/// Handle a key event. Returns true when the buffer changed.
pub fn handle_key(
    buffer: &mut Buffer,
    state: &mut EditorState,
    event: &keyboard::Event,
    rows: usize,
    chars_per_line: usize,
) -> bool {
    let keyboard::Event::KeyPressed { key, modifiers, .. } = event else {
        return false;
    };

    let select = modifiers.shift();
    let mut changed = false;

    if modifiers.command() {
        match key {
            keyboard::Key::Character(character) => match character.as_str() {
                "z" => buffer.undo(),
                "y" => buffer.redo(),
                "a" => buffer.select_all(),
                _ => {}
            },
            _ => {}
        }
        return false;
    }

    match key {
        keyboard::Key::Character(character) => {
            for c in character.chars() {
                if !c.is_control() {
                    buffer.insert_char(c);
                    changed = true;
                }
            }
        }
        keyboard::Key::Named(named) => match named {
            keyboard::key::Named::Enter => {
                buffer.insert_newline();
                changed = true;
            }
            keyboard::key::Named::Backspace => {
                buffer.backspace();
                changed = true;
            }
            keyboard::key::Named::Delete => {
                buffer.delete();
                changed = true;
            }
            keyboard::key::Named::Tab => {
                buffer.indent();
                changed = true;
            }
            keyboard::key::Named::ArrowUp => buffer.move_up(select),
            keyboard::key::Named::ArrowDown => buffer.move_down(select),
            keyboard::key::Named::ArrowLeft => buffer.move_left(select),
            keyboard::key::Named::ArrowRight => buffer.move_right(select),
            keyboard::key::Named::Home => buffer.move_home(select),
            keyboard::key::Named::End => buffer.move_end(select),
            keyboard::key::Named::PageUp => buffer.page_up(rows, select),
            keyboard::key::Named::PageDown => buffer.page_down(rows, select),
            _ => {}
        },
        _ => {}
    }

    keep_visible_wrapped(buffer, state, rows, chars_per_line);
    changed
}

pub fn line_height(font_size: f32) -> f32 {
    (font_size * 1.45).max(14.0)
}

pub fn gutter_width(line_count: usize, font_size: f32) -> f32 {
    (line_count.max(1).to_string().len() as f32 * font_size * 0.62 + 14.0).max(38.0)
}

pub fn chars_per_line(width: f32, line_count: usize, font_size: f32) -> usize {
    let char_width = (font_size * 0.6).max(5.0);
    let usable = (width - gutter_width(line_count, font_size) - 20.0).max(char_width * 8.0);
    ((usable / char_width).floor() as usize).max(8)
}

pub fn wrapped_rows(text: &str, chars_per_line: usize) -> usize {
    let cpl = chars_per_line.max(8);
    let chars = text.chars().count();
    chars.div_ceil(cpl).max(1)
}

/// Keep the cursor line inside the visible row budget, accounting for wrapped
/// lines. Lines are counted in visual rows, not logical lines.
pub fn keep_visible_wrapped(
    buffer: &Buffer,
    state: &mut EditorState,
    rows: usize,
    chars_per_line: usize,
) {
    let rows = rows.max(1);
    let line = buffer.cursor.0.min(buffer.lines.len().saturating_sub(1));
    if line < state.scroll {
        state.scroll = line;
        return;
    }

    let mut used = 0usize;
    let mut end = state.scroll;
    while end < buffer.lines.len() && used < rows {
        used += wrapped_rows(&buffer.lines[end], chars_per_line);
        end += 1;
    }
    if line >= state.scroll && line < end {
        return;
    }

    let mut start = line;
    let mut used = wrapped_rows(&buffer.lines[line], chars_per_line);
    while start > 0 {
        let previous = wrapped_rows(&buffer.lines[start - 1], chars_per_line);
        if used + previous > rows {
            break;
        }
        used += previous;
        start -= 1;
    }
    state.scroll = start;
}

fn token_color(token: &Token, dark: bool) -> Option<Color> {
    let (keyword, string, comment, number) = if dark {
        (
            Color::from_rgb(0.78, 0.55, 0.98),
            Color::from_rgb(0.55, 0.85, 0.55),
            Color::from_rgb(0.55, 0.58, 0.62),
            Color::from_rgb(0.95, 0.72, 0.45),
        )
    } else {
        (
            Color::from_rgb(0.45, 0.15, 0.65),
            Color::from_rgb(0.10, 0.45, 0.15),
            Color::from_rgb(0.45, 0.47, 0.50),
            Color::from_rgb(0.65, 0.35, 0.05),
        )
    };

    match token {
        Token::Keyword => Some(keyword),
        Token::String => Some(string),
        Token::Comment => Some(comment),
        Token::Number => Some(number),
        Token::Plain => None,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Token {
    Plain,
    Keyword,
    String,
    Comment,
    Number,
}

fn tokenize(line: &str, extension: &str) -> Vec<(String, Token)> {
    let keywords: &[&str] = match extension {
        "rs" => &[
            "fn", "let", "mut", "pub", "use", "mod", "struct", "enum", "impl", "trait", "match",
            "if", "else", "for", "while", "loop", "return", "self", "Self", "const", "static",
            "async", "await", "move", "where", "type", "dyn", "ref",
        ],
        "py" => &[
            "def", "class", "import", "from", "return", "if", "elif", "else", "for", "while",
            "with", "as", "try", "except", "finally", "lambda", "None", "True", "False", "and",
            "or", "not", "in", "is", "pass", "raise", "yield",
        ],
        "ts" | "tsx" | "js" | "jsx" => &[
            "function",
            "const",
            "let",
            "var",
            "return",
            "if",
            "else",
            "for",
            "while",
            "class",
            "import",
            "export",
            "from",
            "new",
            "await",
            "async",
            "interface",
            "type",
            "extends",
            "implements",
            "public",
            "private",
            "default",
            "throw",
        ],
        _ => &[],
    };

    let mut tokens = Vec::new();
    let chars: Vec<char> = line.chars().collect();
    let mut index = 0;

    while index < chars.len() {
        let character = chars[index];

        if character == '/' && chars.get(index + 1) == Some(&'/') {
            tokens.push((chars[index..].iter().collect(), Token::Comment));
            break;
        }
        if character == '#' && matches!(extension, "py" | "toml" | "yaml" | "yml" | "sh") {
            tokens.push((chars[index..].iter().collect(), Token::Comment));
            break;
        }
        if character == '"' || character == '\'' || character == '`' {
            let quote = character;
            let mut end = index + 1;
            while end < chars.len() {
                if chars[end] == quote {
                    end += 1;
                    break;
                }
                end += 1;
            }
            tokens.push((chars[index..end].iter().collect(), Token::String));
            index = end;
            continue;
        }
        if character.is_ascii_digit() {
            let mut end = index + 1;
            while end < chars.len()
                && (chars[end].is_ascii_alphanumeric() || chars[end] == '.' || chars[end] == '_')
            {
                end += 1;
            }
            tokens.push((chars[index..end].iter().collect(), Token::Number));
            index = end;
            continue;
        }
        if character.is_alphanumeric() || character == '_' {
            let mut end = index;
            while end < chars.len() && (chars[end].is_alphanumeric() || chars[end] == '_') {
                end += 1;
            }
            let word: String = chars[index..end].iter().collect();
            let token = if keywords.contains(&word.as_str()) {
                Token::Keyword
            } else {
                Token::Plain
            };
            tokens.push((word, token));
            index = end;
            continue;
        }

        tokens.push((character.to_string(), Token::Plain));
        index += 1;
    }

    tokens
}

pub fn view<'a>(
    buffer: &'a Buffer,
    state: &'a EditorState,
    font_size: f32,
    width: f32,
    rows: usize,
    is_dark: bool,
    extension: &str,
) -> Element<'a, Message> {
    let line_height = line_height(font_size);
    let chars_per_line = chars_per_line(width, buffer.lines.len(), font_size);

    let start = state.scroll.min(buffer.lines.len().saturating_sub(1));
    let selection = buffer.selection_range();
    let digits = gutter_width(buffer.lines.len(), font_size);

    let mut body_column = widget::column::with_capacity(rows).spacing(0);
    let mut used_rows = 0usize;

    for line in start..buffer.lines.len() {
        if line > start && used_rows >= rows {
            break;
        }
        let visual_rows = wrapped_rows(&buffer.lines[line], chars_per_line);
        used_rows += visual_rows;
        let current = line == buffer.cursor.0;
        let selected = selection
            .map(|(a, b)| line >= a.0 && line <= b.0)
            .unwrap_or(false);

        let number_class = if current {
            cosmic::theme::Text::Accent
        } else {
            cosmic::theme::Text::Color(if is_dark {
                Color::from_rgb(0.45, 0.47, 0.52)
            } else {
                Color::from_rgb(0.55, 0.57, 0.62)
            })
        };

        let number = widget::container(
            widget::text(format!("{}", line + 1))
                .size(font_size * 0.8)
                .class(number_class)
                .font(cosmic::font::mono()),
        )
        .width(Length::Fixed(digits))
        .align_x(cosmic::iced::alignment::Horizontal::Right)
        .padding([0u16, 6]);

        let tokens = tokenize(&buffer.lines[line], extension);
        let mut row = widget::row::with_capacity(tokens.len() + 2)
            .spacing(0)
            .align_y(cosmic::iced::Alignment::Center)
            .width(Length::Fill);

        let mut column = 0usize;
        for (text, token) in &tokens {
            let length = text.chars().count();
            if current && column <= buffer.cursor.1 && buffer.cursor.1 <= column + length {
                let before: String = text.chars().take(buffer.cursor.1 - column).collect();
                let after: String = text.chars().skip(buffer.cursor.1 - column).collect();
                if !before.is_empty() {
                    row = row.push(token_text(before, token, font_size, is_dark));
                }
                row = row.push(
                    widget::container(widget::text(" "))
                        .width(Length::Fixed(1.0))
                        .height(Length::Fixed(line_height))
                        .style(
                            |theme: &cosmic::Theme| cosmic::iced::widget::container::Style {
                                background: Some(theme.cosmic().accent_color().into()),
                                ..Default::default()
                            },
                        ),
                );
                if !after.is_empty() {
                    row = row.push(token_text(after, token, font_size, is_dark));
                }
            } else {
                row = row.push(token_text(text.clone(), token, font_size, is_dark));
            }
            column += length;
        }

        if current && buffer.cursor.1 >= column {
            row = row.push(
                widget::container(widget::text(" "))
                    .width(Length::Fixed(1.0))
                    .height(Length::Fixed(line_height))
                    .style(
                        |theme: &cosmic::Theme| cosmic::iced::widget::container::Style {
                            background: Some(theme.cosmic().accent_color().into()),
                            ..Default::default()
                        },
                    ),
            );
        }

        let background = if selected {
            cosmic::style::Container::Card
        } else if current {
            cosmic::style::Container::Primary
        } else {
            cosmic::style::Container::Transparent
        };

        let code_container = widget::container(row.wrap())
            .width(Length::Fill)
            .padding([0u16, 6]);

        let line_height = line_height * visual_rows as f32;
        let line_row = widget::row::with_capacity(2)
            .height(Length::Fixed(line_height))
            .align_y(cosmic::iced::Alignment::Start)
            .push(number)
            .push(code_container);

        body_column = body_column.push(
            widget::container(
                widget::mouse_area(line_row)
                    .on_press(Message::EditorClick(line))
                    .on_move(move |point| Message::EditorHover(line, point.x, point.y)),
            )
            .class(background)
            .width(Length::Fill)
            .height(Length::Fixed(line_height)),
        );
    }

    let body = widget::container(body_column)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_y(cosmic::iced::alignment::Vertical::Top);

    widget::container(body)
        .width(Length::Fill)
        .height(Length::Fill)
        .class(cosmic::style::Container::Background)
        .into()
}

fn token_text(
    text: String,
    token: &Token,
    font_size: f32,
    is_dark: bool,
) -> Element<'static, Message> {
    let mut element = widget::text(text)
        .size(font_size)
        .font(cosmic::font::mono())
        .wrapping(cosmic::iced::widget::text::Wrapping::Word);
    if let Some(color) = token_color(token, is_dark) {
        element = element.class(cosmic::theme::Text::Color(color));
    }
    element.into()
}
