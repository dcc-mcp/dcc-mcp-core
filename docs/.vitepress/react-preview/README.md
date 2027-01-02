# DCC Buddy Core documentation preview

This optional React build uses Docusaurus and local search. Production Pages
continues to use the existing VitePress build. No release, deployment or
automatic publishing step is added.

## Build and verify

Start in the repository root with a full Git checkout to preserve entry dates.
Use a clean working directory for each baseline comparison.

```sh
cd docs
vx npm ci
vx npm run docs:build
cd .vitepress/react-preview
vx npm ci --ignore-scripts
vx node build.mjs
vx node node_modules/@docusaurus/core/bin/docusaurus.mjs serve --no-open --host 127.0.0.1
```

The baseline defaults to the sibling VitePress `dist` directory. Set
`DOCS_BASELINE` to an existing build of the same sources to compare against a
separate checkout. The preview lives under `/dcc-mcp-core/`. Its `build/`
directory and generated route inventory stay outside version control.

The preparation step preserves source hashes, heading IDs and relative route
identities. It converts VitePress containers, homepage metadata and local data
links before each locale builds. Each locale owns its search index. The final
gate checks both languages together, including internal links, declared
anchors, canonical paths, discovery files and contrast for selected theme
tokens. The Artwork revision and file hashes live in `artwork.lock.json`.
The build adapts the theme selector locally and never imports the admin app.

A static pass does not establish keyboard, responsive navigation or accessible
search behavior in a browser. Retain the baseline artifact until those checks
and deployment rollback have passed. No shared theme release is implied.
