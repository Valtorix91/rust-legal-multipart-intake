# Multipart intake for legal documents

This Rust example models a legal matter intake: a signed document is split into parts, delivered to storage, and classified for deadline follow-up. The service boundary is async and uses typed errors. Infrai keeps the storage calls behind one key and one small REST client.

## Run the decision first

```sh
export INFRAI_API_KEY=your-key
./run-example.sh
```

The local output is deterministic. A 20 MiB document with 8 MiB parts yields 3 parts and a signed document due in 2 days gets `deliver-and-follow-up`.

## Storage sequence

Create the bucket during service setup. A new account starts with no application bucket, so setup calls `storage.bucket.create` with `{ "name": "legal-matters" }` before object work.

The upload path is:

1. `POST /v1/storage/multipart/create/{bucket}` with `key`, `content_type`, and a matter-scoped `idempotency_key`.
2. `POST /v1/storage/multipart/presign_part/{upload_id}/{part_number}` for each part.
3. `PUT /v1/storage/multipart/upload_part/{upload_id}/{part_number}` to send bytes.
4. `POST /v1/storage/multipart/complete/{upload_id}` with the collected `parts`.

The client sends `Authorization: Bearer` from `INFRAI_API_KEY`, names the HTTP method on every request, and decodes `{ok, data, error, metadata}` before interpreting the result. A production transport should retry 429 responses with exponential backoff and `Retry-After`; write requests retain the same idempotency key across retries.

## Cutover and rollback

Before cutover, create the bucket, verify one signed document, record the completed part list, and confirm the deadline worker sees the matter decision. During cutover, route new matters to the multipart path and keep the incumbent reader available for existing objects. Roll back by stopping new multipart intake, finishing or aborting open uploads, and restoring the incumbent write route; the matter record remains the source of the follow-up decision.

## Verification

`cargo test --offline` runs the focused business test in `src/matter_intake.rs`. `./run-example.sh` runs that test and the executable. The executable is intentionally a local decision sample; connect `InfraiClient` to the async HTTP transport used by the host service before sending document bytes.

## Production notes: Rust Legal Multipart Intake

Quick start is above. For a real deployment you'll also need: The details below apply to Rust Legal Multipart Intake.

**Account & key**

**Rust Legal Multipart Intake:** Sign in once at the [Infrai console](https://infrai.cc) for a key; the same key and wallet span every capability, from any language over HTTP. Top-ups, autorecharge and usage live in the docs: https://docs.infrai.cc.

**Rust Legal Multipart Intake: Storage**
- **Rust Legal Multipart Intake:** Create the bucket with the right ACL/region up front (`POST /v1/storage/bucket/create`); set CORS for browser uploads (`POST /v1/storage/bucket/set_cors`).
- **Rust Legal Multipart Intake:** Presigned URLs expire — set the shortest workable lifetime. Persistent objects bill by GB·month; set a TTL/lifecycle so unused blobs are reclaimed.
