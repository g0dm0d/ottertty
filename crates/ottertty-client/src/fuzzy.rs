//! Finding things by a few of their letters.

/// How well `query` fits `text`; larger is better. Every word of the query has to appear, its
/// letters in order. `None` means it doesn't fit.
pub fn score(query: &str, text: &str) -> Option<i32> {
    let lower = |s: &str| s.chars().flat_map(char::to_lowercase).collect::<Vec<_>>();
    let text = lower(text);
    query.split_whitespace().try_fold(0, |sum, word| Some(sum + word_score(&lower(word), &text)?))
}

fn word_score(word: &[char], text: &[char]) -> Option<i32> {
    // The best of all places where the word can start.
    let starts = (0..text.len()).filter(|&i| text[i] == word[0]);
    starts.filter_map(|start| fit(word, text, start)).max()
}

fn fit(word: &[char], text: &[char], start: usize) -> Option<i32> {
    let (mut at, mut sum) = (start, 0);
    for (i, c) in word.iter().enumerate() {
        let next = at + text.get(at..)?.iter().position(|t| t == c)?;
        let begins = next == 0 || !text[next - 1].is_alphanumeric();
        sum += match () {
            _ if begins => 8,
            _ if i > 0 && next == at => 8,
            _ => 0,
        };
        sum -= if i > 0 { (next - at).min(5) as i32 } else { 0 };
        at = next + 1;
    }
    // Of equals, the one with less around it.
    Some(sum * 16 - (text.len() - word.len()).min(15) as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_likely_one_comes_first() {
        let best = |query: &str, all: &[&'static str]| {
            let mut found: Vec<_> = all.iter().filter_map(|t| Some((score(query, t)?, *t))).collect();
            found.sort_by_key(|(s, _)| -s);
            found.into_iter().map(|(_, t)| t).collect::<Vec<_>>()
        };
        let all = ["Split Right", "Split Down", "Smaller Font", "Scroll to Bottom", "Previous Tab"];
        assert_eq!(best("sr", &all)[0], "Split Right");
        assert_eq!(best("sd", &all), ["Split Down"]);
        assert_eq!(best("tab", &all)[0], "Previous Tab");
        assert_eq!(best("font small", &all), ["Smaller Font"]);
        assert_eq!(best("", &all).len(), 5);
        assert_eq!(best("xyz", &all), [""; 0]);
        assert_eq!(best("ПРИ", &["проект", "мой привет"]), ["мой привет"]);
        assert_eq!(best("api", &["a-p-i", "api", "rapid"])[0], "api");
    }
}
