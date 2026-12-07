# Publish DCC outputs for review

Start the Gateway with `dcc-mcp-server gateway --gateway-persist`. On its default
port, open [the review library](http://127.0.0.1:9765/reviews/) to find reviews by
project or job. The producer must expose artefact resources during the initial
import. For a standalone producer, start `dcc-mcp-server serve --enable-artefact-resources`
with the registry directory used by its tools. An embedded adapter can set
`McpHttpConfig.enable_artefact_resources = True`. After publication the Gateway
owns the snapshot.

## Publish a FileRef

1. Run a DCC tool and keep its returned FileRef and producing instance ID.
2. Select the Gateway endpoint for discovery, description and execution.
   Use its configured origin in place of the default origin below.

   ```shell
   dccmcp --base-url http://127.0.0.1:9765 search --dcc-type gateway --query artefact_publication__publish
   dccmcp --base-url http://127.0.0.1:9765 describe <returned-slug>
   dccmcp --base-url http://127.0.0.1:9765 call <returned-slug> --json-file review.json
   ```

   Use the URI and instance ID from the tool run in `review.json`.

   ```json
   {
     "title": "Hero lighting review",
     "project_id": "show-07",
     "job_id": "lighting-042",
     "instance_id": "<producing-instance-id>",
     "files": {
       "frames/hero.png": {
         "uri": "artefact://sha256/<digest>",
         "mime": "image/png"
       }
     }
   }
   ```

   Attachment names are relative paths using ASCII letters, digits, dots,
   underscores and hyphens. Each segment starts with a letter, digit,
   underscore or hyphen. A FileRef may carry its own `instance_id` for a review spanning multiple DCCs.
   A URI from Gateway `resources/list` already identifies the producer. Pass it
   directly as a file value. Omit `html` for a generated page with thumbnails,
   media controls and file links. To supply the page, pass static `html` using
   relative attachment paths or provide a UTF-8 `files["index.html"]` FileRef.

3. Open `url` for the current head. Share `version_url` for a specific revision.
   For clients connected through a different Gateway origin, resolve `path`
   or `version_path` against that origin. The manifest also gives each file an
   immutable `gateway://publications/…` URI for MCP `resources/read`.

## Revise and retrieve

To append a revision, send the review `id`, the current `expected_version`,
a title, and the new publishing `job_id`. Supply the page again or allow the
Gateway to generate it. Omitted attachments carry forward. A null file removes
that path in the new revision. Concurrent writers using the same base version
get one success and a `version-conflict` for the other write. For retryable
creation, choose a lowercase UUID hex ID and send it with `expected_version: 0`.

Search for the following capabilities under `dcc_type=gateway` and pass the
arguments to the returned slug through `POST /v1/call` or `dccmcp call`.

| Capability | Arguments | Result |
| --- | --- | --- |
| `artefact_publication__list` | `{"project_id":"show-07"}` | Current review heads in that project |
| `artefact_publication__list` | `{"project_id":"show-07","job_id":"lighting-042"}` | Revisions associated with that job |
| `artefact_publication__list` | `{"id":"<review-id>"}` | Version history, newest first |
| `artefact_publication__read` | `{"id":"<review-id>","version":1}` | Fixed version URL and complete file manifest |

Pass `limit` (1 to 100) and the preceding `next_cursor` as `before` to page
through the same filters. A revision indexes the publishing job and the producer
jobs on newly imported FileRefs. Carrying an attachment forward preserves its
provenance. A project's identity is fixed at creation.

The Gateway atomically stores the version, job indexes and SHA-256-verified
bodies in `publications.sqlite3` under its registry directory. Identical
bodies share storage across reviews. The limits are 512 KiB of HTML, 4 MiB per
imported attachment, 32 attachments and 16 MiB per revision. Keep a thumbnail
or short preview FileRef for larger scene packages. Published versions remain
available after producer shutdown and Gateway restart with the same registry.
