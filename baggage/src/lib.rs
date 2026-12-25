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
use std::slice;
use std::sync::Arc;
use std::vec;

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
    members: Option<Arc<Vec<Member>>>,
}

impl fmt::Debug for Baggage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

impl PartialEq for Baggage {
    fn eq(&self, other: &Self) -> bool {
        match (&self.members, &other.members) {
            (None, None) => true,
            (Some(a), Some(b)) if Arc::ptr_eq(a, b) => true,
            _ => {
                self.len() == other.len()
                    && self.members().iter().all(|m| {
                        other.member(m.key.as_str()).is_some_and(|n| {
                            m.value.as_str() == n.value.as_str() && m.properties == n.properties
                        })
                    })
            }
        }
    }
}

impl Eq for Baggage {}

#[derive(Clone, Debug)]
struct Member {
    key: Text,
    value: Text,
    properties: Vec<Property>,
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

    fn into_cow(self) -> Cow<'static, str> {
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
        Self { members: None }
    }

    fn members(&self) -> &[Member] {
        self.members.as_deref().map_or(&[], Vec::as_slice)
    }

    fn member(&self, key: &str) -> Option<&Member> {
        self.members().iter().find(|m| m.key.as_str() == key)
    }

    /// Returns the number of distinct keys.
    pub fn len(&self) -> usize {
        self.members().len()
    }

    /// Returns whether the snapshot contains no members.
    pub fn is_empty(&self) -> bool {
        self.members().is_empty()
    }

    /// Returns the decoded value for `key`, if present.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.member(key).map(|m| m.value.as_str())
    }

    /// Returns the properties in wire order, or `None` when the key is absent.
    pub fn properties(&self, key: &str) -> Option<&[Property]> {
        self.member(key).map(|m| m.properties.as_slice())
    }

    /// Returns a snapshot with `key` set to the displayed value, clearing its properties.
    #[must_use]
    pub fn with(&self, key: impl AsRef<str>, value: impl fmt::Display) -> Self {
        self.with_many([(key, value)])
    }

    /// Returns a snapshot with the pairs applied in order, clearing properties on updated keys.
    #[must_use]
    pub fn with_many<K, V, I>(&self, pairs: I) -> Self
    where
        K: AsRef<str>,
        V: fmt::Display,
        I: IntoIterator<Item = (K, V)>,
    {
        let mut next = self.clone();
        for (key, value) in pairs {
            next.insert_member(Member {
                key: Text::from_str(key.as_ref()),
                value: Text::from_display(&value),
                properties: Vec::new(),
            });
        }
        next
    }

    /// Returns a snapshot without `key` or its properties, sharing the original if absent.
    #[must_use]
    pub fn without(&self, key: &str) -> Self {
        let mut next = self.clone();
        next.remove_member(key);
        next
    }

    /// Copies values and properties from `other`, replacing existing keys in place and
    /// appending new keys in their original order.
    pub fn extend_from(&mut self, other: &Self) {
        if self.is_empty() {
            *self = other.clone();
            return;
        }
        for member in other.members() {
            self.insert_member(member.clone());
        }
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
        .map(Text::into_cow)
    }

    fn insert_member(&mut self, member: Member) -> Option<Text> {
        let members = Arc::make_mut(self.members.get_or_insert_default());
        if let Some(old) = members
            .iter_mut()
            .find(|m| m.key.as_str() == member.key.as_str())
        {
            return Some(std::mem::replace(old, member).value);
        }
        members.push(member);
        None
    }

    /// Removes a member and its properties, returning the previous value.
    pub fn remove(&mut self, key: &str) -> Option<Cow<'static, str>> {
        self.remove_member(key).map(Text::into_cow)
    }

    fn remove_member(&mut self, key: &str) -> Option<Text> {
        let members = self.members.as_mut()?;
        let index = members.iter().position(|m| m.key.as_str() == key)?;
        let value = Arc::make_mut(members).remove(index).value;
        if members.is_empty() {
            self.members = None;
        }
        Some(value)
    }

    /// Keeps only the selected members, preserving their order and properties.
    pub fn retain(&mut self, mut keep: impl FnMut(&str, &str) -> bool) {
        if let Some(members) = &mut self.members {
            Arc::make_mut(members).retain(|m| keep(m.key.as_str(), m.value.as_str()));
            if members.is_empty() {
                self.members = None;
            }
        }
    }

    /// Borrows key-value pairs in insertion order.
    pub fn iter(&self) -> Iter<'_> {
        Iter(self.members().iter())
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
        let mut baggage = Self::new();
        baggage.extend(pairs);
        baggage
    }
}

impl<K, V> Extend<(K, V)> for Baggage
where
    K: Into<Cow<'static, str>>,
    V: Into<Cow<'static, str>>,
{
    fn extend<T: IntoIterator<Item = (K, V)>>(&mut self, pairs: T) {
        for (key, value) in pairs {
            self.insert(key, value);
        }
    }
}

/// Borrowed key-value pairs from [`Baggage::iter`].
#[derive(Clone, Debug)]
pub struct Iter<'a>(slice::Iter<'a, Member>);

impl<'a> Iterator for Iter<'a> {
    type Item = (&'a str, &'a str);

    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().map(|m| (m.key.as_str(), m.value.as_str()))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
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
pub struct IntoIter(Pairs);

#[derive(Debug)]
enum Pairs {
    Owned(vec::IntoIter<Member>),
    // A shared snapshot can carry wire metadata that a span will never consume.
    Shared {
        members: Arc<Vec<Member>>,
        index: usize,
    },
}

impl Iterator for IntoIter {
    type Item = (Cow<'static, str>, Cow<'static, str>);

    fn next(&mut self) -> Option<Self::Item> {
        match &mut self.0 {
            Pairs::Owned(iter) => iter.next().map(|m| (m.key.into_cow(), m.value.into_cow())),
            Pairs::Shared { members, index } => {
                let member = members.get(*index)?;
                *index += 1;
                Some((
                    member.key.clone().into_cow(),
                    member.value.clone().into_cow(),
                ))
            }
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = match &self.0 {
            Pairs::Owned(iter) => iter.len(),
            Pairs::Shared { members, index } => members.len() - index,
        };
        (remaining, Some(remaining))
    }
}

impl ExactSizeIterator for IntoIter {}

impl IntoIterator for Baggage {
    type Item = (Cow<'static, str>, Cow<'static, str>);
    type IntoIter = IntoIter;

    fn into_iter(self) -> Self::IntoIter {
        IntoIter(match self.members.map(Arc::try_unwrap) {
            None => Pairs::Owned(vec::IntoIter::default()),
            Some(Ok(members)) => Pairs::Owned(members.into_iter()),
            Some(Err(members)) => Pairs::Shared { members, index: 0 },
        })
    }
}

#[cfg(feature = "serde")]
impl serde::Serialize for Baggage {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.iter())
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
                let mut baggage = Baggage::new();
                while let Some((key, value)) = map.next_entry::<String, String>()? {
                    baggage.insert(key, value);
                }
                Ok(baggage)
            }
        }

        deserializer.deserialize_map(Visitor)
    }
}
