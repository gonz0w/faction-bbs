//! Single-use display of a local invitation. No delivery or network access.
use faction_core::article_consent::Preview;
use std::io::{self, Write};

const ROWS: usize = 14;

pub enum Action {
    Next,
    /// The caller must still submit this exact preview for core revalidation.
    Confirm(Box<Preview>),
    Declined,
}

pub struct Prompt {
    preview: Option<Box<Preview>>,
    rows: Vec<String>,
    page: usize,
    shown: bool,
}

impl Prompt {
    pub fn new(preview: Preview) -> Self {
        let (label, id) = preview.peer();
        let mut rows = vec![
            format!("Peer: {label}"),
            "Peer ID".into(),
            format!("{:032x}", u128::from_be_bytes(id)),
        ];
        let mut line = String::new();
        for word in preview.warning().split_whitespace() {
            if line.len() + 1 + word.len() > 38 {
                rows.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
        rows.push(line);
        rows.extend([
            "Join | rows without the prefix.".into(),
            "Subject and body use escapes".into(),
            r"\s space, \n newline, \\ backslash".into(),
            r"\u{hex} Unicode character".into(),
        ]);
        let h = preview.headers();
        field(&mut rows, "From", &h.from, false);
        field(&mut rows, "Message-ID", &h.message_id, false);
        field(&mut rows, "Date", &h.date, false);
        field(&mut rows, "Path", &h.path, false);
        field(&mut rows, "Newsgroups", &h.newsgroups.join(","), false);
        let references = h.references.join(" ");
        field(
            &mut rows,
            "References",
            if references.is_empty() {
                "(none)"
            } else {
                &references
            },
            false,
        );
        field(&mut rows, "Subject", &h.subject, true);
        field(&mut rows, "Body", preview.body(), true);
        Self {
            preview: Some(Box::new(preview)),
            rows,
            page: 0,
            shown: false,
        }
    }

    /// Write one page for a terminal of at least 40 columns and 18 rows.
    /// Discard queued answers after flushing the content and before requesting
    /// input. Drop the prompt on disconnect, timeout or interruption.
    pub fn show<W: Write>(
        &mut self,
        out: &mut W,
        ansi: bool,
        discard_input: impl FnOnce(&mut W) -> io::Result<()>,
    ) -> io::Result<()> {
        let preview = self.preview.take().ok_or(io::ErrorKind::InvalidInput)?;
        if ansi {
            out.write_all(b"\x1b[2J\x1b[H")?;
        }
        write!(
            out,
            "Article preview {}/{}\r\n",
            self.page + 1,
            self.rows.len().div_ceil(ROWS)
        )?;
        for line in self.rows[self.page * ROWS..].iter().take(ROWS) {
            write!(out, "{line}\r\n")?;
        }
        out.flush()?;
        discard_input(out)?;
        let command = if self.more() { "NEXT" } else { "SHARE" };
        write!(out, "Type {command} or Enter to cancel> ")?;
        out.flush()?;
        self.preview = Some(preview);
        self.shown = true;
        Ok(())
    }

    fn more(&self) -> bool {
        (self.page + 1) * ROWS < self.rows.len()
    }

    /// Accept exactly one line without its terminal delimiter.
    pub fn answer(&mut self, line: &str) -> Action {
        if let Some(preview) = self.preview.take()
            && std::mem::take(&mut self.shown)
        {
            match (self.more(), line) {
                (true, "NEXT") => {
                    self.page += 1;
                    self.preview = Some(preview);
                    return Action::Next;
                }
                (false, "SHARE") => return Action::Confirm(preview),
                _ => {}
            }
        }
        Action::Declined
    }
}

// Keep every escaped character intact and all article data below a fixed prefix.
fn field(rows: &mut Vec<String>, name: &str, value: &str, escape_spaces: bool) {
    rows.push(name.into());
    let mut line = String::from("| ");
    for ch in value.chars() {
        let token = match ch {
            ' ' if escape_spaces => r"\s".into(),
            '\n' => r"\n".into(),
            '\\' => r"\\".into(),
            ' '..='~' => ch.to_string(),
            _ => ch.escape_unicode().to_string(),
        };
        if line.len() + token.len() > 38 {
            rows.push(std::mem::replace(&mut line, String::from("| ")));
        }
        line.push_str(&token);
    }
    rows.push(line);
}
