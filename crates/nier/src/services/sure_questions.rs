//! The yes/no questions of a reply that plain rules recognise without a model.
use crate::util::lang::Lang;
use std::collections::HashSet;

/// A sentence as the reply writes it, the question to show and its language.
#[derive(Clone, Debug, PartialEq)]
pub struct Sure {
    pub quote: String,
    pub text: String,
    pub lang: Lang,
}

const FRENCH: [&str; 11] = ["tu veux que ", "tu veux qu'", "veux-tu que ", "veux-tu qu'", "veux tu que ", "es-tu d'accord", "tu es d'accord", "d'accord pour ", "je ", "j'", "tu autorises que "];
const ENGLISH: [&str; 12] = ["do you want ", "would you like me ", "want me to ", "shall i ", "should i ", "may i ", "can i ", "do you agree", "are you ok with ", "is that ok with you", "is that ok for you", "is this ok with you"];
/// Words of a question that yes or no does not answer.
const NOT_YES_NO: [&str; 21] = ["ou", "or", "combien", "quand", "comment", "quel", "quels", "quelle", "quelles", "qui", "pourquoi", "what", "which", "when", "how", "who", "where", "why", "whether", "either", "lequel"];
const QUOTE_MARKS: [char; 6] = ['«', '»', '“', '”', '„', '"'];

fn sentences(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut start, mut ended) = (0, false);
    for (i, c) in line.char_indices() {
        if ended && c.is_whitespace() {
            out.push(line[start..i].trim());
            (start, ended) = (i, false);
        } else if matches!(c, '.' | '!' | '?' | '…') {
            ended = true;
        } else if !matches!(c, '*' | '_' | ')') {
            ended = false;
        }
    }
    out.push(line[start..].trim());
    out.retain(|s| !s.is_empty());
    out
}

fn without_bullet(text: &str) -> &str {
    let digits = text.trim_start_matches(|c: char| c.is_ascii_digit());
    if digits.len() < text.len() {
        return digits.strip_prefix(". ").or_else(|| digits.strip_prefix(") ")).unwrap_or(text).trim_start();
    }
    text.strip_prefix("- ").or_else(|| text.strip_prefix("• ")).unwrap_or(text).trim_start()
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or(String::new(), |c| c.to_uppercase().chain(chars).collect())
}

fn sure(sentence: &str) -> Option<Sure> {
    let plain = sentence.replace(['*', '`'], "").replace('’', "'");
    let plain = without_bullet(plain.trim());
    if !plain.ends_with('?') {
        return None;
    }
    let text = plain.rsplit_once(": ").map_or(plain, |(_, asked)| asked).trim();
    let lower = text.to_lowercase();
    let lang = if FRENCH.iter().any(|o| lower.starts_with(o)) {
        Lang::French
    } else if ENGLISH.iter().any(|o| lower.starts_with(o)) {
        Lang::English
    } else {
        return None;
    };
    if lower.split(|c: char| !c.is_alphanumeric()).any(|w| NOT_YES_NO.contains(&w)) {
        return None;
    }
    Some(Sure { quote: sentence.to_string(), text: capitalized(text), lang })
}

/// The sure questions of `reply`, once each; nothing from code, a table, a quoted line or a line that quotes someone.
pub fn of(reply: &str) -> Vec<Sure> {
    let mut out: Vec<Sure> = Vec::new();
    let mut code = false;
    for line in reply.lines().map(str::trim) {
        if line.starts_with("```") {
            code = !code;
            continue;
        }
        if code || line.starts_with(['>', '|', '#']) || line.contains(QUOTE_MARKS) {
            continue;
        }
        for found in sentences(line).into_iter().filter_map(sure) {
            if !out.iter().any(|s| s.text.eq_ignore_ascii_case(&found.text)) {
                out.push(found);
            }
        }
    }
    out
}

const FILLER: [&str; 33] = [
    "about", "accord", "agree", "avec", "cela", "cette", "could", "dans", "elle", "faire", "from", "have", "like", "maintenant", "now", "pour", "question", "shall", "should", "sont", "that", "them", "these", "this", "tout", "veux", "votre", "want", "will", "with", "would", "your", "yours",
];

/// The words that carry a question, cut to four letters so that "publie" and "publier" meet, and its numbers whole.
fn stems(text: &str) -> (HashSet<String>, HashSet<String>) {
    let lower = text.to_lowercase();
    let (numbers, words): (Vec<&str>, Vec<&str>) = lower.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).partition(|w| w.contains(|c: char| c.is_ascii_digit()));
    let words = words.into_iter().filter(|w| w.chars().count() >= 4 && !FILLER.contains(w)).map(|w| w.chars().take(4).collect()).collect();
    (words, numbers.into_iter().map(String::from).collect())
}

/// The same question in other words: one holds every word of the other, at least two, and their numbers are the same.
pub fn same_question(a: &str, b: &str) -> bool {
    let ((a, a_numbers), (b, b_numbers)) = (stems(a), stems(b));
    a.len().min(b.len()) >= 2 && a_numbers == b_numbers && (a.is_subset(&b) || b.is_subset(&a))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Language cases: the French questions Nier must recognise.
    #[test]
    fn the_same_question_in_other_words_is_told_from_another_one() {
        for (a, b) in [("Tu veux que je publie la page ?", "Publier la page maintenant ?"), ("Do you want me to merge the export branch?", "Merge the export branch into main?")] {
            assert!(same_question(a, b) && same_question(b, a), "{a} {b}");
        }
        for (a, b) in [
            ("Je publie la page ?", "Je supprime la page ?"),
            ("Shall I merge branch 12?", "Shall I merge branch 14?"),
            ("Shall I merge the export branch?", "Shall I delete the export branch?"),
            ("Je publie ?", "Publier la page ?"),
        ] {
            assert!(!same_question(a, b), "{a} {b}");
        }
    }

    fn texts(reply: &str) -> Vec<String> {
        of(reply).into_iter().map(|s| s.text).collect()
    }

    // Language cases: the French questions Nier must recognise.
    #[test]
    fn a_direct_yes_no_question_is_sure_in_both_languages() {
        for (reply, text) in [
            ("C'est prêt.\n\n**Tu veux que je lance le test ?**", "Tu veux que je lance le test ?"),
            ("Ma question : es-tu d’accord pour la suite ? Rien ne presse.", "Es-tu d'accord pour la suite ?"),
            ("- je fusionne la branche `demo` ?", "Je fusionne la branche demo ?"),
            ("Done. Do you want me to merge it?", "Do you want me to merge it?"),
            ("2. **Shall I go on?** It takes a minute.", "Shall I go on?"),
        ] {
            assert_eq!(texts(reply), [text], "{reply}");
        }
        let found = of("Fini. **Je publie ?** Merci.").remove(0);
        assert_eq!((found.quote.as_str(), found.lang), ("**Je publie ?**", Lang::French));
    }

    // Language cases: the French questions Nier must recognise.
    #[test]
    fn what_is_not_a_sure_yes_no_question_is_left_to_the_model() {
        for reply in [
            "Tu veux que je publie, ou tu attends ?",
            "Should I merge before or after the release?",
            "Do you want to say which one?",
            "Elle demande « Tu veux que je publie ? » à chaque fois.",
            "The form asks \"Do you want me to publish?\" twice.",
            "> Do you want me to publish?",
            "```\nShall I go on?\n```",
            "| Shall I go on? | yes |",
            "Le test passe-t-il ?",
            "Peux-tu couper le courant ?",
            "Je publie ce soir.",
            "Soll ich weitermachen?",
        ] {
            assert!(of(reply).is_empty(), "{reply}");
        }
    }

    // Language cases: the French questions Nier must recognise.
    #[test]
    fn the_same_question_asked_twice_is_found_once() {
        assert_eq!(texts("Je publie ?\n\nEn bref : je publie ?"), ["Je publie ?"]);
    }
}
