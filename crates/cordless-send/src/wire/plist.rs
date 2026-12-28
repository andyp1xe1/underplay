// Binary property lists (`bplist00`).

use std::collections::HashMap;

use super::{Malformed, Result};

const MAX_DEPTH: usize = 64;
const MAX_VALUES: usize = 100_000;
const MAX_CONTENT: usize = 16 << 20;

const MAGIC: &[u8] = b"bplist00";
// 6 unused bytes, offset size, reference size, then object count, top object and
// offset table position as big-endian u64.
const TRAILER: usize = 32;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Plist {
    Null,
    Bool(bool),
    Integer(i128),
    Real(f64),
    Data(Vec<u8>),
    String(String),
    Array(Vec<Plist>),
    Dict(Dict),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Dict(Vec<(String, Plist)>);

impl Dict {
    pub(crate) fn get(&self, key: &str) -> Option<&Plist> {
        self.0.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub(crate) fn insert(&mut self, key: &str, value: impl Into<Plist>) {
        let value = value.into();
        match self.0.iter_mut().find(|(k, _)| k == key) {
            Some((_, v)) => *v = value,
            None => self.0.push((key.to_owned(), value)),
        }
    }
}

#[cfg(test)]
impl Dict {
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &Plist)> {
        self.0.iter().map(|(k, v)| (&k[..], v))
    }
    pub(crate) fn get_mut(&mut self, key: &str) -> Option<&mut Plist> {
        self.0.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub(crate) fn remove(&mut self, key: &str) {
        self.0.retain(|(k, _)| k != key);
    }
}

#[cfg(test)]
impl Plist {
    pub(crate) fn as_dict_mut(&mut self) -> Option<&mut Dict> {
        match self {
            Plist::Dict(d) => Some(d),
            _ => None,
        }
    }
}

#[cfg(test)]
impl FromIterator<(String, Plist)> for Dict {
    fn from_iter<I: IntoIterator<Item = (String, Plist)>>(items: I) -> Dict {
        Dict(items.into_iter().collect())
    }
}

impl Plist {
    pub(crate) fn dict() -> Plist {
        Plist::Dict(Dict::default())
    }

    pub(crate) fn with(mut self, key: &str, value: impl Into<Plist>) -> Plist {
        if let Plist::Dict(d) = &mut self {
            d.insert(key, value);
        }
        self
    }

    pub(crate) fn with_opt(self, key: &str, value: Option<impl Into<Plist>>) -> Plist {
        match value {
            Some(v) => self.with(key, v),
            None => self,
        }
    }

    pub(crate) fn array(items: impl IntoIterator<Item = impl Into<Plist>>) -> Plist {
        Plist::Array(items.into_iter().map(Into::into).collect())
    }

    pub(crate) fn data(bytes: impl Into<Vec<u8>>) -> Plist {
        Plist::Data(bytes.into())
    }

    pub(crate) fn get(&self, key: &str) -> Option<&Plist> {
        self.as_dict()?.get(key)
    }

    pub(crate) fn as_dict(&self) -> Option<&Dict> {
        match self {
            Plist::Dict(d) => Some(d),
            _ => None,
        }
    }

    pub(crate) fn as_array(&self) -> Option<&[Plist]> {
        match self {
            Plist::Array(a) => Some(a),
            _ => None,
        }
    }

    pub(crate) fn as_bool(&self) -> Option<bool> {
        match self {
            Plist::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub(crate) fn as_i128(&self) -> Option<i128> {
        match self {
            Plist::Integer(i) => Some(*i),
            _ => None,
        }
    }

    pub(crate) fn as_f64(&self) -> Option<f64> {
        match self {
            Plist::Real(r) => Some(*r),
            Plist::Integer(i) => Some(*i as f64),
            _ => None,
        }
    }

    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Plist::String(s) => Some(s),
            _ => None,
        }
    }

    pub(crate) fn as_data(&self) -> Option<&[u8]> {
        match self {
            Plist::Data(d) => Some(d),
            _ => None,
        }
    }

    pub(crate) fn from_bytes(file: &[u8]) -> Result<Plist> {
        Reader::open(file)?.value(None, 0)
    }

    pub(crate) fn to_bytes(&self) -> Vec<u8> {
        write(self)
    }
}

macro_rules! from {
    ($($from:ty => $v:ident $to:expr;)*) => {$(
        impl From<$from> for Plist {
            fn from($v: $from) -> Plist { $to }
        }
    )*};
}
from! {
    bool => v Plist::Bool(v);
    i64 => v Plist::Integer(v.into());
    u16 => v Plist::Integer(v.into());
    u32 => v Plist::Integer(v.into());
    u64 => v Plist::Integer(v.into());
    i32 => v Plist::Integer(v.into());
    i128 => v Plist::Integer(v);
    f64 => v Plist::Real(v);
    &str => v Plist::String(v.to_owned());
    String => v Plist::String(v);
    &String => v Plist::String(v.clone());
    Vec<Plist> => v Plist::Array(v);
}

fn take<'a>(from: &mut &'a [u8], n: usize) -> Result<&'a [u8]> {
    let (taken, rest) = from
        .split_at_checked(n)
        .ok_or(Malformed("plist: truncated"))?;
    *from = rest;
    Ok(taken)
}

fn number(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0, |n, &b| n << 8 | b as u64)
}

struct Reader<'a> {
    objects: &'a [u8],
    table: &'a [u8],
    offset_size: usize,
    ref_size: usize,
    top: usize,
    values_left: usize,
    content_left: usize,
}

impl<'a> Reader<'a> {
    fn open(file: &'a [u8]) -> Result<Reader<'a>> {
        let bad = Malformed("plist: invalid header or trailer");
        if !file.starts_with(MAGIC) || file.len() < MAGIC.len() + TRAILER {
            return Err(bad);
        }
        let (body, trailer) = file.split_at(file.len() - TRAILER);
        let (offset_size, ref_size) = (trailer[6] as usize, trailer[7] as usize);
        let field = |i: usize| usize::try_from(number(&trailer[i..i + 8])).ok();
        let (count, top, table) = (field(8), field(16), field(24));
        let table = (|| {
            let start = table?;
            let len = count?.checked_mul(offset_size)?;
            Some((start, body.get(start..start.checked_add(len)?)?))
        })();
        match (table, top) {
            (Some((start, table)), Some(top))
                if (1..=8).contains(&offset_size) && (1..=8).contains(&ref_size) =>
            {
                Ok(Reader {
                    objects: &body[..start],
                    table,
                    offset_size,
                    ref_size,
                    top,
                    values_left: MAX_VALUES,
                    content_left: MAX_CONTENT,
                })
            }
            _ => Err(bad),
        }
    }

    fn value(&mut self, object: Option<usize>, depth: usize) -> Result<Plist> {
        if depth > MAX_DEPTH || self.values_left == 0 {
            return Err(Malformed("plist: nesting or object limit exceeded"));
        }
        self.values_left -= 1;
        let object = object.unwrap_or(self.top);
        let mut at = object
            .checked_mul(self.offset_size)
            .and_then(|i| self.table.get(i..i + self.offset_size))
            .and_then(|b| usize::try_from(number(b)).ok())
            .filter(|&start| start >= MAGIC.len())
            .and_then(|start| self.objects.get(start..))
            .ok_or(Malformed("plist: object reference out of range"))?;

        let marker = take(&mut at, 1)?[0];
        let (kind, low) = (marker >> 4, marker & 15);
        Ok(match (kind, low) {
            (0, 0) => Plist::Null,
            (0, 8) => Plist::Bool(false),
            (0, 9) => Plist::Bool(true),
            (1, 0..=2) => Plist::Integer(number(take(&mut at, 1 << low)?).into()),
            (1, 3) => Plist::Integer((number(take(&mut at, 8)?) as i64).into()),
            (1, 4) => {
                let b = take(&mut at, 16)?.try_into().expect("16 were taken");
                Plist::Integer(i128::from_be_bytes(b))
            }
            (2, 2) => Plist::Real(f32::from_bits(number(take(&mut at, 4)?) as u32).into()),
            (2, 3) => Plist::Real(f64::from_bits(number(take(&mut at, 8)?))),
            (4, _) => Plist::Data(self.content(&mut at, low, 1)?.to_vec()),
            (5, _) => {
                let text = self.content(&mut at, low, 1)?;
                Plist::String(text.iter().map(|&b| b as char).collect())
            }
            (6, _) => {
                let units = self.content(&mut at, low, 2)?.chunks_exact(2);
                let units = units.map(|c| u16::from_be_bytes([c[0], c[1]]));
                let chars = char::decode_utf16(units);
                Plist::String(
                    chars
                        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
                        .collect(),
                )
            }
            (10, _) => {
                let items = self.references(&mut at, low, 1)?;
                let items = items.map(|i| self.value(Some(i), depth + 1));
                Plist::Array(items.collect::<Result<_>>()?)
            }
            (13, _) => {
                let all: Vec<usize> = self.references(&mut at, low, 2)?.collect();
                let (names, values) = all.split_at(all.len() / 2);
                let mut dict = Vec::new();
                for (&n, &v) in names.iter().zip(values) {
                    let Plist::String(name) = self.value(Some(n), depth + 1)? else {
                        return Err(Malformed("plist: dictionary key is not a string"));
                    };
                    dict.push((name, self.value(Some(v), depth + 1)?));
                }
                Plist::Dict(Dict(dict))
            }
            _ => return Err(Malformed("plist: unsupported object type")),
        })
    }

    fn count(at: &mut &[u8], low: u8) -> Result<usize> {
        if low < 15 {
            return Ok(low.into());
        }
        let marker = take(at, 1)?[0];
        if !(0x10..=0x13).contains(&marker) {
            return Err(Malformed("plist: invalid length"));
        }
        let n = number(take(at, 1 << (marker & 15))?);
        usize::try_from(n).map_err(|_| Malformed("plist: invalid length"))
    }

    fn content(&mut self, at: &mut &'a [u8], low: u8, size: usize) -> Result<&'a [u8]> {
        let len = Self::count(at, low)?.saturating_mul(size);
        self.content_left = self
            .content_left
            .checked_sub(len)
            .ok_or(Malformed("plist: content limit exceeded"))?;
        take(at, len)
    }

    fn references(
        &self,
        at: &mut &'a [u8],
        low: u8,
        lists: usize,
    ) -> Result<impl Iterator<Item = usize> + use<'a>> {
        let len = Self::count(at, low)?
            .saturating_mul(lists)
            .saturating_mul(self.ref_size);
        let refs = take(at, len)?.chunks_exact(self.ref_size);
        Ok(refs.map(|r| usize::try_from(number(r)).unwrap_or(usize::MAX)))
    }
}

#[derive(PartialEq, Eq, Hash)]
enum Shared<'a> {
    Null,
    Bool(bool),
    Integer(i128),
    Real(u64),
    Data(&'a [u8]),
    String(&'a str),
}

#[derive(Default)]
struct Writer<'a> {
    objects: Vec<(Vec<u8>, Vec<usize>)>,
    shared: HashMap<Shared<'a>, usize>,
}

impl<'a> Writer<'a> {
    fn add(&mut self, v: &'a Plist) -> usize {
        let key = match v {
            Plist::Null => Shared::Null,
            Plist::Bool(b) => Shared::Bool(*b),
            Plist::Integer(i) => Shared::Integer(*i),
            Plist::Real(r) => Shared::Real(r.to_bits()),
            Plist::Data(d) => Shared::Data(d),
            Plist::String(s) => Shared::String(s),
            Plist::Array(items) => {
                let me = self.reserve(0xa0, items.len());
                self.objects[me].1 = items.iter().map(|i| self.add(i)).collect();
                return me;
            }
            Plist::Dict(Dict(items)) => {
                let me = self.reserve(0xd0, items.len());
                let mut refs: Vec<usize> = Vec::with_capacity(items.len() * 2);
                refs.extend(
                    items
                        .iter()
                        .map(|(k, _)| self.add_shared(Shared::String(k))),
                );
                refs.extend(items.iter().map(|(_, v)| self.add(v)));
                self.objects[me].1 = refs;
                return me;
            }
        };
        self.add_shared(key)
    }

    fn reserve(&mut self, kind: u8, count: usize) -> usize {
        self.objects.push((head(kind, count), Vec::new()));
        self.objects.len() - 1
    }

    fn add_shared(&mut self, v: Shared<'a>) -> usize {
        if let Some(&i) = self.shared.get(&v) {
            return i;
        }
        let bytes = match &v {
            Shared::Null => vec![0x00],
            Shared::Bool(b) => vec![0x08 | *b as u8],
            Shared::Integer(i) => integer(*i),
            Shared::Real(r) => [&[0x23][..], &r.to_be_bytes()].concat(),
            Shared::Data(d) => [&head(0x40, d.len()), *d].concat(),
            Shared::String(s) if s.is_ascii() => [&head(0x50, s.len()), s.as_bytes()].concat(),
            Shared::String(s) => {
                let mut b = head(0x60, s.encode_utf16().count());
                b.extend(s.encode_utf16().flat_map(u16::to_be_bytes));
                b
            }
        };
        self.objects.push((bytes, Vec::new()));
        self.shared.insert(v, self.objects.len() - 1);
        self.objects.len() - 1
    }
}

fn head(kind: u8, count: usize) -> Vec<u8> {
    if count < 15 {
        vec![kind | count as u8]
    } else {
        [vec![kind | 15], integer(count as i128)].concat()
    }
}

fn integer(i: i128) -> Vec<u8> {
    let (marker, len) = match i {
        0..=0xff => (0x10, 1),
        0x100..=0xffff => (0x11, 2),
        0x1_0000..=0xffff_ffff => (0x12, 4),
        _ if i64::try_from(i).is_ok() => (0x13, 8),
        _ => (0x14, 16),
    };
    [&[marker], &i.to_be_bytes()[16 - len..]].concat()
}

fn size_of(n: usize) -> usize {
    [1, 2, 4]
        .into_iter()
        .find(|s| n >> (8 * s) == 0)
        .unwrap_or(8)
}

fn write(v: &Plist) -> Vec<u8> {
    let mut w = Writer::default();
    let top = w.add(v);
    let count = w.objects.len();
    let ref_size = size_of(count);
    let mut file = MAGIC.to_vec();
    let mut starts = Vec::with_capacity(count);
    for (bytes, refs) in w.objects {
        starts.push(file.len());
        file.extend(bytes);
        for r in refs {
            file.extend_from_slice(&r.to_be_bytes()[8 - ref_size..]);
        }
    }
    let table = file.len();
    let offset_size = size_of(table);
    for s in starts {
        file.extend_from_slice(&s.to_be_bytes()[8 - offset_size..]);
    }
    file.extend([0, 0, 0, 0, 0, 0, offset_size as u8, ref_size as u8]);
    for n in [count, top, table] {
        file.extend((n as u64).to_be_bytes());
    }
    file
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tvpipe::util::vectors;

    fn sample() -> Plist {
        Plist::dict()
            .with("text", "Wohnzimmer")
            .with("unicode", "Sufragerie ă 📺")
            .with(
                "numbers",
                Plist::array([0i64, 255, 256, 65_536, 1 << 32, -1, i64::MIN]),
            )
            .with("large", u64::MAX)
            .with("real", 0.1)
            .with("yes", true)
            .with("data", Plist::data([7; 20]))
            .with("empty", Plist::Array(vec![]))
            .with("again", "Wohnzimmer")
    }

    #[test]
    fn round_trip() {
        let file = sample().to_bytes();
        assert_eq!(Plist::from_bytes(&file).unwrap(), sample());
        assert_eq!(file.windows(10).filter(|w| w == b"Wohnzimmer").count(), 1);
        let long = Plist::array((0..70_000i64).map(|i| i % 300));
        assert_eq!(Plist::from_bytes(&long.to_bytes()).unwrap(), long);
        assert_eq!(
            sample().get("numbers").unwrap().as_array().unwrap().len(),
            7
        );
    }

    #[test]
    fn vectors_and_corruption() {
        let mut good = 0;
        for b in vectors::load("codec/bplist.txt") {
            let file = match b.get("file") {
                Some(f) => {
                    let f = format!("tests/fixtures/codec/bplist/{f}");
                    std::fs::read(vectors::path(&f)).unwrap()
                }
                None => b.hex("encoded"),
            };
            let dated = b.get("expected").is_some_and(|e| e.contains("date"));
            let bad = b.get("error").is_some() || dated;
            let read = Plist::from_bytes(&file);
            assert_eq!(read.is_err(), bad, "{}: {read:?}", b.name());
            if let Ok(v) = read {
                assert_eq!(Plist::from_bytes(&v.to_bytes()).unwrap(), v, "{}", b.name());
                good += 1;
            }
        }
        assert!(good > 5);
        let file = sample().to_bytes();
        for i in 0..file.len() {
            let _ = Plist::from_bytes(&file[..i]);
            for change in [1, 0x80, 0xff] {
                let mut broken = file.clone();
                broken[i] ^= change;
                let _ = Plist::from_bytes(&broken);
            }
        }
    }

    #[test]
    fn expansion_limit() {
        let mut file = MAGIC.to_vec();
        let mut starts = Vec::new();
        for level in 1..=20u8 {
            starts.push(file.len() as u8);
            file.push(0xaa);
            file.extend([level; 10]);
        }
        starts.push(file.len() as u8);
        file.push(0x09);
        let table = file.len() as u64;
        file.extend(&starts);
        file.extend([0, 0, 0, 0, 0, 0, 1, 1]);
        for n in [starts.len() as u64, 0, table] {
            file.extend(n.to_be_bytes());
        }
        assert!(Plist::from_bytes(&file).is_err());
    }
}
