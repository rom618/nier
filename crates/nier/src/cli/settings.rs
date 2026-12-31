//! `nier.env` for a command typed in a terminal: the server is given it by its unit or its supervisor.

use crate::platform::dirs;
use std::io;
use std::path::{Path, PathBuf};

pub fn file(home: &Path) -> PathBuf {
    home.join(".config").join("nier").join("nier.env")
}

/// The commands a person types. Those Nier or an agent's hook starts are given their environment.
pub fn typed(command: &str) -> bool {
    matches!(command, "update" | "open" | "topics" | "mirror" | "export" | "import" | "agent-key" | "migrate" | "sort")
}

fn is_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// On Windows a backslash separates folders: only a pair of quotes around the whole value goes.
#[cfg(windows)]
fn value_of(raw: &str) -> String {
    ['"', '\''].iter().find_map(|q| raw.strip_prefix(*q).and_then(|v| v.strip_suffix(*q))).unwrap_or(raw).to_string()
}

/// As systemd's `EnvironmentFile` reads one line: quotes open a part only at its start, a backslash escapes.
#[cfg(not(windows))]
fn value_of(raw: &str) -> String {
    let (mut out, mut quote, mut starting) = (String::new(), None, true);
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (None, '"' | '\'') if starting => quote = Some(c),
            (None, c) if starting && c.is_whitespace() => {}
            (Some(q), c) if c == q => (quote, starting) = (None, true),
            (Some('\''), c) => out.push(c),
            (in_quotes, '\\') => {
                if let Some(next) = chars.next() {
                    if in_quotes.is_some() && !"\"\\`$".contains(next) {
                        out.push('\\');
                    }
                    out.push(next);
                }
                starting = false;
            }
            (_, c) => {
                out.push(c);
                starting = false;
            }
        }
    }
    out
}

/// The assignments, then the numbers of the lines that set nothing: their text may hold a secret.
pub fn parse(text: &str) -> (Vec<(String, String)>, Vec<usize>) {
    let (mut out, mut ignored) = (Vec::new(), Vec::new());
    for (number, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        match line.split_once('=').filter(|(name, value)| is_name(name.trim_end()) && !value.contains('\0')) {
            Some((name, value)) => out.push((name.trim_end().to_string(), value_of(value.trim()))),
            None => ignored.push(number + 1),
        }
    }
    (out, ignored)
}

/// Gives the command what the server reads in `nier.env`; a variable already set wins.
///
/// # Safety
/// No other thread may exist: this changes the environment of the process.
pub unsafe fn load() -> anyhow::Result<()> {
    let home = dirs::home_opt().ok_or_else(|| anyhow::anyhow!("{} is not set", if cfg!(windows) { "USERPROFILE" } else { "HOME" }))?;
    let path = file(&home);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(anyhow::anyhow!("cannot read {}: {e}", path.display())),
    };
    for (name, value) in parse(&text).0 {
        if std::env::var_os(&name).is_none() {
            // SAFETY: the caller has no other thread.
            unsafe { std::env::set_var(name, value) };
        }
    }
    Ok(())
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;

    #[test]
    fn a_value_reads_as_systemd_reads_it() {
        let cases = [
            (r"plain", "plain"),
            (r#""quoted value""#, "quoted value"),
            (r#"'kept \n as is'"#, r"kept \n as is"),
            (r"a\ b\\c\d", r"a b\cd"),
            (r#""say \"yes\" \$ \n""#, r#"say "yes" $ \n"#),
            (r#""one" "two"three"#, "onetwothree"),
            (r#"mid"dle'"#, r#"mid"dle'"#),
        ];
        for (raw, value) in cases {
            assert_eq!(parse(&format!("A={raw}")).0, [("A".to_string(), value.to_string())], "{raw}");
        }
    }
}

#[cfg(test)]
mod lines {
    use super::*;

    #[test]
    fn settings_are_read_quoted_or_not_and_the_other_lines_are_numbered() {
        let (set, ignored) = parse("\u{feff}# note\nA=1\n B = \"two words\" \n\n; x\nC='3'\n1D=4\nnonsense\nE=\n");
        let set: Vec<(&str, &str)> = set.iter().map(|(n, v)| (n.as_str(), v.as_str())).collect();
        assert_eq!(set, [("A", "1"), ("B", "two words"), ("C", "3"), ("E", "")]);
        assert_eq!(ignored, [7, 8]);
    }
}
