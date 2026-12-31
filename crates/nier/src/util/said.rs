//! Sentences the window shows in the person's language. The server, the database and the agents keep the English;
//! the window finds the sentence in its catalogue (`client/src/lang/fr/server.json`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::ToSchema;

/// A sentence with values: the English, the catalogue key and what fills it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct Said {
    pub text: String,
    pub key: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub args: BTreeMap<String, Value>,
}

impl Said {
    /// A fixed sentence that fills a value of another; `text` is marked with `shown!` where it is written.
    pub fn fixed(text: &str) -> Said {
        Said { text: text.into(), key: text.into(), args: BTreeMap::new() }
    }

    /// Words of a person or an agent: shown as written.
    pub fn words(text: String) -> Said {
        Said { text, key: String::new(), args: BTreeMap::new() }
    }

    /// One of Nier's own code words, said in the window's language; anything else as written.
    pub fn word(word: &str) -> Said {
        let known = match word {
            "done" => shown!("done"),
            "yes" => shown!("yes"),
            "no" => shown!("no"),
            "allow" => shown!("allow"),
            "allow_always" => shown!("allow_always"),
            "deny" => shown!("deny"),
            "accept" => shown!("accept"),
            "refuse" => shown!("refuse"),
            "approve" => shown!("approve"),
            "reject" => shown!("reject"),
            "ran" => shown!("ran"),
            "failed" => shown!("failed"),
            "not run" => shown!("not run"),
            "keep" => shown!("keep"),
            "remove" => shown!("remove"),
            "skip" => shown!("skip"),
            "area" => shown!("area"),
            "task" => shown!("task"),
            "question" => shown!("question"),
            "permission" => shown!("permission"),
            "script" => shown!("script"),
            "check" => shown!("check"),
            "decision" => shown!("decision"),
            "later" => shown!("later"),
            "proposal" => shown!("proposal"),
            "route" => shown!("route"),
            "the agent" => shown!("the agent"),
            "the person" => shown!("the person"),
            _ => return Said::words(word.into()),
        };
        Said::fixed(known)
    }

    /// Sentences one after the other.
    pub fn list(parts: Vec<Said>) -> Said {
        let text = parts.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join(", ");
        Said { text, key: String::new(), args: BTreeMap::from([("list".to_string(), json!(parts))]) }
    }

    /// An event body: the English, and how to say it.
    pub fn body(&self) -> Value {
        json!({"text": self.text, "said": self})
    }
}

impl std::fmt::Display for Said {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

/// A fixed sentence the window shows.
macro_rules! shown {
    ($text:literal) => {
        $text
    };
}
pub(crate) use shown;

/// `said!("Sent to {name}", name = name)`: a `Said` whose text is the key filled with the values.
macro_rules! said {
    ($key:literal $(, $name:ident = $value:expr)* $(,)?) => {{
        let ($($name,)*) = ($(&$value,)*);
        $crate::util::said::Said {
            text: format!($key $(, $name = $name)*),
            key: $key.to_string(),
            args: [$((stringify!($name).to_string(), serde_json::json!($name))),*].into_iter().collect(),
        }
    }};
}
pub(crate) use said;

/// How the window says an item's text and closing line, when Nier wrote them with values.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ItemSaid {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<Said>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_line: Option<Said>,
}

impl ItemSaid {
    /// The stored sentences that still are what the item says.
    pub fn current(json: Option<&str>, text: &str, closed_line: Option<&str>) -> Option<ItemSaid> {
        let mut said: ItemSaid = serde_json::from_str(json?).ok()?;
        said.text = said.text.filter(|s| s.text == text);
        said.closed_line = said.closed_line.filter(|s| Some(s.text.as_str()) == closed_line);
        (said != ItemSaid::default()).then_some(said)
    }
}
