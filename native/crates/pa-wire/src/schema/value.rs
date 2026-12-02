//! The values a schema field, map entry or array item can hold.

/// One decoded value. `Ref` names a child structure by its refId.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    /// `number`, every integer width and both float widths.
    Num(f64),
    /// `string`.
    Str(String),
    /// `boolean`.
    Bool(bool),
    /// A structure in the reference table.
    Ref(u32),
}

impl Value {
    pub(crate) fn as_ref_id(&self) -> Option<u32> {
        match self {
            Value::Ref(id) => Some(*id),
            _ => None,
        }
    }
}
