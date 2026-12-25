//! Which commands may start by themselves.
use ottertty_proto::api::TrustWord::{self, *};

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
    rules.iter().any(|r| fits(r))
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
        let agents = ottertty_proto::api::RestoreSettings::default().trust;
        assert!(trusted(&format!("claude --resume {id}"), &agents));
        assert!(trusted(&format!("pi --session {id}"), &agents));
        assert!(!trusted(&format!("claude --resume {id}"), &[]));
        for bad in ["claude", "claude --resume", "claude --resume x", "nvim -S /x"] {
            assert!(!trusted(bad, &agents), "{bad}");
        }
        assert!(!trusted(&format!("claude --resume {id} --dangerously-skip-permissions"), &agents));
        assert!(!trusted(&format!("/tmp/claude --resume {id}"), &agents));
        let mine = [vec![Is("nvim".into()), Is("-S".into()), Any], vec![Any, Any], vec![]];
        assert!(trusted("nvim -S /x", &mine));
        assert!(!trusted("rm x", &mine) && !trusted("nvim -S /x y", &mine));
    }
}
