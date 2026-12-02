//! The type table: what the JOIN_ROOM reflection says each structure looks like, flattened so a
//! field index maps to a name and a wire type (wire.md §3.9.1), and the bootstrap schema the
//! reflection itself is written in.

use super::value::Value;
use crate::prim::Reader;
use std::collections::{HashMap, HashSet};

/// A primitive wire type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Prim {
    String,
    Boolean,
    Number,
    Int8,
    Uint8,
    Int16,
    Uint16,
    Int32,
    Uint32,
    Int64,
    Uint64,
    Float32,
    Float64,
    BigInt64,
    BigUint64,
    /// A type name this build cannot decode (`quantized`, a future one): the field is known by
    /// name but a value for it cannot be read.
    Unsupported(String),
}

impl Prim {
    pub(crate) fn parse(s: &str) -> Prim {
        match s {
            "string" => Prim::String,
            "boolean" => Prim::Boolean,
            "number" => Prim::Number,
            "int8" => Prim::Int8,
            "uint8" => Prim::Uint8,
            "int16" => Prim::Int16,
            "uint16" => Prim::Uint16,
            "int32" => Prim::Int32,
            "uint32" => Prim::Uint32,
            "int64" => Prim::Int64,
            "uint64" => Prim::Uint64,
            "float32" => Prim::Float32,
            "float64" => Prim::Float64,
            "bigint64" => Prim::BigInt64,
            "biguint64" => Prim::BigUint64,
            other => Prim::Unsupported(other.to_owned()),
        }
    }

    /// Reads one value. `Ok(None)` is JS `undefined` (an odd prefix of a `number`).
    pub(crate) fn read(&self, r: &mut Reader<'_>) -> Result<Option<Value>, ReadError> {
        Ok(Some(match self {
            Prim::String => Value::Str(r.string()?),
            Prim::Boolean => Value::Bool(r.bool()?),
            Prim::Number => match r.number()? {
                Some(f) => Value::Num(f),
                None => return Ok(None),
            },
            Prim::Int8 => Value::Num(f64::from(r.i8()?)),
            Prim::Uint8 => Value::Num(f64::from(r.u8()?)),
            Prim::Int16 => Value::Num(f64::from(r.i16()?)),
            Prim::Uint16 => Value::Num(f64::from(r.u16()?)),
            Prim::Int32 => Value::Num(f64::from(r.i32()?)),
            Prim::Uint32 => Value::Num(f64::from(r.u32()?)),
            Prim::Int64 => Value::Num(r.i64_js()?),
            Prim::Uint64 => Value::Num(r.u64_js()?),
            Prim::Float32 => Value::Num(f64::from(r.f32()?)),
            Prim::Float64 => Value::Num(r.f64()?),
            Prim::BigInt64 => {
                let lo = u64::from(r.u32()?);
                let hi = u64::from(r.u32()?);
                Value::Num(((hi << 32) | lo) as i64 as f64)
            }
            Prim::BigUint64 => {
                let lo = u64::from(r.u32()?);
                let hi = u64::from(r.u32()?);
                Value::Num(((hi << 32) | lo) as f64)
            }
            Prim::Unsupported(name) => return Err(ReadError::Unsupported(name.clone())),
        }))
    }
}

/// Why a primitive could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReadError {
    Eof,
    Unsupported(String),
}

impl From<crate::prim::Eof> for ReadError {
    fn from(_: crate::prim::Eof) -> Self {
        ReadError::Eof
    }
}

/// The kind of a collection field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CollKind {
    Map,
    Array,
    Set,
    Collection,
    Stream,
}

impl CollKind {
    fn parse(s: &str) -> Option<CollKind> {
        Some(match s {
            "map" => CollKind::Map,
            "array" => CollKind::Array,
            "set" => CollKind::Set,
            "collection" => CollKind::Collection,
            "stream" => CollKind::Stream,
            _ => return None,
        })
    }
}

/// What a collection holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Child {
    Prim(Prim),
    /// A structure of this type id.
    Schema(u32),
}

/// The wire type of one field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FieldTy {
    Prim(Prim),
    /// A child structure of this type id.
    Ref(u32),
    Coll(CollKind, Child),
}

/// One field of a flattened type.
#[derive(Debug, Clone)]
pub(crate) struct FieldDef {
    pub name: String,
    pub ty: FieldTy,
}

/// A type with its ancestors' fields first, indices consecutive from 0.
#[derive(Debug, Clone, Default)]
pub(crate) struct TypeDef {
    pub fields: Vec<FieldDef>,
}

/// Every type of one session.
#[derive(Debug, Clone)]
pub(crate) struct TypeTable {
    pub types: HashMap<u32, TypeDef>,
    pub root: u32,
}

/// Field indices must stay below 63: `0xFF` is the structure switch (`DELETE_AND_ADD | 63`).
const MAX_FIELDS: usize = 63;

impl TypeTable {
    pub(crate) fn get(&self, id: u32) -> Option<&TypeDef> {
        self.types.get(&id)
    }

    /// The schema `Reflection` is written in (`Reflection.ts`). Ids are local to this table.
    pub(crate) fn bootstrap() -> TypeTable {
        let f = |name: &str, ty: FieldTy| FieldDef {
            name: name.to_owned(),
            ty,
        };
        let num = || FieldTy::Prim(Prim::Number);
        let string = || FieldTy::Prim(Prim::String);
        let mut types = HashMap::new();
        types.insert(
            0,
            TypeDef {
                fields: vec![
                    f("types", FieldTy::Coll(CollKind::Array, Child::Schema(1))),
                    f("rootType", num()),
                ],
            },
        );
        types.insert(
            1,
            TypeDef {
                fields: vec![
                    f("id", num()),
                    f("extendsId", num()),
                    f("fields", FieldTy::Coll(CollKind::Array, Child::Schema(2))),
                ],
            },
        );
        types.insert(
            2,
            TypeDef {
                fields: vec![
                    f("name", string()),
                    f("type", string()),
                    f("referencedType", num()),
                    f("childPrimitive", string()),
                    f("quantized", FieldTy::Ref(3)),
                ],
            },
        );
        types.insert(
            3,
            TypeDef {
                fields: vec![
                    f("min", FieldTy::Prim(Prim::Float64)),
                    f("max", FieldTy::Prim(Prim::Float64)),
                    f("bits", FieldTy::Prim(Prim::Uint8)),
                    f("mode", FieldTy::Prim(Prim::Uint8)),
                ],
            },
        );
        TypeTable { types, root: 0 }
    }
}

/// What the reflection said about one field, before flattening.
#[derive(Debug, Clone)]
pub(crate) struct RawField {
    pub name: String,
    pub ty: String,
    pub referenced: Option<f64>,
    pub child_primitive: Option<String>,
    pub quantized: bool,
}

/// What the reflection said about one type.
#[derive(Debug, Clone)]
pub(crate) struct RawType {
    pub id: u32,
    pub extends: Option<u32>,
    pub fields: Vec<RawField>,
}

/// Flattens the reflection into a [`TypeTable`] (`Reflection.decode`, second pass).
pub(crate) fn build_table(raw: &[RawType], root: u32) -> Result<TypeTable, String> {
    let by_id: HashMap<u32, &RawType> = raw.iter().map(|t| (t.id, t)).collect();
    let mut types = HashMap::new();
    for t in raw {
        // Ancestors, nearest first; refuse a cycle.
        let mut chain = vec![t];
        let mut seen = HashSet::from([t.id]);
        let mut cur = t;
        while let Some(p) = cur.extends {
            let parent = by_id
                .get(&p)
                .ok_or_else(|| format!("type {} extends unknown type {p}", t.id))?;
            if !seen.insert(p) {
                return Err(format!("type {} has an inheritance cycle", t.id));
            }
            chain.push(parent);
            cur = parent;
        }
        let mut fields = Vec::new();
        for level in chain.iter().rev() {
            for f in &level.fields {
                fields.push(field_def(f, &by_id)?);
            }
        }
        if fields.len() > MAX_FIELDS {
            return Err(format!("type {} has {} fields", t.id, fields.len()));
        }
        types.insert(t.id, TypeDef { fields });
    }
    if !types.contains_key(&root) {
        return Err(format!("root type {root} is not in the reflection"));
    }
    Ok(TypeTable { types, root })
}

fn field_def(f: &RawField, by_id: &HashMap<u32, &RawType>) -> Result<FieldDef, String> {
    let known =
        |id: f64| -> Option<u32> { crate::prim::f64_to_u32(id).filter(|i| by_id.contains_key(i)) };
    let ty = if f.quantized {
        FieldTy::Prim(Prim::Unsupported("quantized".to_owned()))
    } else if let Some(r) = f.referenced {
        // A schema child by type id; a primitive child (referencedType -1) rides childPrimitive.
        let child = if r >= 0.0 {
            match known(r) {
                Some(id) => Child::Schema(id),
                None => return Err(format!("field {} refers to unknown type {r}", f.name)),
            }
        } else {
            Child::Prim(Prim::parse(f.child_primitive.as_deref().unwrap_or("")))
        };
        if f.ty == "ref" {
            match child {
                Child::Schema(id) => FieldTy::Ref(id),
                Child::Prim(p) => FieldTy::Prim(p),
            }
        } else if let Some(kind) = CollKind::parse(&f.ty) {
            FieldTy::Coll(kind, child)
        } else {
            return Err(format!(
                "field {} has unknown collection type {}",
                f.name, f.ty
            ));
        }
    } else {
        FieldTy::Prim(Prim::parse(&f.ty))
    };
    Ok(FieldDef {
        name: f.name.clone(),
        ty,
    })
}
