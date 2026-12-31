use std::path::Path;

/// The name Nier knows a program by: the native Claude Code is a file named by its version.
pub fn program_name(path: &Path) -> Option<String> {
    if path.to_str().is_some_and(|p| p.contains("/claude/versions/")) {
        return Some("claude".into());
    }
    Some(path.file_name()?.to_string_lossy().into_owned())
}

fn text(field: &[u8]) -> String {
    String::from_utf8_lossy(field).into_owned()
}

/// The `KERN_PROCARGS2` block: argc, the program path, zeros, the arguments, then the environment.
pub fn procargs(block: &[u8]) -> Option<(Vec<String>, Vec<String>)> {
    let (count, rest) = block.split_first_chunk::<4>()?;
    let argc = usize::try_from(i32::from_ne_bytes(*count)).ok()?;
    let rest = &rest[rest.iter().position(|b| *b == 0)?..];
    let rest = &rest[rest.iter().position(|b| *b != 0)?..];
    let mut fields = rest.split_inclusive(|b| *b == 0).map(|f| f.strip_suffix(&[0]));
    let args = (0..argc).map(|_| Some(text(fields.next()??))).collect::<Option<Vec<_>>>()?;
    let env = fields.map_while(|f| f.filter(|f| !f.is_empty()).map(text)).collect();
    Some((args, env))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(argc: i32, rest: &str) -> Vec<u8> {
        argc.to_ne_bytes().into_iter().chain(rest.bytes()).collect()
    }

    #[test]
    fn a_procargs_block_gives_its_arguments_and_its_environment() {
        let read = procargs(&block(3, "/bin/x\0\0\0\0x\0-L\0\0HOME=/Users/a b\0K=é\0\0apple=1\0")).unwrap();
        assert_eq!(read.0, ["x", "-L", ""]);
        assert_eq!(read.1, ["HOME=/Users/a b", "K=é"]);
        assert_eq!(procargs(&block(1, "/bin/x\0x\0")).unwrap(), (vec!["x".into()], Vec::new()));
    }

    #[test]
    fn a_cut_or_empty_procargs_block_is_refused() {
        for cut in [Vec::new(), vec![1, 0], block(1, ""), block(1, "/bin/x"), block(1, "/bin/x\0\0\0"), block(2, "/bin/x\0x\0"), block(1, "/bin/x\0x"), block(-1, "/bin/x\0x\0")] {
            assert_eq!(procargs(&cut), None, "{cut:?}");
        }
    }

    #[test]
    fn claude_is_known_by_its_folder_and_the_others_by_their_file() {
        assert_eq!(program_name(Path::new("/Users/a/.local/share/claude/versions/2.1.50")).as_deref(), Some("claude"));
        assert_eq!(program_name(Path::new("/opt/homebrew/bin/tmux")).as_deref(), Some("tmux"));
        assert_eq!(program_name(Path::new("/")), None);
    }
}
