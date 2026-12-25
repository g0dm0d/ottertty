//! Which commands may start by themselves.
use ottertty_proto::api::TrustWord::{self, *};

/// These only open a conversation, and then wait for the user.
fn built_in() -> [Vec<TrustWord>; 3] {
    let agent = |program: &str, resume: &str| vec![Is(program.into()), Is(resume.into()), Uuid];
    [agent("claude", "--resume"), agent("codex", "resume"), agent("pi", "--session")]
}

/// Whether a rule matches every word.
pub fn is_trusted(command: &[String], rules: &[Vec<TrustWord>]) -> bool {
    let fits = |rule: &[TrustWord]| {
        rule.len() == command.len()
            // The program is always named.
            && matches!(rule.first(), Some(Is(_)))
            && rule.iter().zip(command).all(|(r, word)| match r {
                Is(w) => w == word,
                Uuid => is_uuid(word),
                Any => true,
            })
    };
    built_in().iter().any(|r| fits(r)) || rules.iter().any(|r| fits(r))
}

pub fn is_uuid(word: &str) -> bool {
    word.len() == 36
        && word.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_word_counts() {
        let id = "01a2a894-43c7-75d2-89ce-467a38e7a1d9";
        let trusted = |line: &str, rules: &[Vec<TrustWord>]| {
            is_trusted(&line.split(' ').map(String::from).collect::<Vec<_>>(), rules)
        };
        assert!(trusted(&format!("claude --resume {id}"), &[]));
        assert!(trusted(&format!("pi --session {id}"), &[]));
        for bad in ["claude", "claude --resume", "claude --resume x", "nvim -S /x"] {
            assert!(!trusted(bad, &[]), "{bad}");
        }
        assert!(!trusted(&format!("claude --resume {id} --dangerously-skip-permissions"), &[]));
        assert!(!trusted(&format!("/tmp/claude --resume {id}"), &[]));
        let mine = [vec![Is("nvim".into()), Is("-S".into()), Any], vec![Any, Any], vec![]];
        assert!(trusted("nvim -S /x", &mine));
        assert!(!trusted("rm x", &mine) && !trusted("nvim -S /x y", &mine));
    }
}
