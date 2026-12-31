use std::iter::Peekable;
use std::str::Chars;

const WRAPPERS: &[&str] = &["env", "time", "nice", "nohup", "timeout"];
const SHELLS: &[&str] = &["sh", "bash", "zsh"];
const NOT_NAMED: &[&str] = &["cd", "source", "export", "set", "true", "echo"];
const TOKEN_RUN: usize = 16;

#[derive(Default)]
struct Cut {
    commands: Vec<Vec<String>>,
    command: Vec<String>,
    word: Option<String>,
}

impl Cut {
    fn word(&mut self) -> &mut String {
        self.word.get_or_insert_default()
    }

    fn end_word(&mut self) {
        self.command.extend(self.word.take());
    }

    fn end_command(&mut self) {
        self.end_word();
        if !self.command.is_empty() {
            self.commands.push(std::mem::take(&mut self.command));
        }
    }
}

/// The simple commands of a shell line, cut at `&&`, `||`, `;`, `|` and new lines, quotes removed.
pub fn split(line: &str) -> Vec<Vec<String>> {
    let mut cut = Cut::default();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' => cut.word().extend(chars.by_ref().take_while(|&c| c != '\'')),
            '"' => double_quoted(&mut chars, cut.word()),
            '\\' => match chars.next() {
                Some('\n') | None => {}
                Some(next) => cut.word().push(next),
            },
            ' ' | '\t' | '\r' => cut.end_word(),
            '\n' | ';' | '|' => cut.end_command(),
            '&' if chars.next_if_eq(&'&').is_some() => cut.end_command(),
            // `>|` is a redirection, not a pipe.
            '>' => {
                cut.word().push('>');
                cut.word().extend(chars.next_if_eq(&'|'));
            }
            // An apostrophe in a comment would otherwise quote the rest of the line.
            '#' if cut.word.is_none() => while chars.next_if(|&c| c != '\n').is_some() {},
            other => cut.word().push(other),
        }
    }
    cut.end_command();
    cut.commands
}

fn double_quoted(chars: &mut Peekable<Chars<'_>>, word: &mut String) {
    while let Some(c) = chars.next() {
        match c {
            '"' => return,
            '\\' => match chars.next() {
                Some('\n') => {}
                Some(next @ ('"' | '\\' | '$' | '`')) => word.push(next),
                Some(next) => word.extend(['\\', next]),
                None => word.push('\\'),
            },
            other => word.push(other),
        }
    }
}

/// What names a command in the history: "cargo test", "npm run build".
pub fn words(argv: &[String]) -> String {
    let Some((program, args)) = unwrapped(argv).split_first() else {
        return String::new();
    };
    let name = file_name(program);
    if SHELLS.contains(&name)
        && let Some(line) = shell_line(args)
    {
        return script(name, line);
    }
    let more = args.iter().take(2).map(String::as_str).take_while(|w| plain(w));
    std::iter::once(name).chain(more).collect::<Vec<_>>().join(" ")
}

/// The program that is run, by name only, never what a shell is given to run. Empty when it could hold text or a secret.
pub fn program(argv: &[String]) -> String {
    let name = unwrapped(argv).first().map_or("", |first| file_name(first));
    Some(name).filter(|name| plain(name)).unwrap_or_default().to_string()
}

/// `argv` without its leading `NAME=value` and wrappers.
fn unwrapped(mut argv: &[String]) -> &[String] {
    while let Some((first, rest)) = argv.split_first() {
        if assignment(first) {
            argv = rest;
        } else if WRAPPERS.contains(&file_name(first)) {
            argv = after_options(file_name(first), rest);
        } else {
            break;
        }
    }
    argv
}

fn after_options<'a>(wrapper: &str, mut argv: &'a [String]) -> &'a [String] {
    while let Some((first, rest)) = argv.split_first() {
        if first.starts_with('-') {
            argv = if takes_value(wrapper, first) { rest.get(1..).unwrap_or_default() } else { rest };
        } else if wrapper == "timeout" && duration(first) {
            return rest;
        } else {
            break;
        }
    }
    argv
}

fn takes_value(wrapper: &str, option: &str) -> bool {
    matches!(
        (wrapper, option),
        ("timeout", "-s" | "--signal" | "-k" | "--kill-after")
            | ("nice", "-n" | "--adjustment")
            | ("env", "-u" | "--unset" | "-C" | "--chdir")
            | ("time", "-o" | "--output" | "-f" | "--format")
    )
}

fn duration(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_digit())
        && word.trim_end_matches(['s', 'm', 'h', 'd']).chars().all(|c| c.is_ascii_digit() || c == '.')
}

fn assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

// Both separators on every system: a Windows path is named the same wherever it is read.
fn file_name(program: &str) -> &str {
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program);
    name.strip_suffix(".exe").or_else(|| name.strip_suffix(".cmd")).unwrap_or(name)
}

fn plain(word: &str) -> bool {
    !word.is_empty()
        && word.len() <= 40
        && !word.starts_with('-')
        && word.chars().all(|c| c.is_ascii_alphanumeric() || "_.:-".contains(c))
        && !token_like(word)
}

// Names are stored, so a word that could be a secret ends the name.
fn token_like(word: &str) -> bool {
    let hexadecimal = word.chars().all(|c| c.is_ascii_hexdigit() || c == '-') && word.chars().filter(char::is_ascii_hexdigit).count() >= TOKEN_RUN;
    hexadecimal
        || word.split(|c: char| !c.is_ascii_alphanumeric()).any(|run| {
            run.len() >= TOKEN_RUN && run.contains(|c: char| c.is_ascii_digit()) && run.contains(|c: char| c.is_ascii_alphabetic())
        })
}

fn shell_line(args: &[String]) -> Option<&str> {
    let mut from_command = args.iter().skip_while(|a| a.starts_with('-') && *a != "-c" && *a != "-lc");
    from_command.next().filter(|a| *a == "-c" || *a == "-lc")?;
    from_command.next().map(String::as_str)
}

fn script(shell: &str, line: &str) -> String {
    let names: Vec<String> = split(line).iter().map(|command| words(command)).filter(|name| named(name)).take(3).collect();
    if names.is_empty() { shell.to_string() } else { names.join(" && ") }
}

fn named(name: &str) -> bool {
    !name.is_empty() && name.split(' ').next().is_some_and(|program| !NOT_NAMED.contains(&program))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|p| p.to_string()).collect()
    }

    fn name(parts: &[&str]) -> String {
        words(&argv(parts))
    }

    #[test]
    fn a_program_is_named_without_its_folder_or_what_follows() {
        let of = |parts: &[&str]| program(&argv(parts));
        assert_eq!(of(&["/opt/x/cargo", "test", "hunter2"]), "cargo");
        assert_eq!(of(&["API_KEY=hunter2", "timeout", "5", "./run.sh"]), "run.sh");
        assert_eq!(of(&["bash", "-c", "cd /a && npm ci"]), "bash");
        assert_eq!(of(&["sh", "-c", "echo <<EOF\nhunter2 x\nEOF"]), "sh");
        assert_eq!(of(&["timeout", "5", "/bin/zsh", "-lc", "echo <<'EOF'\nhunter3\nEOF"]), "zsh");
        assert_eq!(of(&["env", "-S", "sh -c 'cd /x/hunter2 && ls'"]), "");
        assert_eq!(of(&["sk-0123456789abcdef0123"]), "");
        assert_eq!(of(&["my tool"]), "");
        assert_eq!(of(&[]), "");
    }

    #[test]
    fn a_name_is_the_program_and_up_to_two_words() {
        assert_eq!(name(&["cargo", "test", "-p", "x"]), "cargo test");
        assert_eq!(name(&["npm", "run", "build"]), "npm run build");
        assert_eq!(name(&["npm", "run", "build", "extra"]), "npm run build");
        assert_eq!(name(&["./run.sh", "/home/x"]), "run.sh");
        assert_eq!(name(&["ls"]), "ls");
        assert_eq!(name(&["git", "commit", "two words"]), "git commit");
        assert_eq!(name(&["cargo", "test", "2>&1"]), "cargo test");
        assert_eq!(name(&["tool", &"z".repeat(40)]), format!("tool {}", "z".repeat(40)));
        assert_eq!(name(&["tool", &"z".repeat(41), "b"]), "tool");
        assert_eq!(name(&[]), "");
    }

    #[test]
    fn a_word_that_looks_like_a_token_ends_the_name() {
        let secrets = [
            "abcdefgh12345678",
            "key_a1b2c3d4e5f6g7h8",
            "id:Zx81Zx81Zx81Zx81:end",
            "deadbeefdeadbeef",
            "1234567890123456",
            "123e4567-e89b-12d3-a456-426614174000",
        ];
        for secret in secrets {
            assert_eq!(name(&["tool", secret, "next"]), "tool", "{secret}");
            assert_eq!(name(&["tool", "login", secret]), "tool login", "{secret}");
        }
        assert_eq!(name(&["bash", "-c", "tool login a1b2c3d4e5f6a7b8 && make"]), "tool login && make");
    }

    #[test]
    fn ordinary_words_are_not_taken_for_tokens() {
        for word in ["abcdefgh1234567", "deadbeef", "internationalization", "x86_64-unknown-linux-gnu", "build:web-2"] {
            assert_eq!(name(&["tool", word]), format!("tool {word}"));
        }
    }

    #[test]
    fn assignments_and_wrappers_are_skipped() {
        assert_eq!(name(&["RUST_LOG=x", "timeout", "600", "cargo", "build", "--release"]), "cargo build");
        assert_eq!(name(&["timeout", "-s", "KILL", "-k", "5", "1.5m", "cargo", "test"]), "cargo test");
        assert_eq!(name(&["timeout", "--signal=KILL", "10s", "make"]), "make");
        assert_eq!(name(&["env", "-u", "HOME", "A=1", "make", "all"]), "make all");
        assert_eq!(name(&["nice", "-n", "10", "nohup", "time", "-p", "make"]), "make");
        assert_eq!(name(&["/usr/bin/env", "python3", "tool.py"]), "python3 tool.py");
        assert_eq!(name(&["A=1"]), "");
    }

    #[test]
    fn a_windows_path_gives_the_program_name() {
        assert_eq!(name(&[r"C:\t\cargo.exe", "check"]), "cargo check");
        assert_eq!(name(&[r"C:\t\npm.cmd", "ci"]), "npm ci");
    }

    #[test]
    fn a_shell_line_is_named_by_its_commands() {
        assert_eq!(name(&["bash", "-c", "cd /a && npm ci && npm test"]), "npm ci && npm test");
        assert_eq!(name(&["/bin/zsh", "-lc", "set -e; export A=1; source x; true; echo go; make"]), "make");
        assert_eq!(name(&["bash", "-l", "-c", "make"]), "make");
        assert_eq!(name(&["sh", "-c", "a; b | c || d"]), "a && b && c");
        assert_eq!(name(&["timeout", "60", "sh", "-c", "RUST_LOG=x cargo test"]), "cargo test");
        assert_eq!(name(&["bash", "-c", "# don't stop\nmake"]), "make");
    }

    #[test]
    fn a_shell_with_nothing_to_name_keeps_its_name() {
        assert_eq!(name(&["bash", "-c", "cd /a && echo done"]), "bash");
        assert_eq!(name(&["sh", "-c", ""]), "sh");
        assert_eq!(name(&["sh", "-c"]), "sh");
        assert_eq!(name(&["bash", "build.sh", "-c"]), "bash build.sh");
    }

    #[test]
    fn a_line_is_cut_at_the_operators() {
        let expected = [argv(&["a", "1"]), argv(&["b"]), argv(&["c"]), argv(&["d"]), argv(&["e"]), argv(&["f"])];
        assert_eq!(split("a 1 && b || c; d | e\nf"), expected);
        assert_eq!(split("  ;; && \n"), Vec::<Vec<String>>::new());
    }

    #[test]
    fn redirections_are_not_cuts() {
        assert_eq!(split("a 2>&1 >| out"), [argv(&["a", "2>&1", ">|", "out"])]);
    }

    #[test]
    fn quotes_are_removed_and_do_not_cut() {
        assert_eq!(split(r#"echo "a;b" 'c && d' e"f g"h ''; ls"#), [argv(&["echo", "a;b", "c && d", "ef gh", ""]), argv(&["ls"])]);
        assert_eq!(split(r#"a \; "b\"c\d" 'e\'"#), [argv(&["a", ";", r#"b"c\d"#, r"e\"])]);
        assert_eq!(split("a \\\nb"), [argv(&["a", "b"])]);
    }

    #[test]
    fn a_comment_ends_with_its_line() {
        assert_eq!(split("a # it's; b\nc d#e"), [argv(&["a"]), argv(&["c", "d#e"])]);
    }

    #[test]
    fn an_unclosed_quote_ends_with_the_line() {
        assert_eq!(split(r#"a "b ; c"#), [argv(&["a", "b ; c"])]);
        assert_eq!(split("a 'b | c"), [argv(&["a", "b | c"])]);
        assert_eq!(split(r#"a "b\"#), [argv(&["a", r"b\"])]);
        assert_eq!(split("a \\"), [argv(&["a"])]);
    }
}
