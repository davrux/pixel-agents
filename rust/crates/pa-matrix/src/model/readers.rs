//! Who has read what, for the timeline's status gutter (MATRIX-52; store.ts `readReceipts` and
//! `threadReadReceipts`, matrix.md §4.8).
//!
//! Matrix gives each user one read receipt per room (and one per thread), so a member's newest
//! receipt puts their picture on exactly one row. Only currently JOINED members count, we are
//! never listed (our own marker sits on the newest message and would put our face on everything we
//! sent), and a list is ordered by user id with the default collator so a redraw never shuffles
//! the pictures. A receipt that points at an event which is not a drawn row is returned anyway and
//! the view finds no row for it.
//!
//! Ported from `native/crates/pa-matrix-model/src/readers.rs`.

use std::collections::HashMap;

use crate::model::compat::collate::locale_compare;

/// A reader of a message (`MxReader`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReaderVm {
    /// Their user id.
    pub user_id: String,
    /// Their disambiguated member name.
    pub display_name: String,
    /// Their picture.
    pub avatar_mxc: Option<String>,
}

/// A joined member as the grouping needs it.
#[derive(Debug, Clone)]
pub struct JoinedMember {
    /// User id.
    pub user_id: String,
    /// Disambiguated name.
    pub name: String,
    /// Picture.
    pub avatar_mxc: Option<String>,
}

/// Groups members by the event they have read up to.
///
/// `receipts` maps a user id to the event ids their receipts of this scope name (the main timeline
/// has an unthreaded and a `main` receipt; the newest by row position wins). `rows` is the drawn
/// timeline, oldest first, as `(event id, sender)`: like matrix-js-sdk's synthesized receipts, a
/// member's own newest message counts as read by them when it is newer than their receipt (or
/// they have none).
pub fn group_readers(
    own_user: &str,
    members: &[JoinedMember],
    receipts: &HashMap<String, Vec<String>>,
    rows: &[(Option<String>, String)],
) -> HashMap<String, Vec<ReaderVm>> {
    let pos = |id: &str| rows.iter().position(|(e, _)| e.as_deref() == Some(id));
    let mut out: HashMap<String, Vec<ReaderVm>> = HashMap::new();
    for m in members {
        if m.user_id == own_user {
            continue;
        }
        // The newest receipt by position; one outside the rows is older than any drawn row.
        let mut best: Option<(Option<usize>, &str)> = None;
        for id in receipts.get(&m.user_id).into_iter().flatten() {
            let p = pos(id);
            if best.is_none_or(|(bp, _)| p > bp) {
                best = Some((p, id));
            }
        }
        let synthesized = rows
            .iter()
            .enumerate()
            .rev()
            .find(|(_, (e, s))| e.is_some() && *s == m.user_id)
            .map(|(i, (e, _))| (i, e.clone().unwrap_or_default()));
        let event = match (best, synthesized) {
            (Some((Some(bp), id)), Some((si, sid))) => {
                if si > bp {
                    sid
                } else {
                    id.to_owned()
                }
            }
            (Some((None, _)), Some((_, sid))) => sid,
            (Some((_, id)), None) => id.to_owned(),
            (None, Some((_, sid))) => sid,
            (None, None) => continue,
        };
        out.entry(event).or_default().push(ReaderVm {
            user_id: m.user_id.clone(),
            display_name: m.name.clone(),
            avatar_mxc: m.avatar_mxc.clone(),
        });
    }
    for list in out.values_mut() {
        list.sort_by(|a, b| locale_compare(&a.user_id, &b.user_id));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(id: &str) -> JoinedMember {
        JoinedMember {
            user_id: id.into(),
            name: id.trim_start_matches('@').into(),
            avatar_mxc: None,
        }
    }
    fn rows(n: &[(&str, &str)]) -> Vec<(Option<String>, String)> {
        n.iter().map(|(e, s)| (Some((*e).into()), (*s).into())).collect()
    }
    fn rc(v: &[(&str, &[&str])]) -> HashMap<String, Vec<String>> {
        v.iter()
            .map(|(u, e)| ((*u).into(), e.iter().map(|x| (*x).into()).collect()))
            .collect()
    }

    #[test]
    fn own_receipt_is_never_listed_and_order_is_by_user_id() {
        let r = rows(&[("$1", "@me"), ("$2", "@me")]);
        let g = group_readers(
            "@me",
            &[m("@me"), m("@zed"), m("@amy")],
            &rc(&[("@me", &["$2"]), ("@zed", &["$1"]), ("@amy", &["$1"])]),
            &r,
        );
        assert_eq!(g.len(), 1);
        let ids: Vec<_> = g["$1"].iter().map(|x| x.user_id.as_str()).collect();
        assert_eq!(ids, ["@amy", "@zed"]);
    }

    #[test]
    fn only_joined_members_are_considered() {
        // The caller hands only joined members; a receipt of someone else is ignored.
        let r = rows(&[("$1", "@me")]);
        let g = group_readers("@me", &[m("@amy")], &rc(&[("@bob", &["$1"])]), &r);
        assert!(g.is_empty());
    }

    #[test]
    fn newest_of_unthreaded_and_main_wins() {
        let r = rows(&[("$1", "@me"), ("$2", "@me"), ("$3", "@me")]);
        let g = group_readers("@me", &[m("@amy")], &rc(&[("@amy", &["$3", "$1"])]), &r);
        assert!(g.contains_key("$3") && !g.contains_key("$1"));
    }

    #[test]
    fn receipt_outside_the_rows_is_kept() {
        let r = rows(&[("$1", "@me")]);
        let g = group_readers("@me", &[m("@amy")], &rc(&[("@amy", &["$old"])]), &r);
        assert!(g.contains_key("$old"));
    }

    #[test]
    fn own_newer_message_counts_as_read_by_the_sender() {
        let r = rows(&[("$1", "@me"), ("$2", "@amy")]);
        let g = group_readers("@me", &[m("@amy")], &rc(&[("@amy", &["$1"])]), &r);
        assert!(g.contains_key("$2") && !g.contains_key("$1"));
        let g = group_readers("@me", &[m("@amy")], &HashMap::new(), &r);
        assert!(g.contains_key("$2"));
    }

    #[test]
    fn nobody_without_a_receipt_or_message_is_listed() {
        let r = rows(&[("$1", "@me")]);
        assert!(group_readers("@me", &[m("@amy")], &HashMap::new(), &r).is_empty());
    }
}
