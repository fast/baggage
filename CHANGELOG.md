# Changelog

## Unreleased

### Breaking changes

- Replace `Baggage::scope` with the guard returned by `Baggage::enter` and `Baggage::scope_async` with `future.in_baggage()` or `future.with_baggage(bag)` from `InBaggage`.

### New features

- Gate the active snapshot APIs behind the default `scope` feature and add an optional `serde` feature for string map serialization.
- Make `Baggage::new` a zero-allocation `const fn`, implement `PartialEq` and `Eq`, export `MAX_MEMBERS` and `MAX_BYTES`, and add a chainable `with` and a metadata-preserving `extend_from`.
- Store short keys and values inline without per-string heap allocations.

## v0.0.1

### New features

- Carry string key-value pairs in a `Baggage` snapshot, access them from synchronous and asynchronous scopes, and iterate over borrowed or owned pairs.
- Read and write W3C `baggage` fields with per-member properties, percent encoding and combined size limits.
