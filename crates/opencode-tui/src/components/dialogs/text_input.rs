use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::components::prompt::{
    next_char_boundary, next_word_boundary, prev_char_boundary, prev_word_boundary,
};

/// One editable step decoded from a key event.
///
/// This is the single place that maps Alt/Option word navigation to an edit, so
/// every text input that applies these edits behaves identically.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextEdit {
    Insert(char),
    Backspace,
    Delete,
    MoveLeft,
    MoveRight,
    WordLeft,
    WordRight,
    Home,
    End,
}

impl TextEdit {
    /// Decode a key event into an edit, or `None` when the key is not a text edit.
    ///
    /// Both terminal forms of Alt/Option word navigation are accepted: the arrow
    /// form (`Alt+Left`/`Alt+Right`) and the escaped form (`Alt+b`/`Alt+f`).
    pub fn from_key(key: KeyEvent) -> Option<TextEdit> {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return None;
        }

        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let edit = match key.code {
            KeyCode::Char(c) => {
                if alt {
                    match c {
                        'b' | 'B' => TextEdit::WordLeft,
                        'f' | 'F' => TextEdit::WordRight,
                        _ => return None,
                    }
                } else {
                    TextEdit::Insert(c)
                }
            }
            KeyCode::Left if alt => TextEdit::WordLeft,
            KeyCode::Right if alt => TextEdit::WordRight,
            KeyCode::Left => TextEdit::MoveLeft,
            KeyCode::Right => TextEdit::MoveRight,
            KeyCode::Home => TextEdit::Home,
            KeyCode::End => TextEdit::End,
            KeyCode::Backspace => TextEdit::Backspace,
            KeyCode::Delete => TextEdit::Delete,
            _ => return None,
        };
        Some(edit)
    }
}

/// Small cursor-aware single-line edit buffer for dialog text fields.
///
/// Mirrors the caret behavior of the main prompt (`Backspace`/`Delete` around the caret,
/// `Left`/`Right` by character, `Alt+Left`/`Alt+Right` by word, `Home`/`End` to the boundaries)
/// without pulling in the prompt's multi-line and history machinery.
#[derive(Debug, Default, Clone)]
pub struct DialogTextInput {
    value: String,
    cursor: usize,
}

impl DialogTextInput {
    pub fn new() -> Self {
        Self {
            value: String::new(),
            cursor: 0,
        }
    }

    pub fn set(&mut self, value: String) {
        self.cursor = value.len();
        self.value = value;
    }

    pub fn clear(&mut self) {
        self.value.clear();
        self.cursor = 0;
    }

    pub fn value(&self) -> &str {
        &self.value
    }

    pub fn cursor(&self) -> usize {
        self.cursor.min(self.value.len())
    }

    pub fn split_at_cursor(&self) -> (&str, &str) {
        self.value.split_at(self.cursor())
    }

    pub fn insert_char(&mut self, c: char) {
        self.value.insert(self.cursor(), c);
        self.cursor = self.cursor() + c.len_utf8();
    }

    /// Insert `text` at the caret, flattening line breaks and tabs into single
    /// spaces so a pasted multi-line blob becomes a valid single-line value.
    pub fn insert_str(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }

        let mut normalized = String::with_capacity(text.len());
        let mut pending_cr = false;
        for c in text.chars() {
            match c {
                '\r' => {
                    normalized.push(' ');
                    pending_cr = true;
                }
                '\n' => {
                    if !pending_cr {
                        normalized.push(' ');
                    }
                    pending_cr = false;
                }
                '\t' => {
                    normalized.push(' ');
                    pending_cr = false;
                }
                _ => {
                    normalized.push(c);
                    pending_cr = false;
                }
            }
        }

        let cursor = self.cursor();
        self.value.insert_str(cursor, &normalized);
        self.cursor = cursor + normalized.len();
    }

    pub fn backspace(&mut self) {
        if let Some(prev) = prev_char_boundary(&self.value, self.cursor()) {
            self.value.replace_range(prev..self.cursor(), "");
            self.cursor = prev;
        }
    }

    pub fn delete(&mut self) {
        if let Some(next) = next_char_boundary(&self.value, self.cursor()) {
            self.value.replace_range(self.cursor()..next, "");
        }
    }

    pub fn move_left(&mut self) {
        if let Some(prev) = prev_char_boundary(&self.value, self.cursor()) {
            self.cursor = prev;
        }
    }

    pub fn move_right(&mut self) {
        if let Some(next) = next_char_boundary(&self.value, self.cursor()) {
            self.cursor = next;
        }
    }

    pub fn move_word_left(&mut self) {
        self.cursor = prev_word_boundary(&self.value, self.cursor());
    }

    pub fn move_word_right(&mut self) {
        self.cursor = next_word_boundary(&self.value, self.cursor());
    }

    /// Apply a decoded edit. Returns `true` only when the value changed, so
    /// callers can skip re-filtering on pure caret movement.
    pub fn apply(&mut self, edit: TextEdit) -> bool {
        match edit {
            TextEdit::Insert(c) => {
                self.insert_char(c);
                true
            }
            TextEdit::Backspace => {
                let changed = prev_char_boundary(&self.value, self.cursor()).is_some();
                self.backspace();
                changed
            }
            TextEdit::Delete => {
                let changed = next_char_boundary(&self.value, self.cursor()).is_some();
                self.delete();
                changed
            }
            TextEdit::MoveLeft => {
                self.move_left();
                false
            }
            TextEdit::MoveRight => {
                self.move_right();
                false
            }
            TextEdit::WordLeft => {
                self.move_word_left();
                false
            }
            TextEdit::WordRight => {
                self.move_word_right();
                false
            }
            TextEdit::Home => {
                self.move_home();
                false
            }
            TextEdit::End => {
                self.move_end();
                false
            }
        }
    }

    /// Number of characters before the caret, for masked rendering.
    pub fn chars_before_cursor(&self) -> usize {
        self.split_at_cursor().0.chars().count()
    }

    pub fn move_home(&mut self) {
        self.cursor = 0;
    }

    pub fn move_end(&mut self) {
        self.cursor = self.value.len();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_honors_caret() {
        let mut input = DialogTextInput::new();
        input.set("abcd".to_string());
        input.move_home();
        input.insert_char('X');
        assert_eq!(input.value(), "Xabcd");
        assert_eq!(input.split_at_cursor(), ("X", "abcd"));
    }

    #[test]
    fn backspace_and_delete_around_caret() {
        let mut input = DialogTextInput::new();
        input.set("abcd".to_string());
        input.move_left();
        input.move_left();
        input.backspace();
        assert_eq!(input.value(), "acd");
        input.delete();
        assert_eq!(input.value(), "ad");
    }

    #[test]
    fn caret_movement_by_character() {
        let mut input = DialogTextInput::new();
        input.set("abc".to_string());
        input.move_home();
        assert_eq!(input.cursor(), 0);
        input.move_right();
        assert_eq!(input.cursor(), 1);
        input.move_end();
        assert_eq!(input.cursor(), 3);
        input.move_left();
        assert_eq!(input.cursor(), 2);
    }

    #[test]
    fn word_movement_skips_words_and_punctuation() {
        let mut input = DialogTextInput::new();
        input.set("alpha beta-gamma".to_string());
        input.move_home();
        input.move_word_right();
        assert_eq!(input.split_at_cursor(), ("alpha", " beta-gamma"));
        input.move_word_right();
        assert_eq!(input.split_at_cursor(), ("alpha beta", "-gamma"));
        input.move_word_left();
        assert_eq!(input.split_at_cursor(), ("alpha ", "beta-gamma"));
        input.move_word_left();
        assert_eq!(input.split_at_cursor(), ("", "alpha beta-gamma"));
    }

    #[test]
    fn insert_str_flattens_newlines_and_tabs() {
        let mut input = DialogTextInput::new();
        input.insert_str("line one\r\nline two\nline three\ttail");
        assert_eq!(input.value(), "line one line two line three tail");
        assert_eq!(input.cursor(), input.value().len());
    }

    #[test]
    fn insert_str_honors_caret_and_multibyte() {
        let mut input = DialogTextInput::new();
        input.set("你a好".to_string());
        input.move_home();
        input.move_right();
        input.insert_str("X\r\nY");
        assert_eq!(input.value(), "你X Ya好");
        assert_eq!(input.cursor(), "你X Y".len());
    }

    #[test]
    fn multibyte_editing_is_boundary_safe() {
        let mut input = DialogTextInput::new();
        input.set("你好世界".to_string());
        input.move_end();
        input.backspace();
        assert_eq!(input.value(), "你好世");
        input.move_home();
        input.insert_char('A');
        assert_eq!(input.value(), "A你好世");
        input.move_right();
        input.delete();
        assert_eq!(input.value(), "A你世");
    }

    #[test]
    fn text_edit_decodes_alt_word_forms() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

        for c in ['b', 'B'] {
            assert_eq!(
                TextEdit::from_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::ALT)),
                Some(TextEdit::WordLeft)
            );
        }
        for c in ['f', 'F'] {
            assert_eq!(
                TextEdit::from_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::ALT)),
                Some(TextEdit::WordRight)
            );
        }
        assert_eq!(
            TextEdit::from_key(KeyEvent::new(KeyCode::Left, KeyModifiers::ALT)),
            Some(TextEdit::WordLeft)
        );
        assert_eq!(
            TextEdit::from_key(KeyEvent::new(KeyCode::Right, KeyModifiers::ALT)),
            Some(TextEdit::WordRight)
        );
    }

    #[test]
    fn text_edit_decodes_plain_edits() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

        let plain = |code| TextEdit::from_key(KeyEvent::new(code, KeyModifiers::empty()));
        assert_eq!(plain(KeyCode::Char('x')), Some(TextEdit::Insert('x')));
        assert_eq!(plain(KeyCode::Left), Some(TextEdit::MoveLeft));
        assert_eq!(plain(KeyCode::Right), Some(TextEdit::MoveRight));
        assert_eq!(plain(KeyCode::Home), Some(TextEdit::Home));
        assert_eq!(plain(KeyCode::End), Some(TextEdit::End));
        assert_eq!(plain(KeyCode::Backspace), Some(TextEdit::Backspace));
        assert_eq!(plain(KeyCode::Delete), Some(TextEdit::Delete));
    }

    #[test]
    fn text_edit_rejects_commands_and_control() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

        for code in [
            KeyCode::Enter,
            KeyCode::Esc,
            KeyCode::Tab,
            KeyCode::BackTab,
            KeyCode::Up,
            KeyCode::Down,
        ] {
            assert_eq!(
                TextEdit::from_key(KeyEvent::new(code, KeyModifiers::empty())),
                None
            );
        }
        assert_eq!(
            TextEdit::from_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL)),
            None
        );
        assert_eq!(
            TextEdit::from_key(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::ALT)),
            None
        );
    }

    #[test]
    fn apply_reports_only_content_changes() {
        let mut input = DialogTextInput::new();
        input.set("ab".to_string());

        assert!(!input.apply(TextEdit::MoveLeft));
        assert!(!input.apply(TextEdit::WordLeft));
        assert!(!input.apply(TextEdit::Home));
        assert!(!input.apply(TextEdit::End));

        assert!(input.apply(TextEdit::Insert('c')));
        assert_eq!(input.value(), "abc");

        assert!(input.apply(TextEdit::Backspace));
        assert_eq!(input.value(), "ab");

        assert!(!input.apply(TextEdit::Delete));
        input.apply(TextEdit::Home);
        assert!(input.apply(TextEdit::Delete));
        assert_eq!(input.value(), "b");
    }

    #[test]
    fn chars_before_cursor_counts_characters_not_bytes() {
        let mut input = DialogTextInput::new();
        input.set("你a好".to_string());
        input.move_home();
        input.move_right();
        assert_eq!(input.chars_before_cursor(), 1);
        assert_eq!(input.split_at_cursor().0.len(), "你".len());
        input.move_end();
        assert_eq!(input.chars_before_cursor(), 3);
    }
}
