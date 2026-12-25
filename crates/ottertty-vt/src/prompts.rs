//! What a shell's marks (OSC 133) say about the text on the screen.
use crate::{Result, Term};
use libghostty_vt::{
    fmt,
    point::{Coordinate, Point, Space},
    screen::{CellSemanticContent, RowSemanticPrompt},
};

impl Term {
    /// Whether the user typed something at the shell's prompt that hasn't been sent.
    ///
    /// Counts the cells marked as input between the start of the prompt and the cursor. A prompt
    /// can take several lines by itself, so more lines alone say nothing.
    pub fn has_input(&self) -> Result<bool> {
        let (cx, cy) = self.cursor()?;
        let cursor = self.inner.grid_ref(Point::Active(Coordinate { x: 0, y: cy.into() }))?;
        let Some(Coordinate { mut y, .. }) = self.inner.point_from_grid_ref(cursor, Space::Screen)? else {
            return Ok(false);
        };
        let mut end = cx;
        loop {
            for x in 0..end {
                let cell = self.inner.grid_ref(Point::Screen(Coordinate { x, y }))?.cell()?;
                if cell.semantic_content()? == CellSemanticContent::Input && cell.has_text()? {
                    return Ok(self.prompt_at(Point::Screen(Coordinate { x: 0, y }))? != RowSemanticPrompt::None);
                }
            }
            // Without a prompt here, the shell is about to show it.
            if y == 0 || self.prompt_at(Point::Screen(Coordinate { x: 0, y }))? != RowSemanticPrompt::Continuation {
                return Ok(false);
            }
            y -= 1;
            end = self.inner.cols()?;
        }
    }

    /// The output of the last command, with wrapped lines joined and trailing blanks dropped.
    /// The prompt waiting now doesn't count. Empty when nothing was output or the shell marks
    /// nothing.
    pub fn last_output(&self) -> Result<String> {
        let (_, cy) = self.cursor()?;
        let cursor = self.inner.grid_ref(Point::Active(Coordinate { x: 0, y: cy.into() }))?;
        let Some(Coordinate { mut y, .. }) = self.inner.point_from_grid_ref(cursor, Space::Screen)? else {
            return Ok(String::new());
        };
        // Leave the prompt that waits now, if it is there already.
        while y > 0 && self.prompt_at(Point::Screen(Coordinate { x: 0, y }))? == RowSemanticPrompt::Continuation {
            y -= 1;
        }
        if self.prompt_at(Point::Screen(Coordinate { x: 0, y }))? == RowSemanticPrompt::Prompt {
            let Some(above) = y.checked_sub(1) else { return Ok(String::new()) };
            y = above;
        }
        // What zsh draws before its prompt is not output.
        let row = loop {
            let at = Point::Screen(Coordinate { x: 0, y });
            if self.prompt_at(at)? != RowSemanticPrompt::None {
                return Ok(String::new());
            }
            let row = self.inner.grid_ref(at)?;
            if row.cell()?.semantic_content()? == CellSemanticContent::Output {
                break row;
            }
            let Some(above) = y.checked_sub(1) else { return Ok(String::new()) };
            y = above;
        };
        let Some(selection) = self.inner.select_output(row)? else { return Ok(String::new()) };
        let mut f = fmt::Formatter::new(&self.inner)?;
        f.set_format(fmt::Format::Plain)?;
        f.set_trim(true)?;
        f.set_unwrap(true)?;
        f.set_selection(Some(selection))?;
        Ok(String::from_utf8_lossy(&f.format_alloc(None)?).into_owned())
    }

    fn prompt_at(&self, row: Point) -> Result<RowSemanticPrompt> {
        Ok(self.inner.grid_ref(row)?.row()?.semantic_prompt()?)
    }
}

#[cfg(test)]
mod tests {
    use crate::{Scroll, Term};

    const A: &str = "\x1b]133;D\x07\x1b]133;A\x07$ \x1b]133;B\x07";
    const C: &str = "\r\n\x1b]133;C\x07";

    fn term(parts: &[&str]) -> Term {
        let mut t = Term::new(20, 5).unwrap();
        for p in parts {
            t.feed(p.as_bytes()).unwrap();
        }
        t
    }

    #[test]
    fn knows_what_is_typed() {
        assert!(!term(&[]).has_input().unwrap());
        assert!(!term(&["text"]).has_input().unwrap());
        assert!(!term(&[A]).has_input().unwrap());
        assert!(term(&[A, "l"]).has_input().unwrap());
        assert!(term(&[A, "a line that is longer than a row"]).has_input().unwrap());
        assert!(term(&[A, "just at the end 12"]).has_input().unwrap());
        assert!(!term(&[A, "x", C, "out\x1b]133;B\x07%"]).has_input().unwrap());
        // Suggestions are drawn after the cursor.
        assert!(!term(&[A, "ls -la\x1b[6D"]).has_input().unwrap());
        assert!(!term(&[A, "ls", C, "out\r\n", A]).has_input().unwrap());
        // A prompt of two lines, as on NixOS, with and without something typed.
        let two = "\x1b]133;A\x07\x1b]133;P;k=i\x07\r\nhost$ \x1b]133;B\x07";
        assert!(!term(&[two]).has_input().unwrap());
        assert!(!term(&["out\r\n", two]).has_input().unwrap());
        assert!(term(&[two, "l"]).has_input().unwrap());
        assert!(!term(&[two, "ls", C, "out\r\n", two]).has_input().unwrap());
        assert!(term(&[A, "echo 'a\r\n\x1b]133;P;k=s\x07> \x1b]133;B\x07"]).has_input().unwrap());
    }

    #[test]
    fn finds_the_last_output() {
        let last = |parts: &[&str]| term(parts).last_output().unwrap();
        assert_eq!(last(&[]), "");
        assert_eq!(last(&["no marks\r\n"]), "");
        assert_eq!(last(&[A]), "");
        assert_eq!(last(&[A, "ls", C, "one\r\ntwo\r\n", A]), "one\ntwo");
        assert_eq!(last(&[A, "ls", C, "one\r\ntwo\r\n"]), "one\ntwo");
        assert_eq!(last(&[A, "ls", C, "one\r\n", A, "pwd", C, "/home\r\n\r\n", A, "typed"]), "/home");
        // The last command printed nothing. What came before is not its output.
        assert_eq!(last(&[A, "ls", C, "one\r\n", A, "true", C, A]), "");
        // The next prompt is not there yet.
        assert_eq!(last(&[A, "ls", C, "one\r\n", A, "true", C, "\x1b]133;D\x07"]), "");
        assert_eq!(last(&[A, "ls", C, "one\r\n\x1b]133;D\x07"]), "one");
        // zsh marks a missing newline.
        let end = "\x1b]133;B\x07%                   \r \r";
        assert_eq!(last(&[A, "printf", C, "one", end, A]), "one");
        let end = format!("{end}\x1b]133;D\x07");
        assert_eq!(last(&[A, "printf", C, "one", &end]), "one");
        assert_eq!(last(&[A, "ls", C, "one\r\n", &end]), "one");
        assert_eq!(last(&[A, "ls", C, "one\r\n", A, "true", C, &end]), "");
        // Wrapped lines are whole again, and it may be longer than the screen.
        let long: String = (0..50).map(|i| format!("line {i} {}\r\n", "x".repeat(20))).collect();
        let text = last(&[A, "seq", C, &long, A]);
        assert_eq!(text.lines().count(), 50);
        assert!(text.starts_with("line 0 xxxxxxxxxxxxxxxxxxxx\nline 1 "));
    }

    #[test]
    fn scrolls_between_prompts() {
        let out: String = (0..8).map(|i| format!("{i}\r\n")).collect();
        let mut t = term(&[A, "first", C, &out, A, "second", C, &out, A]);
        t.scroll(Scroll::Prompt(-1)).unwrap();
        assert_eq!(t.view_text().unwrap()[0], "$ second");
        t.scroll(Scroll::Prompt(-1)).unwrap();
        assert_eq!(t.view_text().unwrap()[0], "$ first");
        t.scroll(Scroll::Prompt(1)).unwrap();
        assert_eq!(t.view_text().unwrap()[0], "$ second");
    }
}
