use std::fmt::Write as _;

#[derive(Debug, Clone, PartialEq)]
pub enum PhpKey {
    Int(i64),
    Str(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum PhpValue {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Array(Vec<(PhpKey, PhpValue)>),
}

impl PhpValue {
    pub fn serialize(&self) -> String {
        let mut out = String::new();
        self.write_to(&mut out);
        out
    }

    fn write_to(&self, out: &mut String) {
        match self {
            PhpValue::Null => out.push_str("N;"),
            PhpValue::Bool(value) => {
                let _ = write!(out, "b:{};", u8::from(*value));
            }
            PhpValue::Int(value) => {
                let _ = write!(out, "i:{value};");
            }
            PhpValue::Float(value) => write_float(out, *value),
            PhpValue::Str(value) => write_str(out, value),
            PhpValue::Array(entries) => {
                let _ = write!(out, "a:{}:{{", entries.len());
                for (key, value) in entries {
                    match key {
                        PhpKey::Int(index) => {
                            let _ = write!(out, "i:{index};");
                        }
                        PhpKey::Str(name) => write_str(out, name),
                    }
                    value.write_to(out);
                }
                out.push('}');
            }
        }
    }
}

fn write_str(out: &mut String, value: &str) {
    let _ = write!(out, "s:{}:\"{}\";", value.len(), value);
}

fn write_float(out: &mut String, value: f64) {
    if value.is_nan() {
        out.push_str("d:NAN;");
    } else if value.is_infinite() {
        out.push_str(if value > 0.0 { "d:INF;" } else { "d:-INF;" });
    } else {
        let _ = write!(out, "d:{value};");
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PhpArray(Vec<(PhpKey, PhpValue)>);

impl PhpArray {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(mut self, key: impl Into<String>, value: impl Into<PhpValue>) -> Self {
        self.insert(key, value);
        self
    }

    pub fn insert(&mut self, key: impl Into<String>, value: impl Into<PhpValue>) {
        self.insert_key(PhpKey::Str(key.into()), value.into());
    }

    pub fn set_index(mut self, key: i64, value: impl Into<PhpValue>) -> Self {
        self.insert_key(PhpKey::Int(key), value.into());
        self
    }

    pub fn insert_index(&mut self, key: i64, value: impl Into<PhpValue>) {
        self.insert_key(PhpKey::Int(key), value.into());
    }

    fn insert_key(&mut self, key: PhpKey, value: PhpValue) {
        match self.0.iter_mut().find(|(existing, _)| *existing == key) {
            Some(entry) => entry.1 = value,
            None => self.0.push((key, value)),
        }
    }

    pub fn list<I, V>(items: I) -> Self
    where
        I: IntoIterator<Item = V>,
        V: Into<PhpValue>,
    {
        Self(
            items
                .into_iter()
                .enumerate()
                .map(|(index, value)| (PhpKey::Int(index as i64), value.into()))
                .collect(),
        )
    }

    pub fn serialize(self) -> String {
        PhpValue::from(self).serialize()
    }
}

impl From<PhpArray> for PhpValue {
    fn from(array: PhpArray) -> Self {
        PhpValue::Array(array.0)
    }
}

impl From<bool> for PhpValue {
    fn from(value: bool) -> Self {
        PhpValue::Bool(value)
    }
}

macro_rules! impl_from_int {
    ($($t:ty),*) => {$(
        impl From<$t> for PhpValue {
            fn from(value: $t) -> Self {
                PhpValue::Int(value as i64)
            }
        }
    )*};
}
impl_from_int!(i8, i16, i32, i64, u8, u16, u32);

impl From<f64> for PhpValue {
    fn from(value: f64) -> Self {
        PhpValue::Float(value)
    }
}

impl From<&str> for PhpValue {
    fn from(value: &str) -> Self {
        PhpValue::Str(value.to_owned())
    }
}

impl From<String> for PhpValue {
    fn from(value: String) -> Self {
        PhpValue::Str(value)
    }
}

impl<T: Into<PhpValue>> From<Option<T>> for PhpValue {
    fn from(value: Option<T>) -> Self {
        value.map_or(PhpValue::Null, Into::into)
    }
}
