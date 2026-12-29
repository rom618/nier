fn is_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn unquoted(value: &str) -> &str {
    ['"', '\''].iter().find_map(|q| value.strip_prefix(*q).and_then(|v| v.strip_suffix(*q))).unwrap_or(value)
}

/// systemd's `EnvironmentFile` form, except that a backslash is a plain character: it separates Windows folders.
pub fn parse(text: &str) -> (Vec<(String, String)>, Vec<usize>) {
    let (mut out, mut ignored) = (Vec::new(), Vec::new());
    for (number, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        match line.split_once('=').filter(|(name, _)| is_name(name.trim_end())) {
            Some((name, value)) => out.push((name.trim_end().to_string(), unquoted(value.trim()).to_string())),
            None => ignored.push(number + 1),
        }
    }
    (out, ignored)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_read_quoted_or_not_and_the_other_lines_are_numbered() {
        let (set, ignored) = parse("\u{feff}# note\nA=1\n B = \"two words\" \n\n; x\nC='3'\n1D=4\nnonsense\nE=\n");
        let set: Vec<(&str, &str)> = set.iter().map(|(n, v)| (n.as_str(), v.as_str())).collect();
        assert_eq!(set, [("A", "1"), ("B", "two words"), ("C", "3"), ("E", "")]);
        assert_eq!(ignored, [7, 8]);
    }
}
