// Copyright 2026 tison <wander4096@gmail.com>
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

#![cfg_attr(docsrs, feature(doc_cfg))]
#![deny(missing_docs)]

//! Request-scoped key-value pairs and [W3C Baggage](https://www.w3.org/TR/baggage/) propagation.
//!
//! Pass a [`Baggage`] snapshot directly or use the default `scope` feature to make it available
//! to nested calls through `Baggage::scope`, `Baggage::scope_async` and `Baggage::current`.
//! The optional `serde` feature serializes and deserializes string maps without wire properties.
//! Reading or changing a snapshot does not require an active trace or an async runtime.
//!
//! Treat incoming values and their properties as untrusted. Select the fields that may be logged,
//! attached to a span, or forwarded across a trust boundary. Nothing is exported automatically.
//!
//! # Examples
//!
//! ```
//! # #[cfg(feature = "scope")]
//! # {
//! use baggage::Baggage;
//!
//! let request = Baggage::from([("request_id", "r-42")]);
//! let outgoing = request.scope(|| {
//!     let mut next = Baggage::current();
//!     next.insert("region", "west coast");
//!     next.to_header()
//! })?;
//!
//! assert_eq!(outgoing, "request_id=r-42,region=west%20coast");
//! assert_eq!(request.get("region"), None);
//! # }
//! # Ok::<(), baggage::HeaderError>(())
//! ```

use std::borrow::Cow;
use std::fmt;
use std::fmt::Write;
use std::sync::Arc;

mod header;
pub use self::header::HEADER_NAME;
pub use self::header::HeaderError;
pub use self::header::MAX_BYTES;
pub use self::header::MAX_MEMBERS;

#[cfg(feature = "scope")]
mod scope;

/// An ordered set of case-sensitive string keys and values associated with a request.
///
/// Each key has one value. Replacing a key keeps its original position. Keys and values can be
/// static strings or owned `String`s. Local data has no HTTP size or character restrictions.
/// [`Self::to_header`] checks those restrictions when you send data over the wire.
///
/// Cloning shares the snapshot until either copy is modified. Both borrowed and consuming
/// iteration yield only key-value pairs. [`Self::properties`] exposes the separate wire metadata.
/// Equality ignores member order but includes each member's properties in wire order.
#[derive(Clone, Default)]
pub struct Baggage {
    storage: Storage,
}

impl fmt::Debug for Baggage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

impl PartialEq for Baggage {
    fn eq(&self, other: &Self) -> bool {
        self.shares_storage(other)
            || (self.len() == other.len()
                && (0..self.len()).all(|i| {
                    let m = self.member_at(i);
                    other.member(m.key.as_bytes()).is_some_and(|n| {
                        m.value.as_bytes() == n.value.as_bytes() && m.properties == n.properties
                    })
                }))
    }
}

impl Eq for Baggage {}

#[derive(Clone, Debug)]
struct Member {
    key: Text,
    value: Text,
    properties: Box<[Property]>,
}

impl Member {
    fn displayed(key: impl AsRef<str>, value: impl fmt::Display) -> Self {
        Self {
            key: Text::from_str(key.as_ref()),
            value: Text::from_display(&value),
            properties: Box::default(),
        }
    }

    fn from_pair(
        (key, value): (impl Into<Cow<'static, str>>, impl Into<Cow<'static, str>>),
    ) -> Self {
        Self {
            key: Text::from_cow(key.into()),
            value: Text::from_cow(value.into()),
            properties: Box::default(),
        }
    }
}

fn upsert(entries: &mut Vec<Member>, member: Member) {
    if let Some(old) = entries
        .iter_mut()
        .find(|m| m.key.as_bytes() == member.key.as_bytes())
    {
        *old = member;
    } else {
        entries.push(member);
    }
}

const MAX_CHANGES: usize = 2;

#[derive(Clone, Debug)]
struct Change {
    index: usize,
    member: Member,
}

#[derive(Clone, Debug)]
struct Delta {
    base: Arc<[Member]>,
    changes: [Option<Change>; MAX_CHANGES],
    len: usize,
}

impl Delta {
    fn member_at(&self, index: usize) -> &Member {
        self.changes
            .iter()
            .flatten()
            .find(|c| c.index == index)
            .map_or_else(|| &self.base[index], |c| &c.member)
    }

    fn try_apply(&mut self, member: Member) -> Result<(), Member> {
        let key = member.key.as_bytes();
        if let Some(change) = self
            .changes
            .iter_mut()
            .flatten()
            .find(|c| c.member.key.as_bytes() == key)
        {
            change.member = member;
            return Ok(());
        }
        let Some(slot) = self.changes.iter_mut().find(|slot| slot.is_none()) else {
            return Err(member);
        };
        let index = self
            .base
            .iter()
            .position(|m| m.key.as_bytes() == key)
            .unwrap_or(self.len);
        *slot = Some(Change { index, member });
        self.len = self.len.max(index + 1);
        Ok(())
    }
}

#[derive(Clone, Default)]
enum Storage {
    #[default]
    Empty,
    Flat(Arc<[Member]>),
    Delta(Arc<Delta>),
}

const STACK_MEMBERS: usize = 8;

pub(crate) struct Builder {
    inline: [Option<Member>; STACK_MEMBERS],
    len: usize,
    spill: Vec<Member>,
}

impl Builder {
    fn new() -> Self {
        Self {
            inline: [const { None }; STACK_MEMBERS],
            len: 0,
            spill: Vec::new(),
        }
    }

    fn push(&mut self, member: Member) {
        if !self.spill.is_empty() {
            upsert(&mut self.spill, member);
            return;
        }
        if let Some(old) = self.inline[..self.len]
            .iter_mut()
            .flatten()
            .find(|m| m.key.as_bytes() == member.key.as_bytes())
        {
            *old = member;
        } else if self.len < STACK_MEMBERS {
            self.inline[self.len] = Some(member);
            self.len += 1;
        } else {
            self.spill.reserve(STACK_MEMBERS + 1);
            self.spill
                .extend(self.inline.iter_mut().map(|slot| slot.take().unwrap()));
            self.spill.push(member);
        }
    }

    fn finish(mut self) -> Baggage {
        if self.len == 0 {
            return Baggage::new();
        }
        let entries = if self.spill.is_empty() {
            (0..self.len)
                .map(|i| self.inline[i].take().unwrap())
                .collect()
        } else {
            Arc::from(self.spill)
        };
        Baggage {
            storage: Storage::Flat(entries),
        }
    }
}

const INLINE_CAP: usize = 3 * size_of::<usize>() - 2;
const STACK_FMT_CAP: usize = 256;

#[derive(Clone, Debug)]
enum Text {
    Static(&'static str),
    Inline { len: u8, buf: [u8; INLINE_CAP] },
    Shared(Arc<str>),
}

impl Text {
    fn from_cow(cow: Cow<'static, str>) -> Self {
        match cow {
            Cow::Borrowed(s) => Self::Static(s),
            Cow::Owned(s) if s.len() <= INLINE_CAP => Self::from_str(&s),
            Cow::Owned(s) => Self::Shared(Arc::from(s)),
        }
    }

    fn from_str(s: &str) -> Self {
        if s.len() > INLINE_CAP {
            return Self::Shared(Arc::from(s));
        }
        let mut buf = [0; INLINE_CAP];
        buf[..s.len()].copy_from_slice(s.as_bytes());
        Self::Inline {
            len: s.len() as u8,
            buf,
        }
    }

    fn from_display(value: &impl fmt::Display) -> Self {
        let mut out = StackFmt {
            buf: [0; STACK_FMT_CAP],
            len: 0,
            shared: None,
            spill: String::new(),
        };
        write!(out, "{value}").expect("Display returned an error");
        if let Some(s) = out.shared {
            Self::Shared(s)
        } else if out.spill.is_empty() {
            Self::from_str(out.buffered())
        } else {
            Self::Shared(Arc::from(out.spill))
        }
    }

    fn as_str(&self) -> &str {
        match self {
            Self::Static(s) => s,
            Self::Inline { len, buf } => str::from_utf8(&buf[..usize::from(*len)]).unwrap(),
            Self::Shared(s) => s,
        }
    }

    fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Static(s) => s.as_bytes(),
            Self::Inline { len, buf } => &buf[..usize::from(*len)],
            Self::Shared(s) => s.as_bytes(),
        }
    }

    fn to_cow(&self) -> Cow<'static, str> {
        match self {
            Self::Static(s) => Cow::Borrowed(s),
            _ => Cow::Owned(self.as_str().to_owned()),
        }
    }
}

struct StackFmt {
    buf: [u8; STACK_FMT_CAP],
    len: usize,
    // A single large write can go straight into the final allocation.
    shared: Option<Arc<str>>,
    spill: String,
}

impl StackFmt {
    fn buffered(&self) -> &str {
        str::from_utf8(&self.buf[..self.len]).unwrap()
    }
}

impl fmt::Write for StackFmt {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        if let Some(first) = self.shared.take() {
            self.spill.reserve(first.len() + s.len());
            self.spill.push_str(&first);
        } else if self.spill.is_empty() {
            let end = self.len + s.len();
            if end <= STACK_FMT_CAP {
                self.buf[self.len..end].copy_from_slice(s.as_bytes());
                self.len = end;
                return Ok(());
            }
            if self.len == 0 {
                self.shared = Some(Arc::from(s));
                return Ok(());
            }
            let mut spill = String::with_capacity(end);
            spill.push_str(self.buffered());
            self.spill = spill;
        }
        self.spill.push_str(s);
        Ok(())
    }
}

/// Metadata attached to a single baggage member.
///
/// A flag such as `;sampled` has no value. A property such as `;label=` has an empty value.
/// The meaning of a property is up to the applications exchanging it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Property {
    /// The property name, subject to the same HTTP token rules as a member key.
    pub key: Cow<'static, str>,
    /// The decoded value, or `None` for a flag.
    pub value: Option<Cow<'static, str>>,
}

impl Property {
    /// Creates a property with a value.
    pub fn new(key: impl Into<Cow<'static, str>>, value: impl Into<Cow<'static, str>>) -> Self {
        Self {
            key: key.into(),
            value: Some(value.into()),
        }
    }

    /// Creates a property without a value.
    pub fn flag(key: impl Into<Cow<'static, str>>) -> Self {
        Self {
            key: key.into(),
            value: None,
        }
    }
}

impl Baggage {
    /// Creates an empty snapshot without allocating.
    pub const fn new() -> Self {
        Self {
            storage: Storage::Empty,
        }
    }

    fn shares_storage(&self, other: &Self) -> bool {
        match (&self.storage, &other.storage) {
            (Storage::Empty, Storage::Empty) => true,
            (Storage::Flat(a), Storage::Flat(b)) => Arc::ptr_eq(a, b),
            (Storage::Delta(a), Storage::Delta(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    pub(crate) fn member_at(&self, index: usize) -> &Member {
        match &self.storage {
            Storage::Empty => unreachable!(),
            Storage::Flat(entries) => &entries[index],
            Storage::Delta(delta) => delta.member_at(index),
        }
    }

    fn member(&self, key: &[u8]) -> Option<&Member> {
        match &self.storage {
            Storage::Empty => None,
            Storage::Flat(entries) => entries.iter().find(|m| m.key.as_bytes() == key),
            Storage::Delta(delta) => delta
                .changes
                .iter()
                .flatten()
                .map(|c| &c.member)
                .find(|m| m.key.as_bytes() == key)
                .or_else(|| delta.base.iter().find(|m| m.key.as_bytes() == key)),
        }
    }

    /// Returns the number of distinct keys.
    pub fn len(&self) -> usize {
        match &self.storage {
            Storage::Empty => 0,
            Storage::Flat(entries) => entries.len(),
            Storage::Delta(delta) => delta.len,
        }
    }

    /// Returns whether the snapshot contains no members.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Returns the decoded value for `key`, if present.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.member(key.as_bytes()).map(|m| m.value.as_str())
    }

    /// Returns the properties in wire order, or `None` when the key is absent.
    pub fn properties(&self, key: &str) -> Option<&[Property]> {
        self.member(key.as_bytes()).map(|m| m.properties.as_ref())
    }

    /// Returns a snapshot with `key` set to the displayed value, clearing its properties.
    #[must_use]
    pub fn with(&self, key: impl AsRef<str>, value: impl fmt::Display) -> Self {
        let member = Member::displayed(key, value);
        let key = member.key.as_bytes();
        let entries: Arc<[Member]> = match &self.storage {
            Storage::Empty => Arc::from([member]),
            Storage::Flat(entries) if entries.len() <= MAX_CHANGES => match entries.as_ref() {
                [a] if a.key.as_bytes() == key => Arc::from([member]),
                [a] => Arc::from([a.clone(), member]),
                [a, b] if a.key.as_bytes() == key => Arc::from([member, b.clone()]),
                [a, b] if b.key.as_bytes() == key => Arc::from([a.clone(), member]),
                [a, b] => Arc::from([a.clone(), b.clone(), member]),
                _ => unreachable!(),
            },
            _ => return self.update_members(std::iter::once(member)),
        };
        Self {
            storage: Storage::Flat(entries),
        }
    }

    /// Returns a snapshot with the pairs applied in order, clearing properties on updated keys.
    #[must_use]
    pub fn with_many<K, V, I>(&self, pairs: I) -> Self
    where
        K: AsRef<str>,
        V: fmt::Display,
        I: IntoIterator<Item = (K, V)>,
    {
        self.update_members(pairs.into_iter().map(|(k, v)| Member::displayed(k, v)))
    }

    fn update_members(&self, iter: impl IntoIterator<Item = Member>) -> Self {
        let mut iter = iter.into_iter();
        let Some(first) = iter.next() else {
            return self.clone();
        };
        let mut iter = std::iter::once(first).chain(iter);
        let mut delta = match &self.storage {
            Storage::Flat(base) if base.len() > MAX_CHANGES => Delta {
                base: base.clone(),
                changes: [const { None }; MAX_CHANGES],
                len: base.len(),
            },
            Storage::Delta(delta) => (**delta).clone(),
            _ => {
                let mut builder = Builder::new();
                for i in 0..self.len() {
                    builder.push(self.member_at(i).clone());
                }
                for member in iter {
                    builder.push(member);
                }
                return builder.finish();
            }
        };
        while let Some(member) = iter.next() {
            if let Err(member) = delta.try_apply(member) {
                let mut entries = Vec::with_capacity(delta.len + 1 + iter.size_hint().0);
                entries.extend((0..delta.len).map(|i| delta.member_at(i).clone()));
                upsert(&mut entries, member);
                for member in iter {
                    upsert(&mut entries, member);
                }
                return Self {
                    storage: Storage::Flat(Arc::from(entries)),
                };
            }
        }
        Self {
            storage: Storage::Delta(Arc::new(delta)),
        }
    }

    /// Returns a snapshot without `key` or its properties, sharing the original if absent.
    #[must_use]
    pub fn without(&self, key: &str) -> Self {
        self.position(key)
            .map_or_else(|| self.clone(), |pos| self.without_at(pos))
    }

    fn position(&self, key: &str) -> Option<usize> {
        (0..self.len()).find(|&i| self.member_at(i).key.as_bytes() == key.as_bytes())
    }

    fn without_at(&self, pos: usize) -> Self {
        if self.len() == 1 {
            return Self::new();
        }
        let entries = (0..self.len() - 1)
            .map(|i| self.member_at(if i < pos { i } else { i + 1 }).clone())
            .collect();
        Self {
            storage: Storage::Flat(entries),
        }
    }

    /// Copies values and properties from `other`, replacing existing keys in place and
    /// appending new keys in their original order.
    pub fn extend_from(&mut self, other: &Self) {
        if other.is_empty() || self.shares_storage(other) {
            return;
        }
        if self.is_empty() {
            *self = other.clone();
            return;
        }
        *self = self.update_members((0..other.len()).map(|i| other.member_at(i).clone()));
    }

    /// Sets a value, clearing any previous properties and returning the previous value.
    pub fn insert(
        &mut self,
        key: impl Into<Cow<'static, str>>,
        value: impl Into<Cow<'static, str>>,
    ) -> Option<Cow<'static, str>> {
        self.insert_with_properties(key, value, [])
    }

    /// Sets a value and its properties, returning the previous value.
    ///
    /// ```
    /// use baggage::Baggage;
    /// use baggage::Property;
    ///
    /// let mut bag = Baggage::new();
    /// bag.insert_with_properties(
    ///     "region",
    ///     "us",
    ///     [
    ///         Property::flag("local"),
    ///         Property::new("source", "edge proxy"),
    ///     ],
    /// );
    /// assert_eq!(bag.to_header()?, "region=us;local;source=edge%20proxy");
    /// # Ok::<(), baggage::HeaderError>(())
    /// ```
    pub fn insert_with_properties(
        &mut self,
        key: impl Into<Cow<'static, str>>,
        value: impl Into<Cow<'static, str>>,
        properties: impl IntoIterator<Item = Property>,
    ) -> Option<Cow<'static, str>> {
        self.insert_member(Member {
            key: Text::from_cow(key.into()),
            value: Text::from_cow(value.into()),
            properties: properties.into_iter().collect(),
        })
        .map(|value| value.to_cow())
    }

    fn insert_member(&mut self, member: Member) -> Option<Text> {
        let prev = self.member(member.key.as_bytes()).map(|m| m.value.clone());
        let member = if let Storage::Delta(delta) = &mut self.storage
            && Arc::strong_count(delta) == 1
        {
            match Arc::make_mut(delta).try_apply(member) {
                Ok(()) => return prev,
                Err(member) => member,
            }
        } else {
            member
        };
        *self = self.update_members(std::iter::once(member));
        prev
    }

    /// Removes a member and its properties, returning the previous value.
    pub fn remove(&mut self, key: &str) -> Option<Cow<'static, str>> {
        let pos = self.position(key)?;
        let value = self.member_at(pos).value.to_cow();
        *self = self.without_at(pos);
        Some(value)
    }

    /// Keeps only the selected members, preserving their order and properties.
    pub fn retain(&mut self, mut keep: impl FnMut(&str, &str) -> bool) {
        let mut selected = |i| {
            let m = self.member_at(i);
            keep(m.key.as_str(), m.value.as_str())
        };
        let Some(first_drop) = (0..self.len()).find(|&i| !selected(i)) else {
            return;
        };
        let mut kept = Vec::with_capacity(self.len() - 1);
        kept.extend((0..first_drop).map(|i| self.member_at(i).clone()));
        for i in first_drop + 1..self.len() {
            if selected(i) {
                kept.push(self.member_at(i).clone());
            }
        }
        self.storage = if kept.is_empty() {
            Storage::Empty
        } else {
            Storage::Flat(Arc::from(kept))
        };
    }

    /// Borrows key-value pairs in insertion order.
    pub fn iter(&self) -> Iter<'_> {
        Iter {
            baggage: self,
            index: 0,
            len: self.len(),
        }
    }
}

impl<K, V, const N: usize> From<[(K, V); N]> for Baggage
where
    K: Into<Cow<'static, str>>,
    V: Into<Cow<'static, str>>,
{
    fn from(pairs: [(K, V); N]) -> Self {
        pairs.into_iter().collect()
    }
}

impl<K, V> FromIterator<(K, V)> for Baggage
where
    K: Into<Cow<'static, str>>,
    V: Into<Cow<'static, str>>,
{
    fn from_iter<T: IntoIterator<Item = (K, V)>>(pairs: T) -> Self {
        let mut builder = Builder::new();
        for pair in pairs {
            builder.push(Member::from_pair(pair));
        }
        builder.finish()
    }
}

impl<K, V> Extend<(K, V)> for Baggage
where
    K: Into<Cow<'static, str>>,
    V: Into<Cow<'static, str>>,
{
    fn extend<T: IntoIterator<Item = (K, V)>>(&mut self, pairs: T) {
        *self = self.update_members(pairs.into_iter().map(Member::from_pair));
    }
}

/// Borrowed key-value pairs from [`Baggage::iter`].
#[derive(Clone, Debug)]
pub struct Iter<'a> {
    baggage: &'a Baggage,
    index: usize,
    len: usize,
}

impl<'a> Iterator for Iter<'a> {
    type Item = (&'a str, &'a str);

    fn next(&mut self) -> Option<Self::Item> {
        if self.index == self.len {
            return None;
        }
        let m = self.baggage.member_at(self.index);
        self.index += 1;
        Some((m.key.as_str(), m.value.as_str()))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = self.len - self.index;
        (remaining, Some(remaining))
    }
}

impl ExactSizeIterator for Iter<'_> {}

impl<'a> IntoIterator for &'a Baggage {
    type Item = (&'a str, &'a str);
    type IntoIter = Iter<'a>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

/// Key-value pairs that can outlive the original snapshot.
#[derive(Debug)]
pub struct IntoIter {
    baggage: Baggage,
    index: usize,
    len: usize,
}

impl Iterator for IntoIter {
    type Item = (Cow<'static, str>, Cow<'static, str>);

    fn next(&mut self) -> Option<Self::Item> {
        if self.index == self.len {
            return None;
        }
        let m = self.baggage.member_at(self.index);
        self.index += 1;
        Some((m.key.to_cow(), m.value.to_cow()))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = self.len - self.index;
        (remaining, Some(remaining))
    }
}

impl ExactSizeIterator for IntoIter {}

impl IntoIterator for Baggage {
    type Item = (Cow<'static, str>, Cow<'static, str>);
    type IntoIter = IntoIter;

    fn into_iter(self) -> Self::IntoIter {
        IntoIter {
            len: self.len(),
            baggage: self,
            index: 0,
        }
    }
}

#[cfg(feature = "serde")]
impl serde::Serialize for Baggage {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.iter())
    }
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for Text {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;

        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = Text;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a string")
            }

            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Text, E> {
                Ok(Text::from_str(v))
            }

            fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Text, E> {
                Ok(Text::from_cow(Cow::Owned(v)))
            }
        }

        deserializer.deserialize_string(Visitor)
    }
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for Baggage {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;

        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = Baggage;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a map of string keys to string values")
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Baggage, A::Error> {
                let mut builder = Builder::new();
                while let Some((key, value)) = map.next_entry::<Text, Text>()? {
                    builder.push(Member {
                        key,
                        value,
                        properties: Box::default(),
                    });
                }
                Ok(builder.finish())
            }
        }

        deserializer.deserialize_map(Visitor)
    }
}
