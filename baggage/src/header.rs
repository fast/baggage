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

use std::borrow::Cow;
use std::fmt;

use crate::Baggage;
use crate::Builder;
use crate::Member;
use crate::Property;
use crate::Text;

/// The lowercase HTTP field name for W3C Baggage.
pub const HEADER_NAME: &str = "baggage";

/// Maximum number of members in a W3C Baggage header.
pub const MAX_MEMBERS: usize = 64;

/// Maximum encoded field size in bytes, including separators and properties.
pub const MAX_BYTES: usize = 8192;

/// Why a snapshot cannot be sent as one W3C Baggage header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum HeaderError {
    /// A member or property key is empty or contains a non-token character.
    InvalidKey,
    /// The snapshot contains more than 64 members.
    TooManyMembers,
    /// The encoded field value exceeds 8192 bytes.
    TooManyBytes,
}

impl fmt::Display for HeaderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidKey => "baggage keys must be non-empty HTTP tokens",
            Self::TooManyMembers => "baggage exceeds 64 members",
            Self::TooManyBytes => "encoded baggage exceeds 8192 bytes",
        })
    }
}

impl std::error::Error for HeaderError {}

impl Baggage {
    /// Decodes a single [W3C Baggage](https://www.w3.org/TR/baggage/) field value.
    ///
    /// Uses the same limits and recovery rules as [`Self::from_headers`].
    pub fn from_header(value: &str) -> Self {
        Self::from_headers([value])
    }

    /// Decodes repeated `baggage` field values in received order.
    ///
    /// Reads up to 64 complete members and 8192 bytes, counting commas between fields.
    /// Malformed members, including invalid escapes and properties, consume input budget but
    /// are skipped. Invalid UTF-8 in percent-encoded bytes is replaced with `U+FFFD`.
    /// The last valid occurrence of a key supplies both its value and its properties.
    ///
    /// ```
    /// use baggage::Baggage;
    ///
    /// let bag = Baggage::from_headers(["region=eu,broken", "job=load%20data;batch"]);
    /// assert_eq!(bag.get("job"), Some("load data"));
    /// assert_eq!(bag.to_header()?, "region=eu,job=load%20data;batch");
    /// # Ok::<(), baggage::HeaderError>(())
    /// ```
    pub fn from_headers<'a>(values: impl IntoIterator<Item = &'a str>) -> Self {
        let mut builder = Builder::new();
        let members = values.into_iter().flat_map(|value| value.split(','));
        let mut bytes = 0;
        for (index, raw) in members.take(MAX_MEMBERS).enumerate() {
            bytes += raw.len() + usize::from(index != 0);
            if bytes > MAX_BYTES {
                break;
            }
            if let Some(member) = parse_member(raw) {
                builder.push(member);
            }
        }
        builder.finish()
    }

    /// Encodes the complete snapshot as a `baggage` field value in insertion order.
    ///
    /// An empty snapshot produces an empty string. Omit the field in that case.
    /// Values and property values are percent-encoded from UTF-8. Keys pass through unchanged.
    ///
    /// # Errors
    ///
    /// Returns [`HeaderError`] for a non-token key, more than 64 members, or an encoded value
    /// over 8192 bytes, including separators and properties. No partial field is returned.
    pub fn to_header(&self) -> Result<String, HeaderError> {
        if self.len() > MAX_MEMBERS {
            return Err(HeaderError::TooManyMembers);
        }
        let mut out = String::new();
        for i in 0..self.len() {
            let member = self.member_at(i);
            if !out.is_empty() {
                out.push(',');
            }
            write_pair(&mut out, member.key.as_str(), Some(member.value.as_str()))?;
            for property in &member.properties {
                out.push(';');
                write_pair(&mut out, &property.key, property.value.as_deref())?;
            }
        }
        Ok(out)
    }
}

fn parse_member(raw: &str) -> Option<Member> {
    let mut parts = raw.split(';');
    let (key, value) = parts.next()?.split_once('=')?;
    let key = parse_key(key)?;
    let value = decode_text(value)?;
    let mut properties = Vec::new();
    for property in parts {
        properties.push(match property.split_once('=') {
            Some((key, value)) => {
                Property::new(parse_key(key)?.to_owned(), decode(value)?.into_owned())
            }
            None => Property::flag(parse_key(property)?.to_owned()),
        });
    }
    Some(Member {
        key: Text::from_str(key),
        value,
        properties: properties.into_boxed_slice(),
    })
}

fn parse_key(key: &str) -> Option<&str> {
    let key = key.trim_matches([' ', '\t']);
    is_token(key).then_some(key)
}

// RFC 7230 section 3.2.6. A percent sign is literal in a key.
fn is_token(key: &str) -> bool {
    !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

fn is_literal(byte: u8) -> bool {
    byte.is_ascii_graphic() && !matches!(byte, b'"' | b',' | b';' | b'\\' | b'%')
}

fn decode_text(raw: &str) -> Option<Text> {
    Some(Text::from_str(&decode(raw)?))
}

fn decode(raw: &str) -> Option<Cow<'_, str>> {
    let raw = raw.trim_matches([' ', '\t']);
    if !raw.as_bytes().contains(&b'%') {
        return raw.bytes().all(is_literal).then_some(Cow::Borrowed(raw));
    }
    let mut decoded = Vec::with_capacity(raw.len());
    let mut bytes = raw.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let high = char::from(bytes.next()?).to_digit(16)?;
            let low = char::from(bytes.next()?).to_digit(16)?;
            decoded.push((high * 16 + low) as u8);
        } else if is_literal(byte) {
            decoded.push(byte);
        } else {
            return None;
        }
    }
    Some(Cow::Owned(String::from_utf8(decoded).unwrap_or_else(|e| {
        String::from_utf8_lossy(e.as_bytes()).into_owned()
    })))
}

fn write_pair(out: &mut String, key: &str, value: Option<&str>) -> Result<(), HeaderError> {
    if out.len() + key.len() + usize::from(value.is_some()) > MAX_BYTES {
        return Err(HeaderError::TooManyBytes);
    }
    if !is_token(key) {
        return Err(HeaderError::InvalidKey);
    }
    out.push_str(key);
    if let Some(value) = value {
        out.push('=');
        for byte in value.bytes() {
            if is_literal(byte) {
                out.push(char::from(byte));
            } else {
                const HEX: &[u8; 16] = b"0123456789ABCDEF";
                out.push('%');
                out.push(char::from(HEX[usize::from(byte >> 4)]));
                out.push(char::from(HEX[usize::from(byte & 15)]));
            }
            if out.len() > MAX_BYTES {
                return Err(HeaderError::TooManyBytes);
            }
        }
    }
    Ok(())
}
