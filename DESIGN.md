# Baggage design

`Baggage` carries application-defined strings across a request. A logger, a tracer and an outgoing client can read the same snapshot and make different choices about what to record or send. A request without a trace follows the same path. [W3C Baggage](https://www.w3.org/TR/baggage/) defines a propagation format independent of [Trace Context](https://www.w3.org/TR/trace-context/).

## What belongs in baggage?

Consider a request that triggers a retry in a worker. Only the first two fields below travel with the request snapshot. The last two belong to the retry operation.

| Field        | Local representation | Log record     | Span              | Next service     |
| :----------- | :------------------- | :------------- | :---------------- | :--------------- |
| `request_id` | `"007"`              | String `"007"` | Request span only | `request_id=007` |
| `region`     | `"west"`             | Omitted        | Lookup span only  | Omitted          |
| `attempt`    | `2_u64`              | Number `2`     | Omitted           | Omitted          |
| `retry`      | `true`               | Boolean `true` | Omitted           | Omitted          |

These choices are application policy. There are three independent decisions at each hop.

1. **Admission.** Which incoming values and properties are safe and useful to keep?
2. **Observation.** Which fields may a particular log sink or span record?
3. **Forwarding.** Which fields and properties may cross the next trust boundary?

The crate owns the snapshot and the W3C field codec. It uses only the standard library by default, with an optional `serde` feature for string map serialization. Applications and framework adapters own those three decisions, task creation, transport I/O, trace identity, sampling and telemetry export. A key's presence grants no authority.

## Snapshots and typed values

A snapshot has one string value per case-sensitive key, in insertion order. Each member can also have ordered wire properties. Clones share storage until a write. A synchronous visitor can borrow pairs through `&Baggage`. Consuming a `Baggage` yields pairs that can outlive it, which lets a span retain them. Use `properties(key)` to read metadata separately.

```rust
use baggage::Baggage;

let request = Baggage::from([("request_id", "007")]);
let lookup = request.clone().with("region", "west");
assert_eq!(lookup.get("request_id"), Some("007"));
assert_eq!(lookup.get("region"), Some("west"));
assert_eq!(request.get("region"), None);
```

The wire has no portable type tag. Inferring a number from `"007"` loses identity. A member property such as `;type=u64` is an agreement between particular peers and can be supplied by a remote caller. If a protocol defines a numeric field, validate it once at admission, check its range and put the result in a typed local field. Define what happens on failure. For example, omit an invalid optional retry count instead of silently treating it as zero.

Keep typed application state in a request struct, a framework extension or a logger. A generic `Baggage<T>` would require every consumer to agree on `T` and on how to encode it. An erased value store would need its own rules for ownership, access, redaction and conversion.

## Execution boundaries

Pass a snapshot directly, store it in a framework extension or bind it with [scopes](https://github.com/fast/scopes). Capture it before submitting work to a thread or independent task. Put the snapshot in each queued message. Derive one snapshot per branch or item and return updates explicitly to the caller.

## Framework adapters

### Logforth

A single `Context` can visit selected fields of a request snapshot. It should borrow values as `Value::str`, skip missing keys, stop on a visitor error and tolerate repeated visits. Register it on the emitting side of an asynchronous appender so the queue carries the captured fields. The [Logforth example](examples/src/logforth.rs) uses a snapshot whose entire contents are safe to log.

Migrate a portable key by moving its writer to the request boundary and removing its old log context entry. Keep counters, booleans, maps and byte arrays in typed local fields. Use `Logger::with_fields` for values that should follow an explicit logger handle. Assign one source per output key because layouts resolve duplicates differently. Reserve `trace_id`, `span_id` and `trace_flags` for the trace integration.

### Fastrace

Keep the trace parent and sampling bit in `SpanContext`. A span can copy selected strings from the snapshot once when the application attaches them. Its children choose independently. W3C member properties describe a member on the wire and do not become Fastrace span properties. The [Fastrace example](examples/src/fastrace.rs) uses `add_properties(|| job)` when every field is approved.

### Tower, Axum and streaming bodies

A [Tower service](https://docs.rs/tower-service/latest/tower_service/trait.Service.html) can do work synchronously in `call` before returning a future. [Axum middleware](https://docs.rs/axum/latest/axum/middleware/index.html) uses this interface. Make the admitted snapshot available to both phases through a request extension.

```rust
request.extensions_mut().insert(snapshot);
inner.call(request)
```

The call to `poll_ready` has no request argument. A response future may finish before the first [body frame](https://docs.rs/http-body/latest/http_body/trait.Body.html) is produced. If the producer needs request data, pass the snapshot to it.

### HTTP, gRPC and message carriers

Feed repeated `baggage` fields to `Baggage::from_headers` in received order, for example using [`HeaderMap::get_all`](https://docs.rs/http/latest/http/header/struct.HeaderMap.html#method.get_all). Apply the same codec to ASCII [gRPC metadata](https://grpc.io/docs/guides/metadata/) when peers agree. For a queue, agree on the message attribute name, size limit and lifetime. Keep a separate snapshot for each delivery, even when a consumer processes a batch.

The existing [Tower](https://github.com/fast/fastrace-tower/blob/3137c578db24846917f67efa12a556597bed75c5/src/lib.rs#L93-L150), [Axum](https://github.com/fast/fastrace-axum/blob/1d27e47fb76cc0e13caa55a50d0b94b39b278752/src/lib.rs#L103-L134), [Tonic](https://github.com/fast/fastrace-tonic/blob/3c072cddaded84f58e12a7b605640a5d9dcf1321/src/lib.rs#L93-L150) and [Reqwest](https://github.com/fast/fastrace-reqwest/blob/c1d9efd653fb7e2ecf32b8dc4c4d134a11776670/src/lib.rs#L43-L50) trace integrations illustrate where trace parents are handled. Handling `traceparent` alone leaves `baggage` untouched. Extract baggage even without a valid trace parent, and never derive trace identity from its members.

### OpenTelemetry

[OpenTelemetry Baggage](https://opentelemetry.io/docs/specs/otel/baggage/api/) lives in its own [Context](https://opentelemetry.io/docs/specs/otel/context/). Choose one owner for extraction and injection on a route. Copy approved values at the boundary and decide whether to preserve metadata. Rust OpenTelemetry stores metadata as a string, whereas `Baggage::properties` exposes structured flags and values. Copying pairs alone drops that information.

[Recording attributes](https://opentelemetry.io/docs/concepts/signals/baggage/) is a separate decision. Frameworks that embed `Baggage` directly inside their own active scope carrier can store the snapshot and use its W3C codec directly.

### Cargo dependency identity

Adapters that exchange a `Baggage` must use the same crate instance. Check `cargo tree -d` and `cargo tree -i baggage`. For local development, [patch the registry dependency](https://doc.rust-lang.org/cargo/reference/overriding-dependencies.html#testing-a-bugfix) at the application workspace root and verify that all adapters resolve to the same package.

[Cargo version requirements](https://doc.rust-lang.org/cargo/reference/specifying-dependencies.html) also treat `0.0.1` and `0.0.2` as incompatible. Coordinate adapter upgrades or transfer data explicitly across that boundary.

## Wire policy and trust boundaries

[W3C Baggage](https://www.w3.org/TR/baggage/#limits) defines an interoperability baseline of 64 members and 8192 bytes. This implementation uses those numbers as its wire budget. The local snapshot has no corresponding limit.

- **Decode.** Process complete members in order, counting malformed entries, duplicates and separators across repeated fields. Stop at the first member outside the budget. Skip malformed members individually. Decode escaped UTF-8, replacing invalid byte sequences with `U+FFFD`. The last valid occurrence of a key replaces its value and properties at the key's original position. The standard allows duplicates. This is a normalized view, unsuitable for a byte-preserving proxy.
- **Admit.** Enforce transport limits before parsing. Validate decoded values, including control characters, lengths and allowed vocabularies. Treat properties as untrusted too. Rebuild a fresh snapshot with `insert` or `with` to discard metadata. `retain` and `extend_from` keep properties on selected members. Keep credentials, personal data and authorization decisions out of baggage.
- **Send.** Re-evaluate the destination on every request, retry and redirect. [Clear previous fields](https://opentelemetry.io/docs/specs/otel/context/api-propagators/) before reusing a carrier. Encode only approved members with `to_header`. It checks token names and the size after percent encoding, including properties. Omit an empty result. On `HeaderError` the caller can omit the field or deliberately select a smaller set. The encoder returns no partial result.

A useful integration test interleaves two requests on one worker, sends one through an unsampled trace, and verifies that their log fields, recorded spans and outgoing headers reflect independent policies. Check the idle worker after cancellation and exercise a reused carrier when the next destination accepts no baggage.
