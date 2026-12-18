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

#![deny(missing_docs)]

//! Request-scoped key-value pairs and [W3C Baggage](https://www.w3.org/TR/baggage/) propagation.
//!
//! A [`Baggage`] is a snapshot. Pass it directly, or use [`Baggage::scope`] and
//! [`Baggage::scope_async`] to make it available to nested calls through [`Baggage::current`].
//! Reading or changing a snapshot does not require an active trace or an async runtime.
//!
//! Treat incoming values and their properties as untrusted. Select the fields that may be logged,
//! attached to a span, or forwarded across a trust boundary. Nothing is exported automatically.
//!
//! # Examples
//!
//! ```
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
//! # Ok::<(), baggage::HeaderError>(())
//! ```

use std::borrow::Cow;
use std::slice;
use std::sync::Arc;
use std::vec;

mod header;
pub use self::header::HEADER_NAME;
pub use self::header::HeaderError;

mod scope;

/// An ordered set of case-sensitive string keys and values associated with a request.
///
/// Each key has one value. Replacing a key keeps its original position. Keys and values can be
/// static strings or owned `String`s. Local data has no HTTP size or character restrictions.
/// [`Self::to_header`] checks those restrictions when you send data over the wire.
///
/// Cloning shares the snapshot until either copy is modified. Both borrowed and consuming
/// iteration yield only key-value pairs. [`Self::properties`] exposes the separate wire metadata.
#[derive(Clone, Debug, Default)]
pub struct Baggage {
    members: Arc<Vec<Member>>,
}

#[derive(Clone, Debug)]
struct Member {
    key: Cow<'static, str>,
    value: Cow<'static, str>,
    properties: Vec<Property>,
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
    /// Creates an empty snapshot.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the number of distinct keys.
    pub fn len(&self) -> usize {
        self.members.len()
    }

    /// Returns whether the snapshot contains no members.
    pub fn is_empty(&self) -> bool {
        self.members.is_empty()
    }

    /// Returns the decoded value for `key`, if present.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.members
            .iter()
            .find(|m| m.key == key)
            .map(|m| m.value.as_ref())
    }

    /// Returns the properties in wire order, or `None` when the key is absent.
    pub fn properties(&self, key: &str) -> Option<&[Property]> {
        self.members
            .iter()
            .find(|m| m.key == key)
            .map(|m| m.properties.as_slice())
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
            key: key.into(),
            value: value.into(),
            properties: properties.into_iter().collect(),
        })
    }

    fn insert_member(&mut self, member: Member) -> Option<Cow<'static, str>> {
        let members = Arc::make_mut(&mut self.members);
        if let Some(old) = members.iter_mut().find(|m| m.key == member.key) {
            return Some(std::mem::replace(old, member).value);
        }
        members.push(member);
        None
    }

    /// Removes a member and its properties, returning the previous value.
    pub fn remove(&mut self, key: &str) -> Option<Cow<'static, str>> {
        let index = self.members.iter().position(|m| m.key == key)?;
        Some(Arc::make_mut(&mut self.members).remove(index).value)
    }

    /// Keeps only the selected members, preserving their order and properties.
    pub fn retain(&mut self, mut keep: impl FnMut(&str, &str) -> bool) {
        Arc::make_mut(&mut self.members).retain(|m| keep(&m.key, &m.value));
    }

    /// Borrows key-value pairs in insertion order.
    pub fn iter(&self) -> Iter<'_> {
        Iter(self.members.iter())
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
        self.0.next().map(|m| (m.key.as_ref(), m.value.as_ref()))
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
            Pairs::Owned(iter) => iter.next().map(|m| (m.key, m.value)),
            Pairs::Shared { members, index } => {
                let member = members.get(*index)?;
                *index += 1;
                Some((member.key.clone(), member.value.clone()))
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
        IntoIter(match Arc::try_unwrap(self.members) {
            Ok(members) => Pairs::Owned(members.into_iter()),
            Err(members) => Pairs::Shared { members, index: 0 },
        })
    }
}
