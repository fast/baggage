# Baggage

[![crates.io](https://img.shields.io/crates/v/baggage.svg)](https://crates.io/crates/baggage)
[![Documentation](https://docs.rs/baggage/badge.svg)](https://docs.rs/baggage)
[![CI](https://github.com/fast/baggage/actions/workflows/ci.yml/badge.svg)](https://github.com/fast/baggage/actions/workflows/ci.yml)

Carry request-scoped key-value pairs through Rust code and across services with [W3C Baggage](https://www.w3.org/TR/baggage/). It works with or without distributed tracing.

## Getting started

```shell
cargo add baggage
```

```rust
use baggage::Baggage;
use baggage::HeaderError;

fn main() -> Result<(), HeaderError> {
    let request = Baggage::from([("request_id", "r-42")]);
    let header = {
        let _guard = request.enter();
        prepare_job()?
    };
    assert_eq!(header, "request_id=r-42,queue=image%20jobs");
    assert!(Baggage::current().is_empty());
    Ok(())
}

fn prepare_job() -> Result<String, HeaderError> {
    let mut job = Baggage::current();
    job.insert("queue", "image jobs");
    job.to_header()
}
```

## Scope and propagation

Pass a `Baggage` directly or hold the guard from `bag.enter()` to make the snapshot visible to nested calls on this thread. Drop the guard before any `.await`. To inherit fields, start with `Baggage::current().with("region", "eu")`. The builder consumes its snapshot. Use `bag.clone().with(...)` to keep the original. Clones share data until a write.

Import `baggage::InBaggage` and call `future.in_baggage()` before spawning to capture the current snapshot, or `future.with_baggage(bag)` to supply one. The snapshot is active during each poll and when the future is dropped, including cancellation.

The default `scope` feature uses `pin-project-lite` to store the bound future inline. Set `default-features = false` for a dependency-free snapshot and W3C header codec. Enable the optional `serde` feature to serialize and deserialize string key-value maps without wire properties.

See the [design](DESIGN.md) for typed local fields, task and service boundaries, and how to select separate fields for logs, spans and outgoing requests.

## HTTP headers

Read one `baggage` field with `Baggage::from_header` or pass repeated fields in order to `Baggage::from_headers`. Use `to_header` to encode a field value for the next request. Omit the field if the result is empty.

- Keys are case-sensitive. The last valid value and its properties replace earlier occurrences without changing the key's position.
- Incoming fields share a budget of 64 members and 8192 bytes, including separators. Parsing stops before the first member that exceeds the budget. Malformed members count toward the budget and are skipped individually.
- Local strings are unrestricted. Encoding validates member and property names as HTTP tokens and percent-encodes values. Invalid keys and over-budget snapshots return a `HeaderError`, so the caller can select what to send.
- Treat incoming fields as untrusted. Check both values and properties before logging or forwarding them. `retain` and `extend_from` keep each selected member's properties. Use `insert` or `with` to replace a value and clear its metadata.

## Examples

- [Propagation](examples/src/propagation.rs) carries a job ID to another thread and forwards selected fields.
- [Logforth](examples/src/logforth.rs) borrows the active fields when the logger visits its context.
- [Fastrace](examples/src/fastrace.rs) attaches owned pairs to a span with `span.add_properties(Baggage::current)`.

Both forms of iteration expose only the string pairs. Wire properties stay available through `properties`. The application chooses what reaches a log record or span.

## Development

The minimum supported Rust version is 1.91.0. Run `cargo x check` and `cargo x test` for the workspace. Run `cargo x lint` with nightly Rust, rustfmt and Clippy installed. Use `cargo x bench` to measure fixed workloads for span attachment and header propagation. See the [changelog](CHANGELOG.md) for release history.

## License

Copyright 2026 tison <wander4096@gmail.com>

Licensed under the [Apache License, Version 2.0](LICENSE).
