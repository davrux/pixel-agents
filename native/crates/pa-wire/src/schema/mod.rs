//! The schema reflection decoder (wire.md §3.9): [`SchemaDecoder`] turns the JOIN_ROOM
//! reflection into a type table, then applies full states and patches to a typed
//! [`RoomState`](crate::RoomState), reporting what changed.

pub(crate) mod decode;
pub(crate) mod tree;
pub(crate) mod types;
pub(crate) mod value;

use self::decode::{DecodeError, Run};
use self::tree::{Node, Role, SchemaNode, Tree};
use self::types::{RawField, RawType, TypeTable, build_table};
use self::value::Value;
use crate::state::{Collection, Notes, RoomState, StateEvent};
use crate::{DecodeReport, prim};
use std::collections::HashSet;

/// The schema reflection decoder.
///
/// Bytes in, events out; it owns the typed mirror ([`state`](Self::state)). A frame it cannot
/// decode is dropped whole and leaves the mirror exactly as it was: the first failure of each
/// kind comes back as `Err(DecodeReport)`, later ones of the same kind are counted
/// ([`dropped_frames`](Self::dropped_frames)) and return an empty event list. Things it can
/// work around (a structure it skipped, a field of an unexpected type, a `dir` outside 0..=3)
/// are reported once each through [`take_reports`](Self::take_reports).
#[derive(Clone)]
pub struct SchemaDecoder {
    types: TypeTable,
    tree: Tree,
    state: RoomState,
    notes: Notes,
    /// Entries that have been announced with `Added`: the ones whose changes are reported.
    listening: HashSet<u32>,
    reported: HashSet<String>,
    dropped: u64,
}

fn report(what: &str, e: &DecodeError) -> DecodeReport {
    let (class, detail) = e.describe();
    DecodeReport {
        what: what.to_owned(),
        detail: format!("{class}: {detail}"),
    }
}

fn root_tree(types: &TypeTable) -> Tree {
    let mut tree = Tree::default();
    let n = types.get(types.root).map_or(0, |t| t.fields.len());
    tree.nodes.insert(
        0,
        Node::Schema(SchemaNode {
            ty: types.root,
            fields: vec![None; n],
            role: Role::Root,
        }),
    );
    tree.counts.insert(0, 1);
    tree
}

impl SchemaDecoder {
    /// Builds the type table from the JOIN_ROOM reflection bytes, binding by field name.
    pub fn from_handshake(reflection: &[u8]) -> Result<SchemaDecoder, DecodeReport> {
        let bad = |detail: String| DecodeReport {
            what: "handshake".to_owned(),
            detail,
        };
        if reflection.is_empty() {
            return Err(bad("the JOIN_ROOM frame carried no reflection".to_owned()));
        }
        let boot = TypeTable::bootstrap();
        let mut tree = root_tree(&boot);
        let mut scratch = RoomState::default();
        let mut notes = Notes::default();
        {
            let mut dry = Run::new(&boot, &mut tree, &mut scratch, &mut notes, true);
            dry.run(reflection).map_err(|e| report("handshake", &e))?;
        }
        {
            let mut real = Run::new(&boot, &mut tree, &mut scratch, &mut notes, false);
            real.run(reflection).map_err(|e| report("handshake", &e))?;
        }
        let (raw, root) = extract(&tree).map_err(bad)?;
        let types = build_table(&raw, root).map_err(bad)?;
        let tree = root_tree(&types);
        Ok(SchemaDecoder {
            types,
            tree,
            state: RoomState::default(),
            notes: Notes::default(),
            listening: HashSet::new(),
            reported: HashSet::new(),
            dropped: 0,
        })
    }

    /// Applies a full state (`ROOM_STATE`). On a decoder that already holds a state this is a
    /// resync: the old tree is replaced, and the events say what differs.
    pub fn apply_full(&mut self, bytes: &[u8]) -> Result<Vec<StateEvent>, DecodeReport> {
        if self.tree.nodes.len() <= 1 {
            return match self.apply_inner(bytes) {
                Ok(events) => Ok(events),
                Err(e) => self.drop_frame("full", &e),
            };
        }
        let old_tree = std::mem::replace(&mut self.tree, root_tree(&self.types));
        let old_state = std::mem::take(&mut self.state);
        let old_listening = std::mem::take(&mut self.listening);
        match self.apply_inner(bytes) {
            Ok(_) => Ok(diff_events(&old_state, &self.state)),
            Err(e) => {
                self.tree = old_tree;
                self.state = old_state;
                self.listening = old_listening;
                self.drop_frame("full", &e)
            }
        }
    }

    /// Applies a patch (`ROOM_STATE_PATCH`); on error the patch is dropped (state unchanged) and
    /// reported.
    pub fn apply_patch(&mut self, bytes: &[u8]) -> Result<Vec<StateEvent>, DecodeReport> {
        match self.apply_inner(bytes) {
            Ok(events) => Ok(events),
            Err(e) => self.drop_frame("patch", &e),
        }
    }

    /// Counts a dropped frame; the first of each kind is an `Err`, the rest are silent.
    fn drop_frame(&mut self, what: &str, e: &DecodeError) -> Result<Vec<StateEvent>, DecodeReport> {
        self.dropped += 1;
        let (class, _) = e.describe();
        if self.reported.insert(format!("{what}\u{0}{class}")) {
            Err(report(what, e))
        } else {
            Ok(Vec::new())
        }
    }

    fn apply_inner(&mut self, bytes: &[u8]) -> Result<Vec<StateEvent>, DecodeError> {
        {
            let mut dry = Run::new(
                &self.types,
                &mut self.tree,
                &mut self.state,
                &mut self.notes,
                true,
            );
            dry.run(bytes)?;
        }
        let mut real = Run::new(
            &self.types,
            &mut self.tree,
            &mut self.state,
            &mut self.notes,
            false,
        );
        real.run(bytes)?;
        let events = real.derive_events(&mut self.listening);
        for gone in self.tree.collect_garbage() {
            self.listening.remove(&gone);
        }
        Ok(events)
    }

    /// The mirror.
    pub fn state(&self) -> &RoomState {
        &self.state
    }

    /// Non-fatal observations since the last call, each kind once for the life of the decoder
    /// (`what` is `"state-mismatch"` for WIRE-12, `"field-type"`, `"unknown-ref"`,
    /// `"definition-mismatch"` or `"refcount"`).
    pub fn take_reports(&mut self) -> Vec<DecodeReport> {
        self.notes.take()
    }

    /// WIRE-12: the first synced `dir` outside 0..=3 (`"character.dir = 7"`), for the version
    /// chip. The value itself was stored as 0.
    pub fn state_mismatch(&self) -> Option<&str> {
        self.notes.mismatch.as_deref()
    }

    /// The decoded type table as JSON, `[{id, fields: [{index, name, type}]}]` sorted by id with
    /// each type's ancestors' fields first: what the handshake tests compare to the recorded one.
    #[doc(hidden)]
    pub fn type_table_json(&self) -> serde_json::Value {
        use self::types::{Child, FieldTy};
        let child = |c: &Child| match c {
            Child::Prim(p) => format!("{p:?}").to_lowercase(),
            Child::Schema(id) => format!("#{id}"),
        };
        let mut ids: Vec<u32> = self.types.types.keys().copied().collect();
        ids.sort_unstable();
        serde_json::Value::Array(
            ids.into_iter()
                .map(|id| {
                    let fields: Vec<serde_json::Value> = self.types.types[&id]
                        .fields
                        .iter()
                        .enumerate()
                        .map(|(index, f)| {
                            let ty = match &f.ty {
                                FieldTy::Prim(p) => format!("{p:?}").to_lowercase(),
                                FieldTy::Ref(t) => format!("ref:#{t}"),
                                FieldTy::Coll(k, c) => format!("{k:?}:{}", child(c)).to_lowercase(),
                            };
                            serde_json::json!({"index": index, "name": f.name, "type": ty})
                        })
                        .collect();
                    serde_json::json!({"id": id, "fields": fields})
                })
                .collect(),
        )
    }

    /// How many structures the reference table holds (the root, every entry, every array): what
    /// the soak test watches to prove that nothing accumulates.
    #[doc(hidden)]
    pub fn live_refs(&self) -> usize {
        self.tree.nodes.len()
    }

    /// How many frames have been dropped whole.
    pub fn dropped_frames(&self) -> u64 {
        self.dropped
    }
}

/// Reads the type list out of the decoded `Reflection` tree.
fn extract(tree: &Tree) -> Result<(Vec<RawType>, u32), String> {
    let Some(Node::Schema(root)) = tree.nodes.get(&0) else {
        return Err("reflection has no root".to_owned());
    };
    let num = |v: Option<&Option<Value>>| match v {
        Some(Some(Value::Num(f))) => Some(*f),
        _ => None,
    };
    let text = |v: Option<&Option<Value>>| match v {
        Some(Some(Value::Str(s))) => Some(s.clone()),
        _ => None,
    };
    let items = |id: Option<&Option<Value>>| -> Vec<u32> {
        let Some(Some(Value::Ref(a))) = id else {
            return Vec::new();
        };
        match tree.nodes.get(a) {
            Some(Node::Array(arr)) => arr
                .items
                .iter()
                .flatten()
                .filter_map(Value::as_ref_id)
                .collect(),
            _ => Vec::new(),
        }
    };
    let root_type = num(root.fields.get(1))
        .map(|f| prim::f64_to_u32(f).ok_or_else(|| format!("root type {f} is not a type id")))
        .transpose()?
        .unwrap_or(0);
    let mut raw = Vec::new();
    for tid in items(root.fields.first()) {
        let Some(Node::Schema(t)) = tree.nodes.get(&tid) else {
            continue;
        };
        let id = num(t.fields.first())
            .and_then(prim::f64_to_u32)
            .ok_or_else(|| "a reflection type has no id".to_owned())?;
        let extends = num(t.fields.get(1))
            .map(|f| prim::f64_to_u32(f).ok_or_else(|| format!("type {id} extends {f}")))
            .transpose()?;
        let mut fields = Vec::new();
        for fid in items(t.fields.get(2)) {
            let Some(Node::Schema(f)) = tree.nodes.get(&fid) else {
                continue;
            };
            fields.push(RawField {
                name: text(f.fields.first()).unwrap_or_default(),
                ty: text(f.fields.get(1)).unwrap_or_default(),
                referenced: num(f.fields.get(2)),
                child_primitive: text(f.fields.get(3)),
                quantized: matches!(f.fields.get(4), Some(Some(Value::Ref(_)))),
            });
        }
        raw.push(RawType {
            id,
            extends,
            fields,
        });
    }
    Ok((raw, root_type))
}

/// The events between two mirrors (a resync). Removals first, then adds and changes in key order.
fn diff_events(old: &RoomState, new: &RoomState) -> Vec<StateEvent> {
    fn coll<T: Clone + PartialEq>(
        c: Collection,
        old: &std::collections::BTreeMap<String, T>,
        new: &std::collections::BTreeMap<String, T>,
        fields: impl Fn(&T, &T) -> Vec<&'static str>,
        zero: T,
        out: &mut Vec<StateEvent>,
    ) {
        for k in old.keys().filter(|k| !new.contains_key(*k)) {
            out.push(StateEvent::Removed(c, k.clone()));
        }
        for (k, v) in new {
            match old.get(k) {
                None => {
                    out.push(StateEvent::Added(c, k.clone()));
                    out.push(StateEvent::Changed(c, k.clone(), fields(v, &zero)));
                }
                Some(o) if o != v => out.push(StateEvent::Changed(c, k.clone(), fields(v, o))),
                Some(_) => {}
            }
        }
    }
    let mut out = Vec::new();
    coll(
        Collection::Characters,
        &old.characters,
        &new.characters,
        |a, b| a.changed_fields(b),
        Default::default(),
        &mut out,
    );
    coll(
        Collection::Pets,
        &old.pets,
        &new.pets,
        |a, b| a.changed_fields(b),
        Default::default(),
        &mut out,
    );
    coll(
        Collection::Karts,
        &old.karts,
        &new.karts,
        |a, b| a.changed_fields(b),
        Default::default(),
        &mut out,
    );
    coll(
        Collection::TvScreens,
        &old.tv_screens,
        &new.tv_screens,
        |a, b| a.changed_fields(b),
        Default::default(),
        &mut out,
    );
    if old.race != new.race {
        out.push(StateEvent::RaceChanged);
    }
    if old.furniture_on != new.furniture_on {
        out.push(StateEvent::FurnitureOnChanged);
    }
    if old.slicks != new.slicks {
        out.push(StateEvent::SlicksChanged);
    }
    out
}
