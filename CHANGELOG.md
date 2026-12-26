# Changelog

## v0.0.2 (2026-12-26)

### Breaking changes

- Remove `Baggage::scope`, `Baggage::scope_async` and `Baggage::current`. Pass snapshots directly or bind them to a `Key<Baggage>` with [scopes](https://crates.io/crates/scopes).
- Remove `IntoIter` and consuming iteration over `Baggage`. Iterate over `&bag` to borrow pairs and use `bag.extend_from(&other)` to merge snapshots with their properties.

### New features

- Add an optional `serde` feature for string map serialization while keeping the default build dependency-free.
- Make `Baggage::new` a zero-allocation `const fn`, implement `PartialEq` and `Eq`, export `MAX_MEMBERS` and `MAX_BYTES`, and add a chainable `with` and a metadata-preserving `extend_from`.
- Store snapshots with flat `Arc<[Member]>` slices, a bounded two-change `Delta` overlay, and inline short `Text` values without per-string heap allocations.
- Document baggage admission, execution boundaries, and framework adapter patterns in `DESIGN.md`.

## v0.0.1

### New features

- Carry string key-value pairs in a `Baggage` snapshot, access them from synchronous and asynchronous scopes, and iterate over borrowed or owned pairs.
- Read and write W3C `baggage` fields with per-member properties, percent encoding and combined size limits.
