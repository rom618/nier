use super::pane;

/// What the input box holds of a message typed into it, read from the captured pane.
#[derive(Clone, Debug, PartialEq)]
pub enum Landed {
    Whole,
    Other(String),
    Empty,
    /// A question or a permission dialog hides the box; an Enter there answers it.
    Covered,
    Unseen,
}

const QUEUED_HINT: &str = "Press up to edit queued messages";

pub fn landed(pane: &str, message: &str) -> Landed {
    if covered(pane) {
        return Landed::Covered;
    }
    match pane::box_rows(pane, message.starts_with('!')) {
        None => Landed::Unseen,
        Some(text) if text.is_empty() || text == QUEUED_HINT => Landed::Empty,
        Some(text) if holds_whole(&text, message) => Landed::Whole,
        Some(text) => Landed::Other(text),
    }
}

/// Every dialog ends with this hint, cut by the pane's width in the plan dialog.
pub fn covered(pane: &str) -> bool {
    pane.lines().rev().find(|l| !l.trim().is_empty()).is_some_and(|l| l.to_lowercase().contains("esc to ca"))
}

/// The letters and digits of a text, each with the number of line breaks before it: the box wraps lines and Claude Code drops invisible characters.
fn letters(text: &str) -> Vec<(char, usize)> {
    let mut breaks = 0;
    let mut out = Vec::new();
    for c in text.chars() {
        breaks += usize::from(c == '\n');
        if c.is_alphanumeric() {
            out.push((c, breaks));
        }
    }
    out
}

/// The text of the box cut at its `[Pasted text #1 +8 lines]` marks, each with the line breaks it stands for.
fn marks(shown: &str) -> (String, Vec<(usize, String)>) {
    let mut pieces = shown.split("[Pasted text #");
    let first = pieces.next().unwrap_or_default().to_string();
    let rest = pieces.map(|p| {
        let (mark, after) = p.split_once(']').unwrap_or((p, ""));
        let lines = mark.split_once('+').and_then(|(_, n)| n.split(' ').next()?.parse().ok()).unwrap_or(0);
        (lines, after.to_string())
    });
    (first, rest.collect())
}

fn holds_whole(shown: &str, message: &str) -> bool {
    let wanted = letters(message);
    if wanted.is_empty() {
        return true;
    }
    let find = |from: usize, piece: &[(char, usize)]| (from..=wanted.len().checked_sub(piece.len())?).find(|&i| wanted[i..].iter().zip(piece).all(|(a, b)| a.0 == b.0));
    let total = message.replace("\r\n", "\n").matches('\n').count();
    let (first, pasted) = marks(shown);
    let first = letters(&first);
    if find(0, &first) != Some(0) {
        return false;
    }
    let mut at = first.len();
    for (n, (lines, after)) in pasted.iter().enumerate() {
        let after = letters(after);
        let start = if n + 1 == pasted.len() { wanted.len().checked_sub(after.len()).filter(|&i| find(i, &after) == Some(i)) } else { find(at + 1, &after) };
        let Some(start) = start.filter(|&s| s > at) else { return false };
        let inside = wanted[start - 1].1 - wanted[at].1;
        let before = if at == 0 { 0 } else { wanted[at - 1].1 };
        let around = wanted.get(start).map_or(total, |w| w.1) - before;
        if !(inside..=around).contains(lines) {
            return false;
        }
        at = start + after.len();
    }
    at == wanted.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MESSAGE: &str = "The colour. I would start with a plain blue page under the same title.\n\nYour pages keep the same address.\nThe other page needs one more look.\nThe list starts from zero.\n\nQuestion #1 was: \"Which colour?\"";

    fn shown(body: &str) -> String {
        let rule = "─".repeat(60);
        format!("● earlier answer\n{rule}\n❯ {}\n{rule}\n  ⏸ manual mode on · esc to interrupt\n", body.replace('\n', "\n  "))
    }

    #[test]
    fn a_message_whose_first_lines_were_lost_is_not_whole() {
        assert_eq!(landed(&shown(MESSAGE), MESSAGE), Landed::Whole);
        let tail = &MESSAGE[MESSAGE.find("The other page").unwrap()..];
        assert_eq!(landed(&shown(tail), MESSAGE), Landed::Other(tail.to_string()));
        assert!(matches!(landed(&shown("[Pasted text #1 +3 lines]"), MESSAGE), Landed::Other(_)));
        assert_eq!(landed(&shown("[Pasted text #1 +6 lines]"), MESSAGE), Landed::Whole);
        assert_eq!(landed(&shown(""), MESSAGE), Landed::Empty);
        assert_eq!(landed(&shown("Press up to edit queued messages"), MESSAGE), Landed::Empty);
    }

    #[test]
    fn a_message_shown_partly_as_pasted_marks_is_read_around_them() {
        let head = "The colour. I would start with a plain blue page under the\nsame title.\n\nYour pages keep";
        assert_eq!(landed(&shown(&format!("{head}[Pasted text #2 +4 lines]")), MESSAGE), Landed::Whole);
        assert!(matches!(landed(&shown(&format!("{head}[Pasted text #2 +2 lines]")), MESSAGE), Landed::Other(_)));
        assert!(matches!(landed(&shown("Your pages keep[Pasted text #2 +4 lines]"), MESSAGE), Landed::Other(_)));
        let long = "word ".repeat(300);
        assert_eq!(landed(&shown("[Pasted text #1]word word word[Pasted text #2]"), &long), Landed::Whole);
        assert_eq!(landed(&shown("[Pasted text #1]word word word"), &long), Landed::Whole);
    }

    #[test]
    fn wrapping_invisible_characters_and_text_already_in_the_box_are_told_apart() {
        assert_eq!(landed(&shown("ok ✅ a wo\nrd"), "ok ✅\u{fe0f} a\u{200b} word"), Landed::Whole);
        assert_eq!(landed(&shown("👍"), "👍"), Landed::Whole);
        assert_eq!(landed(&shown("1. first\n2. second"), "1. first\n2. second"), Landed::Whole);
        assert!(matches!(landed(&shown("a draft short"), "short"), Landed::Other(_)));
        let shell = shown("ls -la").replace('❯', "!");
        assert_eq!(landed(&shell, "!ls -la"), Landed::Whole);
        assert_eq!(landed(&shell, "ls -la"), Landed::Unseen);
        assert_eq!(landed("", "ls"), Landed::Unseen);
    }

    #[test]
    fn every_recorded_dialog_covers_the_box() {
        for name in ["perm-always", "perm-amend", "perm-enter", "plan-pick", "single-enter", "tabs-keys", "review-submit"] {
            let path = format!("{}/tests/fixtures/forms/tui/{name}.json", env!("CARGO_MANIFEST_DIR"));
            let file: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
            let before = file["steps"][0]["before"].as_str().unwrap();
            assert_eq!(landed(before, "Yes"), Landed::Covered, "{name}: {before}");
        }
    }
}
