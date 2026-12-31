//! The `nier:` link of a notification. Any page or program can open one, so it only names a topic to show.

use std::ffi::OsStr;
#[cfg(any(windows, test))]
use std::ffi::OsString;

const FLAG: &str = "--link";
const PREFIX: &str = "nier:topic/";
const DIGITS: usize = 18;

/// The topic named by a command line, when its arguments after the program are exactly `--link` and `nier:topic/<number>`.
pub fn topic_of<S: AsRef<OsStr>>(argv: &[S]) -> Option<i64> {
    // The count comes first: quotes in a crafted link add arguments, and none of them may be read.
    let [_, flag, link] = argv else { return None };
    if flag.as_ref() != FLAG {
        return None;
    }
    let number = link.as_ref().to_str()?.strip_prefix(PREFIX)?;
    let plain = number.len() <= DIGITS && number.bytes().all(|b| b.is_ascii_digit());
    if plain { number.parse().ok() } else { None }
}

/// The arguments the next process is started with: all from `--link` on came from the link, and none is carried over.
#[cfg(any(windows, test))]
pub fn before_link(mut args: Vec<OsString>) -> Vec<OsString> {
    if let Some(at) = args.iter().position(|a| a == FLAG) {
        args.truncate(at);
    }
    args
}

#[cfg(any(windows, test))]
pub fn uri(topic: i64) -> String {
    format!("{PREFIX}{topic}")
}

/// Whether the command registered for `nier:` starts a Nier client; another program may own the protocol.
#[cfg(any(windows, test))]
pub fn opens_nier(command: &str) -> bool {
    command.to_ascii_lowercase().ends_with(r#"\nier-client.exe" --link "%1""#)
}

#[cfg(test)]
mod tests {
    use super::{before_link, opens_nier, topic_of, uri};

    #[test]
    fn a_link_names_a_topic() {
        assert_eq!(topic_of(&["nier-client", "--link", "nier:topic/12"]), Some(12));
        assert_eq!(topic_of(&["nier-client", "--link", "nier:topic/999999999999999999"]), Some(999_999_999_999_999_999));
    }

    #[test]
    fn anything_but_the_two_exact_arguments_is_ignored() {
        let refused: &[&[&str]] = &[
            &[],
            &["nier-client"],
            &["--link", "nier:topic/12"],
            &["nier-client", "--link"],
            &["nier-client", "nier:topic/12"],
            &["nier-client", "--link", "nier:topic/12", ""],
            &["nier-client", "--link", "nier:topic/12", "--after", "7"],
            &["nier-client", "--after", "7", "--link", "nier:topic/12"],
            &["nier-client", "--x", "--link", "nier:topic/12"],
            &["nier-client", "--Link", "nier:topic/12"],
            &["nier-client", "--link=nier:topic/12"],
            &["nier-client", "--link", "nier:topic/"],
            &["nier-client", "--link", "nier:topic/1234567890123456789"],
            &["nier-client", "--link", "nier:topic/-1"],
            &["nier-client", "--link", "nier:topic/+1"],
            &["nier-client", "--link", "nier:topic/1 "],
            &["nier-client", "--link", "nier:topic/12/"],
            &["nier-client", "--link", "nier:topic/12?x=1"],
            &["nier-client", "--link", "nier:topic/\u{0661}"],
            &["nier-client", "--link", "nier://topic/12"],
            &["nier-client", "--link", "NIER:topic/12"],
            &["nier-client", "--link", "nier:send/12"],
            &["nier-client", "--link", "file:///etc/passwd"],
        ];
        for args in refused {
            assert_eq!(topic_of(args), None, "{args:?}");
        }
    }

    #[test]
    fn a_link_and_what_follows_it_are_not_carried_over() {
        let left = |args: &[&str]| before_link(args.iter().map(Into::into).collect());
        assert_eq!(left(&["--link", "nier:topic/1"]), [] as [&str; 0]);
        assert_eq!(left(&["--x", "--link", "nier:topic/1", "--after", "7"]), ["--x"]);
        assert_eq!(left(&["--x", "y"]), ["--x", "y"]);
    }

    #[test]
    fn the_link_a_notification_carries_is_read_back() {
        assert_eq!(uri(12), "nier:topic/12");
        assert_eq!(topic_of(&["nier-client".to_string(), "--link".to_string(), uri(12)]), Some(12));
    }

    #[test]
    fn only_a_nier_client_command_makes_the_protocol_nier_s() {
        assert!(opens_nier(r#""C:\Users\a b\.local\lib\nier\nier-client.exe" --link "%1""#));
        assert!(opens_nier(r#""D:\nier\Nier-Client.EXE" --link "%1""#));
        assert!(!opens_nier(r#""C:\other\app.exe" --link "%1""#));
        assert!(!opens_nier(r#""C:\x\nier-client.exe" "%1""#));
        assert!(!opens_nier(r#""C:\x\not-nier-client.exe" --link "%1""#));
        assert!(!opens_nier(""));
    }
}
