# Changelog

## Unreleased

### Breaking changes

- Replace `Baggage::scope` with `BaggageGuard` returned by `Baggage::enter`, and `Baggage::scope_async` with `BaggageFuture` returned by `InBaggage::in_baggage` and `InBaggage::with_baggage`.

### New features

- Gate the active snapshot APIs behind the default `scope` feature and add an optional `serde` feature for string map serialization.
- Make `Baggage::new` a zero-allocation `const fn`, implement `PartialEq` and `Eq`, export `MAX_MEMBERS` and `MAX_BYTES`, and add a chainable `with` and a metadata-preserving `extend_from`.
- Store snapshots with flat `Arc<[Member]>` slices, a bounded two-change `Delta` overlay, and inline short `Text` values without per-string heap allocations.
- Document baggage admission, execution boundaries, and framework adapter patterns in `DESIGN.md`.

## v0.0.1

### New features

- Carry string key-value pairs in a `Baggage` snapshot, access them from synchronous and asynchronous scopes, and iterate over borrowed or owned pairs.
- Read and write W3C `baggage` fields with per-member properties, percent encoding and combined size limits.
