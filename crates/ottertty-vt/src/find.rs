//! Finds text on the screen and in its history.
use crate::{Result, Term};
use libghostty_vt::{
    point::Space,
    search::{MatchBuffer, Search, Status, keys::SelectedIndex},
};
use std::time::{Duration, Instant};

/// A search that is going on. It follows the terminal while that changes.
pub(crate) struct Find {
    search: Search<'static>,
    buffer: MatchBuffer,
}

/// How far a search is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// The match that is selected, from 0 for the newest.
    pub current: Option<usize>,
    pub total: usize,
}

/// A part of a visible row that matches: its first and last column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
    pub row: u16,
    pub from: u16,
    pub to: u16,
}

impl Term {
    /// Starts looking for `text`, or stops if it is empty. Only ASCII letters match in
    /// either case. [`find_step`](Self::find_step) does the work.
    pub fn find(&mut self, text: &str) -> Result<()> {
        if text.is_empty() {
            self.find = None;
            return Ok(());
        }
        if self.find.is_none() {
            self.find = Some(Find { search: Search::new(&self.inner)?, buffer: MatchBuffer::new() });
        }
        if let Some(f) = &mut self.find {
            f.search.set_needle(&mut self.inner, text)?;
        }
        Ok(())
    }

    /// Searches for about `budget`, and returns whether there is more to do. Has to be
    /// called again when the terminal has changed.
    pub fn find_step(&mut self, budget: Duration) -> Result<bool> {
        let Some(f) = &mut self.find else { return Ok(false) };
        let end = Instant::now() + budget;
        f.search.feed(&self.inner)?;
        // At least once, or a slow feed would keep the search from ever ending.
        loop {
            match f.search.tick()? {
                Status::Complete => return Ok(false),
                Status::FeedRequired => f.search.feed(&self.inner)?,
                _ => {}
            }
            if Instant::now() >= end {
                return Ok(true);
            }
        }
    }

    /// Goes to the next older match, or to the next newer one, and around at the ends.
    /// The view moves there and the match becomes the selection.
    pub fn find_next(&mut self, older: bool) -> Result<()> {
        let Some(f) = &mut self.find else { return Ok(()) };
        // What the mouse was selecting is over.
        self.pointer.gesture.reset(&self.inner);
        let found = if older { f.search.select_next(&self.inner)? } else { f.search.select_prev(&self.inner)? };
        if let Some(m) = found {
            let selection = m.selection()?;
            self.inner.set_selection(Some(selection))?;
        }
        Ok(())
    }

    pub fn found(&self) -> Result<Found> {
        use libghostty_vt::value::Source;
        let Some(f) = &self.find else { return Ok(Found::default()) };
        Ok(Found { current: f.search.get_optional::<SelectedIndex>(())?, total: f.search.total_matches()? })
    }

    /// The matches in view.
    pub fn marks(&mut self) -> Result<Vec<Mark>> {
        let Some(f) = &mut self.find else { return Ok(vec![]) };
        let t = &self.inner;
        f.search.feed(t)?;
        let (cols, rows) = (t.cols()?, t.rows()?);
        let mut out = vec![];
        for m in f.search.viewport_matches(t, &mut f.buffer)? {
            let inside = |at| Ok::<_, crate::Error>(t.point_from_grid_ref(at, Space::Viewport)?);
            let inside = |at| inside(at).map(|p| p.filter(|p| p.y < u32::from(rows)));
            // A match over several rows may be only partly in view.
            let (start, end) = match (inside(m.start())?, inside(m.end())?) {
                (None, None) => continue,
                (start, end) => (
                    start.map_or((0, 0), |p| (p.x, p.y as u16)),
                    end.map_or((cols - 1, rows - 1), |p| (p.x, p.y as u16)),
                ),
            };
            for row in start.1..=end.1 {
                let from = if row == start.1 { start.0 } else { 0 };
                let to = if row == end.1 { end.0 } else { cols - 1 };
                out.push(Mark { row, from, to });
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Frame, Scroll};

    fn term(cols: u16, rows: u16, text: &str) -> Term {
        let mut t = Term::new(cols, rows).unwrap();
        t.feed(text.as_bytes()).unwrap();
        t
    }

    fn finish(t: &mut Term) {
        while t.find_step(Duration::from_millis(5)).unwrap() {}
    }

    fn found(t: &Term) -> (Option<usize>, usize) {
        let f = t.found().unwrap();
        (f.current, f.total)
    }

    #[test]
    fn finds_through_history_and_goes_around() {
        let mut t = term(20, 3, "one Error\r\ntwo\r\nthree\r\nfour error\r\nfive\r\nsix\r\nseven");
        t.find("error").unwrap();
        finish(&mut t);
        assert_eq!((found(&t), t.marks().unwrap()), ((None, 2), vec![]), "both are above the view");
        t.find_next(true).unwrap();
        assert_eq!((found(&t), t.selected_text().unwrap().as_deref()), ((Some(0), 2), Some("error")));
        assert!(t.view_text().unwrap().contains(&"four error".to_owned()));
        assert_eq!(t.marks().unwrap().len(), 1);
        t.find_next(true).unwrap();
        assert_eq!((found(&t), t.selected_text().unwrap().as_deref()), ((Some(1), 2), Some("Error")));
        let mut f = Frame::default();
        t.frame(&mut f).unwrap();
        let row = f.rows.iter().position(|r| r.selection == Some((4, 8))).expect("the match is drawn as the selection");
        assert_eq!(t.marks().unwrap()[0], Mark { row: row as u16, from: 4, to: 8 });
        t.find_next(true).unwrap();
        assert_eq!(found(&t).0, Some(0), "around");
        t.find_next(false).unwrap();
        assert_eq!(found(&t).0, Some(1), "and back");
    }

    /// Not a check: prints numbers. Run in release mode with `--ignored --nocapture`.
    #[test]
    #[ignore]
    fn measure_many_matches() {
        for lines in [10_000, 40_000, 160_000] {
            let mut t = term(150, 45, &"some red text to fill the row, as a log would do it\r\n".repeat(lines));
            let (start, mut worst, mut steps) = (Instant::now(), Duration::ZERO, 0);
            // The first letter of most searches.
            t.find("e").unwrap();
            loop {
                let step = Instant::now();
                let more = t.find_step(Duration::from_millis(4)).unwrap();
                worst = worst.max(step.elapsed());
                steps += 1;
                if !more || start.elapsed() > Duration::from_secs(10) {
                    break;
                }
            }
            let all = start.elapsed();
            let time = |f: &mut dyn FnMut()| {
                let start = Instant::now();
                f();
                start.elapsed()
            };
            println!(
                "{:?} in {all:.1?}, {steps} steps, worst {worst:.1?}, idle step {:.1?}, next {:.1?}, marks {:.1?}",
                t.found().unwrap(),
                time(&mut || drop(t.find_step(Duration::ZERO))),
                time(&mut || t.find_next(true).unwrap()),
                time(&mut || drop(t.marks())),
            );
        }
    }

    #[test]
    fn follows_new_output_and_other_texts() {
        let mut t = term(20, 3, "a cat\r\n");
        t.find("cat").unwrap();
        finish(&mut t);
        t.find_next(true).unwrap();
        t.feed(b"cats\r\n").unwrap();
        finish(&mut t);
        assert_eq!(found(&t), (Some(1), 2), "still the same match");
        t.find("cats").unwrap();
        finish(&mut t);
        assert_eq!(found(&t), (None, 1));
        t.find("dog").unwrap();
        finish(&mut t);
        t.find_next(true).unwrap();
        assert_eq!((found(&t), t.marks().unwrap()), ((None, 0), vec![]));
        t.find("").unwrap();
        assert_eq!((found(&t), t.find_step(Duration::ZERO).unwrap()), ((None, 0), false));
    }

    #[test]
    fn marks_cover_wrapped_wide_and_cut_matches() {
        let mut t = term(6, 3, "abcdefghij");
        t.find("efgh").unwrap();
        finish(&mut t);
        let whole = [Mark { row: 0, from: 4, to: 5 }, Mark { row: 1, from: 0, to: 1 }];
        assert_eq!(t.marks().unwrap(), whole);
        // Its first row leaves the view.
        t.feed(b"\r\n1\r\n2").unwrap();
        finish(&mut t);
        assert_eq!(t.marks().unwrap(), [Mark { row: 0, from: 0, to: 1 }]);
        t.scroll(Scroll::Top).unwrap();
        assert_eq!(t.marks().unwrap(), whole);

        let mut t = term(20, 2, "x 你好 Привет");
        t.find("你好").unwrap();
        finish(&mut t);
        let m = t.marks().unwrap();
        assert_eq!((m.len(), m[0].from), (1, 2));
        assert!((4..=5).contains(&m[0].to), "{m:?}");
        // Known limit: only ASCII ignores case.
        for (text, total) in [("Привет", 1), ("привет", 0)] {
            t.find(text).unwrap();
            finish(&mut t);
            assert_eq!(found(&t).1, total, "{text}");
        }
    }
}
