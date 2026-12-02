//! The decode loop: `Decoder.decode` of `@colyseus/schema` 5.0.19 ported operation by operation,
//! writing the typed mirror by field name as it goes.
//!
//! One body of code serves two passes. A **dry** pass parses the whole frame, tracking only which
//! refIds come to exist and of what kind, and touches nothing; if it fails the frame is dropped
//! and the decoder is exactly as it was. The **real** pass then runs the same code with mutation
//! switched on and cannot fail structurally, because it consumes the same bytes the same way.
//! That is what makes "a decode error drops the patch" atomic without cloning the tree.

use super::tree::{ArrayNode, MapNode, Node, OrderedMap, Role, SchemaNode, SetNode, Tree};
use super::types::{Child, CollKind, FieldTy, Prim, ReadError, TypeTable};
use super::value::Value;
use crate::prim::{Eof, Reader};
use crate::state::{
    CharacterSync, Collection, KartSync, Notes, PetSync, RaceSync, RoomState, StateEvent,
    TvScreenSync,
};
use pa_shared::enums::Direction;
use std::collections::{HashMap, HashSet};

const OP_ADD: u8 = 0x80;
const OP_DELETE: u8 = 0x40;
const OP_DELETE_AND_MOVE: u8 = 0x60;
const OP_DELETE_AND_ADD: u8 = 0xC0;
const OP_CLEAR: u8 = 10;
const OP_REVERSE: u8 = 15;
const OP_DELETE_BY_REFID: u8 = 33;
const OP_ADD_BY_REFID: u8 = 129;
const SWITCH: u8 = 0xFF;
const TYPE_ID: u8 = 213;

/// Array positions beyond this are refused: a gap-write allocates the gap.
const MAX_ARRAY_INDEX: u32 = 1 << 18;

/// Why a frame could not be decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DecodeError {
    Eof,
    Unsupported(String),
    Malformed(String),
}

impl From<Eof> for DecodeError {
    fn from(_: Eof) -> Self {
        DecodeError::Eof
    }
}

impl From<ReadError> for DecodeError {
    fn from(e: ReadError) -> Self {
        match e {
            ReadError::Eof => DecodeError::Eof,
            ReadError::Unsupported(t) => DecodeError::Unsupported(t),
        }
    }
}

impl DecodeError {
    /// `(class, detail)` of the report.
    pub(crate) fn describe(&self) -> (&'static str, String) {
        match self {
            DecodeError::Eof => ("truncated", "the frame ended inside a value".to_owned()),
            DecodeError::Unsupported(t) => {
                ("unsupported", format!("field type {t:?} cannot be decoded"))
            }
            DecodeError::Malformed(m) => ("malformed", m.clone()),
        }
    }
}

/// How a structure is shaped, as far as parsing a frame needs to know.
#[derive(Debug, Clone)]
enum Kind {
    Schema(u32),
    Map(Child),
    Array(Child),
    Set(CollKind, Child),
}

impl Kind {
    fn of(n: &Node) -> Kind {
        match n {
            Node::Schema(s) => Kind::Schema(s.ty),
            Node::Map(m) => Kind::Map(m.child.clone()),
            Node::Array(a) => Kind::Array(a.child.clone()),
            Node::Set(s) => Kind::Set(s.kind, s.child.clone()),
        }
    }
}

/// The type a slot holds.
#[derive(Debug, Clone, Copy)]
enum SlotTy<'t> {
    Prim(&'t Prim),
    Schema(u32),
    Coll(CollKind, &'t Child),
}

impl<'t> SlotTy<'t> {
    fn of_field(t: &'t FieldTy) -> SlotTy<'t> {
        match t {
            FieldTy::Prim(p) => SlotTy::Prim(p),
            FieldTy::Ref(id) => SlotTy::Schema(*id),
            FieldTy::Coll(k, c) => SlotTy::Coll(*k, c),
        }
    }

    fn of_child(c: &'t Child) -> SlotTy<'t> {
        match c {
            Child::Prim(p) => SlotTy::Prim(p),
            Child::Schema(id) => SlotTy::Schema(*id),
        }
    }
}

/// Where a change happened inside its structure.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Key {
    Field(usize),
    Entry(Option<String>),
    Index(u32),
}

/// One entry of the JS decoder's `allChanges`.
#[derive(Debug, Clone)]
pub(crate) struct Change {
    pub ref_id: u32,
    pub op: u8,
    pub key: Key,
    pub prev: Option<Value>,
    pub value: Option<Value>,
}

/// One pass over one frame.
pub(crate) struct Run<'a> {
    types: &'a TypeTable,
    tree: &'a mut Tree,
    typed: &'a mut RoomState,
    notes: &'a mut Notes,
    dry: bool,
    overlay: HashMap<u32, Kind>,
    pub changes: Vec<Change>,
    cur: u32,
    dirty_arrays: HashSet<u32>,
}

impl<'a> Run<'a> {
    pub(crate) fn new(
        types: &'a TypeTable,
        tree: &'a mut Tree,
        typed: &'a mut RoomState,
        notes: &'a mut Notes,
        dry: bool,
    ) -> Run<'a> {
        Run {
            types,
            tree,
            typed,
            notes,
            dry,
            overlay: HashMap::new(),
            changes: Vec::new(),
            cur: 0,
            dirty_arrays: HashSet::new(),
        }
    }

    // ------------------------------------------------------------------ reference table

    fn has(&self, id: u32) -> bool {
        self.tree.has(id) || self.overlay.contains_key(&id)
    }

    fn kind(&self, id: u32) -> Option<Kind> {
        self.overlay
            .get(&id)
            .cloned()
            .or_else(|| self.tree.nodes.get(&id).map(Kind::of))
    }

    fn create(&mut self, id: u32, kind: Kind) {
        if self.dry {
            self.overlay.insert(id, kind);
            return;
        }
        let node = match kind {
            Kind::Schema(ty) => {
                let n = self.types.get(ty).map_or(0, |t| t.fields.len());
                Node::Schema(SchemaNode {
                    ty,
                    fields: vec![None; n],
                    role: Role::None,
                })
            }
            Kind::Map(child) => Node::Map(MapNode {
                child,
                role: Role::None,
                keys: HashMap::new(),
                items: OrderedMap::default(),
            }),
            Kind::Array(child) => Node::Array(ArrayNode {
                child,
                role: Role::None,
                items: Vec::new(),
                needs_compaction: false,
            }),
            Kind::Set(kind, child) => Node::Set(SetNode {
                kind,
                child,
                items: OrderedMap::default(),
            }),
        };
        self.tree.nodes.insert(id, node);
    }

    fn release(&mut self, id: u32) {
        if !self.dry && !self.tree.remove_ref(id) {
            self.notes.once(
                "refcount",
                "",
                format!("released refId {id} that has no references"),
            );
        }
    }

    fn note(&mut self, what: &str, detail: String) {
        if !self.dry {
            self.notes.once(what, "", detail);
        }
    }

    // ------------------------------------------------------------------ the loop

    /// Decodes one frame body (`Decoder.decode`).
    pub(crate) fn run(&mut self, bytes: &[u8]) -> Result<(), DecodeError> {
        let mut r = Reader::new(bytes);
        self.cur = 0;
        while r.pos < bytes.len() {
            if bytes[r.pos] == SWITCH {
                r.pos += 1;
                self.end_struct(self.cur);
                let next = r.index()?;
                match next.filter(|id| self.has(*id)) {
                    Some(id) => self.cur = id,
                    None => {
                        self.note(
                            "unknown-ref",
                            format!("switch to unknown refId {next:?}; skipped"),
                        );
                        self.skip_structure(&mut r);
                    }
                }
                continue;
            }
            let kind = self.kind(self.cur).ok_or_else(|| {
                DecodeError::Malformed(format!("current refId {} vanished", self.cur))
            })?;
            let mismatch = match kind {
                Kind::Schema(ty) => self.schema_op(&mut r, ty)?,
                Kind::Map(child) => self.keyvalue_op(&mut r, true, &child)?,
                Kind::Set(_, child) => self.keyvalue_op(&mut r, false, &child)?,
                Kind::Array(child) => self.array_op(&mut r, &child)?,
            };
            if mismatch {
                self.note(
                    "definition-mismatch",
                    "a field index the type does not define; skipped".to_owned(),
                );
                self.skip_structure(&mut r);
            }
        }
        self.end_struct(self.cur);
        Ok(())
    }

    /// `skipCurrentStructure`: drop bytes until the next switch to a refId we know.
    fn skip_structure(&mut self, r: &mut Reader<'_>) {
        while r.pos < r.b.len() {
            if r.b[r.pos] == SWITCH {
                let mut look = Reader::at(r.b, r.pos + 1);
                if let Ok(Some(id)) = look.index()
                    && self.has(id)
                {
                    break;
                }
            }
            r.pos += 1;
        }
    }

    /// The close of a structure's operations: holes of an array are removed, and the typed
    /// mirror is rebuilt from it.
    fn end_struct(&mut self, id: u32) {
        if self.dry || !self.dirty_arrays.remove(&id) {
            return;
        }
        if let Some(Node::Array(a)) = self.tree.nodes.get_mut(&id)
            && a.needs_compaction
        {
            a.needs_compaction = false;
            a.items.retain(Option::is_some);
        }
        self.project_array(id);
    }

    // ------------------------------------------------------------------ values

    /// `decodeValue`: what the slot holds after this operation, or `None` for `undefined`. The
    /// caller removes the slot's old entry for a DELETE (`deleteByIndex`).
    fn read_value(
        &mut self,
        op: u8,
        prev: &Option<Value>,
        ty: SlotTy<'_>,
        r: &mut Reader<'_>,
    ) -> Result<Option<Value>, DecodeError> {
        if op & OP_DELETE != 0
            && let Some(Value::Ref(pid)) = prev
        {
            self.release(*pid);
        }
        if op == OP_DELETE {
            return Ok(None);
        }
        match ty {
            SlotTy::Prim(p) => Ok(p.read(r)?),
            SlotTy::Schema(tid) => {
                let id = r
                    .index()?
                    .ok_or_else(|| DecodeError::Malformed("refId is not a number".to_owned()))?;
                let exists = self.has(id);
                if op & OP_ADD == 0 {
                    return Ok(exists.then_some(Value::Ref(id)));
                }
                let mut node_ty = tid;
                if r.peek() == Some(TYPE_ID) {
                    r.pos += 1;
                    let t = r.index()?;
                    if let Some(t) = t.filter(|t| self.types.get(*t).is_some()) {
                        node_ty = t;
                    }
                }
                if !exists {
                    self.create(id, Kind::Schema(node_ty));
                }
                let value = Some(Value::Ref(id));
                let incr = value != *prev || op == OP_DELETE_AND_ADD;
                if !self.dry {
                    self.tree.add_ref(id, incr);
                }
                Ok(value)
            }
            SlotTy::Coll(kind, child) => {
                let id = r
                    .index()?
                    .ok_or_else(|| DecodeError::Malformed("refId is not a number".to_owned()))?;
                let exists = self.has(id);
                if let Some(Value::Ref(pid)) = prev
                    && *pid != id
                {
                    // The field now names another collection: release the old one and
                    // announce the removal of everything in it.
                    if op & OP_DELETE == 0 {
                        self.release(*pid);
                    }
                    if !self.dry {
                        self.push_removals(*pid);
                    }
                }
                if !exists {
                    self.create(
                        id,
                        match kind {
                            CollKind::Map => Kind::Map(child.clone()),
                            CollKind::Array => Kind::Array(child.clone()),
                            k => Kind::Set(k, child.clone()),
                        },
                    );
                }
                let reuses_previous = exists && prev.is_some();
                let incr = !reuses_previous || op == OP_DELETE_AND_ADD;
                if !self.dry {
                    self.tree.add_ref(id, incr);
                }
                Ok(Some(Value::Ref(id)))
            }
        }
    }

    /// DELETE changes for every entry of collection `id` (a replaced collection field, or CLEAR).
    fn push_removals(&mut self, id: u32) {
        let mut out = Vec::new();
        match self.tree.nodes.get(&id) {
            Some(Node::Map(m)) => {
                for (k, v) in m.items.iter() {
                    out.push((Key::Entry(Some(k.clone())), v.clone()));
                }
            }
            Some(Node::Array(a)) => {
                for (i, v) in a.items.iter().enumerate() {
                    if let Some(v) = v {
                        out.push((Key::Index(i as u32), v.clone()));
                    }
                }
            }
            Some(Node::Set(s)) => {
                for (k, v) in s.items.iter() {
                    out.push((Key::Index(k.parse().unwrap_or(0)), v.clone()));
                }
            }
            _ => {}
        }
        for (key, v) in out {
            self.changes.push(Change {
                ref_id: id,
                op: OP_DELETE,
                key,
                prev: Some(v),
                value: None,
            });
        }
    }

    /// `removeChildRefs`: announces and releases every child of a collection, then empties it.
    fn remove_child_refs(&mut self, id: u32) {
        self.push_removals(id);
        let kids: Vec<u32> = self
            .tree
            .nodes
            .get(&id)
            .map(Node::child_refs)
            .unwrap_or_default();
        for k in kids {
            self.release(k);
        }
    }

    // ------------------------------------------------------------------ schema fields

    /// One operation on a schema instance. `Ok(true)` is a definition mismatch.
    fn schema_op(&mut self, r: &mut Reader<'_>, ty: u32) -> Result<bool, DecodeError> {
        let b = r.u8()?;
        let op = (b >> 6) << 6;
        let index = usize::from(b) % if op == 0 { 255 } else { usize::from(op) };
        let types = self.types;
        let Some(field) = types.get(ty).and_then(|t| t.fields.get(index)) else {
            return Ok(true);
        };
        let cur = self.cur;
        let prev = if self.dry {
            None
        } else {
            match self.tree.nodes.get(&cur) {
                Some(Node::Schema(n)) => n.fields.get(index).cloned().flatten(),
                _ => None,
            }
        };
        let value = self.read_value(op, &prev, SlotTy::of_field(&field.ty), r)?;
        if self.dry {
            return Ok(false);
        }
        // deleteByIndex
        if op & OP_DELETE != 0 && op != OP_DELETE_AND_ADD {
            self.set_slot(cur, index, None);
            self.reset_typed_field(cur, &field.name, &prev);
        }
        if let Some(v) = &value {
            self.set_slot(cur, index, Some(v.clone()));
            match v {
                Value::Ref(child) => {
                    self.attach(cur, &field.name, *child, prev.as_ref() != Some(v))
                }
                prim => self.typed_set(cur, &field.name, prim),
            }
        }
        if prev != value {
            self.changes.push(Change {
                ref_id: cur,
                op,
                key: Key::Field(index),
                prev,
                value,
            });
        }
        Ok(false)
    }

    fn set_slot(&mut self, node: u32, index: usize, v: Option<Value>) {
        if let Some(Node::Schema(n)) = self.tree.nodes.get_mut(&node)
            && let Some(slot) = n.fields.get_mut(index)
        {
            *slot = v;
        }
    }

    // ------------------------------------------------------------------ typed mirror

    /// A primitive field of `node` arrived: write it by name into whatever `node` is.
    fn typed_set(&mut self, node: u32, name: &str, v: &Value) {
        let Some(n) = self.tree.nodes.get(&node) else {
            return;
        };
        match n.role() {
            Role::Entry(Collection::Characters, key) => entry_set(
                &mut self.typed.characters,
                key,
                "character",
                name,
                v,
                self.notes,
            ),
            Role::Entry(Collection::Pets, key) => {
                entry_set(&mut self.typed.pets, key, "pet", name, v, self.notes)
            }
            Role::Entry(Collection::Karts, key) => {
                entry_set(&mut self.typed.karts, key, "kart", name, v, self.notes)
            }
            Role::Entry(Collection::TvScreens, key) => {
                if !self.typed.tv_screens.contains_key(key) {
                    self.typed
                        .tv_screens
                        .insert(key.clone(), TvScreenSync::default());
                }
                if let Some(e) = self.typed.tv_screens.get_mut(key) {
                    e.set_named(name, v, self.notes);
                }
            }
            Role::Race => {
                self.typed.race.set_named(name, v, self.notes);
            }
            _ => {}
        }
    }

    /// A DELETE on a field: back to the zero value (a deleted reference also drops what it held).
    fn reset_typed_field(&mut self, node: u32, name: &str, prev: &Option<Value>) {
        let Some(n) = self.tree.nodes.get(&node) else {
            return;
        };
        match n.role() {
            Role::Entry(Collection::Characters, key) => {
                if let Some(e) = self.typed.characters.get_mut(key) {
                    e.reset_named(name);
                }
            }
            Role::Entry(Collection::Pets, key) => {
                if let Some(e) = self.typed.pets.get_mut(key) {
                    e.reset_named(name);
                }
            }
            Role::Entry(Collection::Karts, key) => {
                if let Some(e) = self.typed.karts.get_mut(key) {
                    e.reset_named(name);
                }
            }
            Role::Entry(Collection::TvScreens, key) => {
                if let Some(e) = self.typed.tv_screens.get_mut(key) {
                    if name == "delays" {
                        e.delays.clear();
                    } else {
                        e.reset_named(name);
                    }
                }
            }
            Role::Race => self.typed.race.reset_named(name),
            Role::Root if matches!(prev, Some(Value::Ref(_))) => match name {
                "characters" => self.typed.characters.clear(),
                "pets" => self.typed.pets.clear(),
                "karts" => self.typed.karts.clear(),
                "tvScreens" => self.typed.tv_screens.clear(),
                "race" => self.typed.race = RaceSync::default(),
                "furnitureOn" => self.typed.furniture_on.clear(),
                "slicks" => self.typed.slicks.clear(),
                _ => {}
            },
            _ => {}
        }
    }

    /// `child` now hangs off `parent` as field `name`: decide what it is to the mirror.
    fn attach(&mut self, parent: u32, name: &str, child: u32, changed: bool) {
        let parent_role = self
            .tree
            .nodes
            .get(&parent)
            .map(|n| n.role().clone())
            .unwrap_or_default();
        let role = match (&parent_role, name) {
            (Role::Root, "characters") => Role::Map(Collection::Characters),
            (Role::Root, "pets") => Role::Map(Collection::Pets),
            (Role::Root, "karts") => Role::Map(Collection::Karts),
            (Role::Root, "tvScreens") => Role::Map(Collection::TvScreens),
            (Role::Root, "race") => Role::Race,
            (Role::Root, "furnitureOn") => Role::FurnitureOn,
            (Role::Root, "slicks") => Role::Slicks,
            (Role::Entry(Collection::TvScreens, key), "delays") => Role::TvDelays(key.clone()),
            _ => return,
        };
        let fits = matches!(
            (self.tree.nodes.get(&child), &role),
            (Some(Node::Map(_)), Role::Map(_))
                | (Some(Node::Schema(_)), Role::Race)
                | (
                    Some(Node::Array(_)),
                    Role::FurnitureOn | Role::Slicks | Role::TvDelays(_)
                )
        );
        if !fits {
            self.note(
                "field-type",
                format!("{name} is not the kind of structure this build expects"),
            );
            return;
        }
        if changed {
            match &role {
                Role::Map(c) => self.typed.clear_collection(*c),
                Role::Race => self.typed.race = RaceSync::default(),
                _ => {}
            }
        }
        let is_array = matches!(role, Role::FurnitureOn | Role::Slicks | Role::TvDelays(_));
        if let Some(n) = self.tree.nodes.get_mut(&child) {
            n.set_role(role);
        }
        if is_array {
            self.project_array(child);
        }
    }

    /// Rebuilds the typed list an array stands for.
    fn project_array(&mut self, id: u32) {
        let Some(Node::Array(a)) = self.tree.nodes.get(&id) else {
            return;
        };
        match &a.role {
            Role::FurnitureOn => {
                self.typed.furniture_on = a
                    .items
                    .iter()
                    .flatten()
                    .filter_map(|v| match v {
                        Value::Str(s) => Some(s.clone()),
                        _ => None,
                    })
                    .collect();
            }
            Role::Slicks => {
                self.typed.slicks = a
                    .items
                    .iter()
                    .flatten()
                    .filter_map(|v| match v {
                        Value::Num(f) => crate::prim::f64_to_u32(*f),
                        _ => None,
                    })
                    .collect();
            }
            Role::TvDelays(key) => {
                if let Some(tv) = self.typed.tv_screens.get_mut(key) {
                    tv.delays = a
                        .items
                        .iter()
                        .flatten()
                        .filter_map(|v| match v {
                            Value::Num(f) => {
                                crate::prim::f64_to_u32(*f).and_then(|n| u16::try_from(n).ok())
                            }
                            _ => None,
                        })
                        .collect();
                }
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------------ maps and sets

    /// One operation on a map (`is_map`) or a set, collection or stream. Always `Ok(false)`: a
    /// collection has no definition to mismatch (the shape matches `schema_op`).
    fn keyvalue_op(
        &mut self,
        r: &mut Reader<'_>,
        is_map: bool,
        child: &Child,
    ) -> Result<bool, DecodeError> {
        let op = r.u8()?;
        let id = self.cur;
        if op == OP_CLEAR {
            if !self.dry {
                self.remove_child_refs(id);
                let role = match self.tree.nodes.get_mut(&id) {
                    Some(Node::Map(m)) => {
                        m.items.clear();
                        m.keys.clear();
                        m.role.clone()
                    }
                    Some(Node::Set(s)) => {
                        s.items.clear();
                        Role::None
                    }
                    _ => Role::None,
                };
                if let Role::Map(c) = role {
                    self.typed.clear_collection(c);
                }
            }
            return Ok(false);
        }
        let index = r
            .index()?
            .ok_or_else(|| DecodeError::Malformed("collection index is not a number".to_owned()))?;
        let mut key: Option<String> = None;
        if op & OP_ADD != 0 {
            if is_map {
                let k = r.string()?;
                if !self.dry
                    && let Some(Node::Map(m)) = self.tree.nodes.get_mut(&id)
                {
                    m.keys.insert(index, k.clone());
                }
                key = Some(k);
            }
        } else if is_map
            && !self.dry
            && let Some(Node::Map(m)) = self.tree.nodes.get(&id)
        {
            key = m.keys.get(&index).cloned();
        }
        // Sets are keyed by the decimal wire index.
        let slot_key = if is_map {
            key.clone()
        } else {
            Some(index.to_string())
        };
        let prev = if self.dry {
            None
        } else {
            slot_key
                .as_deref()
                .and_then(|k| match self.tree.nodes.get(&id) {
                    Some(Node::Map(m)) => m.items.get(k).cloned(),
                    Some(Node::Set(s)) => s.items.get(k).cloned(),
                    _ => None,
                })
        };
        let value = self.read_value(op, &prev, SlotTy::of_child(child), r)?;
        if self.dry {
            return Ok(false);
        }
        let role = self
            .tree
            .nodes
            .get(&id)
            .map(|n| n.role().clone())
            .unwrap_or_default();
        // deleteByIndex
        if op & OP_DELETE != 0
            && op != OP_DELETE_AND_ADD
            && let Some(k) = &slot_key
        {
            match self.tree.nodes.get_mut(&id) {
                Some(Node::Map(m)) => {
                    m.items.remove(k);
                    m.keys.remove(&index);
                }
                Some(Node::Set(s)) => {
                    s.items.remove(k);
                }
                _ => {}
            }
            if let Role::Map(c) = &role {
                self.typed.remove_entry(*c, k);
            }
        }
        if let (Some(v), Some(k)) = (&value, &slot_key) {
            match self.tree.nodes.get_mut(&id) {
                Some(Node::Map(m)) => m.items.insert(k.clone(), v.clone()),
                Some(Node::Set(s)) if s.items.get(k).is_none() => {
                    s.items.insert(k.clone(), v.clone());
                }
                _ => {}
            }
            if let (Role::Map(c), Value::Ref(cid)) = (&role, v) {
                if let Some(n @ Node::Schema(_)) = self.tree.nodes.get_mut(cid) {
                    n.set_role(Role::Entry(*c, k.clone()));
                }
                if prev.as_ref() != Some(v) || !self.typed.has_entry(*c, k) {
                    self.typed.new_entry(*c, k);
                }
            }
        }
        if prev != value {
            self.changes.push(Change {
                ref_id: id,
                op,
                key: if is_map {
                    Key::Entry(key)
                } else {
                    Key::Index(index)
                },
                prev,
                value,
            });
        }
        Ok(false)
    }

    // ------------------------------------------------------------------ arrays

    fn array_op(&mut self, r: &mut Reader<'_>, child: &Child) -> Result<bool, DecodeError> {
        let id = self.cur;
        let op = r.u8()?;
        if !self.dry {
            self.dirty_arrays.insert(id);
        }
        let index: u32;
        match op {
            OP_CLEAR => {
                if !self.dry {
                    self.remove_child_refs(id);
                    if let Some(Node::Array(a)) = self.tree.nodes.get_mut(&id) {
                        a.items.clear();
                    }
                }
                return Ok(false);
            }
            OP_REVERSE => {
                if !self.dry
                    && let Some(Node::Array(a)) = self.tree.nodes.get_mut(&id)
                {
                    a.items.reverse();
                }
                return Ok(false);
            }
            OP_DELETE_BY_REFID => {
                let rid = r
                    .index()?
                    .ok_or_else(|| DecodeError::Malformed("refId is not a number".to_owned()))?;
                if self.dry || !self.has(rid) {
                    return Ok(false);
                }
                self.release(rid);
                let pos = match self.tree.nodes.get(&id) {
                    Some(Node::Array(a)) => {
                        a.items.iter().position(|v| *v == Some(Value::Ref(rid)))
                    }
                    _ => None,
                };
                let Some(pos) = pos else {
                    return Ok(false);
                };
                if let Some(Node::Array(a)) = self.tree.nodes.get_mut(&id) {
                    a.items[pos] = None;
                    a.needs_compaction = true;
                }
                self.changes.push(Change {
                    ref_id: id,
                    op: OP_DELETE,
                    key: Key::Index(pos as u32),
                    prev: Some(Value::Ref(rid)),
                    value: None,
                });
                return Ok(false);
            }
            OP_ADD_BY_REFID => {
                let rid = r
                    .index()?
                    .ok_or_else(|| DecodeError::Malformed("refId is not a number".to_owned()))?;
                let mut at = None;
                if !self.dry
                    && self.has(rid)
                    && let Some(Node::Array(a)) = self.tree.nodes.get(&id)
                {
                    at = a.items.iter().position(|v| *v == Some(Value::Ref(rid)));
                }
                index = match at {
                    Some(p) => p as u32,
                    None if self.dry => 0,
                    None => match self.tree.nodes.get(&id) {
                        Some(Node::Array(a)) => a.items.len() as u32,
                        _ => 0,
                    },
                };
            }
            _ => {
                index = r.index()?.ok_or_else(|| {
                    DecodeError::Malformed("array index is not a number".to_owned())
                })?;
                if index > MAX_ARRAY_INDEX {
                    return Err(DecodeError::Malformed(format!(
                        "array index {index} out of range"
                    )));
                }
            }
        }
        let prev = if self.dry {
            None
        } else {
            match self.tree.nodes.get(&id) {
                Some(Node::Array(a)) => a.items.get(index as usize).cloned().flatten(),
                _ => None,
            }
        };
        let value = self.read_value(op, &prev, SlotTy::of_child(child), r)?;
        if self.dry {
            return Ok(false);
        }
        if op & OP_DELETE != 0
            && op != OP_DELETE_AND_ADD
            && let Some(Node::Array(a)) = self.tree.nodes.get_mut(&id)
        {
            if let Some(slot) = a.items.get_mut(index as usize) {
                *slot = None;
            }
            a.needs_compaction = true;
        }
        if let Some(v) = &value
            && prev.as_ref() != Some(v)
            && let Some(Node::Array(a)) = self.tree.nodes.get_mut(&id)
        {
            set_at(a, index as usize, v.clone(), op);
        }
        if prev != value {
            self.changes.push(Change {
                ref_id: id,
                op,
                key: Key::Index(index),
                prev,
                value,
            });
        }
        Ok(false)
    }

    // ------------------------------------------------------------------ events

    /// What the JS callbacks would have fired for these changes, restricted to what the mirror
    /// exposes. `listening` holds the entries that have been announced (and so have an
    /// `onChange` registered); it is updated here.
    pub(crate) fn derive_events(&self, listening: &mut HashSet<u32>) -> Vec<StateEvent> {
        let mut events: Vec<StateEvent> = Vec::new();
        let mut entry_event: HashMap<u32, usize> = HashMap::new();
        let (mut race, mut furniture, mut slicks) = (false, false, false);
        for ch in &self.changes {
            let Some(node) = self.tree.nodes.get(&ch.ref_id) else {
                continue;
            };
            match node.role() {
                Role::Map(coll) => {
                    let Key::Entry(Some(key)) = &ch.key else {
                        continue;
                    };
                    let added = if ch.op & OP_DELETE != 0 {
                        if ch.prev.is_some() {
                            events.push(StateEvent::Removed(*coll, key.clone()));
                        }
                        ch.op & OP_ADD != 0
                    } else {
                        ch.op & OP_ADD != 0 && ch.prev != ch.value
                    };
                    if added {
                        events.push(StateEvent::Added(*coll, key.clone()));
                        if let Some(Value::Ref(c)) = &ch.value {
                            listening.insert(*c);
                        }
                    }
                }
                Role::Entry(coll, key) if listening.contains(&ch.ref_id) => {
                    let at = *entry_event.entry(ch.ref_id).or_insert_with(|| {
                        events.push(StateEvent::Changed(*coll, key.clone(), Vec::new()));
                        events.len() - 1
                    });
                    if let (Key::Field(idx), Node::Schema(s)) = (&ch.key, node) {
                        let wire = self
                            .types
                            .get(s.ty)
                            .and_then(|t| t.fields.get(*idx))
                            .map(|f| f.name.as_str());
                        let known = wire.and_then(|w| match coll {
                            Collection::Characters => CharacterSync::static_name(w),
                            Collection::Pets => PetSync::static_name(w),
                            Collection::Karts => KartSync::static_name(w),
                            Collection::TvScreens => TvScreenSync::static_name(w),
                        });
                        if let (Some(name), StateEvent::Changed(_, _, names)) =
                            (known, &mut events[at])
                            && !names.contains(&name)
                        {
                            names.push(name);
                        }
                    }
                }
                Role::Race => race = true,
                Role::FurnitureOn => furniture = true,
                Role::Slicks => slicks = true,
                Role::Root => {
                    if let Key::Field(idx) = &ch.key
                        && let Node::Schema(s) = node
                    {
                        match self
                            .types
                            .get(s.ty)
                            .and_then(|t| t.fields.get(*idx))
                            .map(|f| f.name.as_str())
                        {
                            Some("race") => race = true,
                            Some("furnitureOn") => furniture = true,
                            Some("slicks") => slicks = true,
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        // Once per patch, after the entry events (their order against these is not observable
        // in the JS callbacks, which do not hook these structures).
        if race {
            events.push(StateEvent::RaceChanged);
        }
        if furniture {
            events.push(StateEvent::FurnitureOnChanged);
        }
        if slicks {
            events.push(StateEvent::SlicksChanged);
        }
        events
    }
}

/// `ArraySchema.$setAt`.
fn set_at(a: &mut ArrayNode, index: usize, value: Value, op: u8) {
    let occupied = a.items.get(index).is_some_and(Option::is_some);
    if op == OP_ADD && occupied {
        // An ADD at an occupied position is an insert: everything after moves up.
        a.items.insert(index, Some(value));
    } else if op == OP_DELETE_AND_MOVE {
        if index < a.items.len() {
            a.items.remove(index);
        }
        put(a, index, value);
    } else {
        put(a, index, value);
    }
}

fn put(a: &mut ArrayNode, index: usize, value: Value) {
    if index > a.items.len() {
        a.needs_compaction = true; // a gap-write leaves holes
    }
    if index >= a.items.len() {
        a.items.resize(index + 1, None);
    }
    a.items[index] = Some(value);
}

/// Writes one field of a map entry, creating the entry if the mirror lacks it.
fn entry_set<T: crate::state::Synced>(
    map: &mut std::collections::BTreeMap<String, T>,
    key: &str,
    label: &str,
    name: &str,
    v: &Value,
    notes: &mut Notes,
) {
    if !map.contains_key(key) {
        map.insert(key.to_owned(), T::default());
    }
    let Some(e) = map.get_mut(key) else {
        return;
    };
    if name == "dir"
        && let Some(slot) = e.dir_slot()
    {
        match v {
            Value::Num(f) if f.fract() == 0.0 && (0.0..=255.0).contains(f) => {
                let (d, bad) = Direction::from_synced(*f as u8);
                *slot = d.as_i32() as u8;
                if bad {
                    notes.state_mismatch(Direction::mismatch_text(label, *f as u8));
                }
            }
            _ => notes.field_mismatch(label, "dir"),
        }
        return;
    }
    e.set_named(name, v, notes);
}
