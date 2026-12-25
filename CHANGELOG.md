# Changelog

## Unreleased

### New features

- Gate `Baggage::current`, `Baggage::scope`, and `Baggage::scope_async` behind the default `scope` feature, and add an optional `serde` feature for string map serialization.
- Make `Baggage::new` a zero-allocation `const fn`, implement `PartialEq` and `Eq`, export `MAX_MEMBERS` and `MAX_BYTES`, and add `with`, `with_many`, `without`, and `extend_from` snapshot helpers.
- Store short keys and values inline without per-string heap allocations.

## v0.0.1

### New features

- Carry string key-value pairs in a `Baggage` snapshot, access them from synchronous and asynchronous scopes, and iterate over borrowed or owned pairs.
- Read and write W3C `baggage` fields with per-member properties, percent encoding and combined size limits.
