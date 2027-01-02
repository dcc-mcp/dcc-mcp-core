# Optional closed-log archives

Enable the `archive` feature on `dcc-mcp-logging` to store an already closed
batch of at most 4 MiB. The default tracing subscriber, rolling writer and
retention policies do not discover, rewrite or delete segments.

## Ownership

Authenticate the caller, choose the partition and open the reader inside the
trusted application. Pass an application-owned `Scope` to both
`archive_closed` and `Segment::read`. Never derive the scope or filesystem
path from search text. The destination must be a new file in a private
directory. A repeated write fails even if the bytes are identical.

Scope fingerprints detect accidental cross-account or cross-project reads.
The checksum detects corruption. Neither replaces filesystem permissions,
authentication, encryption or an authoritative audit receipt. Apply the
existing redaction policy before archival and again before exporting bytes.
Keep unredacted local recovery data within its original trust boundary.

## Search and recovery

`Segment::find` returns the first exact byte match per LF-delimited line,
with a one-based line number and a zero-based absolute byte offset. Queries
are limited to 1,024 bytes and 1,024 results. A separate truncation flag
distinguishes a complete result from a bounded page. A query never returns
a line body. Use `Segment::original` only for authorized byte-level recovery.
Missing, malformed and out-of-scope segments return errors.

The versioned segment contains a scope fingerprint, codec, checksum and
payload. The writer compares raw bytes, standard zstd and a zstd-compressed
stream of repeated literal spans with length-prefixed decimal runs. Values
retain their spelling, including leading zeroes. High-entropy inputs can
fall back to the original bytes. Search scans a verified decoded segment in
memory. It has no persistent index and does not search compressed data
directly.

The design draws on the distinction between repeated log structure and
variable values described in [CLP, OSDI 2021](https://www.usenix.org/conference/osdi21/presentation/rodrigues).
It uses an independent bounded format.

Run `vx cargo test -p dcc-mcp-logging --features archive` for synthetic
round trips, independent query checks, scope isolation and recovery tests.
