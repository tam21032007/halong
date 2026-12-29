//! Settings for the AI limits (`[limits]` in config.toml) and what is told of the agents.
//!
//! From Smooth (GPL-3.0-only), changed since.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

macro_rules! choice {
    ($(#[$m:meta])* $n:ident { $($v:ident),+ }) => {
        $(#[$m])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "kebab-case")]
        pub enum $n { #[default] $($v),+ }
        impl $n { pub const ALL: &'static [$n] = &[$($n::$v),+]; }
    };
}

choice!(
    /// Which limit of an account stands for all of them.
    Number { Fullest, Session, Week }
);
choice!(
    /// What the numbers and rings of the AI limits stand for.
    Count { Left, Used }
);
choice!(
    /// How much of the AI limits the bar shows: only rings, one inside the other, or also words.
    Detail { Rings, Numbers, Names }
);
choice!(
    /// Which news of the agents in T3 Code the pill tells: none, only when one cannot go on alone, or also when one is done.
    Agents { Off, Needed, All }
);
choice!(
    /// Where an AI account is shown.
    Seat { Bar, Panel, Hidden }
);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
// A slip in the file is said, as with all other settings.
#[serde(default, deny_unknown_fields)]
pub struct Ai {
    /// Read what T3 Code knows.
    pub t3: bool,
    /// Read what the Claude app and Claude Code tell.
    pub claude: bool,
    pub codex: bool,
    /// Files and https addresses with numbers of one's own.
    pub sources: Vec<String>,
    pub number: Number,
    pub count: Count,
    pub detail: Detail,
    pub warn: bool,
    /// By account. For the others see `usage::seats`.
    pub accounts: BTreeMap<String, Seat>,
}

impl Default for Ai {
    fn default() -> Self {
        Self { t3: true, claude: true, codex: true, sources: vec![], number: Number::Fullest, count: Count::Left, detail: Detail::Rings, warn: true, accounts: BTreeMap::new() }
    }
}
impl Ai {
    /// What to show for a limit of which this share, 0–1, is used.
    pub fn shown(&self, used: f32) -> f32 {
        match self.count {
            Count::Left => 1.0 - used,
            Count::Used => used,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_count_down_unless_told_otherwise() {
        assert_eq!(Ai::default().shown(0.25), 0.75);
        assert_eq!(Ai { count: Count::Used, ..Ai::default() }.shown(0.25), 0.25);
    }

    #[test]
    fn what_is_left_out_has_its_default_and_a_slip_is_said() {
        let ai: Ai = serde_json::from_str(r#"{"number":"week","detail":"names","accounts":{"claude":"panel"}}"#).unwrap();
        assert_eq!(ai, Ai { number: Number::Week, detail: Detail::Names, accounts: [("claude".to_string(), Seat::Panel)].into(), ..Ai::default() });
        assert!(serde_json::from_str::<Ai>(r#"{"nubmer":"week"}"#).is_err());
    }
}
