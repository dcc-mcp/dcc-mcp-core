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

## Local Python and command line

Build the Core extension with the additional `log-archive` Cargo feature.
The operator creates a private directory and sets `DCC_MCP_LOG_ARCHIVE_DIR`,
`DCC_MCP_LOG_ARCHIVE_ACCOUNT` and `DCC_MCP_LOG_ARCHIVE_PROJECT` from trusted
configuration. This local interface is intended for the same OS user who
owns the log files. Do not expose the environment or directory to untrusted
clients.

```sh
printf 'task=5 started\ntask=5 completed\n' | python -m dcc_mcp_core.experimental.log_archive write batch1
printf 'task=5' | python -m dcc_mcp_core.experimental.log_archive find batch1 --limit 10
```

The CLI accepts a single closed byte batch or a literal on stdin. It returns
JSON with line numbers and byte offsets, never the matching log text.
A verified empty result differs from a missing or unauthorized segment.
For local byte recovery, use `ClosedLogs(directory, account=..., project=...)`
from the same module and call `recover("batch1")`. Only send previously
redacted bytes to `write`. The codec preserves all supplied bytes exactly.
