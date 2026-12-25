# Baggage

[![crates.io](https://img.shields.io/crates/v/baggage.svg)](https://crates.io/crates/baggage)
[![Documentation](https://docs.rs/baggage/badge.svg)](https://docs.rs/baggage)
[![CI](https://github.com/monotelemetry/baggage/actions/workflows/ci.yml/badge.svg)](https://github.com/monotelemetry/baggage/actions/workflows/ci.yml)

Carry request-scoped key-value pairs through Rust code and across services with [W3C Baggage](https://www.w3.org/TR/baggage/). The crate uses only the standard library by default. It works with or without distributed tracing.

## Getting started

```shell
cargo add baggage
```

```rust
use baggage::Baggage;
use baggage::HeaderError;

fn main() -> Result<(), HeaderError> {
    let request = Baggage::from([("request_id", "r-42")]);
    let header = request.with("queue", "image jobs").to_header()?;
    assert_eq!(header, "request_id=r-42,queue=image%20jobs");
    Ok(())
}
```

Enable the optional `serde` feature to serialize and deserialize string key-value maps without wire properties.

See the [design](DESIGN.md) for typed local fields, task and service boundaries, and how to select separate fields for logs, spans and outgoing requests.

## HTTP headers

Read one `baggage` field with `Baggage::from_header` or pass repeated fields in order to `Baggage::from_headers`. Use `to_header` to encode a field value for the next request. Omit the field if the result is empty.

- Keys are case-sensitive. The last valid value and its properties replace earlier occurrences without changing the key's position.
- Incoming fields share a budget of 64 members and 8192 bytes, including separators. Parsing stops before the first member that exceeds the budget. Malformed members count toward the budget and are skipped individually.
- Local strings are unrestricted. Encoding validates member and property names as HTTP tokens and percent-encodes values. Invalid keys and over-budget snapshots return a `HeaderError`, so the caller can select what to send.
- Treat incoming fields as untrusted. Check both values and properties before logging or forwarding them. `retain` and `extend_from` keep each selected member's properties. Use `insert` or `with` to replace a value and clear its metadata.

## Examples

- [Propagation](examples/src/propagation.rs) carries a job ID to another thread and forwards selected fields.
- [Logforth](examples/src/logforth.rs) borrows fields from the request snapshot when the logger visits its context.
- [Fastrace](examples/src/fastrace.rs) attaches owned pairs to a span with `span.add_properties(|| job)`.

Both forms of iteration expose only the string pairs. Wire properties stay available through `properties`. The application chooses what reaches a log record or span.

## Development

The minimum supported Rust version is 1.91.0. Run `cargo x check` and `cargo x test` for the workspace. Run `cargo x lint` with nightly Rust, rustfmt and Clippy installed. Use `cargo x bench` to measure fixed workloads for span attachment and header propagation. See the [changelog](CHANGELOG.md) for release history.

## License

Copyright 2026 MonoTelemetry Developers

Licensed under the [Apache License, Version 2.0](LICENSE).
