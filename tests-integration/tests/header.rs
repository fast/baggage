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

use baggage::Baggage;
use baggage::HeaderError;
use baggage::Property;

#[test]
fn normalizes_whitespace_without_trimming_escaped_spaces() {
    let bag = Baggage::from_headers([
        " \tuser = Am%c3%a9lie ; flag\t ; label = ; label = a%3bb ",
        "token=a=b==, empty= , space=%20a+b%20",
    ]);

    assert_eq!(bag.get("user"), Some("Amélie"));
    assert_eq!(
        bag.properties("user").unwrap(),
        [
            Property::flag("flag"),
            Property::new("label", ""),
            Property::new("label", "a;b"),
        ]
    );
    assert_eq!(bag.get("token"), Some("a=b=="));
    assert_eq!(bag.get("empty"), Some(""));
    assert_eq!(bag.get("space"), Some(" a+b "));
    assert_eq!(
        bag.to_header().unwrap(),
        "user=Am%C3%A9lie;flag;label=;label=a%3Bb,token=a=b==,empty=,space=%20a+b%20"
    );
}

#[test]
fn escapes_delimiters_controls_and_unicode_once() {
    let mut bag = Baggage::new();
    bag.insert_with_properties(
        "x%2Cy",
        "%2C,;\"\\\r\n\0💼",
        [Property::new("note", "a,b;c%")],
    );
    let header = bag.to_header().unwrap();
    assert_eq!(
        header,
        "x%2Cy=%252C%2C%3B%22%5C%0D%0A%00%F0%9F%92%BC;note=a%2Cb%3Bc%25"
    );

    let parsed = Baggage::from_header(&header);
    assert_eq!(parsed.get("x%2Cy"), bag.get("x%2Cy"));
    assert_eq!(parsed.properties("x%2Cy"), bag.properties("x%2Cy"));
}

#[test]
fn rejects_malformed_members_without_losing_neighbors_or_prior_values() {
    for invalid in [
        "missing",
        "=bad",
        "a b=bad",
        "a:b=bad",
        "k=%",
        "k=%0",
        "k=%ZZ",
        "k=é",
        "k=a b",
        "k=\"a\"",
        "k=a\\b",
        "k=a\r\n",
        "k=x;",
        "k=x;=v",
        "k=x;prop=%g0",
    ] {
        let bag = Baggage::from_headers(["k=ok;old", invalid, "next=v"]);
        assert_eq!(bag.to_header().unwrap(), "k=ok;old,next=v", "{invalid:?}");
    }
}

#[test]
fn replaces_invalid_utf8_in_values_and_properties() {
    let bag = Baggage::from_header("x=before%FFafter;note=%E2%82");
    assert_eq!(bag.get("x"), Some("before\u{fffd}after"));
    assert_eq!(
        bag.properties("x").unwrap(),
        [Property::new("note", "\u{fffd}")]
    );
    assert_eq!(
        bag.to_header().unwrap(),
        "x=before%EF%BF%BDafter;note=%EF%BF%BD"
    );
}

#[test]
fn invalid_local_keys_cannot_introduce_header_fields_or_members() {
    for key in [
        "",
        "bad:",
        "trailing ",
        "a=b",
        "a,b",
        "a;b",
        "a\r\nx",
        "地区",
    ] {
        let mut bag = Baggage::from([(key, "v")]);
        assert_eq!(bag.get(key), Some("v"));
        assert_eq!(bag.to_header(), Err(HeaderError::InvalidKey));
        bag.remove(key);
        bag.insert_with_properties("valid", "", [Property::flag(key)]);
        assert_eq!(bag.to_header(), Err(HeaderError::InvalidKey));
    }
}

#[test]
fn counts_members_across_header_lines_before_deduplication() {
    let mut local: Baggage = (0..63).map(|i| (format!("k{i}"), "x")).collect();
    let first = local.to_header().unwrap();
    let incoming = Baggage::from_headers([first.as_str(), "k0=replaced,extra=no"]);
    assert_eq!(incoming.get("k0"), Some("replaced"));
    assert_eq!(incoming.get("extra"), None);

    local.insert("last", "yes");
    let full = local.to_header().unwrap();
    assert_eq!(Baggage::from_header(&full).get("last"), Some("yes"));
    local.insert("extra", "no");
    assert_eq!(local.to_header(), Err(HeaderError::TooManyMembers));
}

#[test]
fn counts_encoded_bytes_including_commas_and_properties_without_cutting_members() {
    let first = format!("x={}", "a".repeat(8180));
    let second = "y=%20;p=1";
    let full = format!("{first},{second}");
    assert_eq!(full.len(), 8192);
    let mut bag = Baggage::from_headers([first.as_str(), second, "z=ignored"]);
    assert_eq!(bag.to_header().unwrap(), full);

    bag.insert_with_properties("y", " ", [Property::new("p", "12")]);
    assert_eq!(bag.to_header(), Err(HeaderError::TooManyBytes));
    let oversized = Baggage::from_headers([first.as_str(), "y=%20;p=12"]);
    assert_eq!(oversized.to_header().unwrap(), first);
}
