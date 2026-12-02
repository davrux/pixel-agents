//! Input rules of the panel: the MXID pattern, the `/matrix` command (MATRIX-05) and the join
//! input parsing of matrix.md section 3.4.10.

use pa_matrix_timeline::js::is_space;

use crate::texts;

/// `^@[^:\s]+:[^:\s]+$` (JavaScript `\s`).
pub fn is_mxid(s: &str) -> bool {
    let Some(rest) = s.strip_prefix('@') else {
        return false;
    };
    let mut parts = rest.split(':');
    let (Some(local), Some(server), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let ok = |p: &str| !p.is_empty() && !p.chars().any(is_space);
    ok(local) && ok(server)
}

/// What `/matrix [arg]` does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MatrixCommand {
    /// A system line to show instead.
    Say(&'static str),
    /// Open (or toggle) the window; with an address, also `open_dm`.
    Open(Option<String>),
}

/// `/matrix [@user:server]` (MATRIX-05). `identity_known` is false before the server said who we are.
pub fn matrix_command(arg: &str, identity_known: bool) -> MatrixCommand {
    if !identity_known {
        return MatrixCommand::Say(texts::CMD_STILL_CONNECTING);
    }
    let arg = pa_matrix_timeline::js::trim(arg);
    if arg.is_empty() {
        return MatrixCommand::Open(None);
    }
    if is_mxid(arg) {
        MatrixCommand::Open(Some(arg.to_owned()))
    } else {
        MatrixCommand::Say(texts::CMD_USAGE)
    }
}

/// A parsed join input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinTarget {
    /// The alias (`#...`) or room id (`!...`).
    pub id_or_alias: String,
    /// The server to route through, when one is known.
    pub via: Option<String>,
}

/// Matrix.md 3.4.10. `None` is the bad-input case (`Enter an address like #room:server.`).
pub fn parse_join(input: &str) -> Option<JoinTarget> {
    let trimmed = pa_matrix_timeline::js::trim(input);
    let mut tokens = trimmed.split(is_space).filter(|t| !t.is_empty());
    let first = tokens.next()?;
    let second = tokens.next();
    if first.starts_with('#') {
        Some(JoinTarget {
            id_or_alias: first.to_owned(),
            via: second.map(str::to_owned),
        })
    } else if first.starts_with('!') {
        let via = match second {
            Some(v) => Some(v.to_owned()),
            None => first
                .split_once(':')
                .map(|(_, server)| server.to_owned())
                .filter(|s| !s.is_empty()),
        };
        Some(JoinTarget {
            id_or_alias: first.to_owned(),
            via: via.filter(|v| !v.is_empty()),
        })
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matrix_05_command() {
        assert_eq!(
            matrix_command("", false),
            MatrixCommand::Say("Still connecting \u{2014} try again in a moment.")
        );
        assert_eq!(matrix_command("  ", true), MatrixCommand::Open(None));
        assert_eq!(
            matrix_command("@a:b.c", true),
            MatrixCommand::Open(Some("@a:b.c".into()))
        );
        assert_eq!(
            matrix_command("alice", true),
            MatrixCommand::Say("Usage: /matrix [@user:server]")
        );
    }

    #[test]
    fn matrix_01_mxid_pattern() {
        assert!(is_mxid("@a:b"));
        assert!(!is_mxid("@a:b:c"));
        assert!(!is_mxid("@a b:c"));
        assert!(!is_mxid("a:b"));
        assert!(!is_mxid("@:b"));
        assert!(!is_mxid("@a:"));
        assert!(!is_mxid("@a:b\u{a0}"));
    }

    #[test]
    fn matrix_89_join_parsing() {
        let t = parse_join("  #room:example.org  ").unwrap();
        assert_eq!((t.id_or_alias.as_str(), t.via), ("#room:example.org", None));
        let t = parse_join("#room:a.org via.b.org").unwrap();
        assert_eq!(t.via.as_deref(), Some("via.b.org"));
        let t = parse_join("!abc:example.org").unwrap();
        assert_eq!(t.via.as_deref(), Some("example.org"));
        let t = parse_join("!abc:example.org matrix.org").unwrap();
        assert_eq!(t.via.as_deref(), Some("matrix.org"));
        let t = parse_join("!abc").unwrap();
        assert_eq!(t.via, None);
        assert!(parse_join("room:server").is_none());
        assert!(parse_join("   ").is_none());
    }
}
