//! Projection of a partial streamed JSON response into readable plain text.
//!
//! The provider streams the structured response (`language`, `summary`,
//! `changes[{title, detail, refs}]`, `risks[{detail, refs}]`) as JSON text, so
//! the panel cannot show raw fragments. [`project_draft`] takes **everything
//! received so far**, cut at any byte, and extracts the string values that can
//! already be shown.
//!
//! This is presentation only. A draft is never a result: it has no references,
//! its language is not checked and its text may still change or be discarded.
//! The only way to confirm a response is `validate_response`; nothing here
//! replaces it, and nothing produced here may be stored as a result.
//!
//! The returned text is plain text. It is neither escaped nor sanitised as
//! HTML: the UI must render it as text (for example a text node), never as
//! markup. Control characters other than newline and tab are dropped.

/// Maximum nesting skipped while looking for the fields of interest.
const MAX_DEPTH: usize = 32;

/// The part of a partial response that can already be shown.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Draft {
    /// Summary text received so far, if the `summary` string has started.
    pub summary: Option<String>,
    /// Changes with at least a title or a detail to show, in arrival order.
    pub changes: Vec<DraftChange>,
}

/// One change of the draft. Absent fields have not started arriving.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DraftChange {
    /// Title received so far.
    pub title: Option<String>,
    /// Detail received so far.
    pub detail: Option<String>,
}

impl Draft {
    /// Whether nothing can be shown yet.
    pub fn is_empty(&self) -> bool {
        self.summary.is_none() && self.changes.is_empty()
    }

    /// Plain text for the panel: the summary, then one block per change with its
    /// title and detail on separate lines. Blocks are separated by a blank line.
    pub fn to_text(&self) -> String {
        let mut blocks: Vec<String> = Vec::new();
        blocks.extend(self.summary.clone());
        for change in &self.changes {
            let lines: Vec<&str> = [change.title.as_deref(), change.detail.as_deref()]
                .into_iter()
                .flatten()
                .collect();
            blocks.push(lines.join("\n"));
        }
        blocks.join("\n\n")
    }
}

/// Project the bytes received so far into a [`Draft`].
///
/// Total and deterministic: it never panics, whatever the input, and the same
/// bytes always give the same draft. A trailing incomplete UTF-8 sequence is
/// ignored, invalid bytes elsewhere become U+FFFD, and malformed JSON simply
/// ends the projection with what was already extracted. A string value that is
/// still arriving is returned as far as it goes; an incomplete escape sequence
/// at the end is left out. Fields other than `summary`, `changes[].title` and
/// `changes[].detail` (`language`, `refs`, `risks`, unknown keys) are ignored.
///
/// Apart from the unfinished tail, a longer prefix of the same response gives
/// a draft whose strings extend those of the shorter one.
pub fn project_draft(received: &[u8]) -> Draft {
    let text = String::from_utf8_lossy(without_incomplete_tail(received));
    let mut draft = Draft::default();
    // Whatever ends the walk (end of input or malformed JSON), keep what was extracted.
    let _ = Parser {
        text: &text,
        pos: 0,
    }
    .root(&mut draft);
    draft.summary = draft.summary.filter(|text| !text.is_empty());
    for change in &mut draft.changes {
        change.title = change.title.take().filter(|text| !text.is_empty());
        change.detail = change.detail.take().filter(|text| !text.is_empty());
    }
    draft
        .changes
        .retain(|change| change.title.is_some() || change.detail.is_some());
    draft
}

/// Drops a final UTF-8 sequence that has started but is not complete yet.
fn without_incomplete_tail(bytes: &[u8]) -> &[u8] {
    let is_continuation = |byte: &u8| (0x80..=0xBF).contains(byte);
    for back in 1..=bytes.len().min(3) {
        let start = bytes.len() - back;
        let needed = match bytes[start] {
            0xC2..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF4 => 4,
            byte if is_continuation(&byte) => continue,
            _ => break,
        };
        if needed > back && bytes[start + 1..].iter().all(is_continuation) {
            return &bytes[..start];
        }
        break;
    }
    bytes
}

/// The walk ends here: input exhausted or not the JSON that was expected.
struct Stop;

type Step<T = ()> = Result<T, Stop>;

struct Parser<'a> {
    text: &'a str,
    pos: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.pos).copied()
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn next_byte(&mut self) -> Step<u8> {
        self.skip_whitespace();
        self.peek().ok_or(Stop)
    }

    fn eat(&mut self, expected: u8) -> Step {
        if self.next_byte()? == expected {
            self.pos += 1;
            Ok(())
        } else {
            Err(Stop)
        }
    }

    /// Reads the closing of an item: `,` to continue, or `close` to finish.
    fn separator(&mut self, close: u8) -> Step<bool> {
        let byte = self.next_byte()?;
        self.pos += 1;
        match byte {
            b',' => Ok(true),
            byte if byte == close => Ok(false),
            _ => Err(Stop),
        }
    }

    fn root(&mut self, draft: &mut Draft) -> Step {
        self.eat(b'{')?;
        loop {
            match self.next_byte()? {
                b'}' => return Ok(()),
                b'"' => {}
                _ => return Err(Stop),
            }
            let key = self.key()?;
            self.eat(b':')?;
            match (key.as_str(), self.next_byte()?) {
                ("summary", b'"') => {
                    let mut text = String::new();
                    let result = self.string(&mut text);
                    draft.summary = Some(text);
                    result?;
                }
                ("changes", b'[') => self.changes(draft)?,
                _ => self.skip_value(0)?,
            }
            if self.separator(b'}')? {
                continue;
            }
            return Ok(());
        }
    }

    fn changes(&mut self, draft: &mut Draft) -> Step {
        draft.changes.clear();
        self.pos += 1;
        loop {
            match self.next_byte()? {
                b']' => {
                    self.pos += 1;
                    return Ok(());
                }
                b'{' => self.change(draft)?,
                _ => self.skip_value(1)?,
            }
            if self.separator(b']')? {
                continue;
            }
            return Ok(());
        }
    }

    fn change(&mut self, draft: &mut Draft) -> Step {
        draft.changes.push(DraftChange::default());
        let index = draft.changes.len() - 1;
        self.pos += 1;
        loop {
            match self.next_byte()? {
                b'}' => {
                    self.pos += 1;
                    return Ok(());
                }
                b'"' => {}
                _ => return Err(Stop),
            }
            let key = self.key()?;
            self.eat(b':')?;
            let value = self.next_byte()?;
            let field = match (key.as_str(), value) {
                ("title", b'"') => Some(&mut draft.changes[index].title),
                ("detail", b'"') => Some(&mut draft.changes[index].detail),
                _ => None,
            };
            if let Some(field) = field {
                let mut text = String::new();
                let result = self.string(&mut text);
                *field = Some(text);
                result?;
            } else {
                self.skip_value(2)?;
            }
            if self.separator(b'}')? {
                continue;
            }
            return Ok(());
        }
    }

    fn key(&mut self) -> Step<String> {
        let mut key = String::new();
        self.string(&mut key)?;
        Ok(key)
    }

    fn skip_value(&mut self, depth: usize) -> Step {
        if depth > MAX_DEPTH {
            return Err(Stop);
        }
        match self.next_byte()? {
            b'"' => self.string(&mut String::new()),
            open @ (b'{' | b'[') => {
                let close = if open == b'{' { b'}' } else { b']' };
                self.pos += 1;
                loop {
                    if self.next_byte()? == close {
                        self.pos += 1;
                        return Ok(());
                    }
                    if open == b'{' {
                        self.key_only()?;
                        self.eat(b':')?;
                    }
                    self.skip_value(depth + 1)?;
                    if self.separator(close)? {
                        continue;
                    }
                    return Ok(());
                }
            }
            _ => self.skip_literal(),
        }
    }

    fn key_only(&mut self) -> Step {
        if self.next_byte()? == b'"' {
            self.string(&mut String::new())
        } else {
            Err(Stop)
        }
    }

    /// Numbers, `true`, `false` and `null`. A literal that reaches the end of
    /// the input may still be growing, so it counts as incomplete.
    fn skip_literal(&mut self) -> Step {
        let start = self.pos;
        while let Some(byte) = self.peek() {
            if matches!(byte, b',' | b']' | b'}' | b' ' | b'\t' | b'\n' | b'\r') {
                return if self.pos > start { Ok(()) } else { Err(Stop) };
            }
            self.pos += 1;
        }
        Err(Stop)
    }

    /// Reads a string whose opening quote is next. Every character read is
    /// appended to `out`, so a string cut in the middle keeps its beginning.
    fn string(&mut self, out: &mut String) -> Step {
        self.pos += 1;
        loop {
            let character = self.text[self.pos..].chars().next().ok_or(Stop)?;
            self.pos += character.len_utf8();
            match character {
                '"' => return Ok(()),
                '\\' => {
                    let decoded = self.escape()?;
                    push_text(out, decoded);
                }
                character => push_text(out, character),
            }
        }
    }

    fn escape(&mut self) -> Step<char> {
        let kind = self.text[self.pos..].chars().next().ok_or(Stop)?;
        self.pos += kind.len_utf8();
        Ok(match kind {
            '"' | '\\' | '/' => kind,
            'b' => '\u{8}',
            'f' => '\u{c}',
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            'u' => self.unicode()?,
            _ => return Err(Stop),
        })
    }

    fn hex4(&mut self) -> Step<u32> {
        let mut value = 0;
        let mut chars = self.text[self.pos..].chars();
        for _ in 0..4 {
            let digit = chars.next().ok_or(Stop)?.to_digit(16).ok_or(Stop)?;
            value = value * 16 + digit;
        }
        self.pos += 4; // four ASCII hex digits
        Ok(value)
    }

    fn unicode(&mut self) -> Step<char> {
        let first = self.hex4()?;
        match first {
            0xD800..=0xDBFF => {
                let rest = &self.text[self.pos..];
                if !rest.starts_with("\\u") {
                    // A second `\u` may still be on its way; otherwise the pair is broken.
                    return if "\\u".starts_with(rest) {
                        Err(Stop)
                    } else {
                        Ok(char::REPLACEMENT_CHARACTER)
                    };
                }
                let before = self.pos;
                self.pos += 2;
                let second = self.hex4()?;
                if (0xDC00..=0xDFFF).contains(&second) {
                    let code = 0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00);
                    Ok(char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER))
                } else {
                    self.pos = before; // the second escape is read on its own
                    Ok(char::REPLACEMENT_CHARACTER)
                }
            }
            code => Ok(char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER)),
        }
    }
}

/// Plain text only: control characters other than newline and tab are dropped.
fn push_text(out: &mut String, character: char) {
    if character == '\n' || character == '\t' || !character.is_control() {
        out.push(character);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: &str = r#"{"language":"es","summary":"Cambia la <b>etiqueta</b> de \"revisión\".\nListo.","changes":[{"title":"Etiqueta","detail":"Ahora dice «Listo» ✓ 😀","refs":["F1:H1"]},{"title":"Segundo","detail":"Otro \\ detalle\tcon tabulación","refs":["F2:H1"]}],"risks":[{"detail":"No debe aparecer","refs":["F1:H1"]}]}"#;

    fn draft(text: &str) -> Draft {
        project_draft(text.as_bytes())
    }

    #[test]
    fn a_complete_response_projects_summary_titles_and_details() {
        let projected = draft(FULL);
        assert_eq!(
            projected.summary.as_deref(),
            Some("Cambia la <b>etiqueta</b> de \"revisión\".\nListo.")
        );
        assert_eq!(projected.changes.len(), 2);
        assert_eq!(projected.changes[0].title.as_deref(), Some("Etiqueta"));
        assert_eq!(
            projected.changes[0].detail.as_deref(),
            Some("Ahora dice «Listo» ✓ 😀")
        );
        assert_eq!(
            projected.changes[1].detail.as_deref(),
            Some("Otro \\ detalle\tcon tabulación")
        );
    }

    #[test]
    fn html_is_returned_as_literal_text() {
        let projected = draft(r#"{"summary":"<img src=x onerror=alert(1)> &amp; <script>"}"#);
        assert_eq!(
            projected.summary.as_deref(),
            Some("<img src=x onerror=alert(1)> &amp; <script>")
        );
    }

    #[test]
    fn a_string_in_progress_is_shown_as_far_as_it_goes() {
        assert_eq!(
            draft(r#"{"summary":"Cambia la etiq"#).summary.as_deref(),
            Some("Cambia la etiq")
        );
    }

    #[test]
    fn nothing_is_shown_before_a_value_starts() {
        for prefix in [
            "",
            "{",
            r#"{"summ"#,
            r#"{"summary""#,
            r#"{"summary":"#,
            r#"{"summary": "#,
            r#"{"summary":""#,
            r#"{"changes":[{"title":""#,
        ] {
            assert!(draft(prefix).is_empty(), "{prefix:?}");
        }
    }

    #[test]
    fn an_incomplete_escape_at_the_end_is_left_out() {
        assert_eq!(draft(r#"{"summary":"ab\"#).summary.as_deref(), Some("ab"));
        assert_eq!(
            draft(r#"{"summary":"ab\u00"#).summary.as_deref(),
            Some("ab")
        );
        assert_eq!(
            draft(r#"{"summary":"ab\ud83d"#).summary.as_deref(),
            Some("ab")
        );
        assert_eq!(
            draft(r#"{"summary":"ab\ud83d\ude"#).summary.as_deref(),
            Some("ab")
        );
        assert_eq!(draft(r#"{"summary":"abá"#).summary.as_deref(), Some("abá"));
    }

    #[test]
    fn a_split_utf8_character_is_not_shown_half_way() {
        let bytes = r#"{"summary":"ñ"}"#.as_bytes();
        let cut = bytes.iter().position(|byte| *byte == 0xC3).unwrap() + 1;
        assert!(project_draft(&bytes[..cut]).is_empty());
        assert_eq!(project_draft(&bytes[..=cut]).summary.as_deref(), Some("ñ"));
    }

    #[test]
    fn a_change_appears_once_it_has_something_to_show() {
        let received = r#"{"summary":"S","changes":[{"title":"Uno","detail":"Det"#;
        let projected = draft(received);
        assert_eq!(projected.changes.len(), 1);
        assert_eq!(projected.changes[0].title.as_deref(), Some("Uno"));
        assert_eq!(projected.changes[0].detail.as_deref(), Some("Det"));
        assert!(
            draft(r#"{"changes":[{"refs":["F1:H1"],"#)
                .changes
                .is_empty()
        );
    }

    #[test]
    fn risks_refs_language_and_unknown_fields_are_ignored() {
        let projected = draft(
            r#"{"extra":{"summary":"no","changes":[1,2,{"title":"no"}]},"language":"es","risks":[{"detail":"no"}],"summary":"sí","changes":[{"extra":[{"title":"no"}],"title":"t","refs":["x"]}]}"#,
        );
        assert_eq!(projected.summary.as_deref(), Some("sí"));
        assert_eq!(projected.changes.len(), 1);
        assert_eq!(projected.changes[0].title.as_deref(), Some("t"));
        assert!(projected.changes[0].detail.is_none());
    }

    #[test]
    fn malformed_input_stops_without_panicking() {
        for received in [
            "not json",
            "[1,2,3]",
            r#"{"summary":42,"changes":"x"}"#,
            r#"{"summary" "x"}"#,
            "\u{0}\u{1}",
            r#"{"summary":"ok","changes":[}"#,
        ] {
            let _ = draft(received);
        }
        assert_eq!(
            draft(r#"{"summary":"ok","changes":[}"#).summary.as_deref(),
            Some("ok")
        );
        assert!(draft("[1,2,3]").is_empty());
    }

    #[test]
    fn deep_nesting_is_bounded() {
        let nested = format!("{{\"x\":{}1", "[".repeat(10_000));
        assert!(draft(&nested).is_empty());
        assert_eq!(
            draft(&format!(
                "{{\"x\":{}{}, \"summary\":\"ok\"}}",
                "[".repeat(10),
                "]".repeat(10)
            ))
            .summary
            .as_deref(),
            Some("ok")
        );
    }

    #[test]
    fn control_characters_are_dropped_except_newline_and_tab() {
        let projected = draft("{\"summary\":\"a\u{1b}[31mb\\u0007c\\nd\\te\"}");
        assert_eq!(projected.summary.as_deref(), Some("a[31mbc\nd\te"));
    }

    #[test]
    fn a_repeated_field_replaces_the_previous_value() {
        assert_eq!(
            draft(r#"{"summary":"uno","summary":"dos"}"#)
                .summary
                .as_deref(),
            Some("dos")
        );
    }

    #[test]
    fn to_text_joins_summary_and_changes_with_blank_lines() {
        let projected = draft(FULL);
        assert_eq!(
            projected.to_text(),
            "Cambia la <b>etiqueta</b> de \"revisión\".\nListo.\n\nEtiqueta\nAhora dice «Listo» ✓ 😀\n\nSegundo\nOtro \\ detalle\tcon tabulación"
        );
        assert_eq!(Draft::default().to_text(), "");
    }

    #[test]
    fn every_byte_prefix_projects_a_prefix_of_the_final_draft() {
        let bytes = FULL.as_bytes();
        let last = project_draft(bytes);
        assert!(last.summary.is_some() && last.changes.len() == 2);
        let mut previous_changes = 0;
        for end in 0..=bytes.len() {
            let partial = project_draft(&bytes[..end]);
            if let Some(summary) = &partial.summary {
                assert!(
                    last.summary.as_ref().unwrap().starts_with(summary.as_str()),
                    "summary at {end}"
                );
            }
            assert!(
                partial.changes.len() >= previous_changes,
                "changes shrank at {end}"
            );
            previous_changes = partial.changes.len();
            for (shown, done) in partial.changes.iter().zip(&last.changes) {
                for (shown, done) in [(&shown.title, &done.title), (&shown.detail, &done.detail)] {
                    if let Some(shown) = shown {
                        assert!(
                            done.as_ref().unwrap().starts_with(shown.as_str()),
                            "change text at {end}"
                        );
                    }
                }
            }
            assert_eq!(
                partial,
                project_draft(&bytes[..end]),
                "deterministic at {end}"
            );
        }
    }
}
