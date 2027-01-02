# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.22.10](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.22.9...v0.22.10) (2027-01-02)


### Bug Fixes

* **ci:** route macOS py37 to native Intel runners and classify admission failures ([#3245](https://github.com/dcc-mcp/dcc-mcp-core/issues/3245)) ([6afc0e4](https://github.com/dcc-mcp/dcc-mcp-core/commit/6afc0e4715b732deead32b5b9578fed3ba24f0ef))
* **gateway:** preserve relay tunnel prefix in health probe URL ([#3247](https://github.com/dcc-mcp/dcc-mcp-core/issues/3247)) ([b5c3476](https://github.com/dcc-mcp/dcc-mcp-core/commit/b5c34763b5ed73b2d7a3899af5136e16399baa33)), refs [#3246](https://github.com/dcc-mcp/dcc-mcp-core/issues/3246)
* **release:** align trusted py37 workflow tooling ([#3251](https://github.com/dcc-mcp/dcc-mcp-core/issues/3251)) ([d0b264f](https://github.com/dcc-mcp/dcc-mcp-core/commit/d0b264f2ff2171ffe34375c7d4c6476fbaecb61b))

## [0.22.9](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.22.8...v0.22.9) (2027-01-01)


### Features

* **admin-ui:** improve host icons, skill discovery and responsive layouts (from [#3176](https://github.com/dcc-mcp/dcc-mcp-core/issues/3176)) ([#3209](https://github.com/dcc-mcp/dcc-mcp-core/issues/3209)) ([2defcb1](https://github.com/dcc-mcp/dcc-mcp-core/commit/2defcb18cbc7d46eb11cbbf08e92fc4db42ceec3))
* **assets:** add optional OpenAssetIO manager adapter and SDK lifecycle proof ([62dcd29](https://github.com/dcc-mcp/dcc-mcp-core/commit/62dcd29109f9f1f083dbc4670022f584802a4ede))
* **sdk:** add relocatable native SDK packaging, CMake target, and consumer smoke ([#3199](https://github.com/dcc-mcp/dcc-mcp-core/issues/3199)) ([65b5e14](https://github.com/dcc-mcp/dcc-mcp-core/commit/65b5e144739ec2d4df2f4f60b88d2f67b68693f0))


### Bug Fixes

* **assets:** harden OpenAssetIO lock, preflight revision, and candidate readback ([f731082](https://github.com/dcc-mcp/dcc-mcp-core/commit/f731082c6f8f80e603b99d5bdf47c3876b415eb9))
* **ci,tests:** install hypothesis in 3.8+ CI matrices and decouple parametrized naming tests ([b22cabb](https://github.com/dcc-mcp/dcc-mcp-core/commit/b22cabb001b73aa4d428e97189efb9bdc4173667))
* **ci:** align lock version gate with trusted PyPI evidence ([#3239](https://github.com/dcc-mcp/dcc-mcp-core/issues/3239)) ([fc6adc3](https://github.com/dcc-mcp/dcc-mcp-core/commit/fc6adc3170df140cbe2527d3836f90b8ef23438f))
* **ci:** install actionlint release binary and format naming property test ([f4aa1d6](https://github.com/dcc-mcp/dcc-mcp-core/commit/f4aa1d6eb6e1f7ecc85f3e1a8702f83eab498a2e))
* **ci:** pin released model-spec-v2 schema digest ([#3203](https://github.com/dcc-mcp/dcc-mcp-core/issues/3203)) ([0277dda](https://github.com/dcc-mcp/dcc-mcp-core/commit/0277dda8a8f2352744dec48921acb7d1d01eb7f1))
* **ci:** verify per-distribution PyPI availability in lock version gate ([#3222](https://github.com/dcc-mcp/dcc-mcp-core/issues/3222)) ([a7fd4b7](https://github.com/dcc-mcp/dcc-mcp-core/commit/a7fd4b7975f7eebaf5cf332e717083345067b6d0))
* preserve standalone server identity and restore Linux gateway restarts ([#3218](https://github.com/dcc-mcp/dcc-mcp-core/issues/3218)) ([5ed5121](https://github.com/dcc-mcp/dcc-mcp-core/commit/5ed5121622d4146c066ad586100cb74a9c163670))
* **release:** add py37-lite safe.directory and GHCR login for semantic linux-py37 ([#3205](https://github.com/dcc-mcp/dcc-mcp-core/issues/3205)) ([f18ef01](https://github.com/dcc-mcp/dcc-mcp-core/commit/f18ef01380f5aea9482453747d87b1cda3f3f4c1))
* report the installed Core version on Python 3.7 before native import ([#3220](https://github.com/dcc-mcp/dcc-mcp-core/issues/3220)) ([743ffb1](https://github.com/dcc-mcp/dcc-mcp-core/commit/743ffb17e15de1b75d33728e2eac16469eef9f17))
* restore sidecar registration after gateway restart ([#3204](https://github.com/dcc-mcp/dcc-mcp-core/issues/3204)) ([6ec7e0d](https://github.com/dcc-mcp/dcc-mcp-core/commit/6ec7e0d618b99df0fddbd6a826c4905915b3197d))

## [0.22.8](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.22.7...v0.22.8) (2026-12-30)


### Features

* **admin-ui:** add skill filters and DCC icons ([#3169](https://github.com/dcc-mcp/dcc-mcp-core/issues/3169)) ([5104ad1](https://github.com/dcc-mcp/dcc-mcp-core/commit/5104ad1ca544fc1dbc62f722a0128400e4e7d9bc))
* **admin-ui:** neutralize dark dashboard surfaces ([#3163](https://github.com/dcc-mcp/dcc-mcp-core/issues/3163)) ([4bcf2d1](https://github.com/dcc-mcp/dcc-mcp-core/commit/4bcf2d1e05226eeeade4c14f3587a0227b4d3186))
* **catalog:** register experimental lightcraft and pdfcraft adapters ([#3145](https://github.com/dcc-mcp/dcc-mcp-core/issues/3145)) ([4c58acb](https://github.com/dcc-mcp/dcc-mcp-core/commit/4c58acb19212650400491e9c1e6a001075be3601))
* **ci:** gate catalog core_requirement bounds and cover prerelease cases ([#3172](https://github.com/dcc-mcp/dcc-mcp-core/issues/3172)) ([427418f](https://github.com/dcc-mcp/dcc-mcp-core/commit/427418f11efa3078afb6fce44379b4e83789e5ae))
* **extensions:** add optional asset-management provider contract ([#3185](https://github.com/dcc-mcp/dcc-mcp-core/issues/3185)) ([1bb3b94](https://github.com/dcc-mcp/dcc-mcp-core/commit/1bb3b94f17eeaa61df0afe50a55979a988401129))
* **verification:** add deterministic review gates and strict spec quality gate ([#3126](https://github.com/dcc-mcp/dcc-mcp-core/issues/3126)) ([05f1ce8](https://github.com/dcc-mcp/dcc-mcp-core/commit/05f1ce8a262cb5e441d4be893390dfe99b5e8c9f))
* **transport:** add scoped lifecycle event bridge and receipt reconciliation ([#3187](https://github.com/dcc-mcp/dcc-mcp-core/issues/3187)) ([c48947d](https://github.com/dcc-mcp/dcc-mcp-core/commit/c48947d474f89d21bac919e30460715b5660280b))


### Bug Fixes

* **admin-ui:** disable ancestor PostCSS config lookup ([#3180](https://github.com/dcc-mcp/dcc-mcp-core/issues/3180)) ([d406499](https://github.com/dcc-mcp/dcc-mcp-core/commit/d406499c74badbfa2884d5a0ef6a1c26b7c99286))
* **catalog:** align Python CoreVersion.parse with Rust fail-closed contract ([#3160](https://github.com/dcc-mcp/dcc-mcp-core/issues/3160)) ([36cf781](https://github.com/dcc-mcp/dcc-mcp-core/commit/36cf781ba162bccb505bbce80838d9cdfaf8e601))
* **ci:** log in to GHCR before pulling python-3.7-builder in Linux docker run ([#3175](https://github.com/dcc-mcp/dcc-mcp-core/issues/3175)) ([26f3807](https://github.com/dcc-mcp/dcc-mcp-core/commit/26f380723e8a99197f5c3329748f109109b76772))
* **ci:** require notes for the already-landed 0.22.8 squash title ([0594b3f](https://github.com/dcc-mcp/dcc-mcp-core/commit/0594b3f7e8ab735919333db94530b4da9b6d12f6))
* **ci:** use Python module pip in py37 lite test ([#3167](https://github.com/dcc-mcp/dcc-mcp-core/issues/3167)) ([28add85](https://github.com/dcc-mcp/dcc-mcp-core/commit/28add850a1227f5f0058ddad0cb1c2aa2dfa8ad2))
* **cua-cli:** reap timed-out bridge cleanly and make stop idempotent ([#3151](https://github.com/dcc-mcp/dcc-mcp-core/issues/3151)) ([a2ac79d](https://github.com/dcc-mcp/dcc-mcp-core/commit/a2ac79dfca2f3c5919bb21e919d1d48566c045c8))
* **readiness:** negotiate Streamable HTTP and validate probe replies ([#3159](https://github.com/dcc-mcp/dcc-mcp-core/issues/3159)) ([d17323f](https://github.com/dcc-mcp/dcc-mcp-core/commit/d17323f9535298da4340f0ac7d72ba819f1db63e))
* **release:** pass GHCR package permission to wheels workflow ([#3170](https://github.com/dcc-mcp/dcc-mcp-core/issues/3170)) ([b782607](https://github.com/dcc-mcp/dcc-mcp-core/commit/b78260784f024411cde469364e4827cced99571f))
* **release:** use declared GHCR pull secret ([#3168](https://github.com/dcc-mcp/dcc-mcp-core/issues/3168)) ([0d79b3e](https://github.com/dcc-mcp/dcc-mcp-core/commit/0d79b3e307655c8cf0d4b17a6ccfbb80d99b630a))
* **sdk:** route local skill discovery calls to discovery endpoint ([#3181](https://github.com/dcc-mcp/dcc-mcp-core/issues/3181)) ([9ac0742](https://github.com/dcc-mcp/dcc-mcp-core/commit/9ac0742643efe71c803120e570ae1754a2293aaf))
* secure Qt dispatcher and stabilize Python 3.7 CI ([#3166](https://github.com/dcc-mcp/dcc-mcp-core/issues/3166)) ([61823fe](https://github.com/dcc-mcp/dcc-mcp-core/commit/61823fef87e159d24b4dfec1bc2658e9d55c4ffc))


### Documentation

* **agents:** add CI resource planning and py37/abi3 Rust build policy ([#3135](https://github.com/dcc-mcp/dcc-mcp-core/issues/3135)) ([b527f0a](https://github.com/dcc-mcp/dcc-mcp-core/commit/b527f0af8958e3613fb95c04cb86a8bf477a1465))
* **core:** remove internal issue keys from rustdoc comments ([#3157](https://github.com/dcc-mcp/dcc-mcp-core/issues/3157)) ([ac47513](https://github.com/dcc-mcp/dcc-mcp-core/commit/ac47513a6c2b9bf55d8ac6f5d4e0e578649592a2))
* **db:** remove internal issue keys from rustdoc comments ([#3152](https://github.com/dcc-mcp/dcc-mcp-core/issues/3152)) ([89088b5](https://github.com/dcc-mcp/dcc-mcp-core/commit/89088b5c6f8db70e30705291e0aa6ea23e0c21dc))
* **gateway:** remove internal issue keys from rustdoc comments ([#3156](https://github.com/dcc-mcp/dcc-mcp-core/issues/3156)) ([2a04ee1](https://github.com/dcc-mcp/dcc-mcp-core/commit/2a04ee1af62ab6891aa0c28166e525e89735b589))
* remove internal tracker IDs from gateway, marketplace, and telemetry comments ([509dc45](https://github.com/dcc-mcp/dcc-mcp-core/commit/509dc458bcced63f17da05a661d0fa8cf93fe9d8))
* server and semantic extraction compatibility map and contract tests ([#3150](https://github.com/dcc-mcp/dcc-mcp-core/issues/3150)) ([c351dc7](https://github.com/dcc-mcp/dcc-mcp-core/commit/c351dc7b6b4a259eadb440c09d6a3280e94ccfc8))
* **skills-bench:** remove internal issue keys from module rustdoc comments ([#3153](https://github.com/dcc-mcp/dcc-mcp-core/issues/3153)) ([216a2bc](https://github.com/dcc-mcp/dcc-mcp-core/commit/216a2bcab3dc9bc197c1d656a29b22830b528d4a))
* **skills-bench:** remove internal issue keys from rustdoc comments ([#3154](https://github.com/dcc-mcp/dcc-mcp-core/issues/3154)) ([efadb91](https://github.com/dcc-mcp/dcc-mcp-core/commit/efadb91299a7786744ca5818149c20ac61eecd17))
* **skills:** remove internal issue keys from rustdoc comments ([#3155](https://github.com/dcc-mcp/dcc-mcp-core/issues/3155)) ([4a71d6d](https://github.com/dcc-mcp/dcc-mcp-core/commit/4a71d6d81000ab186dba6600129e1319139e98af))

## [0.22.7](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.22.6...v0.22.7) (2026-12-24)


### Features

* **core:** add tool-level capability tier declaration contract ([#3121](https://github.com/dcc-mcp/dcc-mcp-core/issues/3121)) ([a1c278c](https://github.com/dcc-mcp/dcc-mcp-core/commit/a1c278cef7286473a214afce5873e43c25b28eb0))
* **observability:** standardize request_id correlation fields and error envelope propagation ([#3118](https://github.com/dcc-mcp/dcc-mcp-core/issues/3118)) ([965b116](https://github.com/dcc-mcp/dcc-mcp-core/commit/965b1161300355255c73805c1ccc21d36a208ee7))
* **protocols:** define batch/macro dispatch envelope contract ([#3117](https://github.com/dcc-mcp/dcc-mcp-core/issues/3117)) ([776414c](https://github.com/dcc-mcp/dcc-mcp-core/commit/776414ced28af9200838e42a6ac538dee4ed457d))
* **protocol:** support MCP completion/complete for prompts and resources ([b0a8cc5](https://github.com/dcc-mcp/dcc-mcp-core/commit/b0a8cc5310706ca18bad6b9ffaf546b412d6d427))
* **resources:** implement MCP resources/templates/list across per-DCC server and gateway ([#3115](https://github.com/dcc-mcp/dcc-mcp-core/issues/3115)) ([5fe836d](https://github.com/dcc-mcp/dcc-mcp-core/commit/5fe836d6c0c45d7f5c2da4374becd5033b79ff94))


### Bug Fixes

* **admin-ui:** show install notice for shared marketplace installs ([#3124](https://github.com/dcc-mcp/dcc-mcp-core/issues/3124)) ([14d826b](https://github.com/dcc-mcp/dcc-mcp-core/commit/14d826b817a4068651e2e923228ff3cc4bb9eaa2))
* close SQLite memory connections and skip expired operations ([b20d7de](https://github.com/dcc-mcp/dcc-mcp-core/commit/b20d7de425db661ba94e5358ff877fa2371d4e6c))
* close SQLite memory connections and skip expired operations ([#3106](https://github.com/dcc-mcp/dcc-mcp-core/issues/3106)) ([b20d7de](https://github.com/dcc-mcp/dcc-mcp-core/commit/b20d7de425db661ba94e5358ff877fa2371d4e6c))
* **gateway-search:** use canonical dccmcp CLI name in preflight hints ([#3128](https://github.com/dcc-mcp/dcc-mcp-core/issues/3128)) ([94505f8](https://github.com/dcc-mcp/dcc-mcp-core/commit/94505f80f2a6d4590d628f70ae4a1f6310701529))
* **gateway:** decode SSE completion responses on isolated forwarding path ([f809328](https://github.com/dcc-mcp/dcc-mcp-core/commit/f809328146c6df5c4dc7971cec1e894cc7715015))
* **gateway:** keep failed-readiness adapters out of the dispatchable set ([#3120](https://github.com/dcc-mcp/dcc-mcp-core/issues/3120)) ([9cd658f](https://github.com/dcc-mcp/dcc-mcp-core/commit/9cd658f87fd7c198de72cdcdff096a5d4520cf0b))
* preserve explicit tool names in lifecycle feedback ([d952a09](https://github.com/dcc-mcp/dcc-mcp-core/commit/d952a0944a7af9d01fb3e71f65383c4c08b1fd22))
* **protocol:** address completion/complete review findings ([42350f2](https://github.com/dcc-mcp/dcc-mcp-core/commit/42350f2adae85d9e198ea6978cb7fa3b1e3f481d))
* **protocol:** align completion concrete identity checks with read path ([0d02869](https://github.com/dcc-mcp/dcc-mcp-core/commit/0d02869b468abedd6d697bcdeaad6f09d3b775aa))
* **protocol:** align completion/complete with advertised resource templates ([487d1f0](https://github.com/dcc-mcp/dcc-mcp-core/commit/487d1f0d7842c865914c46a5bfe3d59179378823)), refs [#3114](https://github.com/dcc-mcp/dcc-mcp-core/issues/3114)
* **protocol:** enforce strict completion URI forms and argument scoping ([1e8884d](https://github.com/dcc-mcp/dcc-mcp-core/commit/1e8884dc7859de8f7b159751136476a7d987330a)), refs [#3114](https://github.com/dcc-mcp/dcc-mcp-core/issues/3114)
* **protocol:** handle skill resource schemes, open breakers, and diagnostics template ([7abc334](https://github.com/dcc-mcp/dcc-mcp-core/commit/7abc33495764caaea562822dd7f34f7fb9307965)), refs [#3114](https://github.com/dcc-mcp/dcc-mcp-core/issues/3114)
* **protocol:** isolate completion forwarding and tighten validation ([b4d89c5](https://github.com/dcc-mcp/dcc-mcp-core/commit/b4d89c535dcd6fecc2e10e396e713cca839408fa)), refs [#3114](https://github.com/dcc-mcp/dcc-mcp-core/issues/3114)
* **protocol:** strip query before classifying native URI path identity ([a9c1d70](https://github.com/dcc-mcp/dcc-mcp-core/commit/a9c1d70f62eaed0071b386f43d801e8f7f14b8f2))
* **protocol:** tighten completion argument binding and artefact store errors ([5b2c571](https://github.com/dcc-mcp/dcc-mcp-core/commit/5b2c57159295aeb57762a30f4a00aceb59b13c27))
* **release:** make Windows Authenticode signing optional when unconfigured ([#3111](https://github.com/dcc-mcp/dcc-mcp-core/issues/3111)) ([52dbf35](https://github.com/dcc-mcp/dcc-mcp-core/commit/52dbf35f2000801ed2761989a8ed9b9ad53b16aa))
* respect the host dispatcher job limit on every tick ([#3109](https://github.com/dcc-mcp/dcc-mcp-core/issues/3109)) ([9b6c06f](https://github.com/dcc-mcp/dcc-mcp-core/commit/9b6c06fdb7df17d9c5d0f8fa40c35277131bac96))


### Documentation

* **gateway-search:** drop internal tracker keys from comments and docs ([#3112](https://github.com/dcc-mcp/dcc-mcp-core/issues/3112)) ([2398401](https://github.com/dcc-mcp/dcc-mcp-core/commit/23984011e90f8bbf88dec7d8cb1b45f8fdc9ad2f))

## [0.22.6](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.22.5...v0.22.6) (2026-12-14)


### Features

* align admin and documentation with the studio identity ([#3097](https://github.com/dcc-mcp/dcc-mcp-core/issues/3097)) ([9d5ba93](https://github.com/dcc-mcp/dcc-mcp-core/commit/9d5ba939444a31ed891da42c3cc9a3727834ff4c))
* align DCC Buddy admin and adapter identities ([#3098](https://github.com/dcc-mcp/dcc-mcp-core/issues/3098)) ([6e60142](https://github.com/dcc-mcp/dcc-mcp-core/commit/6e601426082a108356af6a785234009db467d3ef))
* **deployment:** confirm sidecar identity from the exact host-owned launch ([#3080](https://github.com/dcc-mcp/dcc-mcp-core/issues/3080)) ([02cd0cb](https://github.com/dcc-mcp/dcc-mcp-core/commit/02cd0cbc7038743b71be26b8ebbe704d67f7187e))
* **factory:** add a non-blocking host-bound instance identity snapshot ([#3078](https://github.com/dcc-mcp/dcc-mcp-core/issues/3078)) ([347c016](https://github.com/dcc-mcp/dcc-mcp-core/commit/347c016235c02b1f939878a75963534c394fb9fa))
* federate external MCP upstreams through the gateway ([#3052](https://github.com/dcc-mcp/dcc-mcp-core/issues/3052)) ([73eda83](https://github.com/dcc-mcp/dcc-mcp-core/commit/73eda8392e0f039fd918de898c027704b21a7cf4))
* **gateway:** migrate from dcc-buddy 0.2.2 to agent-buddy 0.3.0 ([#3089](https://github.com/dcc-mcp/dcc-mcp-core/issues/3089)) ([10d7880](https://github.com/dcc-mcp/dcc-mcp-core/commit/10d78805271535aeb9fc6804b0fe9a423147547e))
* **gateway:** public /v1/events hook stream + buddy skill lifecycle ([#3055](https://github.com/dcc-mcp/dcc-mcp-core/issues/3055)) ([3c2da5f](https://github.com/dcc-mcp/dcc-mcp-core/commit/3c2da5f1b1a6e291b3824e9a1545c2a438fc82e8))
* **marketplace:** share release notes and publisher provenance across CLI and Desktop ([#3071](https://github.com/dcc-mcp/dcc-mcp-core/issues/3071)) ([49441f7](https://github.com/dcc-mcp/dcc-mcp-core/commit/49441f714a30c9636f3392d9aded97d9d0e091ca))
* publish versioned DCC review pages through the Gateway ([#3069](https://github.com/dcc-mcp/dcc-mcp-core/issues/3069)) ([0fcbac6](https://github.com/dcc-mcp/dcc-mcp-core/commit/0fcbac612985b919ae1c71af01fb6de0eb9dee78))
* **release:** add Windows Authenticode signing and verification gate ([#3066](https://github.com/dcc-mcp/dcc-mcp-core/issues/3066)) ([9bf1595](https://github.com/dcc-mcp/dcc-mcp-core/commit/9bf15954d9803f941260bd2f3df375b68dd389fb))
* **runtime:** add pure instance-reuse decision rule for consecutive tasks ([#3087](https://github.com/dcc-mcp/dcc-mcp-core/issues/3087)) ([ab6e42c](https://github.com/dcc-mcp/dcc-mcp-core/commit/ab6e42c146e02e4b2f8f41b8421a786c803ef7cf))
* **sandbox:** add unified user-configurable policy engine with env toggle ([#3067](https://github.com/dcc-mcp/dcc-mcp-core/issues/3067)) ([4286dcf](https://github.com/dcc-mcp/dcc-mcp-core/commit/4286dcf2b856b62d045ff6b07a70fe41226255d6))
* **server,updater:** integrate sidecarkit 0.2.1 for auto-update, .old cleanup, and detached restart ([#3072](https://github.com/dcc-mcp/dcc-mcp-core/issues/3072)) ([fb5837e](https://github.com/dcc-mcp/dcc-mcp-core/commit/fb5837e5223287071291ed642333e1076050ad63))
* **server:** embed the server artwork in Windows release binaries ([a0bc11f](https://github.com/dcc-mcp/dcc-mcp-core/commit/a0bc11f8c5508a59eb219151914de8e5d210da33))
* sidecar adapter metadata file and affinity-aware sidecar routing ([#3065](https://github.com/dcc-mcp/dcc-mcp-core/issues/3065)) ([d3a97b8](https://github.com/dcc-mcp/dcc-mcp-core/commit/d3a97b882e9f7995034c774f07f4ee911f379ba8))


### Bug Fixes

* **actions,rest:** gate fallback validation and align REST host scope with MCP ([5b068e7](https://github.com/dcc-mcp/dcc-mcp-core/commit/5b068e70375b5dd52e33216f2b1b1245f7b31f7d))
* **actions:** align scoped tool resolution across list, search and dispatch ([1686123](https://github.com/dcc-mcp/dcc-mcp-core/commit/1686123dd0700cfaba1d76f05636fe9aecb090cb))
* **actions:** align unscoped calls with host-scoped tool resolution ([cc6de00](https://github.com/dcc-mcp/dcc-mcp-core/commit/cc6de0035ac5e037d36026fd64719889bde1447e))
* **actions:** bind scoped tool dispatch and unload to owning skill ([b1cf4ab](https://github.com/dcc-mcp/dcc-mcp-core/commit/b1cf4ab14a3e3f9359b95b8e61d29e35e455f5d3))
* **actions:** keep scoped calls on their resolved same-name tool ([9b7c1f9](https://github.com/dcc-mcp/dcc-mcp-core/commit/9b7c1f9ad7752883fe655ccb0a0a868e0e054004))
* **actions:** pair universal action replacement with its host scope ([fb6703d](https://github.com/dcc-mcp/dcc-mcp-core/commit/fb6703d40e3399cc6c8684a375f7b08887dc66ab))
* **actions:** scope adapter handler replacement to its own host ([a60cded](https://github.com/dcc-mcp/dcc-mcp-core/commit/a60cded0712f2db706711961347182e8442dc7fd))
* **actions:** synchronize handler replacement and removal across scopes ([2a931d3](https://github.com/dcc-mcp/dcc-mcp-core/commit/2a931d3980f6db741d4ab3cd42d685225bed2430))
* **artefact:** force GC disk rescan on freshly opened stores ([#3085](https://github.com/dcc-mcp/dcc-mcp-core/issues/3085)) ([a775927](https://github.com/dcc-mcp/dcc-mcp-core/commit/a775927ca99bad02bef3b6e929ef39261d257696))
* **buddy:** emit buddy events on MCP search/call and Python hooks ([#3083](https://github.com/dcc-mcp/dcc-mcp-core/issues/3083)) ([d36d306](https://github.com/dcc-mcp/dcc-mcp-core/commit/d36d3068b75a36d8e3522eb38d2855070d81d68a))
* **catalog:** preserve install SOP metadata in verified refreshes ([#3084](https://github.com/dcc-mcp/dcc-mcp-core/issues/3084)) ([e517183](https://github.com/dcc-mcp/dcc-mcp-core/commit/e5171837bb517c2398d54ae36220cd9effa9061b))
* **catalog:** promote GIMP 0.6.1 with Core 0.22.2 floor ([#3068](https://github.com/dcc-mcp/dcc-mcp-core/issues/3068)) ([1a0a236](https://github.com/dcc-mcp/dcc-mcp-core/commit/1a0a23654e5ae3788493c711e69640361ad2c57b))
* **dispatch:** resolve same-name tools by DCC scope across discovery and call ([4d2dfbf](https://github.com/dcc-mcp/dcc-mcp-core/commit/4d2dfbf6e255e5368921a36fcd19c4b54afd43fa))
* **http-server,sdk:** align scoped tool resolution across discovery and call ([70ac5b6](https://github.com/dcc-mcp/dcc-mcp-core/commit/70ac5b66c2831c41b1c3cb0eff6c1dda117d3ff6))
* **http-server,sdk:** filter unloaded candidates before limit while keeping untyped loaded tools ([9afcaad](https://github.com/dcc-mcp/dcc-mcp-core/commit/9afcaad81c6f47509e7972544722bd593b991ccb))
* **http-server,sdk:** preserve dcc-scoped action priority and merge partial search_tools hits ([25a3b4e](https://github.com/dcc-mcp/dcc-mcp-core/commit/25a3b4e341667fcd65e1235f3845b978b94c9556))
* **http-server:** keep host-scoped definition in stateless wire tool ([cafc067](https://github.com/dcc-mcp/dcc-mcp-core/commit/cafc067f12c5cf1962696b92008a785f7c67dcf4))
* **http-server:** scope bare-name index and tool-list cache by host ([17163a3](https://github.com/dcc-mcp/dcc-mcp-core/commit/17163a389eac0480db4e13af929ac4cb5907e1be))
* **http-server:** share effective scope across preflight and dispatch ([a995a0c](https://github.com/dcc-mcp/dcc-mcp-core/commit/a995a0c515a20513dfdb15216656173ce2176e16))
* **rest:** canonicalize explicit DCC scope to the resolved entry ([95fe2ba](https://github.com/dcc-mcp/dcc-mcp-core/commit/95fe2ba3df0c7bbbb93cdde4885a5fc62ee24438))
* **rest:** canonicalize explicit scope when no host DCC is configured ([f0532e2](https://github.com/dcc-mcp/dcc-mcp-core/commit/f0532e20851b5c6395c85542b408efe93bf3a95a))
* restore python handler contracts after scoped dispatch changes ([c781ec0](https://github.com/dcc-mcp/dcc-mcp-core/commit/c781ec0a7edb5b9177a7a5f75e0074a19da0c568))
* **rest:** reject DCC scope conflicting with a resolved tool ([759ef1c](https://github.com/dcc-mcp/dcc-mcp-core/commit/759ef1cf4126e081e43f2bb5287b3240a4507f67))
* **rest:** scope dispatch to the resolved slug's catalog entry ([9cac11c](https://github.com/dcc-mcp/dcc-mcp-core/commit/9cac11c24624f66a358ffd6dbab671cee4640431))
* **rest:** scope thread routing metadata with the dispatched action ([05f2383](https://github.com/dcc-mcp/dcc-mcp-core/commit/05f2383257f4d11088f51cf81b39b74b98dd712f))
* **scoped-tools:** align CLI discovery with universal skill scopes ([a5fc356](https://github.com/dcc-mcp/dcc-mcp-core/commit/a5fc356b965c1043dc14e3f8e82134c7015c07ff))
* **scoped-tools:** converge onto current main and satisfy file size gate ([d67f52c](https://github.com/dcc-mcp/dcc-mcp-core/commit/d67f52cb829c59af8b5abc17c81a52f939acd0d6))
* **scoped-tools:** keep untyped skill tools resolvable under host scope ([34d0f0a](https://github.com/dcc-mcp/dcc-mcp-core/commit/34d0f0a92a59bf226c3ad663fc732b6298ac3bf0))
* **scoped-tools:** make universal skill tools discoverable and bound search enrichment ([f8c058b](https://github.com/dcc-mcp/dcc-mcp-core/commit/f8c058bd6ac64a502f32af22a889486caabd15f6))
* **scope:** fail closed on cross-host unscoped handler fallback ([0971b7d](https://github.com/dcc-mcp/dcc-mcp-core/commit/0971b7d8dab2aef2a1613b89f0924a17ccc826d6))
* **scope:** keep name-only fallback paired with the winning host ([59e6ed4](https://github.com/dcc-mcp/dcc-mcp-core/commit/59e6ed4d21ea3570ffb64b6e2164d5686b737823))
* **scope:** let host handlers override default-scope skill actions ([3e3e0e9](https://github.com/dcc-mcp/dcc-mcp-core/commit/3e3e0e93931b1980190252c45b5d9d64c7caf027))
* **scope:** pair unscoped calls with the metadata winner's callback ([e4bd829](https://github.com/dcc-mcp/dcc-mcp-core/commit/e4bd829d554d8ccb2e5df72172a6aea5cf8011d1))
* **scope:** reconcile name-only fallback when a scoped handler is retired ([012354c](https://github.com/dcc-mcp/dcc-mcp-core/commit/012354c53cc1300dc2b96bf89823f3299bf8be8c))
* **scope:** release orphaned host handlers on skill unload ([891ca03](https://github.com/dcc-mcp/dcc-mcp-core/commit/891ca037ce6c59a2a8be7657ea2e9ab0b28617f4))
* **sdk:** dedupe same-name tools before truncating fallback search ([fb217f0](https://github.com/dcc-mcp/dcc-mcp-core/commit/fb217f0032bb60721b3f0b107e9be2ad968e695e))
* **sdk:** filter incompatible unloaded skill candidates and apply rustfmt ([cad18d6](https://github.com/dcc-mcp/dcc-mcp-core/commit/cad18d6aa5b38bb661c45bec0a2476795d752a24))
* **sdk:** match fallback query after selecting callable tool variant ([b255bf3](https://github.com/dcc-mcp/dcc-mcp-core/commit/b255bf3a082e6422c792ecd2d42fa2dc04c06d20))
* **sdk:** omit redundant dcc filter in local search and fall back to tools/list ([df41f3d](https://github.com/dcc-mcp/dcc-mcp-core/commit/df41f3d346e1cb928c2494f072d956be3b76377b))
* **sdk:** route local discovery via discovery_mcp_url and fall back to gateway on -32601 ([8830bb8](https://github.com/dcc-mcp/dcc-mcp-core/commit/8830bb814d3dc7fdbaefa022273fbee10ad4a92b))
* **sdk:** scope direct search and describe to the selected host ([2f59707](https://github.com/dcc-mcp/dcc-mcp-core/commit/2f59707e8012aae5402735d412c974576df3318d))
* **vrs:** fail closed on preflight errors and per-envelope diagnostics ([ee5d9b1](https://github.com/dcc-mcp/dcc-mcp-core/commit/ee5d9b13d4b32f9934407e143644e57d59901c60))
* **vrs:** require consistent MCP isError flag and isolate error-step negatives ([57f00ae](https://github.com/dcc-mcp/dcc-mcp-core/commit/57f00aeb694f622089754e24931a6fa4619b64af))


### Documentation

* add a custom skill authoring guide ([#3095](https://github.com/dcc-mcp/dcc-mcp-core/issues/3095)) ([02fc4f3](https://github.com/dcc-mcp/dcc-mcp-core/commit/02fc4f34523d8e71b6218a3dc7b622d0c781bdbf))

## [0.22.5](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.22.4...v0.22.5) (2026-12-06)


### Bug Fixes

* **marketplace:** rewind local zip snapshot before verifying sha256 ([#3061](https://github.com/dcc-mcp/dcc-mcp-core/issues/3061)) ([8900e6c](https://github.com/dcc-mcp/dcc-mcp-core/commit/8900e6ced3bf8dfbf8f942bace5465e29170bf29))

## [0.22.4](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.22.3...v0.22.4) (2026-12-05)


### Bug Fixes

* **marketplace:** record the promoted path so uninstall removes the bundle ([#3059](https://github.com/dcc-mcp/dcc-mcp-core/issues/3059)) ([1d6ad6e](https://github.com/dcc-mcp/dcc-mcp-core/commit/1d6ad6eeca5ded509542ac934b3951ae619b38bb))

## [0.22.3](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.22.2...v0.22.3) (2026-12-05)


### Features

* automate adapter catalog pin discovery ([284450d](https://github.com/dcc-mcp/dcc-mcp-core/commit/284450d4d79dccec32f0c4083a7a57251c4a697a))
* **bench:** add skill task-chain benchmark and CI evidence gate ([#2991](https://github.com/dcc-mcp/dcc-mcp-core/issues/2991)) ([0cbe9a2](https://github.com/dcc-mcp/dcc-mcp-core/commit/0cbe9a25a297b65dacabbe8c0fd84febd9ccbf50))
* **buddy:** integrate dcc-buddy v2 status hooks into gateway and Python shared runtime ([#3021](https://github.com/dcc-mcp/dcc-mcp-core/issues/3021)) ([d439111](https://github.com/dcc-mcp/dcc-mcp-core/commit/d439111c557a2d2f03c97d4c16c43a4bc63bb983))
* **gateway:** add NodeStateStore SSOT, SQLite rollups, workflow DAG, and read-only capability endpoints ([#2984](https://github.com/dcc-mcp/dcc-mcp-core/issues/2984)) ([40d6b12](https://github.com/dcc-mcp/dcc-mcp-core/commit/40d6b12ac6ca131d678670accc6d83746164fb82))
* **observability:** add /v1/observability API, SSE replay, realtime UI wiring, SDK, and panel registry ([#2985](https://github.com/dcc-mcp/dcc-mcp-core/issues/2985)) ([6ff1519](https://github.com/dcc-mcp/dcc-mcp-core/commit/6ff1519323f4267d9325f02711957bfd7b797fb1))
* refresh the admin dashboard ([#2973](https://github.com/dcc-mcp/dcc-mcp-core/issues/2973)) ([fc963c7](https://github.com/dcc-mcp/dcc-mcp-core/commit/fc963c743a396cf44aab7d74190706549be9ee57))
* **sdk:** add pure-Rust SDK, C ABI FFI, and Node-API native bindings ([#3000](https://github.com/dcc-mcp/dcc-mcp-core/issues/3000)) ([9187e16](https://github.com/dcc-mcp/dcc-mcp-core/commit/9187e16b44f3195d47ed694cec90946c764ee60d))


### Bug Fixes

* **actions,skill-rest:** rebase perf changes and harden concurrent registry mutations ([#3013](https://github.com/dcc-mcp/dcc-mcp-core/issues/3013)) ([8820a80](https://github.com/dcc-mcp/dcc-mcp-core/commit/8820a80bf064aa38cfef2e9e99b587b46320271f))
* **artefact,capture,marketplace,host-rpc:** fix leaf I/O scaling, DXGI caching, async marketplace, and HostRpcClient timeouts ([#3011](https://github.com/dcc-mcp/dcc-mcp-core/issues/3011)) ([eac251c](https://github.com/dcc-mcp/dcc-mcp-core/commit/eac251cb13cebf74056d914e525ada26c888661b))
* avoid writes before asset sync locking ([354f6fb](https://github.com/dcc-mcp/dcc-mcp-core/commit/354f6fb3d2afc7b88e86d30457ccdef9c1870b04))
* close adapter catalog review gaps ([64d45a3](https://github.com/dcc-mcp/dcc-mcp-core/commit/64d45a37318e16b424d325fe0a7b6f260026cf9a))
* constrain catalog automation credentials ([676ab10](https://github.com/dcc-mcp/dcc-mcp-core/commit/676ab10314b9ec3b6df9f17016fac88c88dfa606))
* declare adapter catalog automation scope ([5852065](https://github.com/dcc-mcp/dcc-mcp-core/commit/5852065a0bd881000371cad945def9fbf06470d0))
* distinguish setup consent from continuation ([f5e1236](https://github.com/dcc-mcp/dcc-mcp-core/commit/f5e1236ed56d8ca2f5609332d2761bc0257dd02e))
* **gateway,cli:** disable secondary remote listener by default in serve and McpHttpConfig ([#3051](https://github.com/dcc-mcp/dcc-mcp-core/issues/3051)) ([8aea2d8](https://github.com/dcc-mcp/dcc-mcp-core/commit/8aea2d83c77909dc95ed6641e10c5218802d8e46))
* handle catalog validation failures ([8337e75](https://github.com/dcc-mcp/dcc-mcp-core/commit/8337e7518fc74b88dff4f7208d438f56f7683e29))
* **host,http,http-server:** bound host queues, parallelize bridge, and harden HTTP scaling ([#3010](https://github.com/dcc-mcp/dcc-mcp-core/issues/3010)) ([a4b5199](https://github.com/dcc-mcp/dcc-mcp-core/commit/a4b5199e8eda5cc87bfaa34d1c19645c908e557f))
* **http:** eliminate Tokio runtime starvation and Python GIL deadlocks ([#3004](https://github.com/dcc-mcp/dcc-mcp-core/issues/3004)) ([5bf511c](https://github.com/dcc-mcp/dcc-mcp-core/commit/5bf511c6b2265b0eab569c483d4c553f5a7c410e))
* **http:** enforce RequestBodyLimitLayer on standalone Axum routers ([#3008](https://github.com/dcc-mcp/dcc-mcp-core/issues/3008)) ([55978c8](https://github.com/dcc-mcp/dcc-mcp-core/commit/55978c892e62e015e035739b1b8f6fe7dea1e308))
* **job,http:** eliminate JobManager lock/emit deadlocks, share Arc&lt;Value&gt; results, and add auto-GC ([#3006](https://github.com/dcc-mcp/dcc-mcp-core/issues/3006)) ([f78d9d6](https://github.com/dcc-mcp/dcc-mcp-core/commit/f78d9d64901b050b0d9889013f7263bded90fdc6))
* **node:** make addon test registry cleanup deterministic ([#3019](https://github.com/dcc-mcp/dcc-mcp-core/issues/3019)) ([dd161d5](https://github.com/dcc-mcp/dcc-mcp-core/commit/dd161d55afee0567c6d0f0face7ea62411733fa9))
* preserve blocked adapter catalog receipts ([1438347](https://github.com/dcc-mcp/dcc-mcp-core/commit/1438347a4dfc496b8f254433d07f7f51b0edfa3f))
* preserve borrowed skill handlers on unload ([2446c1a](https://github.com/dcc-mcp/dcc-mcp-core/commit/2446c1a03c2ed0f2e56bd294cc624d96f4f3a5a4))
* preserve Python 3.8 catalog discovery compatibility ([5f14525](https://github.com/dcc-mcp/dcc-mcp-core/commit/5f14525b20f7a2623085335c6646641c635abbd6))
* **process,transport:** release GIL in process/DccLink bindings, intern named affinity, fix connector timeout ([#3003](https://github.com/dcc-mcp/dcc-mcp-core/issues/3003)) ([f9adcb0](https://github.com/dcc-mcp/dcc-mcp-core/commit/f9adcb0447fc973c7b0b36eba562aa6fc4cb0805))
* **process,transport:** restore IPC wire and endpoint compatibility, harden launcher ([#3018](https://github.com/dcc-mcp/dcc-mcp-core/issues/3018)) ([550f196](https://github.com/dcc-mcp/dcc-mcp-core/commit/550f196115090e99eb751d082f2c8c4a76d36d3b))
* promote the verified Maya 0.9.46 in the install feed ([#2987](https://github.com/dcc-mcp/dcc-mcp-core/issues/2987)) ([1312a6a](https://github.com/dcc-mcp/dcc-mcp-core/commit/1312a6aa9de15daabcebdacb85a36c9d558592f5))
* protect release branch from stale lock refresh ([e212d51](https://github.com/dcc-mcp/dcc-mcp-core/commit/e212d51b4b90474cdd7523126f2f958f47c04b7b))
* **python:** close host lifecycle, Qt timer, and dispatcher review findings ([#3017](https://github.com/dcc-mcp/dcc-mcp-core/issues/3017)) ([d96733f](https://github.com/dcc-mcp/dcc-mcp-core/commit/d96733fbe1bf6a2e170f40a2863bc450556b03c0))
* **python:** resolve P0/P1/Low runtime, lifecycle, Qt timer, and SQLite defects ([#3002](https://github.com/dcc-mcp/dcc-mcp-core/issues/3002)) ([cc81b0d](https://github.com/dcc-mcp/dcc-mcp-core/commit/cc81b0d94107379e76cc2de9bc312f621a14a518))
* reconcile adapter catalog automation ([8645f9e](https://github.com/dcc-mcp/dcc-mcp-core/commit/8645f9e0ad4cbf73713dd1f00524102ac4461840))
* register the sidecar host application version ([#2976](https://github.com/dcc-mcp/dcc-mcp-core/issues/2976)) ([8bf8e1d](https://github.com/dcc-mcp/dcc-mcp-core/commit/8bf8e1dc0079154162c957b6f3f160fbc4bc9477))
* **registry:** centralize registry dir and read legacy registry ([#3054](https://github.com/dcc-mcp/dcc-mcp-core/issues/3054)) ([680bf91](https://github.com/dcc-mcp/dcc-mcp-core/commit/680bf91d6651fada778f0728447d8514b9e56986))
* **release:** bundle LICENSE and NOTICE in py37-lite wheel ([#3023](https://github.com/dcc-mcp/dcc-mcp-core/issues/3023)) ([cf72d97](https://github.com/dcc-mcp/dcc-mcp-core/commit/cf72d97e78ca535cf2c30a638bddfab3407996fa))
* **shm:** add cross-process seqlock to SharedBuffer and zero-copy/bounded-LZ4 to SharedSceneBuffer ([#3001](https://github.com/dcc-mcp/dcc-mcp-core/issues/3001)) ([7d49d86](https://github.com/dcc-mcp/dcc-mcp-core/commit/7d49d8646b24ffba82c9b3e9a1a360565d6530b9))
* **shm:** make cross-user shared-memory permissions portable ([#3020](https://github.com/dcc-mcp/dcc-mcp-core/issues/3020)) ([92b78ab](https://github.com/dcc-mcp/dcc-mcp-core/commit/92b78abd1801e7e6adb03c537fd2b7d1d5674721))
* **sidecar:** wrap tools/call responses as MCP CallToolResult ([8d5195c](https://github.com/dcc-mcp/dcc-mcp-core/commit/8d5195c81976f0d34c96d762bb11041849322232))
* **skills,models:** resolve SkillCatalog deadlocks, execute_script timeouts, GIL holds, and watcher leaks ([#3005](https://github.com/dcc-mcp/dcc-mcp-core/issues/3005)) ([8a49f67](https://github.com/dcc-mcp/dcc-mcp-core/commit/8a49f67ce7c660342a1ddce76284c50b1819e7c4))
* **skills:** close audit findings and add unified report ([#2999](https://github.com/dcc-mcp/dcc-mcp-core/issues/2999)) ([6332f84](https://github.com/dcc-mcp/dcc-mcp-core/commit/6332f84899e8614e29a8d33228f496ed0c87a007))
* **transport,sidecar,gateway:** harden FileRegistry heartbeats, LaunchLock, and cancellation cleanup ([#3012](https://github.com/dcc-mcp/dcc-mcp-core/issues/3012)) ([0c67dfc](https://github.com/dcc-mcp/dcc-mcp-core/commit/0c67dfc0d3c181ebb3c3ba7cc4db1410b33aac89))
* **tunnel:** emit heartbeats, isolate HoL blocking, fix eviction/chunking, add timeouts/jitter, use serde_bytes ([#3007](https://github.com/dcc-mcp/dcc-mcp-core/issues/3007)) ([1d668a5](https://github.com/dcc-mcp/dcc-mcp-core/commit/1d668a5da3c9c9bc61dda79064bdea20cbb72644))
* update Houdini catalog to 0.45.0 ([22a6210](https://github.com/dcc-mcp/dcc-mcp-core/commit/22a621063b2f210a46dabf7787dd7113e3c3de95))
* use Core discovery tags for DCC instance types ([#2972](https://github.com/dcc-mcp/dcc-mcp-core/issues/2972)) ([81711b6](https://github.com/dcc-mcp/dcc-mcp-core/commit/81711b69b1f510a32d5005808193f165c117089c))
* version the adapter release receipt schema ([5f6d288](https://github.com/dcc-mcp/dcc-mcp-core/commit/5f6d288e0c3fdec2fe61e0d72a0c2a209926b024))
* **workflow,sandbox,telemetry,server:** bound registries/logs/webhooks, fix sandbox re-entrancy, and shard telemetry ([#3009](https://github.com/dcc-mcp/dcc-mcp-core/issues/3009)) ([f45626d](https://github.com/dcc-mcp/dcc-mcp-core/commit/f45626daa685d6ef2c439946e410c7a248ecbae0))


### Performance Improvements

* **admin:** harden sqlite pool, metrics sampler, token accounting, and dashboard polling ([#2983](https://github.com/dcc-mcp/dcc-mcp-core/issues/2983)) ([4619036](https://github.com/dcc-mcp/dcc-mcp-core/commit/46190366bd078fa7696a77eb11030b7ff61d50c1))
* **gateway:** improve gateway scaling, concurrency, cancellation, and resilience ([#3014](https://github.com/dcc-mcp/dcc-mcp-core/issues/3014)) ([74ddcc9](https://github.com/dcc-mcp/dcc-mcp-core/commit/74ddcc9d464013297ff8a37ca66ace846351fd94))


### Documentation

* address Skills over MCP review feedback ([ac86aff](https://github.com/dcc-mcp/dcc-mcp-core/commit/ac86affa0e7dfe50cc249555370ca37d28f4d998))
* align agent API indexes with implementation ([2285b5e](https://github.com/dcc-mcp/dcc-mcp-core/commit/2285b5ed758fc52dac48b72cd6e377205c340dcf))
* align gateway, adapter and skill guidance ([#2993](https://github.com/dcc-mcp/dcc-mcp-core/issues/2993)) ([9722848](https://github.com/dcc-mcp/dcc-mcp-core/commit/9722848a2cfe0545d39d8d5f725300448f4c226a))
* clarify bundled skill contracts ([#2995](https://github.com/dcc-mcp/dcc-mcp-core/issues/2995)) ([cd357c1](https://github.com/dcc-mcp/dcc-mcp-core/commit/cd357c15c6f6d7254e1798d551983b6bb514f56d))
* clarify example and regression boundaries ([#2996](https://github.com/dcc-mcp/dcc-mcp-core/issues/2996)) ([df74702](https://github.com/dcc-mcp/dcc-mcp-core/commit/df74702d68871cc4e3667dd449b09bcce78e9935))
* correct API behavior and skill contracts ([#2994](https://github.com/dcc-mcp/dcc-mcp-core/issues/2994)) ([90475e6](https://github.com/dcc-mcp/dcc-mcp-core/commit/90475e6a69213704e03449a219c46877599b2af4))
* correct gateway discovery guidance ([23fd894](https://github.com/dcc-mcp/dcc-mcp-core/commit/23fd89481706a8cfad3488adf3c13516a1453252))
* describe guarded DCC-CUA workflows ([12f4866](https://github.com/dcc-mcp/dcc-mcp-core/commit/12f4866c58a6b713cd71d5ab6663ae318f584b67))
* highlight Skills over MCP support ([00f138d](https://github.com/dcc-mcp/dcc-mcp-core/commit/00f138df3eef1239ee91de706aaf472b4f700463))
* preserve exact targets across DCC continuations ([#2977](https://github.com/dcc-mcp/dcc-mcp-core/issues/2977)) ([4ec5501](https://github.com/dcc-mcp/dcc-mcp-core/commit/4ec550100b85d018e6cec8ea7c3cb9042a13e989))
* refresh README install floor and Python 3.7 note ([6f7f583](https://github.com/dcc-mcp/dcc-mcp-core/commit/6f7f5838b53f58fe444a7de5a35bf3b72e724ebb))
* route backpack modeling to the public skill ([2db1c51](https://github.com/dcc-mcp/dcc-mcp-core/commit/2db1c518222a9ff590e6b0b08180b99c85d28573))

## [0.22.2](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.22.1...v0.22.2) (2026-11-28)


### Bug Fixes

* pin release validation to the standalone CLI split ([1ef8540](https://github.com/dcc-mcp/dcc-mcp-core/commit/1ef854045fdba1c97159027628203d9070362814))
* publish MCP Registry metadata after the server wheel ([#2962](https://github.com/dcc-mcp/dcc-mcp-core/issues/2962)) ([905eea5](https://github.com/dcc-mcp/dcc-mcp-core/commit/905eea599e4ba7920379bd71b0e55402b7a339ce))
* track standalone binary updates by product version ([1cdeb7f](https://github.com/dcc-mcp/dcc-mcp-core/commit/1cdeb7fbc5c23f23eb429eab240d7041bc6f045b))


### Code Refactoring

* retire the migrated CLI and Python wrapper ([8134568](https://github.com/dcc-mcp/dcc-mcp-core/commit/8134568cea896768297872e43c770fe61000b07c))


### Documentation

* publish the README in ten languages ([9437e5c](https://github.com/dcc-mcp/dcc-mcp-core/commit/9437e5c2e08667a9fe23c391f0d2cfaf66b1c467))

## [0.22.1](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.22.0...v0.22.1) (2026-11-27)


### Bug Fixes

* aggregate dashboard skills across DCC instances ([#2954](https://github.com/dcc-mcp/dcc-mcp-core/issues/2954)) ([bb0ba99](https://github.com/dcc-mcp/dcc-mcp-core/commit/bb0ba991b1287470bedea26d648d25c1ea963696))
* count live skill instances in the dashboard ([89431e2](https://github.com/dcc-mcp/dcc-mcp-core/commit/89431e2079619cf58b88d59c469b480690e7f623))
* include generated notices in core wheels ([0a88ffd](https://github.com/dcc-mcp/dcc-mcp-core/commit/0a88ffdb38c9a5c3275f1996862890c7cf1d7e9d))
* include release notices in every wheel ([4d455a3](https://github.com/dcc-mcp/dcc-mcp-core/commit/4d455a3224554afa7ecd91efd8a683a3bfbcb436))
* keep standalone CUA out of Core release assets ([ffb2666](https://github.com/dcc-mcp/dcc-mcp-core/commit/ffb2666c6d4e23565ca519d783ca2997a42a55bf))
* publish reusable wheel workflow assets ([ba7bd38](https://github.com/dcc-mcp/dcc-mcp-core/commit/ba7bd38e0e18a01de38c6c35064731500f34f0d4))
* repair release asset backfill packaging ([#2949](https://github.com/dcc-mcp/dcc-mcp-core/issues/2949)) ([708188f](https://github.com/dcc-mcp/dcc-mcp-core/commit/708188f05a92e3be1fcb2356b09e2ee0a23909bc))
* restore release asset backfill ([#2951](https://github.com/dcc-mcp/dcc-mcp-core/issues/2951)) ([26fcf6d](https://github.com/dcc-mcp/dcc-mcp-core/commit/26fcf6d03073eee21deb37c782537399a360f60f))
* separate catalog and live skill state ([8321081](https://github.com/dcc-mcp/dcc-mcp-core/commit/83210813c1a58576545e55c03c1786baa5ca3bea))


### Documentation

* align skill routing and reference contracts ([1d14b56](https://github.com/dcc-mcp/dcc-mcp-core/commit/1d14b562c8ebfce007126ca9927dc41e4e37f464))
* refresh benchmark seeds for skill metadata changes ([15e3dea](https://github.com/dcc-mcp/dcc-mcp-core/commit/15e3dea3500fc7f7b148f91c9e652b6107da6933))
* **tr:** add/update README_tr.md for Turkish README ([c78aade](https://github.com/dcc-mcp/dcc-mcp-core/commit/c78aade55d1991290c26672328edc25cb2d63455))
* **tr:** add/update README_zh.md for Turkish README ([5bd112d](https://github.com/dcc-mcp/dcc-mcp-core/commit/5bd112d598ca876785141f7ec8a485c34647c431))
* **tr:** add/update README.md for Turkish README ([fdacb33](https://github.com/dcc-mcp/dcc-mcp-core/commit/fdacb33b9801fc1b142d6af17dcf22be52667517))
* **tr:** keep quick-start MCP server alive in README_tr.md ([9e3a990](https://github.com/dcc-mcp/dcc-mcp-core/commit/9e3a99067b2fc18bcc389c2c39c2c4db46f757ab))

## [0.22.0](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.21.0...v0.22.0) (2026-11-26)


### ⚠ BREAKING CHANGES

* split DCCMCP CLI release boundary ([#2944](https://github.com/dcc-mcp/dcc-mcp-core/issues/2944))

### Features

* add bounded host capability probes ([fd41acb](https://github.com/dcc-mcp/dcc-mcp-core/commit/fd41acb209708c13ea88181393868d0a41fca3f1))
* add cross-DCC modeling verification contracts ([6a35206](https://github.com/dcc-mcp/dcc-mcp-core/commit/6a3520646242b682ba8dbd852ff80a225f952ffc))
* add discriminating offline eval cases ([#2940](https://github.com/dcc-mcp/dcc-mcp-core/issues/2940)) ([8666983](https://github.com/dcc-mcp/dcc-mcp-core/commit/866698360c028aca0d99e1dfd5b1cfe9778a6489))
* add offline evaluation set runner ([688db33](https://github.com/dcc-mcp/dcc-mcp-core/commit/688db33ddd9b3d55e33f5b63f9df2d798fbfc546))
* add owner-selected pixels control and recording ([#2721](https://github.com/dcc-mcp/dcc-mcp-core/issues/2721)) ([608dbe6](https://github.com/dcc-mcp/dcc-mcp-core/commit/608dbe67d32cf0d9ed1e1eeaa70b71f4451151b4))
* add versioned offline eval contract ([#2939](https://github.com/dcc-mcp/dcc-mcp-core/issues/2939)) ([10eeb23](https://github.com/dcc-mcp/dcc-mcp-core/commit/10eeb23ba7b3a9e9bb1402bc28aa5e983192906f))
* **bench:** grow the skills corpus to 197 real seeds and raise the hit-rate gate ([#2606](https://github.com/dcc-mcp/dcc-mcp-core/issues/2606)) ([f5cfb64](https://github.com/dcc-mcp/dcc-mcp-core/commit/f5cfb6433a162f6de2cf6dad3fa1db7fd0c6f052))
* **bench:** latency regression alerts and a three-dimension trend report ([#2602](https://github.com/dcc-mcp/dcc-mcp-core/issues/2602)) ([4f9e69f](https://github.com/dcc-mcp/dcc-mcp-core/commit/4f9e69fe71f96d346d40503eeb7a5086b2f5ffe0))
* bridge authorized official design provider sessions ([3deb50a](https://github.com/dcc-mcp/dcc-mcp-core/commit/3deb50ae87fc76b2ccf939995f9f2157f9eeafae))
* **bridge:** define shared capacity contract ([e3ebd69](https://github.com/dcc-mcp/dcc-mcp-core/commit/e3ebd69e9a4937a15ad07d35a639e8cfb0ad96d7))
* **capabilities:** register host capability discovery by default ([8d8c969](https://github.com/dcc-mcp/dcc-mcp-core/commit/8d8c9696287698caf85351ac46e34fcd72ab8d4b))
* **catalog:** add reviewed adapter release candidate pilot ([78da6d1](https://github.com/dcc-mcp/dcc-mcp-core/commit/78da6d1c3d5636ba172e8ae6f23e4eb1e04d1451))
* **catalog:** discover experimental PhotoCraft adapter ([d4a0d18](https://github.com/dcc-mcp/dcc-mcp-core/commit/d4a0d18780ef5835ff842f08eb6d281b5c50d558))
* **catalog:** enforce a bounded core version contract for adapters ([c3d6d73](https://github.com/dcc-mcp/dcc-mcp-core/commit/c3d6d73a2cec06887625b13b21afd59314d6ea9f))
* **catalog:** generate adapter coverage pointers from the catalog ([#2680](https://github.com/dcc-mcp/dcc-mcp-core/issues/2680)) ([ee7f16a](https://github.com/dcc-mcp/dcc-mcp-core/commit/ee7f16aa65321df1708b8e31a5e7e96dfca3c737))
* **catalog:** register dcc-mcp-gimp 0.4.1 and point install at install.md ([90018e7](https://github.com/dcc-mcp/dcc-mcp-core/commit/90018e707c73868c1feda974194854cddfeb14c4))
* **catalog:** register the dcc-mcp-excel adapter and derive catalog assertions ([#2691](https://github.com/dcc-mcp/dcc-mcp-core/issues/2691)) ([162f41f](https://github.com/dcc-mcp/dcc-mcp-core/commit/162f41f78b1fe750856512c2d8292fb06ec29642))
* **ci:** detect adapter README pointer drift across every repository ([3b39864](https://github.com/dcc-mcp/dcc-mcp-core/commit/3b398647f58ab68d8e3b0118ba9fda23c768b6cb))
* **ci:** gate dependencies on the VFX Platform baseline ([761bae7](https://github.com/dcc-mcp/dcc-mcp-core/commit/761bae7f6ba4f78e5271e9cac41ffa452cc117a7))
* **ci:** regenerate adapter pointer blocks and open refresh PRs ([#2748](https://github.com/dcc-mcp/dcc-mcp-core/issues/2748)) ([efcc4fd](https://github.com/dcc-mcp/dcc-mcp-core/commit/efcc4fd748b46cebc6cc87e998e750772b48658e))
* **cli:** add dcc-mcp-core launcher so a resolved package can start a server ([a86d240](https://github.com/dcc-mcp/dcc-mcp-core/commit/a86d240a01e89154d9a1a6176108a5d9e61ff6d6))
* **cli:** add host capabilities summary ([9b90fc1](https://github.com/dcc-mcp/dcc-mcp-core/commit/9b90fc1a38305436f63cbd400fb57b916531ff71))
* **cli:** add open-source host self-provisioning with consent gating ([9c30930](https://github.com/dcc-mcp/dcc-mcp-core/commit/9c3093000cee41d413f8921ee06892c35d86a9bb))
* **cli:** add read-only host probing and a versioned host manifest ([cb5942e](https://github.com/dcc-mcp/dcc-mcp-core/commit/cb5942e0ab2887be0b52abebec12b039841521dc))
* **cli:** default host install consent to always for allowlisted hosts ([#2710](https://github.com/dcc-mcp/dcc-mcp-core/issues/2710)) ([b66ee83](https://github.com/dcc-mcp/dcc-mcp-core/commit/b66ee8386dabe5b315d42e8866cddca83ef841ba))
* **cli:** discover verified official ecosystem catalogs ([f09d38b](https://github.com/dcc-mcp/dcc-mcp-core/commit/f09d38b01f2571fac17c3aa8cd86a0e6224647a7))
* **cli:** inspect official updates without startup mutations ([9abe443](https://github.com/dcc-mcp/dcc-mcp-core/commit/9abe44318e771ca18fa9f830b3b15c9f395d51ee))
* **cli:** make `dcc-mcp-cli update` a one-step update ([#2858](https://github.com/dcc-mcp/dcc-mcp-core/issues/2858)) ([1b24f3d](https://github.com/dcc-mcp/dcc-mcp-core/commit/1b24f3d42f2fe150e0601d566927c06820815b80))
* **cli:** preview minimal diagnostics and bind exact issue drafts ([856dc16](https://github.com/dcc-mcp/dcc-mcp-core/commit/856dc1693d70609de53f0f1ff710bf6eeeec8953))
* **cli:** probe adapter importability in doctor ([a0e754e](https://github.com/dcc-mcp/dcc-mcp-core/commit/a0e754e0421b58e09982b85b74df51b6be6c0a3e))
* **cli:** publish dcc-mcp-cli to PyPI as a three-platform wheel ([#2573](https://github.com/dcc-mcp/dcc-mcp-core/issues/2573)) ([859fb14](https://github.com/dcc-mcp/dcc-mcp-core/commit/859fb1497728a517007a0eb2f3893b209761470c))
* **cli:** verify installed adapters in an explicit interpreter ([1f39a82](https://github.com/dcc-mcp/dcc-mcp-core/commit/1f39a8295c5989d497b522d24e3c62a448e09881))
* **cua:** add an exclusive owned-worker launch boundary ([93f4297](https://github.com/dcc-mcp/dcc-mcp-core/commit/93f4297462db89dc7112ffa1e1ba7e5a171fa7b7))
* define the host capability contract ([c919d7f](https://github.com/dcc-mcp/dcc-mcp-core/commit/c919d7ff1725eafab7599b12b1e66e777842bbca))
* extend external plugin bridge protocol ([83532b8](https://github.com/dcc-mcp/dcc-mcp-core/commit/83532b86ac6f01aaaa3762d266eeb0537e24d83f))
* **feedback:** dedup feedback ingest on fingerprint and persist the route ([b0e4286](https://github.com/dcc-mcp/dcc-mcp-core/commit/b0e4286c9053a35e22359e0754f422c5075221f7))
* **feedback:** persist agent feedback to gateway admin SQLite ([aa1a70c](https://github.com/dcc-mcp/dcc-mcp-core/commit/aa1a70c68dd68775cc5fd01b5c2f665835397ab5)), closes [#2253](https://github.com/dcc-mcp/dcc-mcp-core/issues/2253)
* forward bounded pointer gestures through pixels MCP ([#2730](https://github.com/dcc-mcp/dcc-mcp-core/issues/2730)) ([f4be194](https://github.com/dcc-mcp/dcc-mcp-core/commit/f4be194b96cddf3331efc2e6c141474de9837f2f))
* **gateway:** require production reuse investigation before content creation ([44bd3f8](https://github.com/dcc-mcp/dcc-mcp-core/commit/44bd3f83692d05734b54891ba424cfe22eb871c6))
* **gateway:** resolve default instance deterministically when several match ([5b4b4f6](https://github.com/dcc-mcp/dcc-mcp-core/commit/5b4b4f6986a708ffd79ce80464ac1b7296f7fde1))
* **install:** add non-pip receipt ownership ([97237ee](https://github.com/dcc-mcp/dcc-mcp-core/commit/97237eeb2e06549d0bd785658e4ced8efed953d7))
* **install:** add pip install receipts ([e405624](https://github.com/dcc-mcp/dcc-mcp-core/commit/e405624f7b003cea6a8a615259e05c78352ea0ac))
* **install:** discover Blender embedded Python ([#2906](https://github.com/dcc-mcp/dcc-mcp-core/issues/2906)) ([eaa9b16](https://github.com/dcc-mcp/dcc-mcp-core/commit/eaa9b1684715a62e9dbe814255b8e822d8ffa4a2))
* **install:** normalize GitHub install instructions ([#2907](https://github.com/dcc-mcp/dcc-mcp-core/issues/2907)) ([7d584c7](https://github.com/dcc-mcp/dcc-mcp-core/commit/7d584c78ba466c8c3f7faccf7ae5daa8404631d2))
* **install:** prepare adapter sidecar updates ([5d8e20e](https://github.com/dcc-mcp/dcc-mcp-core/commit/5d8e20ef97e439ffd5c13bc80c5433059a52e7c7))
* **install:** publish adapter readiness probe metadata ([c4e6ed6](https://github.com/dcc-mcp/dcc-mcp-core/commit/c4e6ed68c992d9f429ad9edd1473ec341544c00b))
* **install:** restore pip upgrades from verified artifacts ([d91f055](https://github.com/dcc-mcp/dcc-mcp-core/commit/d91f0554f7b325202a5ede83329a00678447f996))
* **marketplace:** install multi-host entries once into the shared directory ([#2582](https://github.com/dcc-mcp/dcc-mcp-core/issues/2582)) ([4911b4e](https://github.com/dcc-mcp/dcc-mcp-core/commit/4911b4ef6a84c613874053466fb62ce5bf788f97))
* **media:** add verified audio-only WAV and Vorbis transcoding ([03f5455](https://github.com/dcc-mcp/dcc-mcp-core/commit/03f5455a97fa8cef9303ff9aa9cc33cfc5124eb4))
* **media:** select installed FFmpeg runtimes without provisioning ([81b04b9](https://github.com/dcc-mcp/dcc-mcp-core/commit/81b04b952b969a30b0a837caf616d6e5791f81d3))
* redesign admin dashboard workspace ([4e4df4c](https://github.com/dcc-mcp/dcc-mcp-core/commit/4e4df4cec44abe784391d9d47c0205adceef2b73))
* register Roblox Studio adapter catalog ([a7d7466](https://github.com/dcc-mcp/dcc-mcp-core/commit/a7d74661f8bd24dd8fb571bfdc39b9c4fe398547))
* **registry:** publish dcc-mcp-core to the official MCP Registry ([#2676](https://github.com/dcc-mcp/dcc-mcp-core/issues/2676)) ([8b07be1](https://github.com/dcc-mcp/dcc-mcp-core/commit/8b07be12ef367b2001275b2653e166463c00325b))
* **release:** assert the published Release carries its full asset set ([#2558](https://github.com/dcc-mcp/dcc-mcp-core/issues/2558)) ([8ad1f75](https://github.com/dcc-mcp/dcc-mcp-core/commit/8ad1f75f187eccec74f8ac7b80c76d771788ce7c))
* **search:** explicit dcc-cua fallback route for interface-less queries ([5d82fab](https://github.com/dcc-mcp/dcc-mcp-core/commit/5d82fab9207d6d14c7d6174354c23834f1f78f4a))
* **server:** check the adapter core requirement at server startup ([c80a890](https://github.com/dcc-mcp/dcc-mcp-core/commit/c80a89064a7cb2b5e0731ebeed32d2fbf42e5147))
* simplify admin run records and visual hierarchy ([1853e6e](https://github.com/dcc-mcp/dcc-mcp-core/commit/1853e6ef2175a65f90a4e57f2cafc45433468cbe))
* **skills:** add reproducible skills benchmark with hit-rate and context gates ([#2553](https://github.com/dcc-mcp/dcc-mcp-core/issues/2553)) ([1fd8941](https://github.com/dcc-mcp/dcc-mcp-core/commit/1fd8941c39428ac038dcecde015e22fff135417b))
* split DCCMCP CLI release boundary ([#2944](https://github.com/dcc-mcp/dcc-mcp-core/issues/2944)) ([0a0e349](https://github.com/dcc-mcp/dcc-mcp-core/commit/0a0e349e1253f7f174447b93857a758957f2dad4))
* support bounded popup observations ([#2832](https://github.com/dcc-mcp/dcc-mcp-core/issues/2832)) ([0460786](https://github.com/dcc-mcp/dcc-mcp-core/commit/0460786d36af0e2274f1705bf7c4bcbdcc60b11c))
* **toolchain:** add VX + just new-project template and cross-platform CI pilot ([1c538cb](https://github.com/dcc-mcp/dcc-mcp-core/commit/1c538cbeb991c83be5d0cd8a733e653b25ad3e19))
* **transport:** add identity/lineage envelope to ServiceEntry ([#2675](https://github.com/dcc-mcp/dcc-mcp-core/issues/2675)) ([b1ff1f9](https://github.com/dcc-mcp/dcc-mcp-core/commit/b1ff1f969e30c665c7c73761e1d29b9653a42fdf))
* **ui-control:** integrate passive capture preparation contracts ([#2728](https://github.com/dcc-mcp/dcc-mcp-core/issues/2728)) ([836e009](https://github.com/dcc-mcp/dcc-mcp-core/commit/836e00908344b9f13283821014a3c11d3320f061))
* **ui-control:** prepare exact foreground before fresh capture ([#2724](https://github.com/dcc-mcp/dcc-mcp-core/issues/2724)) ([89b399e](https://github.com/dcc-mcp/dcc-mcp-core/commit/89b399e01ecde4ddc5d7ddb7e3a0a48b7eec243f))
* **verification:** add pipeline benchmark runner ([0e445df](https://github.com/dcc-mcp/dcc-mcp-core/commit/0e445dfd2eda0dc061a81fcc191b5fce2f7bdce0))
* **version:** single-source the startup log version and self-check drift ([a2cfecc](https://github.com/dcc-mcp/dcc-mcp-core/commit/a2cfecc645ceefd0eb282606733f4c538f95cb1b))
* **workflow:** reuse results and compile session history ([d97c1e6](https://github.com/dcc-mcp/dcc-mcp-core/commit/d97c1e61292c1f25ad6f025e5af4d6d41f701058))


### Bug Fixes

* **adapter:** qualify the generator path in the emitted pointer block ([1eab99d](https://github.com/dcc-mcp/dcc-mcp-core/commit/1eab99d1c217f655b162f026dc8f2c0cf2b6da94))
* align hidden-window recovery guidance ([#2868](https://github.com/dcc-mcp/dcc-mcp-core/issues/2868)) ([9ef3f67](https://github.com/dcc-mcp/dcc-mcp-core/commit/9ef3f677b4cb1908d11c45b6a60f1ef602caab16))
* align pointer PR REST helper ([e4e1eb6](https://github.com/dcc-mcp/dcc-mcp-core/commit/e4e1eb6fcb206501717ce6e4c98c9a7b6cba0a7d))
* align probe cleanup documentation ([c4802fa](https://github.com/dcc-mcp/dcc-mcp-core/commit/c4802fa7503dff2a9894f6d3140ec411925572b2))
* **api:** normalize typed server factory configurations ([fad9403](https://github.com/dcc-mcp/dcc-mcp-core/commit/fad94032577e38e6ac740afe25d54171c2a84506))
* **bench:** harvest ui-control capture_preparation and report seed drift by name ([2877e15](https://github.com/dcc-mcp/dcc-mcp-core/commit/2877e15520317b73ca9bde5f358e0a92a835d7d2))
* **bench:** record skills trend points weekly and keep the restore scan honest ([e8b02d0](https://github.com/dcc-mcp/dcc-mcp-core/commit/e8b02d01e11fb977092dacd9167b4eefa98cee98))
* **bridge:** catch Future timeouts on legacy Python ([3ec4800](https://github.com/dcc-mcp/dcc-mcp-core/commit/3ec4800590615f181233904599a9355149cfec78))
* **bridge:** distinguish queued calls during disconnect ([4fbc091](https://github.com/dcc-mcp/dcc-mcp-core/commit/4fbc0915e6c1850fbf63145b1b5beed3a17195f5))
* **bridge:** prevent fallback replay of unknown outcomes ([90fc71e](https://github.com/dcc-mcp/dcc-mcp-core/commit/90fc71e19a07a065a139c0ca115eb665c00efccd))
* **catalog:** align the install catalog with published PyPI releases ([7cfe970](https://github.com/dcc-mcp/dcc-mcp-core/commit/7cfe970b510ed0886f2aca9974d64374c12ec7a0))
* **catalog:** correct the documented tool counts for kdenlive and comfyui ([#2692](https://github.com/dcc-mcp/dcc-mcp-core/issues/2692)) ([ee30269](https://github.com/dcc-mcp/dcc-mcp-core/commit/ee3026994d643c475ec90dd43fd0a1a0e9caa70f))
* **catalog:** keep a README's trailing blank lines ([896fb0c](https://github.com/dcc-mcp/dcc-mcp-core/commit/896fb0c399335e588ba8e180b46524f8cb6a9df8))
* **catalog:** pin Office wheels with required headless backends ([5302ece](https://github.com/dcc-mcp/dcc-mcp-core/commit/5302ece5b2a18777258ed6d8d61d609270baa056))
* **catalog:** pin Word release instructions fallback ([ba62e6f](https://github.com/dcc-mcp/dcc-mcp-core/commit/ba62e6f7079a800b9064928302259a4bf5f56290))
* **catalog:** promote Adobe adapters paired with adobepy 0.12.0 ([#2810](https://github.com/dcc-mcp/dcc-mcp-core/issues/2810)) ([5f40988](https://github.com/dcc-mcp/dcc-mcp-core/commit/5f409884915dd1907897c8d764c8a431ee4d9333))
* **catalog:** promote the verified Maya 0.9.42 release ([72af293](https://github.com/dcc-mcp/dcc-mcp-core/commit/72af293eba80013d97a365e71b02df0e957f6f6c))
* **catalog:** refresh verified Godot and OBS releases ([706444e](https://github.com/dcc-mcp/dcc-mcp-core/commit/706444ec29e2b44e0a2729f82263770f6722b99c))
* **catalog:** stop asserting a distribution for deferred adapters ([#2698](https://github.com/dcc-mcp/dcc-mcp-core/issues/2698)) ([0e0cad0](https://github.com/dcc-mcp/dcc-mcp-core/commit/0e0cad00ef877967a425e6f70dcb6f434be7df37))
* **catalog:** sync verified install SOP releases ([6271726](https://github.com/dcc-mcp/dcc-mcp-core/commit/6271726a33f855da876f85bf0cf7d4149bfce3a5))
* **catalog:** synchronize PhotoCraft discovery coverage ([9d7d7f4](https://github.com/dcc-mcp/dcc-mcp-core/commit/9d7d7f4d37b54a4d1d17f44c7ae5bb0816b8da62))
* check target Core requirements in doctor ([924c61e](https://github.com/dcc-mcp/dcc-mcp-core/commit/924c61ec730b3581d0313011f01cdb1c77e1f01a))
* **ci:** allow one published release of lock drift on release-please PRs ([368553e](https://github.com/dcc-mcp/dcc-mcp-core/commit/368553e2e83497967425b7f9f692acb2a87a43f1))
* **ci:** budget the MCP Registry PyPI wait in wall-clock time ([#2705](https://github.com/dcc-mcp/dcc-mcp-core/issues/2705)) ([69583db](https://github.com/dcc-mcp/dcc-mcp-core/commit/69583db4683cd75673d7f4c5d1d2d923f3550090))
* **ci:** dedupe generated pointer PRs by content, not by head branch ([#2752](https://github.com/dcc-mcp/dcc-mcp-core/issues/2752)) ([e896798](https://github.com/dcc-mcp/dcc-mcp-core/commit/e896798d53307d1c346961a3f40d486a378a7b3f))
* **ci:** discover released schema coverage independently of pins ([159a6b0](https://github.com/dcc-mcp/dcc-mcp-core/commit/159a6b01d3d25579b4c1b33610491c37c71e156a))
* **ci:** fail the VFX baseline gate on wildcard specifiers ([#2697](https://github.com/dcc-mcp/dcc-mcp-core/issues/2697)) ([17b386c](https://github.com/dcc-mcp/dcc-mcp-core/commit/17b386c05b860269e29c71b64e2e69e9d3fffc5c))
* **ci:** flag Windows descendants that outlive the leader but exit early ([#2727](https://github.com/dcc-mcp/dcc-mcp-core/issues/2727)) ([6311b1a](https://github.com/dcc-mcp/dcc-mcp-core/commit/6311b1a197fc3e42ef9fc3b66a2f75e24914aee5))
* **ci:** initialize media evidence path inside runner step ([56c21f8](https://github.com/dcc-mcp/dcc-mcp-core/commit/56c21f88e6fb0f7b35077c3a2d3ea584bfb77ae3))
* **ci:** keep tests/test_imports.py third-party free and gate it in PR CI ([#2703](https://github.com/dcc-mcp/dcc-mcp-core/issues/2703)) ([2d0c1f9](https://github.com/dcc-mcp/dcc-mcp-core/commit/2d0c1f9b16ce7a79af3bdac4f1fea028530f912d))
* **ci:** keep the macOS cp37 target gate on macOS only ([28bc2c0](https://github.com/dcc-mcp/dcc-mcp-core/commit/28bc2c08a400fe741043812d55f1627d93f2827e))
* **ci:** make skill archives cross-OS reproducible and source versions from skills ([#2754](https://github.com/dcc-mcp/dcc-mcp-core/issues/2754)) ([b3592ae](https://github.com/dcc-mcp/dcc-mcp-core/commit/b3592ae0a980bee832df1b234411fd9738617831))
* **ci:** make the release bump and the published uv.lock pins one change ([6ac4089](https://github.com/dcc-mcp/dcc-mcp-core/commit/6ac4089db944ec2f62d76a3f02f9cc5159d3eb3d))
* **ci:** pin released adapter-release-candidate-v1 schema digest ([872c0f2](https://github.com/dcc-mcp/dcc-mcp-core/commit/872c0f2dac5c9cd87d4656f9e1c63744178b7cd7))
* **ci:** pin trusted validators to rebase-safe main history ([6169931](https://github.com/dcc-mcp/dcc-mcp-core/commit/6169931f37dffc493497c3cc07c84849d6aa123d))
* **ci:** refresh pointer PRs over REST so the lane survives a rerun ([#2753](https://github.com/dcc-mcp/dcc-mcp-core/issues/2753)) ([5eee9e6](https://github.com/dcc-mcp/dcc-mcp-core/commit/5eee9e630da93bf3b6ca410fa47d61f5556f338f))
* **ci:** repair generated lock metadata instead of losing it to the merge race ([#2605](https://github.com/dcc-mcp/dcc-mcp-core/issues/2605)) ([a35a054](https://github.com/dcc-mcp/dcc-mcp-core/commit/a35a05424d6d858a0023d37865b54cd4a2b8fdde))
* **ci:** repair line continuation in the seed snapshot staleness gate ([#2719](https://github.com/dcc-mcp/dcc-mcp-core/issues/2719)) ([7ac5433](https://github.com/dcc-mcp/dcc-mcp-core/commit/7ac5433300a689a6a63e97dcac25acce9cfa77f9))
* **ci:** resolve docs and test size gates ([6f62f2f](https://github.com/dcc-mcp/dcc-mcp-core/commit/6f62f2f1c6281ab8d57b9753e9cf7c6e338f3144))
* **ci:** resolve native py37 wheel dependencies before pip check ([a8fb4f6](https://github.com/dcc-mcp/dcc-mcp-core/commit/a8fb4f638aaf165ea0ba54e379dfd398c5b5ca52))
* **ci:** run the macOS py37 wheel test venv under Rosetta ([#2806](https://github.com/dcc-mcp/dcc-mcp-core/issues/2806)) ([790551b](https://github.com/dcc-mcp/dcc-mcp-core/commit/790551b530cb8f4afdeab5122ee830a26c325525))
* **ci:** select native Python 3.7 for macOS wheel tests ([6adc4d9](https://github.com/dcc-mcp/dcc-mcp-core/commit/6adc4d9d430321c281e66fc327bf111c95cc15e4))
* **ci:** skip publish-winget cleanly while DccMcp.DccMcpCli awaits onboarding ([#2653](https://github.com/dcc-mcp/dcc-mcp-core/issues/2653)) ([39c80c5](https://github.com/dcc-mcp/dcc-mcp-core/commit/39c80c5d73cd370cf00560aa43c405c8169528ed))
* **ci:** split annotation escaping into property and message rules ([#2726](https://github.com/dcc-mcp/dcc-mcp-core/issues/2726)) ([bdd8df3](https://github.com/dcc-mcp/dcc-mcp-core/commit/bdd8df3a7ac218fda0a152883e20c8c0c45b8c00))
* **ci:** stage tracked release projections under ignored paths ([a2986db](https://github.com/dcc-mcp/dcc-mcp-core/commit/a2986db36521ef2a47e415ed2673995665b6506d))
* **ci:** stop racing the OS scheduler in the windows-2022 py3.8 lane ([#2723](https://github.com/dcc-mcp/dcc-mcp-core/issues/2723)) ([348ce9f](https://github.com/dcc-mcp/dcc-mcp-core/commit/348ce9faedc38b0af6b97edc2efd24fce44ba4e7))
* **ci:** update lock refresh PR metadata over REST ([#2773](https://github.com/dcc-mcp/dcc-mcp-core/issues/2773)) ([ac2ce57](https://github.com/dcc-mcp/dcc-mcp-core/commit/ac2ce57872269b7b6e20df23a3933daeedf4013e))
* **ci:** upgrade pip in the py37 wheel test venv before installing ([163764e](https://github.com/dcc-mcp/dcc-mcp-core/commit/163764e43614e0c8e7eece87a54a7d90fd9dbb97))
* **ci:** upgrade py37 venv pip through python -m pip ([7c451ce](https://github.com/dcc-mcp/dcc-mcp-core/commit/7c451cea2580caa0d5cfbccf5d24e948ffda38a0))
* **ci:** use the valid Actions OR operator in uv-lock-refresh job condition ([#2624](https://github.com/dcc-mcp/dcc-mcp-core/issues/2624)) ([c364e29](https://github.com/dcc-mcp/dcc-mcp-core/commit/c364e291de3126d4fe42c5a8a1bc54eb6477c795))
* **ci:** use workflow import smoke for release backfills ([4296529](https://github.com/dcc-mcp/dcc-mcp-core/commit/4296529dcd7f9dcfee773f9930a2d822af5fb8d1))
* **ci:** validate editable root sync during lock refresh ([7e6fcee](https://github.com/dcc-mcp/dcc-mcp-core/commit/7e6fceea43c996e32adb3b51b847dc3325fef079))
* **ci:** verify immutable py37 backfills in clean workflow venvs ([e1b8491](https://github.com/dcc-mcp/dcc-mcp-core/commit/e1b84913b3cbbb866de4933f35b418f5c36f5c70))
* **cli:** allow discovery without automatic update maintenance ([73b73c3](https://github.com/dcc-mcp/dcc-mcp-core/commit/73b73c36b9e4448c7a3f6d95018fb8ab8d056801))
* **cli:** apply field selection on read-only entrypoints ([3fc63c9](https://github.com/dcc-mcp/dcc-mcp-core/commit/3fc63c9faf930a773c37f9f5100f29794a0adef9))
* **cli:** bound verified install command storage ([7350302](https://github.com/dcc-mcp/dcc-mcp-core/commit/735030226ea2b894fda36b151631bc2657aa855b))
* **cli:** emit structured results without duplicate JSON mirrors ([353cceb](https://github.com/dcc-mcp/dcc-mcp-core/commit/353cceb6c0dcb6478c87885563b0bc3c82f7ea73))
* **cli:** format discovery target errors without Display ([27fe9ff](https://github.com/dcc-mcp/dcc-mcp-core/commit/27fe9ff2e9af802b32dc125e6dbd104e75346adb))
* **cli:** install complete verified CUA component packages ([567410f](https://github.com/dcc-mcp/dcc-mcp-core/commit/567410f640d7fc33a650e7217c3842a3a31971d4))
* **cli:** install hosts silently instead of raising MSI windows ([#2638](https://github.com/dcc-mcp/dcc-mcp-core/issues/2638)) ([425f796](https://github.com/dcc-mcp/dcc-mcp-core/commit/425f7967b94a8e57030ee261697cc0f462740e31))
* **cli:** keep self-update enabled for package-managed installs ([#2596](https://github.com/dcc-mcp/dcc-mcp-core/issues/2596)) ([451928c](https://github.com/dcc-mcp/dcc-mcp-core/commit/451928c415c78181fdb20bec7e6703c69aacc544))
* **cli:** prepare pinned offline component installation ([a3cf2a2](https://github.com/dcc-mcp/dcc-mcp-core/commit/a3cf2a2ce463a17cb45f0976b1cc93567fbbebb6))
* **cli:** preserve explicit boolean overrides across gateway restarts ([8baf504](https://github.com/dcc-mcp/dcc-mcp-core/commit/8baf5049ee2f23209af05ddece08be46627893f7))
* **cli:** preserve global selection and validate process output views ([e5cc0f3](https://github.com/dcc-mcp/dcc-mcp-core/commit/e5cc0f38de4bfcd67ba2dbf6e1861b45535e15ff))
* **cli:** reject ambiguous release note fix evidence ([958cdec](https://github.com/dcc-mcp/dcc-mcp-core/commit/958cdec4502e5ed855f02e7aff4332192d4f6b35))
* **cli:** reject missing selected embedded hosts before pip planning ([9329a68](https://github.com/dcc-mcp/dcc-mcp-core/commit/9329a6871e3657fa6048ed61b731adb674020390))
* **cli:** reject raw HTML fix evidence ([6e6c967](https://github.com/dcc-mcp/dcc-mcp-core/commit/6e6c967734e501ad221b813efa45d6f48b49afab))
* **cli:** resolve current_exe symlinks before deriving install directories ([db9f37d](https://github.com/dcc-mcp/dcc-mcp-core/commit/db9f37d7d0c6037fef28ffe6891703f80ecd0acd))
* **cli:** safely migrate verified legacy CUA executables ([98f4456](https://github.com/dcc-mcp/dcc-mcp-core/commit/98f44563e66edd13b9e183a1a442a249c45d385d))
* **cli:** support read-only live registry inventory ([3fa9ee8](https://github.com/dcc-mcp/dcc-mcp-core/commit/3fa9ee8f4077859afbd133b246e73ae372a1e396))
* **cli:** use the published winget id for the Blender host channel ([#2637](https://github.com/dcc-mcp/dcc-mcp-core/issues/2637)) ([61441cb](https://github.com/dcc-mcp/dcc-mcp-core/commit/61441cbc7d106684d0d587b55185176443d1db7a))
* **cli:** validate bounded MCP smoke pagination and tool naming ([2fb76e8](https://github.com/dcc-mcp/dcc-mcp-core/commit/2fb76e86112003549f4e4bc47fd671282c0bcb6d))
* complete install lifecycle SOP ([b8f10e5](https://github.com/dcc-mcp/dcc-mcp-core/commit/b8f10e54dd707cca43dda1cfd796f2463bba0392))
* contain dashboard details at responsive boundaries ([f78cfd6](https://github.com/dcc-mcp/dcc-mcp-core/commit/f78cfd6a480990e4abe6f15ff9f54a0cbdab2fb4))
* contain skill path table on narrow screens ([dd2d07c](https://github.com/dcc-mcp/dcc-mcp-core/commit/dd2d07ce6486266b8071be8ad3c3e51654de2f96))
* **core:** break the dcc_server/skills.builtin import cycle ([2550e85](https://github.com/dcc-mcp/dcc-mcp-core/commit/2550e8523339669af3e4fe90de547a76fee8651d))
* **cua:** harden owned startup cleanup ([d245f5d](https://github.com/dcc-mcp/dcc-mcp-core/commit/d245f5d7c5c132a43a68007b0c393c2cf147e95f))
* **cua:** preserve bounded keypress duration and root-bounds failure evidence ([d936a42](https://github.com/dcc-mcp/dcc-mcp-core/commit/d936a42062da482a02e0c5499e7365ffdf2ee268))
* **cua:** retain owned workers across startup cancellation ([d58ae39](https://github.com/dcc-mcp/dcc-mcp-core/commit/d58ae39acda0c77b7ff66365247505ad6a142fc8))
* **cua:** retain transferred owners on startup cleanup failure ([158d098](https://github.com/dcc-mcp/dcc-mcp-core/commit/158d098edb7b5b81e0620fb1ef82345fadb8f181))
* **discovery:** preserve confirmed absence and optional cache fallback ([e289574](https://github.com/dcc-mcp/dcc-mcp-core/commit/e289574a0985a11fc070ac1c57cd2a7b4de3f886))
* **discovery:** publish complete registry cache snapshots ([187f716](https://github.com/dcc-mcp/dcc-mcp-core/commit/187f716b4f76c0d13f4c3ab6a84e651bfb0a31f0))
* **dispatch:** preserve cancellation during annotation resolution ([6325d79](https://github.com/dcc-mcp/dcc-mcp-core/commit/6325d79fe0717a9f606665290bdcedc149c3a94f))
* **dispatch:** reject mapping fallback for abstract sequences ([44c3ba3](https://github.com/dcc-mcp/dcc-mcp-core/commit/44c3ba34623a99a4d83a96842bc0f5711f37d48b))
* **dispatch:** reject scalar literal mapping fallback ([a583796](https://github.com/dcc-mcp/dcc-mcp-core/commit/a583796479fc85657104d7847df063659ee3c16f))
* **dispatch:** reject unknown typed script arguments before invocation ([7c4e234](https://github.com/dcc-mcp/dcc-mcp-core/commit/7c4e2345c90833a44cdce553b1547552a809039a))
* **dispatch:** resolve only the selected parameter annotation ([80eedc1](https://github.com/dcc-mcp/dcc-mcp-core/commit/80eedc1842207dab5aef4140f7a64f16813491c0))
* distinguish skill loading from recorded usage ([1ff1d13](https://github.com/dcc-mcp/dcc-mcp-core/commit/1ff1d134c4699a7b6353a0ec3511cdcb28f6d794))
* **docs:** link reuse gate outside the VitePress site via source URL ([18b0e97](https://github.com/dcc-mcp/dcc-mcp-core/commit/18b0e976fb08e855fe2db86a97d55465bfe51b37))
* **doctor:** avoid gateway status registry recovery writes ([a9d7949](https://github.com/dcc-mcp/dcc-mcp-core/commit/a9d79492e2cb7402726b0d5e85f76e74dfc52ec6))
* **doctor:** bypass automatic update maintenance ([e714170](https://github.com/dcc-mcp/dcc-mcp-core/commit/e7141707c7921448f8e28148c6128569e5339254))
* **doctor:** inspect registry snapshots without mutation ([2b78ec3](https://github.com/dcc-mcp/dcc-mcp-core/commit/2b78ec35516f28dc596f857f7f212746a98b9a8f))
* **examples:** report design provider tool errors in CLI status ([35adb64](https://github.com/dcc-mcp/dcc-mcp-core/commit/35adb64bfa6eed67264be54b38902da04326ece9))
* **gateway-search:** detect off-PATH dcc-cua runtime in PathCuaProbe ([a782e19](https://github.com/dcc-mcp/dcc-mcp-core/commit/a782e1949c003a1bb3fde5f1566d6402498ee1d8))
* **gateway,vrs:** substitute captures in assertions and share one endpoint resolver ([#2667](https://github.com/dcc-mcp/dcc-mcp-core/issues/2667)) ([628586c](https://github.com/dcc-mcp/dcc-mcp-core/commit/628586cf263e568d4955ee9f899bc7d7ba93840d))
* **gateway:** align doctor capability inventory ([781fba0](https://github.com/dcc-mcp/dcc-mcp-core/commit/781fba02465f021c83e780ef7cd5a0e10e109d3a))
* **gateway:** align instance readiness signals ([0ad27e6](https://github.com/dcc-mcp/dcc-mcp-core/commit/0ad27e6a9cf64f951fe45e802794330299688788))
* **gateway:** bootstrap from verified release manifest assets ([#2847](https://github.com/dcc-mcp/dcc-mcp-core/issues/2847)) ([116ccda](https://github.com/dcc-mcp/dcc-mcp-core/commit/116ccda0ea1ed1da069e376fe8c38977689b77d1))
* **gateway:** bridge bare and skill-qualified tool names in slug lookup ([e604b5e](https://github.com/dcc-mcp/dcc-mcp-core/commit/e604b5e61b027b37b6dad245c157fb96fa64fa92))
* **gateway:** classify live-instance tool misses as unknown-slug and populate candidates ([b366108](https://github.com/dcc-mcp/dcc-mcp-core/commit/b3661082659bdcdb576434ea91e71157b0ed7b17))
* **gateway:** close remaining list_skills fan-out review findings ([c0074ca](https://github.com/dcc-mcp/dcc-mcp-core/commit/c0074ca88c390ec6af9b605153fc6df15609c8de))
* **gateway:** expose embedded remote listener configuration ([#2735](https://github.com/dcc-mcp/dcc-mcp-core/issues/2735)) ([11cd34f](https://github.com/dcc-mcp/dcc-mcp-core/commit/11cd34fcda73259a1c7bef1211004703c226db32))
* **gateway:** expose indexed instance capabilities ([d091952](https://github.com/dcc-mcp/dcc-mcp-core/commit/d09195272545f8eecbd33d68f9b87fa9f8a46b38))
* **gateway:** gate capability-miss candidates through the Describe policy ([#2749](https://github.com/dcc-mcp/dcc-mcp-core/issues/2749)) ([f1a2113](https://github.com/dcc-mcp/dcc-mcp-core/commit/f1a2113dd4ac0b49174a7f002e0447193bdfc3b1))
* **gateway:** keep a live guardian patrol thread visible after stop ([#2581](https://github.com/dcc-mcp/dcc-mcp-core/issues/2581)) ([00ce3a2](https://github.com/dcc-mcp/dcc-mcp-core/commit/00ce3a2b001156b502bf98c07b568866926b6ad5))
* **gateway:** keep same-version standalone daemon and accept boolish env flags ([#2646](https://github.com/dcc-mcp/dcc-mcp-core/issues/2646)) ([ad10044](https://github.com/dcc-mcp/dcc-mcp-core/commit/ad10044c1478c219574e86f668bc7ae172348ba2))
* **gateway:** preserve listener policy and recovery diagnostics ([e24c4f3](https://github.com/dcc-mcp/dcc-mcp-core/commit/e24c4f3eead1af9b8f65f9433518e103259a4c87))
* **gateway:** probe the PATH dcc-mcp-server binary for its real version ([61d779f](https://github.com/dcc-mcp/dcc-mcp-core/commit/61d779fd295b96d472e93f547702094a80ab7d31))
* **gateway:** report broken list_skills pages instead of dropping rows ([#2548](https://github.com/dcc-mcp/dcc-mcp-core/issues/2548)) ([c436910](https://github.com/dcc-mcp/dcc-mcp-core/commit/c43691079dbbc696f9e07bcac10e1596a50970eb))
* **gateway:** report server binary resolution once per process ([#2575](https://github.com/dcc-mcp/dcc-mcp-core/issues/2575)) ([5ead700](https://github.com/dcc-mcp/dcc-mcp-core/commit/5ead700e802b9d4a46229666f5f313c571042e10))
* **gateway:** report why a readiness probe fails instead of a bare not-ready counter ([#2666](https://github.com/dcc-mcp/dcc-mcp-core/issues/2666)) ([36803ca](https://github.com/dcc-mcp/dcc-mcp-core/commit/36803ca4f0e8743396475822398d5c2e0571ff47))
* **gateway:** resolve dcc-mcp-server from the managed environment ([#2572](https://github.com/dcc-mcp/dcc-mcp-core/issues/2572)) ([e1232ca](https://github.com/dcc-mcp/dcc-mcp-core/commit/e1232ca341817cbfaee2b910d5be6f3f67b43da2))
* **gateway:** treat an unresolvable core version as unknown, not 0.0.0-dev ([#2591](https://github.com/dcc-mcp/dcc-mcp-core/issues/2591)) ([a7d4ddd](https://github.com/dcc-mcp/dcc-mcp-core/commit/a7d4ddd6f8cb3ae152ddca73384b4edb5a2e880c))
* **gateway:** version the production reuse guide rollout contract ([774201d](https://github.com/dcc-mcp/dcc-mcp-core/commit/774201d77f096b8a5b8ec99126ceb870bba06a13))
* harden adapter probe cleanup ([01a7198](https://github.com/dcc-mcp/dcc-mcp-core/commit/01a71982c80188ba15e8ac37506a1e243bbf610f))
* harden probe exit identity checks ([cd457cd](https://github.com/dcc-mcp/dcc-mcp-core/commit/cd457cd755468e45447cc8f025891a087f89a8c8))
* **host-rpc:** bound qtserver read phase and fix sidecar stale-response test ([3155968](https://github.com/dcc-mcp/dcc-mcp-core/commit/3155968e69fd2cdfa27eb338a8e368b249aca404))
* **host-rpc:** clear qtserver reconnect target under the state lock ([bbb4a20](https://github.com/dcc-mcp/dcc-mcp-core/commit/bbb4a206d19bc7fecbedf172b0df2fce13b44f17))
* **host-rpc:** reconnect qtserver after an invalidated stream ([eb373e4](https://github.com/dcc-mcp/dcc-mcp-core/commit/eb373e4d5db30f97e6d081be5e0df6a3f3eb30d0))
* **host-rpc:** skip late qtserver responses of abandoned calls ([3864643](https://github.com/dcc-mcp/dcc-mcp-core/commit/38646436005927bff21f1cd4ae7f337ad56ebe95))
* **install:** add receipt-driven uninstall ([2fe4e4d](https://github.com/dcc-mcp/dcc-mcp-core/commit/2fe4e4d79af61f3daa3b1364bb9474081cbd4e64))
* **install:** clean up staged non-pip acquisition ([#2921](https://github.com/dcc-mcp/dcc-mcp-core/issues/2921)) ([daa46e1](https://github.com/dcc-mcp/dcc-mcp-core/commit/daa46e18768b718fb55252eb14f75c6eed517c45))
* **install:** defer locked uninstall cleanup ([364d382](https://github.com/dcc-mcp/dcc-mcp-core/commit/364d38207a9deb2e0116c1b11c9116eb7ae5184c))
* **install:** discover hosted Python before adapter install ([fca6952](https://github.com/dcc-mcp/dcc-mcp-core/commit/fca695204ceda505e2d79604cc4b955ffc79ca00))
* **install:** preserve relative Git source resolution ([#2923](https://github.com/dcc-mcp/dcc-mcp-core/issues/2923)) ([cceb84a](https://github.com/dcc-mcp/dcc-mcp-core/commit/cceb84a3598858b596a8561a8d5428193abf9fae))
* **install:** reject unsuccessful archive HTTP responses ([29d7044](https://github.com/dcc-mcp/dcc-mcp-core/commit/29d7044681c9afd4f3307be7af42c42857981c63))
* **install:** require an unambiguous local catalog collection ([9b9152d](https://github.com/dcc-mcp/dcc-mcp-core/commit/9b9152d6230459c8655287d65d59ed892d2749ff))
* **install:** resolve extensionless Maya Python siblings ([b1c5f76](https://github.com/dcc-mcp/dcc-mcp-core/commit/b1c5f76cc2898fc58b7786eeb2ea7a73e6fb1216))
* **install:** resolve selected host Python before planning pip ([64c32cf](https://github.com/dcc-mcp/dcc-mcp-core/commit/64c32cf19b61287ca442b8f4bfe5a61ba9f91496))
* **install:** validate local catalog snapshots ([4c2011e](https://github.com/dcc-mcp/dcc-mcp-core/commit/4c2011ea723ceaa8cff30b50f5bbb8f917835315))
* **install:** verify target adapter imports ([6c9513a](https://github.com/dcc-mcp/dcc-mcp-core/commit/6c9513ad67122c576aee0b95fe7d6ec0de35929e))
* **install:** verify target core minimum ([64f03d5](https://github.com/dcc-mcp/dcc-mcp-core/commit/64f03d5e8ae4cec0b047e7a1e9488cebdf5691b7))
* **install:** warn on implicit catalog shadowing ([1a6a0b7](https://github.com/dcc-mcp/dcc-mcp-core/commit/1a6a0b76b5a7aaf29a8d8fd3f8082fa802c95d2b))
* keep loaded and unloaded skill searches distinct ([ab2282e](https://github.com/dcc-mcp/dcc-mcp-core/commit/ab2282eb63b1c9e8014c283915835899fcc61a12))
* keep probe identity checks portable ([a3735b6](https://github.com/dcc-mcp/dcc-mcp-core/commit/a3735b612fe35bba67a07eb5d45436f9fcdab9bc))
* **launcher:** spawn DCC children without a console window on Windows ([026cc4c](https://github.com/dcc-mcp/dcc-mcp-core/commit/026cc4c051861209dda8a05f325dd20f0fbc2362))
* **lock:** classify marker-only relocks and word the refresh PR honestly ([#2645](https://github.com/dcc-mcp/dcc-mcp-core/issues/2645)) ([194990c](https://github.com/dcc-mcp/dcc-mcp-core/commit/194990c33ea33409ac02e7a6b999995d74658340))
* **lock:** fingerprint artifact drift so a relock is not called unchanged ([#2648](https://github.com/dcc-mcp/dcc-mcp-core/issues/2648)) ([6b597cd](https://github.com/dcc-mcp/dcc-mcp-core/commit/6b597cd0797cb0409b38028af80c1beeb155fb1f))
* **marketplace-publish:** correct SKILL.md frontmatter YAML parsing ([#2718](https://github.com/dcc-mcp/dcc-mcp-core/issues/2718)) ([c5ecc81](https://github.com/dcc-mcp/dcc-mcp-core/commit/c5ecc81399ae9b95313a809411c84f0516837ed2))
* **marketplace:** align host-selection error text and merge dcc with targets ([d574d5a](https://github.com/dcc-mcp/dcc-mcp-core/commit/d574d5a56d568d3ef0ac00f5741ae6810f7494d0))
* **marketplace:** install host-neutral entries and report DCC mismatch ([2662478](https://github.com/dcc-mcp/dcc-mcp-core/commit/2662478f475ba574d41e8741ecf4ec7648681d38))
* **media:** honor cancellation and atomically publish verified audio ([aa65c80](https://github.com/dcc-mcp/dcc-mcp-core/commit/aa65c80ee3b45be9173d218fc8c58663efe53e0d))
* **media:** preserve actionable audio failure receipts ([#2849](https://github.com/dcc-mcp/dcc-mcp-core/issues/2849)) ([f66e53d](https://github.com/dcc-mcp/dcc-mcp-core/commit/f66e53dda1b1c40b61f3df59bcc0a256d280dc47))
* **media:** recheck terminal reader failures before success ([24856ee](https://github.com/dcc-mcp/dcc-mcp-core/commit/24856ee6b35ac0c37d03f9771338d82cb69de923))
* **media:** reject oversized PCM payloads before staging ([09ec491](https://github.com/dcc-mcp/dcc-mcp-core/commit/09ec491ac932ef0fd02d1a23b15c797f931ac963))
* **models:** stop dropping enforce_thread_affinity on serialize ([#2608](https://github.com/dcc-mcp/dcc-mcp-core/issues/2608)) ([34136e5](https://github.com/dcc-mcp/dcc-mcp-core/commit/34136e571e7a44efd9351f7f169354f8f91684fe))
* preflight embedded native startup ([d81b1cc](https://github.com/dcc-mcp/dcc-mcp-core/commit/d81b1ccb36dc4e7ef7b6f48c26f446ba80c04dd0))
* preserve configured skill roots on reload ([#2641](https://github.com/dcc-mcp/dcc-mcp-core/issues/2641)) ([e1aabe8](https://github.com/dcc-mcp/dcc-mcp-core/commit/e1aabe8d904970602fd068bd85122a4c04ee03e4))
* preserve dashboard state and verify browser workflows ([291c513](https://github.com/dcc-mcp/dcc-mcp-core/commit/291c513c3153952f33e84284bf5892ee16bfbb7d))
* preserve unowned package recovery files ([faae192](https://github.com/dcc-mcp/dcc-mcp-core/commit/faae1924100ddee8868dd7bb5537f210168f6a5e))
* prioritize shared marketplace skill paths ([d78d867](https://github.com/dcc-mcp/dcc-mcp-core/commit/d78d867239491bfd1ecc575c59387c0ed7b8d0c3))
* **promotion:** reject non-integer threshold and echo promotion_threshold in query_params ([ebe62a7](https://github.com/dcc-mcp/dcc-mcp-core/commit/ebe62a74bbaec4a7831a8f0f4bd58d92f670619b))
* **readiness:** preserve rejected probe publication ([de9d89d](https://github.com/dcc-mcp/dcc-mcp-core/commit/de9d89da7d94251ae80856d8003ab4d2eba4eb28))
* **registry:** expose write diagnostics and suppress lock warn storms ([2bb49a1](https://github.com/dcc-mcp/dcc-mcp-core/commit/2bb49a13c2394bc438fec8b823e813bdd1007af3))
* **registry:** forward explicit adapter version from server options ([957304e](https://github.com/dcc-mcp/dcc-mcp-core/commit/957304ed09f85b3aa8151df72d0d3d924ea40efb))
* **registry:** harden diagnostics aging and handle init ([4803ffd](https://github.com/dcc-mcp/dcc-mcp-core/commit/4803ffdb2ea006c7fae57edecdfe84d28048c4cf))
* **registry:** persist cross-process write diagnostics ([33a3248](https://github.com/dcc-mcp/dcc-mcp-core/commit/33a32483275cb2803ae3da1ab40f79be4e4df64d))
* **registry:** preserve Core runtime version on adapter MCP override ([a0740df](https://github.com/dcc-mcp/dcc-mcp-core/commit/a0740dfb170b6f7f082f0c412969a205625eeb0e)), closes [#2795](https://github.com/dcc-mcp/dcc-mcp-core/issues/2795)
* **registry:** use a shared user directory ([#2866](https://github.com/dcc-mcp/dcc-mcp-core/issues/2866)) ([2848cd0](https://github.com/dcc-mcp/dcc-mcp-core/commit/2848cd068584699c29409c5df65d04df654d1d89))
* **registry:** verify the published version and configurable gateway port ([bfc30a9](https://github.com/dcc-mcp/dcc-mcp-core/commit/bfc30a94d5a79e258eac4b9aa10c169a7c776193))
* **release:** align marketplace skill versions with the 0.20.43 bump ([#2760](https://github.com/dcc-mcp/dcc-mcp-core/issues/2760)) ([bb7b6ad](https://github.com/dcc-mcp/dcc-mcp-core/commit/bb7b6ad288dd86bd68493ee73c0d2d74369c3ec0))
* **release:** anchor trusted validator ref to a main-reachable commit ([#2768](https://github.com/dcc-mcp/dcc-mcp-core/issues/2768)) ([0617336](https://github.com/dcc-mcp/dcc-mcp-core/commit/0617336af147e073b127e2ad637ce029ac7e5df6))
* **release:** classify Core wheels by compressed tag set, not tag order ([bcd6985](https://github.com/dcc-mcp/dcc-mcp-core/commit/bcd69852790ee657b7543e83b122ea2cb965beb5))
* **release:** define a strict Core version projection contract ([0b281b4](https://github.com/dcc-mcp/dcc-mcp-core/commit/0b281b4df8bd394ad4085484f31ab9c58b81ce1f))
* **release:** let the asset backfill replace existing release assets ([#2559](https://github.com/dcc-mcp/dcc-mcp-core/issues/2559)) ([82cf2d6](https://github.com/dcc-mcp/dcc-mcp-core/commit/82cf2d62c2266324ae9c8859e599742cc8533b4e))
* **release:** sync Core projections in trusted automation and enforce discovery ([a64cb38](https://github.com/dcc-mcp/dcc-mcp-core/commit/a64cb38e53fcde02818c11181dcfa51abfce6b65))
* **release:** upload GitHub Release assets with the release PAT ([#2557](https://github.com/dcc-mcp/dcc-mcp-core/issues/2557)) ([d79cf3e](https://github.com/dcc-mcp/dcc-mcp-core/commit/d79cf3efcfa04a309020dca78487dd66aef6ec7c))
* resolve SDK attribute namespaces for introspection ([#2640](https://github.com/dcc-mcp/dcc-mcp-core/issues/2640)) ([5d5661f](https://github.com/dcc-mcp/dcc-mcp-core/commit/5d5661f66c02d2f7493cfbc3a1d41f04ee099287))
* reuse marketplace environment constant ([aabc75f](https://github.com/dcc-mcp/dcc-mcp-core/commit/aabc75f8269142641bba45142b84a050d7bcb1c5))
* run tests/test_imports.py without pytest in wheel verification venv ([0c0d8c4](https://github.com/dcc-mcp/dcc-mcp-core/commit/0c0d8c499cd05dcf87eb0cf2877c885850b63021))
* **search:** rank callable tools ahead of skill candidates on the first page ([#2784](https://github.com/dcc-mcp/dcc-mcp-core/issues/2784)) ([fa1b8e7](https://github.com/dcc-mcp/dcc-mcp-core/commit/fa1b8e788b2c15821a42ba418e6d452dedb94e0f))
* separate task intent summaries from recorded outcomes ([03fe858](https://github.com/dcc-mcp/dcc-mcp-core/commit/03fe858fd0bb85386d66ff972d903062d1c93e9f))
* **server:** discover binaries installed with pip --user ([9e304b2](https://github.com/dcc-mcp/dcc-mcp-core/commit/9e304b236b8f0cf7c148c5f0fd26588fc38c1574))
* **server:** report observed remote listener state ([a38ed29](https://github.com/dcc-mcp/dcc-mcp-core/commit/a38ed29b6ca7eba3f0adc667dd92e9e4a491cfac))
* **server:** require POSIX execute bit for sysconfig binary candidates ([8da8de5](https://github.com/dcc-mcp/dcc-mcp-core/commit/8da8de5b8e550cecbfabf409feef7684cb6a10fa))
* **skill-discovery:** discover host-neutral marketplace skills from &lt;root&gt;/any ([#2574](https://github.com/dcc-mcp/dcc-mcp-core/issues/2574)) ([141c901](https://github.com/dcc-mcp/dcc-mcp-core/commit/141c901447d017cc3263d46c20a6e0d61562aa58))
* **skills:** align publishable skill metadata with the marketplace contract ([#2715](https://github.com/dcc-mcp/dcc-mcp-core/issues/2715)) ([42e6de5](https://github.com/dcc-mcp/dcc-mcp-core/commit/42e6de53a53412a885dc4e74bd9426b79e98cd98))
* **skills:** bound list_skills pages so multi-DCC context stays flat ([#2547](https://github.com/dcc-mcp/dcc-mcp-core/issues/2547)) ([dc0e6c2](https://github.com/dcc-mcp/dcc-mcp-core/commit/dc0e6c213d2b86b145110aba713b57c96f9f5853))
* **skills:** refresh official seeds and remove recovery diagnostics ([213d483](https://github.com/dcc-mcp/dcc-mcp-core/commit/213d48351a4112e4fb0ae5f0710e4669243e05c9))
* **skills:** reject non-slug lines when parsing depends.md ([388741a](https://github.com/dcc-mcp/dcc-mcp-core/commit/388741ac3c2129d55b0b20539faa62104d3862fa))
* **skills:** reject prose lines when parsing metadata/depends.md ([68b5709](https://github.com/dcc-mcp/dcc-mcp-core/commit/68b570909e5fc565a862309d4a15381366c8c06d))
* **skills:** state the depends.md slug-check boundary, warn on dropped entries ([50e08be](https://github.com/dcc-mcp/dcc-mcp-core/commit/50e08be5e86a8836725a399163cae4471425c2d3))
* **skills:** surface hard rediscover failures across the PyO3 boundary ([ed013f1](https://github.com/dcc-mcp/dcc-mcp-core/commit/ed013f15f8ac46e7cb3d4d33aa26a7080dd07033))
* synchronize persisted session trace reads ([86decf4](https://github.com/dcc-mcp/dcc-mcp-core/commit/86decf495cb26ae141bf17421e2919d1c6b4e0b2))
* **test:** merge duplicate doctor test modules ([9b2b5a0](https://github.com/dcc-mcp/dcc-mcp-core/commit/9b2b5a0cd5909fc989ec93def6dfbbd4ad6f3bc2))
* **tests:** scope static import guard exemption to the import location ([#2717](https://github.com/dcc-mcp/dcc-mcp-core/issues/2717)) ([07d04db](https://github.com/dcc-mcp/dcc-mcp-core/commit/07d04db2c50ce25fe0b8bcb594b48e61e9b877e8))
* **tests:** stop owned registry fixture groups on timeout ([f5443de](https://github.com/dcc-mcp/dcc-mcp-core/commit/f5443dea16ba1b35f10e48414a8cd1d9ef2fcee5))
* **tests:** stop workers test from depending on the runner process table ([#2625](https://github.com/dcc-mcp/dcc-mcp-core/issues/2625)) ([02fb69a](https://github.com/dcc-mcp/dcc-mcp-core/commit/02fb69a4ad15454ea16598619748d752121b3965))
* tolerate exited probe writer races ([e7c9af7](https://github.com/dcc-mcp/dcc-mcp-core/commit/e7c9af7b01b4f5cf98843a716cb6b7f4f2a20afb))
* **toolchain:** force UTF-8 stdio in verify harness for Windows runners ([8e86464](https://github.com/dcc-mcp/dcc-mcp-core/commit/8e86464921b69a6ad3b1895b5a02bb9ceb12894e))
* **toolchain:** harden template CI snippets and fix harness drift check ([ab2eb93](https://github.com/dcc-mcp/dcc-mcp-core/commit/ab2eb9300a754edeae71caa76e81cac8528ac232))
* **translate:** drop stdio requests whose caller already gave up ([#2881](https://github.com/dcc-mcp/dcc-mcp-core/issues/2881)) ([34e0327](https://github.com/dcc-mcp/dcc-mcp-core/commit/34e03276b175939b629395644886b1e77dc4d290))
* **translate:** preserve literal stdio arguments with quoted paths ([d260399](https://github.com/dcc-mcp/dcc-mcp-core/commit/d260399821772ab8e0fcfbb0d55552b17e24c40a))
* **ui-control:** bound native reason and author schema-accurate capture recovery ([38ff8a2](https://github.com/dcc-mcp/dcc-mcp-core/commit/38ff8a235a2e0ac04a3fdeef5e92e124640a6686)), closes [#2819](https://github.com/dcc-mcp/dcc-mcp-core/issues/2819)
* **ui-control:** omit unusable snapshot step from pixels-only capture recovery ([641281a](https://github.com/dcc-mcp/dcc-mcp-core/commit/641281aed24734f700fc8caefdceb3e7c0e80fcb))
* **ui-control:** retain safe audit diagnostics ([c787973](https://github.com/dcc-mcp/dcc-mcp-core/commit/c7879737eabe78e8f864ece5585dbb037002cb47))
* **ui-control:** retain safe failure diagnostics in audit ([#2869](https://github.com/dcc-mcp/dcc-mcp-core/issues/2869)) ([d9451ae](https://github.com/dcc-mcp/dcc-mcp-core/commit/d9451ae5cb20281d086b3fee134cf8941493979e))
* update shared marketplace install test ([480f8ba](https://github.com/dcc-mcp/dcc-mcp-core/commit/480f8babadd8bf729552f58e1dbd3a5f6b27b0d2))
* **updater:** activate staged updates on Windows when the old image is still mapped ([#2875](https://github.com/dcc-mcp/dcc-mcp-core/issues/2875)) ([fc7f115](https://github.com/dcc-mcp/dcc-mcp-core/commit/fc7f115889ee8aff3b0315b94fcc43d0adc35cab))
* **updater:** restore package modes and reconcile interrupted upgrades ([e9a7169](https://github.com/dcc-mcp/dcc-mcp-core/commit/e9a71693a7a16a67702d5d118c0a028cb916d664))
* **updater:** retain prepared ownership after failed file operations ([85c6b9e](https://github.com/dcc-mcp/dcc-mcp-core/commit/85c6b9eb5c8115b3f250b0a01f2085cf4b892e95))
* **verification:** decode binary PNM samples without losing pixels ([4fa1468](https://github.com/dcc-mcp/dcc-mcp-core/commit/4fa14689be8f3e76462a1264aed4ac3c42cd803e))
* **verification:** pair comparison sheet with image stats ([#2901](https://github.com/dcc-mcp/dcc-mcp-core/issues/2901)) ([832aa79](https://github.com/dcc-mcp/dcc-mcp-core/commit/832aa797e84bda9d1cc9a2dc07d367d7b426dfda))
* verify adapter core against target interpreter ([23fb313](https://github.com/dcc-mcp/dcc-mcp-core/commit/23fb3132a258eb2ca52684728cfa93a941bbab05))
* **verify:** adapt safe report identifier calls ([b367735](https://github.com/dcc-mcp/dcc-mcp-core/commit/b367735e5e5c40167635d09c654feb5b09e5512c))
* **verify:** bound adapter import probe ([39eb030](https://github.com/dcc-mcp/dcc-mcp-core/commit/39eb0301b5e512804a93d51fad3327425954335e))
* **verify:** classify inherited writer timeout ([e2c9fe6](https://github.com/dcc-mcp/dcc-mcp-core/commit/e2c9fe627fc0d0a4de360c6b831c27b259370a0e))
* **verify:** confirm writer exit from owned cleanup ([d22ea57](https://github.com/dcc-mcp/dcc-mcp-core/commit/d22ea57e156c83d09387670a60c687714badefc1))
* **verify:** correct inherited writer fixture indentation ([63419ba](https://github.com/dcc-mcp/dcc-mcp-core/commit/63419bab7218cf49fb3e962b559298a9f82ca63f))
* **verify:** correct probe fixture format string ([49ddea4](https://github.com/dcc-mcp/dcc-mcp-core/commit/49ddea4e19ed6e0a391946663ef418c0c23e3a79))
* **verify:** correct Windows probe handle contracts ([6203a77](https://github.com/dcc-mcp/dcc-mcp-core/commit/6203a772094ada93e9cbf3418dcd8163de12a21b))
* **verify:** distinguish probe failures and resolve test interpreters ([f426c22](https://github.com/dcc-mcp/dcc-mcp-core/commit/f426c22e6958442a9f84697289c43c2ec53ed063))
* **verify:** harden adapter import probe cleanup ([fcb5728](https://github.com/dcc-mcp/dcc-mcp-core/commit/fcb5728565f486771c399cfac7d0f2717390ede6))
* **verify:** harden probe cleanup and output capture ([77f93df](https://github.com/dcc-mcp/dcc-mcp-core/commit/77f93dfe2d46d4d6e5218e63a3ef8b81b11d6c97))
* **verify:** make probe timeout injection local ([0223168](https://github.com/dcc-mcp/dcc-mcp-core/commit/02231685af17c3fddabed59e73b7a7092632f848))
* **verify:** preserve core compatibility evidence ([ce9e31b](https://github.com/dcc-mcp/dcc-mcp-core/commit/ce9e31b13b316072640bce9f40dd58a6feb173a3))
* **verify:** preserve probe script arguments ([76a43bf](https://github.com/dcc-mcp/dcc-mcp-core/commit/76a43bf3c0e70553cc22ab8e3815465e319df528))
* **verify:** prove inherited writer exit on unix ([39f9c0b](https://github.com/dcc-mcp/dcc-mcp-core/commit/39f9c0b14cefbf9649325c5418aef61eedbd28b7))
* **verify:** repair probe compile and fixture seams ([52cc38d](https://github.com/dcc-mcp/dcc-mcp-core/commit/52cc38d6e36e5baad322bffa248d286446763e0b))
* **verify:** resolve probe compile and clippy errors ([fdb59d3](https://github.com/dcc-mcp/dcc-mcp-core/commit/fdb59d3c1b0489ca6b02121ac45b8d5424ed790f))
* **verify:** resolve probe compile diagnostics ([b1c52c1](https://github.com/dcc-mcp/dcc-mcp-core/commit/b1c52c17d9237ea19619fdd93b41b3e0398342bf))
* **verify:** satisfy rebased formatting ([1be79ac](https://github.com/dcc-mcp/dcc-mcp-core/commit/1be79ac242b628bdc60f16e4a49d2f2697d94071))
* **verify:** scale probe cleanup reserve ([d81a016](https://github.com/dcc-mcp/dcc-mcp-core/commit/d81a016aaeea14d51452829cedcffc6387d056e4))
* **verify:** spool adapter probe output ([91da1b2](https://github.com/dcc-mcp/dcc-mcp-core/commit/91da1b2c592d574b61117772c9f2283d948c4988))
* **verify:** use TempDir path accessor ([8076dba](https://github.com/dcc-mcp/dcc-mcp-core/commit/8076dba1541e7033d3dbe00dfbeb7789a54103c6))
* **winget:** judge manifest validation by its error marker, not its exit code ([3397431](https://github.com/dcc-mcp/dcc-mcp-core/commit/339743115d523a1bea3feee840359e846c8fcb8f))
* **winget:** leave the first-manifest validation step explicitly ([#2622](https://github.com/dcc-mcp/dcc-mcp-core/issues/2622)) ([5ff92b7](https://github.com/dcc-mcp/dcc-mcp-core/commit/5ff92b77d3e6944ed5dd7d2091400083e2ddbadf))
* **workflow:** gate per-stage overhead on the median, not the tail ([#2671](https://github.com/dcc-mcp/dcc-mcp-core/issues/2671)) ([32b17a9](https://github.com/dcc-mcp/dcc-mcp-core/commit/32b17a94cacb707cdd7c8dead3599aa0dae9a13d))


### Code Refactoring

* **deployment:** rename INSTALL_SOP_SCHEMA_VERSION to INSTALL_SOP_SCHEMA_REVISION ([#2656](https://github.com/dcc-mcp/dcc-mcp-core/issues/2656)) ([b78f28c](https://github.com/dcc-mcp/dcc-mcp-core/commit/b78f28c1582eade2243fce4bea8f5812469e5915))
* **dispatch:** isolate script invocation within file limits ([4c03dda](https://github.com/dcc-mcp/dcc-mcp-core/commit/4c03dda2b86b628d814a732d639141f5c3232b9d))
* **gateway:** move the guardian patrol loop into its own module ([70d9056](https://github.com/dcc-mcp/dcc-mcp-core/commit/70d905614211bc21c61f0a2f787c3cefc41ee0ad))
* **gateway:** unify idle-timeout default constants and add graceful drain ([#2737](https://github.com/dcc-mcp/dcc-mcp-core/issues/2737)) ([6c2c579](https://github.com/dcc-mcp/dcc-mcp-core/commit/6c2c579227ab3edd33289a10d84797bb7a49d936))
* **scripts:** remove unused PR identity helpers ([#2779](https://github.com/dcc-mcp/dcc-mcp-core/issues/2779)) ([7c5593a](https://github.com/dcc-mcp/dcc-mcp-core/commit/7c5593a0bcaa592603b88d7a538d7fccacd68902))
* **transport:** split read-only registry helper ([ded56ce](https://github.com/dcc-mcp/dcc-mcp-core/commit/ded56cefadbaca55e9ee7f6412c2a5d2190ec9de))
* **verify:** split adapter import tests ([e1ed12b](https://github.com/dcc-mcp/dcc-mcp-core/commit/e1ed12bc7a65dc3f767d5e39b1995b98c504e37a))


### Documentation

* **adapter-launch-plan:** qualify harmless stale-row reuse ([ce5e9ba](https://github.com/dcc-mcp/dcc-mcp-core/commit/ce5e9ba6a7f681a601f68e5cc955638ff6a135ce))
* **adapter:** correct convergence, truthy, and keyword claims ([c05e1cb](https://github.com/dcc-mcp/dcc-mcp-core/commit/c05e1cb70b9846eab259d1be6938ba1858337510))
* **adapter:** launch plan and readiness contract for start-instance ([e3057f5](https://github.com/dcc-mcp/dcc-mcp-core/commit/e3057f581cdb81ab0b1dbb54c4ec3954e715d1ba))
* **adapter:** qualify convergence, truthy, and tokenizer claims ([9cb18ff](https://github.com/dcc-mcp/dcc-mcp-core/commit/9cb18ffad9f84e625a5d237b54bdf75fba9f1003))
* add cross-DCC modeling adoption matrix ([b36085e](https://github.com/dcc-mcp/dcc-mcp-core/commit/b36085e9f7d7ec007a62f73ef7ece13d8edd90d1))
* add MCP 2026-07-28 migration guide ([#2564](https://github.com/dcc-mcp/dcc-mcp-core/issues/2564)) ([7fd29da](https://github.com/dcc-mcp/dcc-mcp-core/commit/7fd29da909de509345705e8e77ea9a9fc650ef61))
* **adr-010:** reconcile Tasks claims with the published 2026-07-28 surface ([#2823](https://github.com/dcc-mcp/dcc-mcp-core/issues/2823)) ([226c7af](https://github.com/dcc-mcp/dcc-mcp-core/commit/226c7af150f6e675f7162e5234edda5f7ea9c65c))
* **api:** expose memory-providers page in VitePress sidebar ([7cdbf25](https://github.com/dcc-mcp/dcc-mcp-core/commit/7cdbf25a918c2d536da1171310b28a7bb41e311a))
* **catalog:** align compatibility and coverage versions ([a4b21ae](https://github.com/dcc-mcp/dcc-mcp-core/commit/a4b21aeec9f23cd8679b8fe570180c0a1eaa94e9))
* **catalog:** correct pinned host and smoke evidence ([f92e0d5](https://github.com/dcc-mcp/dcc-mcp-core/commit/f92e0d59d87f96e09e3064b51893e67076db400f))
* **ci:** align the macOS py37 install floor on 10.12 in three comments ([0a97c4e](https://github.com/dcc-mcp/dcc-mcp-core/commit/0a97c4e65a35c376b07b58322eda59d544f5a32e))
* **ci:** correct the py37 venv root-cause comment ([8300cc2](https://github.com/dcc-mcp/dcc-mcp-core/commit/8300cc2d26788e08130a90f0d32a204138c45b5e))
* **cli:** qualify keyword_words split boundary as ASCII ([#2720](https://github.com/dcc-mcp/dcc-mcp-core/issues/2720)) ([d717fbc](https://github.com/dcc-mcp/dcc-mcp-core/commit/d717fbc15911ee6d384fb487cbf3b317951498ce))
* document Windows MSVC toolchain selection ([55c7dc8](https://github.com/dcc-mcp/dcc-mcp-core/commit/55c7dc8791d7c8a26a2b7a87b3cd8ad6a362a637))
* explain MCP Registry setup and verification ([a901a1f](https://github.com/dcc-mcp/dcc-mcp-core/commit/a901a1fe598ebc237659c7516b2dc208e4a7d32a))
* **feedback:** correct the feedback_findings growth rationale and clean up leftovers ([#2545](https://github.com/dcc-mcp/dcc-mcp-core/issues/2545)) ([e1e6c38](https://github.com/dcc-mcp/dcc-mcp-core/commit/e1e6c3897ae020daf9ad77ec2a7b049b11e5bf26))
* **gateway:** clarify direct CLI reuse gate coverage ([874a7ab](https://github.com/dcc-mcp/dcc-mcp-core/commit/874a7aba4df3736323a97be93afeacad09461faf))
* **guide:** correct the core version floor for install SOP v2 ([#2552](https://github.com/dcc-mcp/dcc-mcp-core/issues/2552)) ([be97216](https://github.com/dcc-mcp/dcc-mcp-core/commit/be97216b0ee2988b849aa1f9e928b90bdd5adab8))
* **guide:** make the Install SOP version declaration recommended ([e677d95](https://github.com/dcc-mcp/dcc-mcp-core/commit/e677d959f8fa5bc0b895fa9ddbe0e9fef5fcc2e9))
* **install-sop:** write down the schema versioning and no-rewrite policy ([0e2ac96](https://github.com/dcc-mcp/dcc-mcp-core/commit/0e2ac9647c6a225af9b4f100f3062932f71daf3b))
* link cross-DCC modeling implementation issues ([e26be81](https://github.com/dcc-mcp/dcc-mcp-core/commit/e26be8104c86f8d50e26069343e11b8606dab662))
* **lint:** gate agent-facing playbook coverage in CI ([#2512](https://github.com/dcc-mcp/dcc-mcp-core/issues/2512)) ([fc018d5](https://github.com/dcc-mcp/dcc-mcp-core/commit/fc018d5345b51b54671c1953d704334986a4b147))
* **lint:** keep generated snapshot data out of the drift corpus ([8c0145c](https://github.com/dcc-mcp/dcc-mcp-core/commit/8c0145cc016b43148b43c1e1e6e531bcd43a2a56))
* **lint:** skip YAML frontmatter in the emoji rules ([b891a72](https://github.com/dcc-mcp/dcc-mcp-core/commit/b891a724678f49545a7855ea0f8c2c3bbbd6f53a))
* point agent guide links at absolute URLs for files outside the docs root ([a3dd38e](https://github.com/dcc-mcp/dcc-mcp-core/commit/a3dd38ee7fc951008a1810cafce05f6eb8e5507f))
* **readiness:** keep facade docstring within file-size limit ([199147a](https://github.com/dcc-mcp/dcc-mcp-core/commit/199147add08b04817b9cdabcc0fc57bb389a049a))
* **readme:** add the MCP Registry badge ([1101668](https://github.com/dcc-mcp/dcc-mcp-core/commit/1101668ca80f9d8394f457b746f54ad63c712d30))
* **readme:** add the MCP Toplist badge ([4c5f645](https://github.com/dcc-mcp/dcc-mcp-core/commit/4c5f64590ae3504adc8c9ef5609a2353f56e5938))
* **readme:** add Try this hero for Blender material 60s showcase ([#2880](https://github.com/dcc-mcp/dcc-mcp-core/issues/2880)) ([7970ea9](https://github.com/dcc-mcp/dcc-mcp-core/commit/7970ea9aaa54587e7c4237bff0181689b702169f))
* **readme:** host matrix and shared contracts on the first screen ([#2672](https://github.com/dcc-mcp/dcc-mcp-core/issues/2672)) ([fffb85e](https://github.com/dcc-mcp/dcc-mcp-core/commit/fffb85e738c2ecea48e77fb47741c4cee2996c2c))
* **server:** document user-install binary discovery ([db43aa4](https://github.com/dcc-mcp/dcc-mcp-core/commit/db43aa4a2962280e4617ca249243712f08f5c007))
* single-source agent contract into AGENTS.md ([fcc9e62](https://github.com/dcc-mcp/dcc-mcp-core/commit/fcc9e622a76387338c7702b5f0b68f73305678ab))
* **skills-bench:** drop the internal issue key from the module doc ([3e95330](https://github.com/dcc-mcp/dcc-mcp-core/commit/3e9533049657e07b939c5e747baa2314a565f405))
* teach repeatable DCC iteration ([b917322](https://github.com/dcc-mcp/dcc-mcp-core/commit/b917322a76718e014c352d98419f35209de19c18))
* **test:** correct lower-bound wording in observability query tests ([cffae09](https://github.com/dcc-mcp/dcc-mcp-core/commit/cffae09c0423ae86bc936d16054c7b635809c19e))
* **workflow,transport:** pin the overhead gate's real coverage, record bench policy ([3f6307c](https://github.com/dcc-mcp/dcc-mcp-core/commit/3f6307c94c675de12a2ece064e4c3cef95eaea9a))
* **workflows:** encourage quality free game templates and assets ([14955da](https://github.com/dcc-mcp/dcc-mcp-core/commit/14955da063341d8c7c24af72d85efc46d4ca9e3b))

## [0.20.55](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.54...v0.20.55) (2026-11-24)


### Features

* register Roblox Studio adapter catalog ([a7d7466](https://github.com/dcc-mcp/dcc-mcp-core/commit/a7d74661f8bd24dd8fb571bfdc39b9c4fe398547))

## [0.20.54](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.53...v0.20.54) (2026-11-24)


### Features

* refine admin dashboard control plane ([9e6646e](https://github.com/dcc-mcp/dcc-mcp-core/commit/9e6646ef9a41f753d46a2c83bb64a156fd4c495b))
* add bounded host capability probes ([fd41acb](https://github.com/dcc-mcp/dcc-mcp-core/commit/fd41acb209708c13ea88181393868d0a41fca3f1))
* add cross-DCC modeling verification contracts ([6a35206](https://github.com/dcc-mcp/dcc-mcp-core/commit/6a3520646242b682ba8dbd852ff80a225f952ffc))
* **bridge:** define shared capacity contract ([e3ebd69](https://github.com/dcc-mcp/dcc-mcp-core/commit/e3ebd69e9a4937a15ad07d35a639e8cfb0ad96d7))
* **capabilities:** register host capability discovery by default ([8d8c969](https://github.com/dcc-mcp/dcc-mcp-core/commit/8d8c9696287698caf85351ac46e34fcd72ab8d4b))
* **cli:** add host capabilities summary ([9b90fc1](https://github.com/dcc-mcp/dcc-mcp-core/commit/9b90fc1a38305436f63cbd400fb57b916531ff71))
* **cli:** make `dcc-mcp-cli update` a one-step update ([#2858](https://github.com/dcc-mcp/dcc-mcp-core/issues/2858)) ([1b24f3d](https://github.com/dcc-mcp/dcc-mcp-core/commit/1b24f3d42f2fe150e0601d566927c06820815b80))
* **cli:** verify installed adapters in an explicit interpreter ([1f39a82](https://github.com/dcc-mcp/dcc-mcp-core/commit/1f39a8295c5989d497b522d24e3c62a448e09881))
* **cua:** add an exclusive owned-worker launch boundary ([93f4297](https://github.com/dcc-mcp/dcc-mcp-core/commit/93f4297462db89dc7112ffa1e1ba7e5a171fa7b7))
* define the host capability contract ([c919d7f](https://github.com/dcc-mcp/dcc-mcp-core/commit/c919d7ff1725eafab7599b12b1e66e777842bbca))
* extend external plugin bridge protocol ([83532b8](https://github.com/dcc-mcp/dcc-mcp-core/commit/83532b86ac6f01aaaa3762d266eeb0537e24d83f))
* **install:** add non-pip receipt ownership ([97237ee](https://github.com/dcc-mcp/dcc-mcp-core/commit/97237eeb2e06549d0bd785658e4ced8efed953d7))
* **install:** add pip install receipts ([e405624](https://github.com/dcc-mcp/dcc-mcp-core/commit/e405624f7b003cea6a8a615259e05c78352ea0ac))
* **install:** discover Blender embedded Python ([#2906](https://github.com/dcc-mcp/dcc-mcp-core/issues/2906)) ([eaa9b16](https://github.com/dcc-mcp/dcc-mcp-core/commit/eaa9b1684715a62e9dbe814255b8e822d8ffa4a2))
* **install:** normalize GitHub install instructions ([#2907](https://github.com/dcc-mcp/dcc-mcp-core/issues/2907)) ([7d584c7](https://github.com/dcc-mcp/dcc-mcp-core/commit/7d584c78ba466c8c3f7faccf7ae5daa8404631d2))
* **install:** prepare adapter sidecar updates ([5d8e20e](https://github.com/dcc-mcp/dcc-mcp-core/commit/5d8e20ef97e439ffd5c13bc80c5433059a52e7c7))
* **install:** publish adapter readiness probe metadata ([c4e6ed6](https://github.com/dcc-mcp/dcc-mcp-core/commit/c4e6ed68c992d9f429ad9edd1473ec341544c00b))
* **install:** restore pip upgrades from verified artifacts ([d91f055](https://github.com/dcc-mcp/dcc-mcp-core/commit/d91f0554f7b325202a5ede83329a00678447f996))
* **verification:** add pipeline benchmark runner ([0e445df](https://github.com/dcc-mcp/dcc-mcp-core/commit/0e445dfd2eda0dc061a81fcc191b5fce2f7bdce0))
* **workflow:** reuse results and compile session history ([d97c1e6](https://github.com/dcc-mcp/dcc-mcp-core/commit/d97c1e61292c1f25ad6f025e5af4d6d41f701058))


### Bug Fixes

* align pointer PR REST helper ([e4e1eb6](https://github.com/dcc-mcp/dcc-mcp-core/commit/e4e1eb6fcb206501717ce6e4c98c9a7b6cba0a7d))
* align probe cleanup documentation ([c4802fa](https://github.com/dcc-mcp/dcc-mcp-core/commit/c4802fa7503dff2a9894f6d3140ec411925572b2))
* check target Core requirements in doctor ([924c61e](https://github.com/dcc-mcp/dcc-mcp-core/commit/924c61ec730b3581d0313011f01cdb1c77e1f01a))
* **ci:** refresh pointer PRs over REST so the lane survives a rerun ([#2753](https://github.com/dcc-mcp/dcc-mcp-core/issues/2753)) ([5eee9e6](https://github.com/dcc-mcp/dcc-mcp-core/commit/5eee9e630da93bf3b6ca410fa47d61f5556f338f))
* **ci:** resolve docs and test size gates ([6f62f2f](https://github.com/dcc-mcp/dcc-mcp-core/commit/6f62f2f1c6281ab8d57b9753e9cf7c6e338f3144))
* **cua:** harden owned startup cleanup ([d245f5d](https://github.com/dcc-mcp/dcc-mcp-core/commit/d245f5d7c5c132a43a68007b0c393c2cf147e95f))
* **cua:** retain owned workers across startup cancellation ([d58ae39](https://github.com/dcc-mcp/dcc-mcp-core/commit/d58ae39acda0c77b7ff66365247505ad6a142fc8))
* **cua:** retain transferred owners on startup cleanup failure ([158d098](https://github.com/dcc-mcp/dcc-mcp-core/commit/158d098edb7b5b81e0620fb1ef82345fadb8f181))
* **gateway:** align doctor capability inventory ([781fba0](https://github.com/dcc-mcp/dcc-mcp-core/commit/781fba02465f021c83e780ef7cd5a0e10e109d3a))
* **gateway:** align instance readiness signals ([0ad27e6](https://github.com/dcc-mcp/dcc-mcp-core/commit/0ad27e6a9cf64f951fe45e802794330299688788))
* **gateway:** bootstrap from verified release manifest assets ([#2847](https://github.com/dcc-mcp/dcc-mcp-core/issues/2847)) ([116ccda](https://github.com/dcc-mcp/dcc-mcp-core/commit/116ccda0ea1ed1da069e376fe8c38977689b77d1))
* **gateway:** expose indexed instance capabilities ([d091952](https://github.com/dcc-mcp/dcc-mcp-core/commit/d09195272545f8eecbd33d68f9b87fa9f8a46b38))
* harden adapter probe cleanup ([01a7198](https://github.com/dcc-mcp/dcc-mcp-core/commit/01a71982c80188ba15e8ac37506a1e243bbf610f))
* harden probe exit identity checks ([cd457cd](https://github.com/dcc-mcp/dcc-mcp-core/commit/cd457cd755468e45447cc8f025891a087f89a8c8))
* **host-rpc:** bound qtserver read phase and fix sidecar stale-response test ([3155968](https://github.com/dcc-mcp/dcc-mcp-core/commit/3155968e69fd2cdfa27eb338a8e368b249aca404))
* **host-rpc:** clear qtserver reconnect target under the state lock ([bbb4a20](https://github.com/dcc-mcp/dcc-mcp-core/commit/bbb4a206d19bc7fecbedf172b0df2fce13b44f17))
* **host-rpc:** reconnect qtserver after an invalidated stream ([eb373e4](https://github.com/dcc-mcp/dcc-mcp-core/commit/eb373e4d5db30f97e6d081be5e0df6a3f3eb30d0))
* **host-rpc:** skip late qtserver responses of abandoned calls ([3864643](https://github.com/dcc-mcp/dcc-mcp-core/commit/38646436005927bff21f1cd4ae7f337ad56ebe95))
* **install:** add receipt-driven uninstall ([2fe4e4d](https://github.com/dcc-mcp/dcc-mcp-core/commit/2fe4e4d79af61f3daa3b1364bb9474081cbd4e64))
* **install:** clean up staged non-pip acquisition ([#2921](https://github.com/dcc-mcp/dcc-mcp-core/issues/2921)) ([daa46e1](https://github.com/dcc-mcp/dcc-mcp-core/commit/daa46e18768b718fb55252eb14f75c6eed517c45))
* **install:** defer locked uninstall cleanup ([364d382](https://github.com/dcc-mcp/dcc-mcp-core/commit/364d38207a9deb2e0116c1b11c9116eb7ae5184c))
* **install:** discover hosted Python before adapter install ([fca6952](https://github.com/dcc-mcp/dcc-mcp-core/commit/fca695204ceda505e2d79604cc4b955ffc79ca00))
* **install:** preserve relative Git source resolution ([#2923](https://github.com/dcc-mcp/dcc-mcp-core/issues/2923)) ([cceb84a](https://github.com/dcc-mcp/dcc-mcp-core/commit/cceb84a3598858b596a8561a8d5428193abf9fae))
* **install:** verify target adapter imports ([6c9513a](https://github.com/dcc-mcp/dcc-mcp-core/commit/6c9513ad67122c576aee0b95fe7d6ec0de35929e))
* **install:** verify target core minimum ([64f03d5](https://github.com/dcc-mcp/dcc-mcp-core/commit/64f03d5e8ae4cec0b047e7a1e9488cebdf5691b7))
* **install:** warn on implicit catalog shadowing ([1a6a0b7](https://github.com/dcc-mcp/dcc-mcp-core/commit/1a6a0b76b5a7aaf29a8d8fd3f8082fa802c95d2b))
* keep probe identity checks portable ([a3735b6](https://github.com/dcc-mcp/dcc-mcp-core/commit/a3735b612fe35bba67a07eb5d45436f9fcdab9bc))
* **media:** preserve actionable audio failure receipts ([#2849](https://github.com/dcc-mcp/dcc-mcp-core/issues/2849)) ([f66e53d](https://github.com/dcc-mcp/dcc-mcp-core/commit/f66e53dda1b1c40b61f3df59bcc0a256d280dc47))
* preflight embedded native startup ([d81b1cc](https://github.com/dcc-mcp/dcc-mcp-core/commit/d81b1ccb36dc4e7ef7b6f48c26f446ba80c04dd0))
* prioritize shared marketplace skill paths ([d78d867](https://github.com/dcc-mcp/dcc-mcp-core/commit/d78d867239491bfd1ecc575c59387c0ed7b8d0c3))
* **registry:** expose write diagnostics and suppress lock warn storms ([2bb49a1](https://github.com/dcc-mcp/dcc-mcp-core/commit/2bb49a13c2394bc438fec8b823e813bdd1007af3))
* **registry:** harden diagnostics aging and handle init ([4803ffd](https://github.com/dcc-mcp/dcc-mcp-core/commit/4803ffdb2ea006c7fae57edecdfe84d28048c4cf))
* **registry:** persist cross-process write diagnostics ([33a3248](https://github.com/dcc-mcp/dcc-mcp-core/commit/33a32483275cb2803ae3da1ab40f79be4e4df64d))
* **registry:** use a shared user directory ([#2866](https://github.com/dcc-mcp/dcc-mcp-core/issues/2866)) ([2848cd0](https://github.com/dcc-mcp/dcc-mcp-core/commit/2848cd068584699c29409c5df65d04df654d1d89))
* **release:** classify Core wheels by compressed tag set, not tag order ([bcd6985](https://github.com/dcc-mcp/dcc-mcp-core/commit/bcd69852790ee657b7543e83b122ea2cb965beb5))
* reuse marketplace environment constant ([aabc75f](https://github.com/dcc-mcp/dcc-mcp-core/commit/aabc75f8269142641bba45142b84a050d7bcb1c5))
* **server:** report observed remote listener state ([a38ed29](https://github.com/dcc-mcp/dcc-mcp-core/commit/a38ed29b6ca7eba3f0adc667dd92e9e4a491cfac))
* **test:** merge duplicate doctor test modules ([9b2b5a0](https://github.com/dcc-mcp/dcc-mcp-core/commit/9b2b5a0cd5909fc989ec93def6dfbbd4ad6f3bc2))
* tolerate exited probe writer races ([e7c9af7](https://github.com/dcc-mcp/dcc-mcp-core/commit/e7c9af7b01b4f5cf98843a716cb6b7f4f2a20afb))
* **translate:** drop stdio requests whose caller already gave up ([#2881](https://github.com/dcc-mcp/dcc-mcp-core/issues/2881)) ([34e0327](https://github.com/dcc-mcp/dcc-mcp-core/commit/34e03276b175939b629395644886b1e77dc4d290))
* **ui-control:** retain safe audit diagnostics ([c787973](https://github.com/dcc-mcp/dcc-mcp-core/commit/c7879737eabe78e8f864ece5585dbb037002cb47))
* **ui-control:** retain safe failure diagnostics in audit ([#2869](https://github.com/dcc-mcp/dcc-mcp-core/issues/2869)) ([d9451ae](https://github.com/dcc-mcp/dcc-mcp-core/commit/d9451ae5cb20281d086b3fee134cf8941493979e))
* update shared marketplace install test ([480f8ba](https://github.com/dcc-mcp/dcc-mcp-core/commit/480f8babadd8bf729552f58e1dbd3a5f6b27b0d2))
* **updater:** activate staged updates on Windows when the old image is still mapped ([#2875](https://github.com/dcc-mcp/dcc-mcp-core/issues/2875)) ([fc7f115](https://github.com/dcc-mcp/dcc-mcp-core/commit/fc7f115889ee8aff3b0315b94fcc43d0adc35cab))
* **verification:** pair comparison sheet with image stats ([#2901](https://github.com/dcc-mcp/dcc-mcp-core/issues/2901)) ([832aa79](https://github.com/dcc-mcp/dcc-mcp-core/commit/832aa797e84bda9d1cc9a2dc07d367d7b426dfda))
* verify adapter core against target interpreter ([23fb313](https://github.com/dcc-mcp/dcc-mcp-core/commit/23fb3132a258eb2ca52684728cfa93a941bbab05))
* **verify:** adapt safe report identifier calls ([b367735](https://github.com/dcc-mcp/dcc-mcp-core/commit/b367735e5e5c40167635d09c654feb5b09e5512c))
* **verify:** bound adapter import probe ([39eb030](https://github.com/dcc-mcp/dcc-mcp-core/commit/39eb0301b5e512804a93d51fad3327425954335e))
* **verify:** classify inherited writer timeout ([e2c9fe6](https://github.com/dcc-mcp/dcc-mcp-core/commit/e2c9fe627fc0d0a4de360c6b831c27b259370a0e))
* **verify:** confirm writer exit from owned cleanup ([d22ea57](https://github.com/dcc-mcp/dcc-mcp-core/commit/d22ea57e156c83d09387670a60c687714badefc1))
* **verify:** correct inherited writer fixture indentation ([63419ba](https://github.com/dcc-mcp/dcc-mcp-core/commit/63419bab7218cf49fb3e962b559298a9f82ca63f))
* **verify:** correct probe fixture format string ([49ddea4](https://github.com/dcc-mcp/dcc-mcp-core/commit/49ddea4e19ed6e0a391946663ef418c0c23e3a79))
* **verify:** correct Windows probe handle contracts ([6203a77](https://github.com/dcc-mcp/dcc-mcp-core/commit/6203a772094ada93e9cbf3418dcd8163de12a21b))
* **verify:** distinguish probe failures and resolve test interpreters ([f426c22](https://github.com/dcc-mcp/dcc-mcp-core/commit/f426c22e6958442a9f84697289c43c2ec53ed063))
* **verify:** harden adapter import probe cleanup ([fcb5728](https://github.com/dcc-mcp/dcc-mcp-core/commit/fcb5728565f486771c399cfac7d0f2717390ede6))
* **verify:** harden probe cleanup and output capture ([77f93df](https://github.com/dcc-mcp/dcc-mcp-core/commit/77f93dfe2d46d4d6e5218e63a3ef8b81b11d6c97))
* **verify:** make probe timeout injection local ([0223168](https://github.com/dcc-mcp/dcc-mcp-core/commit/02231685af17c3fddabed59e73b7a7092632f848))
* **verify:** preserve core compatibility evidence ([ce9e31b](https://github.com/dcc-mcp/dcc-mcp-core/commit/ce9e31b13b316072640bce9f40dd58a6feb173a3))
* **verify:** preserve probe script arguments ([76a43bf](https://github.com/dcc-mcp/dcc-mcp-core/commit/76a43bf3c0e70553cc22ab8e3815465e319df528))
* **verify:** prove inherited writer exit on unix ([39f9c0b](https://github.com/dcc-mcp/dcc-mcp-core/commit/39f9c0b14cefbf9649325c5418aef61eedbd28b7))
* **verify:** repair probe compile and fixture seams ([52cc38d](https://github.com/dcc-mcp/dcc-mcp-core/commit/52cc38d6e36e5baad322bffa248d286446763e0b))
* **verify:** resolve probe compile and clippy errors ([fdb59d3](https://github.com/dcc-mcp/dcc-mcp-core/commit/fdb59d3c1b0489ca6b02121ac45b8d5424ed790f))
* **verify:** resolve probe compile diagnostics ([b1c52c1](https://github.com/dcc-mcp/dcc-mcp-core/commit/b1c52c17d9237ea19619fdd93b41b3e0398342bf))
* **verify:** satisfy rebased formatting ([1be79ac](https://github.com/dcc-mcp/dcc-mcp-core/commit/1be79ac242b628bdc60f16e4a49d2f2697d94071))
* **verify:** scale probe cleanup reserve ([d81a016](https://github.com/dcc-mcp/dcc-mcp-core/commit/d81a016aaeea14d51452829cedcffc6387d056e4))
* **verify:** spool adapter probe output ([91da1b2](https://github.com/dcc-mcp/dcc-mcp-core/commit/91da1b2c592d574b61117772c9f2283d948c4988))
* **verify:** use TempDir path accessor ([8076dba](https://github.com/dcc-mcp/dcc-mcp-core/commit/8076dba1541e7033d3dbe00dfbeb7789a54103c6))


### Code Refactoring

* **verify:** split adapter import tests ([e1ed12b](https://github.com/dcc-mcp/dcc-mcp-core/commit/e1ed12bc7a65dc3f767d5e39b1995b98c504e37a))


### Documentation

* **adr-010:** reconcile Tasks claims with the published 2026-07-28 surface ([#2823](https://github.com/dcc-mcp/dcc-mcp-core/issues/2823)) ([226c7af](https://github.com/dcc-mcp/dcc-mcp-core/commit/226c7af150f6e675f7162e5234edda5f7ea9c65c))
* **readme:** add Try this hero for Blender material 60s showcase ([#2880](https://github.com/dcc-mcp/dcc-mcp-core/issues/2880)) ([7970ea9](https://github.com/dcc-mcp/dcc-mcp-core/commit/7970ea9aaa54587e7c4237bff0181689b702169f))
* teach repeatable DCC iteration ([b917322](https://github.com/dcc-mcp/dcc-mcp-core/commit/b917322a76718e014c352d98419f35209de19c18))

## [0.20.53](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.52...v0.20.53) (2026-11-01)


### Features

* **toolchain:** add VX + just new-project template and cross-platform CI pilot ([1c538cb](https://github.com/dcc-mcp/dcc-mcp-core/commit/1c538cbeb991c83be5d0cd8a733e653b25ad3e19))


### Bug Fixes

* **cli:** support read-only live registry inventory ([3fa9ee8](https://github.com/dcc-mcp/dcc-mcp-core/commit/3fa9ee8f4077859afbd133b246e73ae372a1e396))
* **toolchain:** force UTF-8 stdio in verify harness for Windows runners ([8e86464](https://github.com/dcc-mcp/dcc-mcp-core/commit/8e86464921b69a6ad3b1895b5a02bb9ceb12894e))
* **toolchain:** harden template CI snippets and fix harness drift check ([ab2eb93](https://github.com/dcc-mcp/dcc-mcp-core/commit/ab2eb9300a754edeae71caa76e81cac8528ac232))


### Code Refactoring

* **transport:** split read-only registry helper ([ded56ce](https://github.com/dcc-mcp/dcc-mcp-core/commit/ded56cefadbaca55e9ee7f6412c2a5d2190ec9de))

## [0.20.52](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.51...v0.20.52) (2026-10-29)


### Bug Fixes

* **bridge:** catch Future timeouts on legacy Python ([3ec4800](https://github.com/dcc-mcp/dcc-mcp-core/commit/3ec4800590615f181233904599a9355149cfec78))
* **bridge:** distinguish queued calls during disconnect ([4fbc091](https://github.com/dcc-mcp/dcc-mcp-core/commit/4fbc0915e6c1850fbf63145b1b5beed3a17195f5))
* **bridge:** prevent fallback replay of unknown outcomes ([90fc71e](https://github.com/dcc-mcp/dcc-mcp-core/commit/90fc71e19a07a065a139c0ca115eb665c00efccd))
* **dispatch:** preserve cancellation during annotation resolution ([6325d79](https://github.com/dcc-mcp/dcc-mcp-core/commit/6325d79fe0717a9f606665290bdcedc149c3a94f))
* **dispatch:** reject mapping fallback for abstract sequences ([44c3ba3](https://github.com/dcc-mcp/dcc-mcp-core/commit/44c3ba34623a99a4d83a96842bc0f5711f37d48b))
* **dispatch:** reject scalar literal mapping fallback ([a583796](https://github.com/dcc-mcp/dcc-mcp-core/commit/a583796479fc85657104d7847df063659ee3c16f))
* **dispatch:** reject unknown typed script arguments before invocation ([7c4e234](https://github.com/dcc-mcp/dcc-mcp-core/commit/7c4e2345c90833a44cdce553b1547552a809039a))
* **dispatch:** resolve only the selected parameter annotation ([80eedc1](https://github.com/dcc-mcp/dcc-mcp-core/commit/80eedc1842207dab5aef4140f7a64f16813491c0))


### Code Refactoring

* **dispatch:** isolate script invocation within file limits ([4c03dda](https://github.com/dcc-mcp/dcc-mcp-core/commit/4c03dda2b86b628d814a732d639141f5c3232b9d))

## [0.20.51](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.50...v0.20.51) (2026-10-28)


### Bug Fixes

* align hidden-window recovery guidance ([#2868](https://github.com/dcc-mcp/dcc-mcp-core/issues/2868)) ([9ef3f67](https://github.com/dcc-mcp/dcc-mcp-core/commit/9ef3f677b4cb1908d11c45b6a60f1ef602caab16))

## [0.20.50](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.49...v0.20.50) (2026-10-27)


### Bug Fixes

* **cli:** apply field selection on read-only entrypoints ([3fc63c9](https://github.com/dcc-mcp/dcc-mcp-core/commit/3fc63c9faf930a773c37f9f5100f29794a0adef9))
* **cli:** emit structured results without duplicate JSON mirrors ([353cceb](https://github.com/dcc-mcp/dcc-mcp-core/commit/353cceb6c0dcb6478c87885563b0bc3c82f7ea73))
* **cli:** preserve global selection and validate process output views ([e5cc0f3](https://github.com/dcc-mcp/dcc-mcp-core/commit/e5cc0f38de4bfcd67ba2dbf6e1861b45535e15ff))

## [0.20.49](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.48...v0.20.49) (2026-10-26)


### Bug Fixes

* **catalog:** sync verified install SOP releases ([6271726](https://github.com/dcc-mcp/dcc-mcp-core/commit/6271726a33f855da876f85bf0cf7d4149bfce3a5))
* **discovery:** preserve confirmed absence and optional cache fallback ([e289574](https://github.com/dcc-mcp/dcc-mcp-core/commit/e289574a0985a11fc070ac1c57cd2a7b4de3f886))
* **doctor:** avoid gateway status registry recovery writes ([a9d7949](https://github.com/dcc-mcp/dcc-mcp-core/commit/a9d79492e2cb7402726b0d5e85f76e74dfc52ec6))
* **doctor:** bypass automatic update maintenance ([e714170](https://github.com/dcc-mcp/dcc-mcp-core/commit/e7141707c7921448f8e28148c6128569e5339254))
* **doctor:** inspect registry snapshots without mutation ([2b78ec3](https://github.com/dcc-mcp/dcc-mcp-core/commit/2b78ec35516f28dc596f857f7f212746a98b9a8f))
* **registry:** forward explicit adapter version from server options ([957304e](https://github.com/dcc-mcp/dcc-mcp-core/commit/957304ed09f85b3aa8151df72d0d3d924ea40efb))


### Documentation

* **catalog:** align compatibility and coverage versions ([a4b21ae](https://github.com/dcc-mcp/dcc-mcp-core/commit/a4b21aeec9f23cd8679b8fe570180c0a1eaa94e9))
* **catalog:** correct pinned host and smoke evidence ([f92e0d5](https://github.com/dcc-mcp/dcc-mcp-core/commit/f92e0d59d87f96e09e3064b51893e67076db400f))

## [0.20.48](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.47...v0.20.48) (2026-10-25)


### Features

* **catalog:** discover experimental PhotoCraft adapter ([d4a0d18](https://github.com/dcc-mcp/dcc-mcp-core/commit/d4a0d18780ef5835ff842f08eb6d281b5c50d558))


### Bug Fixes

* **catalog:** synchronize PhotoCraft discovery coverage ([9d7d7f4](https://github.com/dcc-mcp/dcc-mcp-core/commit/9d7d7f4d37b54a4d1d17f44c7ae5bb0816b8da62))
* **cli:** bound verified install command storage ([7350302](https://github.com/dcc-mcp/dcc-mcp-core/commit/735030226ea2b894fda36b151631bc2657aa855b))
* **cli:** prepare pinned offline component installation ([a3cf2a2](https://github.com/dcc-mcp/dcc-mcp-core/commit/a3cf2a2ce463a17cb45f0976b1cc93567fbbebb6))
* **cli:** reject missing selected embedded hosts before pip planning ([9329a68](https://github.com/dcc-mcp/dcc-mcp-core/commit/9329a6871e3657fa6048ed61b731adb674020390))
* **examples:** report design provider tool errors in CLI status ([35adb64](https://github.com/dcc-mcp/dcc-mcp-core/commit/35adb64bfa6eed67264be54b38902da04326ece9))
* **install:** reject unsuccessful archive HTTP responses ([29d7044](https://github.com/dcc-mcp/dcc-mcp-core/commit/29d7044681c9afd4f3307be7af42c42857981c63))
* **install:** require an unambiguous local catalog collection ([9b9152d](https://github.com/dcc-mcp/dcc-mcp-core/commit/9b9152d6230459c8655287d65d59ed892d2749ff))
* **install:** resolve extensionless Maya Python siblings ([b1c5f76](https://github.com/dcc-mcp/dcc-mcp-core/commit/b1c5f76cc2898fc58b7786eeb2ea7a73e6fb1216))
* **install:** resolve selected host Python before planning pip ([64c32cf](https://github.com/dcc-mcp/dcc-mcp-core/commit/64c32cf19b61287ca442b8f4bfe5a61ba9f91496))
* **install:** validate local catalog snapshots ([4c2011e](https://github.com/dcc-mcp/dcc-mcp-core/commit/4c2011ea723ceaa8cff30b50f5bbb8f917835315))
* preserve unowned package recovery files ([faae192](https://github.com/dcc-mcp/dcc-mcp-core/commit/faae1924100ddee8868dd7bb5537f210168f6a5e))
* **updater:** retain prepared ownership after failed file operations ([85c6b9e](https://github.com/dcc-mcp/dcc-mcp-core/commit/85c6b9eb5c8115b3f250b0a01f2085cf4b892e95))


### Documentation

* explain MCP Registry setup and verification ([a901a1f](https://github.com/dcc-mcp/dcc-mcp-core/commit/a901a1fe598ebc237659c7516b2dc208e4a7d32a))

## [0.20.47](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.46...v0.20.47) (2026-10-23)


### Features

* **media:** add verified audio-only WAV and Vorbis transcoding ([03f5455](https://github.com/dcc-mcp/dcc-mcp-core/commit/03f5455a97fa8cef9303ff9aa9cc33cfc5124eb4))
* **media:** select installed FFmpeg runtimes without provisioning ([81b04b9](https://github.com/dcc-mcp/dcc-mcp-core/commit/81b04b952b969a30b0a837caf616d6e5791f81d3))
* support bounded popup observations ([#2832](https://github.com/dcc-mcp/dcc-mcp-core/issues/2832)) ([0460786](https://github.com/dcc-mcp/dcc-mcp-core/commit/0460786d36af0e2274f1705bf7c4bcbdcc60b11c))


### Bug Fixes

* **catalog:** pin Office wheels with required headless backends ([5302ece](https://github.com/dcc-mcp/dcc-mcp-core/commit/5302ece5b2a18777258ed6d8d61d609270baa056))
* **catalog:** pin Word release instructions fallback ([ba62e6f](https://github.com/dcc-mcp/dcc-mcp-core/commit/ba62e6f7079a800b9064928302259a4bf5f56290))
* **catalog:** promote the verified Maya 0.9.42 release ([72af293](https://github.com/dcc-mcp/dcc-mcp-core/commit/72af293eba80013d97a365e71b02df0e957f6f6c))
* **ci:** initialize media evidence path inside runner step ([56c21f8](https://github.com/dcc-mcp/dcc-mcp-core/commit/56c21f88e6fb0f7b35077c3a2d3ea584bfb77ae3))
* **ci:** pin released adapter-release-candidate-v1 schema digest ([872c0f2](https://github.com/dcc-mcp/dcc-mcp-core/commit/872c0f2dac5c9cd87d4656f9e1c63744178b7cd7))
* **ci:** run the macOS py37 wheel test venv under Rosetta ([#2806](https://github.com/dcc-mcp/dcc-mcp-core/issues/2806)) ([790551b](https://github.com/dcc-mcp/dcc-mcp-core/commit/790551b530cb8f4afdeab5122ee830a26c325525))
* **cua:** preserve bounded keypress duration and root-bounds failure evidence ([d936a42](https://github.com/dcc-mcp/dcc-mcp-core/commit/d936a42062da482a02e0c5499e7365ffdf2ee268))
* **gateway-search:** detect off-PATH dcc-cua runtime in PathCuaProbe ([a782e19](https://github.com/dcc-mcp/dcc-mcp-core/commit/a782e1949c003a1bb3fde5f1566d6402498ee1d8))
* **launcher:** spawn DCC children without a console window on Windows ([026cc4c](https://github.com/dcc-mcp/dcc-mcp-core/commit/026cc4c051861209dda8a05f325dd20f0fbc2362))
* **media:** honor cancellation and atomically publish verified audio ([aa65c80](https://github.com/dcc-mcp/dcc-mcp-core/commit/aa65c80ee3b45be9173d218fc8c58663efe53e0d))
* **media:** recheck terminal reader failures before success ([24856ee](https://github.com/dcc-mcp/dcc-mcp-core/commit/24856ee6b35ac0c37d03f9771338d82cb69de923))
* **media:** reject oversized PCM payloads before staging ([09ec491](https://github.com/dcc-mcp/dcc-mcp-core/commit/09ec491ac932ef0fd02d1a23b15c797f931ac963))
* **search:** rank callable tools ahead of skill candidates on the first page ([#2784](https://github.com/dcc-mcp/dcc-mcp-core/issues/2784)) ([fa1b8e7](https://github.com/dcc-mcp/dcc-mcp-core/commit/fa1b8e788b2c15821a42ba418e6d452dedb94e0f))
* **skills:** refresh official seeds and remove recovery diagnostics ([213d483](https://github.com/dcc-mcp/dcc-mcp-core/commit/213d48351a4112e4fb0ae5f0710e4669243e05c9))
* **ui-control:** bound native reason and author schema-accurate capture recovery ([38ff8a2](https://github.com/dcc-mcp/dcc-mcp-core/commit/38ff8a235a2e0ac04a3fdeef5e92e124640a6686)), closes [#2819](https://github.com/dcc-mcp/dcc-mcp-core/issues/2819)
* **ui-control:** omit unusable snapshot step from pixels-only capture recovery ([641281a](https://github.com/dcc-mcp/dcc-mcp-core/commit/641281aed24734f700fc8caefdceb3e7c0e80fcb))


### Documentation

* **api:** expose memory-providers page in VitePress sidebar ([7cdbf25](https://github.com/dcc-mcp/dcc-mcp-core/commit/7cdbf25a918c2d536da1171310b28a7bb41e311a))
* **workflows:** encourage quality free game templates and assets ([14955da](https://github.com/dcc-mcp/dcc-mcp-core/commit/14955da063341d8c7c24af72d85efc46d4ca9e3b))

## [0.20.46](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.45...v0.20.46) (2026-10-19)


### Features

* **catalog:** add reviewed adapter release candidate pilot ([78da6d1](https://github.com/dcc-mcp/dcc-mcp-core/commit/78da6d1c3d5636ba172e8ae6f23e4eb1e04d1451))
* redesign admin dashboard workspace ([4e4df4c](https://github.com/dcc-mcp/dcc-mcp-core/commit/4e4df4cec44abe784391d9d47c0205adceef2b73))
* simplify admin run records and visual hierarchy ([1853e6e](https://github.com/dcc-mcp/dcc-mcp-core/commit/1853e6ef2175a65f90a4e57f2cafc45433468cbe))


### Bug Fixes

* **api:** normalize typed server factory configurations ([fad9403](https://github.com/dcc-mcp/dcc-mcp-core/commit/fad94032577e38e6ac740afe25d54171c2a84506))
* **catalog:** promote Adobe adapters paired with adobepy 0.12.0 ([#2810](https://github.com/dcc-mcp/dcc-mcp-core/issues/2810)) ([5f40988](https://github.com/dcc-mcp/dcc-mcp-core/commit/5f409884915dd1907897c8d764c8a431ee4d9333))
* **catalog:** refresh verified Godot and OBS releases ([706444e](https://github.com/dcc-mcp/dcc-mcp-core/commit/706444ec29e2b44e0a2729f82263770f6722b99c))
* **ci:** discover released schema coverage independently of pins ([159a6b0](https://github.com/dcc-mcp/dcc-mcp-core/commit/159a6b01d3d25579b4c1b33610491c37c71e156a))
* **ci:** keep the macOS cp37 target gate on macOS only ([28bc2c0](https://github.com/dcc-mcp/dcc-mcp-core/commit/28bc2c08a400fe741043812d55f1627d93f2827e))
* **ci:** resolve native py37 wheel dependencies before pip check ([a8fb4f6](https://github.com/dcc-mcp/dcc-mcp-core/commit/a8fb4f638aaf165ea0ba54e379dfd398c5b5ca52))
* **ci:** select native Python 3.7 for macOS wheel tests ([6adc4d9](https://github.com/dcc-mcp/dcc-mcp-core/commit/6adc4d9d430321c281e66fc327bf111c95cc15e4))
* **ci:** upgrade pip in the py37 wheel test venv before installing ([163764e](https://github.com/dcc-mcp/dcc-mcp-core/commit/163764e43614e0c8e7eece87a54a7d90fd9dbb97))
* **ci:** upgrade py37 venv pip through python -m pip ([7c451ce](https://github.com/dcc-mcp/dcc-mcp-core/commit/7c451cea2580caa0d5cfbccf5d24e948ffda38a0))
* **ci:** verify immutable py37 backfills in clean workflow venvs ([e1b8491](https://github.com/dcc-mcp/dcc-mcp-core/commit/e1b84913b3cbbb866de4933f35b418f5c36f5c70))
* **cli:** allow discovery without automatic update maintenance ([73b73c3](https://github.com/dcc-mcp/dcc-mcp-core/commit/73b73c36b9e4448c7a3f6d95018fb8ab8d056801))
* **cli:** install complete verified CUA component packages ([567410f](https://github.com/dcc-mcp/dcc-mcp-core/commit/567410f640d7fc33a650e7217c3842a3a31971d4))
* **cli:** preserve explicit boolean overrides across gateway restarts ([8baf504](https://github.com/dcc-mcp/dcc-mcp-core/commit/8baf5049ee2f23209af05ddece08be46627893f7))
* **cli:** safely migrate verified legacy CUA executables ([98f4456](https://github.com/dcc-mcp/dcc-mcp-core/commit/98f44563e66edd13b9e183a1a442a249c45d385d))
* **cli:** validate bounded MCP smoke pagination and tool naming ([2fb76e8](https://github.com/dcc-mcp/dcc-mcp-core/commit/2fb76e86112003549f4e4bc47fd671282c0bcb6d))
* contain dashboard details at responsive boundaries ([f78cfd6](https://github.com/dcc-mcp/dcc-mcp-core/commit/f78cfd6a480990e4abe6f15ff9f54a0cbdab2fb4))
* contain skill path table on narrow screens ([dd2d07c](https://github.com/dcc-mcp/dcc-mcp-core/commit/dd2d07ce6486266b8071be8ad3c3e51654de2f96))
* **discovery:** publish complete registry cache snapshots ([187f716](https://github.com/dcc-mcp/dcc-mcp-core/commit/187f716b4f76c0d13f4c3ab6a84e651bfb0a31f0))
* distinguish skill loading from recorded usage ([1ff1d13](https://github.com/dcc-mcp/dcc-mcp-core/commit/1ff1d134c4699a7b6353a0ec3511cdcb28f6d794))
* **gateway:** preserve listener policy and recovery diagnostics ([e24c4f3](https://github.com/dcc-mcp/dcc-mcp-core/commit/e24c4f3eead1af9b8f65f9433518e103259a4c87))
* keep loaded and unloaded skill searches distinct ([ab2282e](https://github.com/dcc-mcp/dcc-mcp-core/commit/ab2282eb63b1c9e8014c283915835899fcc61a12))
* preserve dashboard state and verify browser workflows ([291c513](https://github.com/dcc-mcp/dcc-mcp-core/commit/291c513c3153952f33e84284bf5892ee16bfbb7d))
* **registry:** preserve Core runtime version on adapter MCP override ([a0740df](https://github.com/dcc-mcp/dcc-mcp-core/commit/a0740dfb170b6f7f082f0c412969a205625eeb0e)), closes [#2795](https://github.com/dcc-mcp/dcc-mcp-core/issues/2795)
* separate task intent summaries from recorded outcomes ([03fe858](https://github.com/dcc-mcp/dcc-mcp-core/commit/03fe858fd0bb85386d66ff972d903062d1c93e9f))
* **server:** discover binaries installed with pip --user ([9e304b2](https://github.com/dcc-mcp/dcc-mcp-core/commit/9e304b236b8f0cf7c148c5f0fd26588fc38c1574))
* **server:** require POSIX execute bit for sysconfig binary candidates ([8da8de5](https://github.com/dcc-mcp/dcc-mcp-core/commit/8da8de5b8e550cecbfabf409feef7684cb6a10fa))
* **translate:** preserve literal stdio arguments with quoted paths ([d260399](https://github.com/dcc-mcp/dcc-mcp-core/commit/d260399821772ab8e0fcfbb0d55552b17e24c40a))
* **updater:** restore package modes and reconcile interrupted upgrades ([e9a7169](https://github.com/dcc-mcp/dcc-mcp-core/commit/e9a71693a7a16a67702d5d118c0a028cb916d664))


### Documentation

* **adapter-launch-plan:** qualify harmless stale-row reuse ([ce5e9ba](https://github.com/dcc-mcp/dcc-mcp-core/commit/ce5e9ba6a7f681a601f68e5cc955638ff6a135ce))
* **ci:** correct the py37 venv root-cause comment ([8300cc2](https://github.com/dcc-mcp/dcc-mcp-core/commit/8300cc2d26788e08130a90f0d32a204138c45b5e))
* **server:** document user-install binary discovery ([db43aa4](https://github.com/dcc-mcp/dcc-mcp-core/commit/db43aa4a2962280e4617ca249243712f08f5c007))

## [0.20.45](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.44...v0.20.45) (2026-10-12)


### Features

* **gateway:** require production reuse investigation before content creation ([44bd3f8](https://github.com/dcc-mcp/dcc-mcp-core/commit/44bd3f83692d05734b54891ba424cfe22eb871c6))


### Bug Fixes

* **docs:** link reuse gate outside the VitePress site via source URL ([18b0e97](https://github.com/dcc-mcp/dcc-mcp-core/commit/18b0e976fb08e855fe2db86a97d55465bfe51b37))
* **gateway:** version the production reuse guide rollout contract ([774201d](https://github.com/dcc-mcp/dcc-mcp-core/commit/774201d77f096b8a5b8ec99126ceb870bba06a13))
* **release:** anchor trusted validator ref to a main-reachable commit ([#2768](https://github.com/dcc-mcp/dcc-mcp-core/issues/2768)) ([0617336](https://github.com/dcc-mcp/dcc-mcp-core/commit/0617336af147e073b127e2ad637ce029ac7e5df6))
* **release:** define a strict Core version projection contract ([0b281b4](https://github.com/dcc-mcp/dcc-mcp-core/commit/0b281b4df8bd394ad4085484f31ab9c58b81ce1f))
* **release:** sync Core projections in trusted automation and enforce discovery ([a64cb38](https://github.com/dcc-mcp/dcc-mcp-core/commit/a64cb38e53fcde02818c11181dcfa51abfce6b65))


### Documentation

* **gateway:** clarify direct CLI reuse gate coverage ([874a7ab](https://github.com/dcc-mcp/dcc-mcp-core/commit/874a7aba4df3736323a97be93afeacad09461faf))

## [0.20.44](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.43...v0.20.44) (2026-10-12)


### Bug Fixes

* **release:** align marketplace skill versions with the 0.20.43 bump ([#2760](https://github.com/dcc-mcp/dcc-mcp-core/issues/2760)) ([bb7b6ad](https://github.com/dcc-mcp/dcc-mcp-core/commit/bb7b6ad288dd86bd68493ee73c0d2d74369c3ec0))

## [0.20.43](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.42...v0.20.43) (2026-10-08)


### Features

* **cli:** add dcc-mcp-core launcher so a resolved package can start a server ([a86d240](https://github.com/dcc-mcp/dcc-mcp-core/commit/a86d240a01e89154d9a1a6176108a5d9e61ff6d6))


### Bug Fixes

* **ci:** budget the MCP Registry PyPI wait in wall-clock time ([#2705](https://github.com/dcc-mcp/dcc-mcp-core/issues/2705)) ([69583db](https://github.com/dcc-mcp/dcc-mcp-core/commit/69583db4683cd75673d7f4c5d1d2d923f3550090))
* **ci:** keep tests/test_imports.py third-party free and gate it in PR CI ([#2703](https://github.com/dcc-mcp/dcc-mcp-core/issues/2703)) ([2d0c1f9](https://github.com/dcc-mcp/dcc-mcp-core/commit/2d0c1f9b16ce7a79af3bdac4f1fea028530f912d))
* run tests/test_imports.py without pytest in wheel verification venv ([0c0d8c4](https://github.com/dcc-mcp/dcc-mcp-core/commit/0c0d8c499cd05dcf87eb0cf2877c885850b63021))


### Documentation

* **readme:** add the MCP Registry badge ([1101668](https://github.com/dcc-mcp/dcc-mcp-core/commit/1101668ca80f9d8394f457b746f54ad63c712d30))

## [0.20.42](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.41...v0.20.42) (2026-10-06)


### Features

* bridge authorized official design provider sessions ([3deb50a](https://github.com/dcc-mcp/dcc-mcp-core/commit/3deb50ae87fc76b2ccf939995f9f2157f9eeafae))
* **catalog:** enforce a bounded core version contract for adapters ([c3d6d73](https://github.com/dcc-mcp/dcc-mcp-core/commit/c3d6d73a2cec06887625b13b21afd59314d6ea9f))
* **catalog:** generate adapter coverage pointers from the catalog ([#2680](https://github.com/dcc-mcp/dcc-mcp-core/issues/2680)) ([ee7f16a](https://github.com/dcc-mcp/dcc-mcp-core/commit/ee7f16aa65321df1708b8e31a5e7e96dfca3c737))
* **gateway:** resolve default instance deterministically when several match ([5b4b4f6](https://github.com/dcc-mcp/dcc-mcp-core/commit/5b4b4f6986a708ffd79ce80464ac1b7296f7fde1))
* **registry:** publish dcc-mcp-core to the official MCP Registry ([#2676](https://github.com/dcc-mcp/dcc-mcp-core/issues/2676)) ([8b07be1](https://github.com/dcc-mcp/dcc-mcp-core/commit/8b07be12ef367b2001275b2653e166463c00325b))
* **transport:** add identity/lineage envelope to ServiceEntry ([#2675](https://github.com/dcc-mcp/dcc-mcp-core/issues/2675)) ([b1ff1f9](https://github.com/dcc-mcp/dcc-mcp-core/commit/b1ff1f969e30c665c7c73761e1d29b9653a42fdf))
* **version:** single-source the startup log version and self-check drift ([a2cfecc](https://github.com/dcc-mcp/dcc-mcp-core/commit/a2cfecc645ceefd0eb282606733f4c538f95cb1b))


### Bug Fixes

* **adapter:** qualify the generator path in the emitted pointer block ([1eab99d](https://github.com/dcc-mcp/dcc-mcp-core/commit/1eab99d1c217f655b162f026dc8f2c0cf2b6da94))
* **catalog:** keep a README's trailing blank lines ([896fb0c](https://github.com/dcc-mcp/dcc-mcp-core/commit/896fb0c399335e588ba8e180b46524f8cb6a9df8))
* **core:** break the dcc_server/skills.builtin import cycle ([2550e85](https://github.com/dcc-mcp/dcc-mcp-core/commit/2550e8523339669af3e4fe90de547a76fee8651d))
* **gateway,vrs:** substitute captures in assertions and share one endpoint resolver ([#2667](https://github.com/dcc-mcp/dcc-mcp-core/issues/2667)) ([628586c](https://github.com/dcc-mcp/dcc-mcp-core/commit/628586cf263e568d4955ee9f899bc7d7ba93840d))
* **gateway:** report why a readiness probe fails instead of a bare not-ready counter ([#2666](https://github.com/dcc-mcp/dcc-mcp-core/issues/2666)) ([36803ca](https://github.com/dcc-mcp/dcc-mcp-core/commit/36803ca4f0e8743396475822398d5c2e0571ff47))
* **registry:** verify the published version and configurable gateway port ([bfc30a9](https://github.com/dcc-mcp/dcc-mcp-core/commit/bfc30a94d5a79e258eac4b9aa10c169a7c776193))
* **workflow:** gate per-stage overhead on the median, not the tail ([#2671](https://github.com/dcc-mcp/dcc-mcp-core/issues/2671)) ([32b17a9](https://github.com/dcc-mcp/dcc-mcp-core/commit/32b17a94cacb707cdd7c8dead3599aa0dae9a13d))


### Documentation

* **adapter:** correct convergence, truthy, and keyword claims ([c05e1cb](https://github.com/dcc-mcp/dcc-mcp-core/commit/c05e1cb70b9846eab259d1be6938ba1858337510))
* **adapter:** launch plan and readiness contract for start-instance ([e3057f5](https://github.com/dcc-mcp/dcc-mcp-core/commit/e3057f581cdb81ab0b1dbb54c4ec3954e715d1ba))
* **adapter:** qualify convergence, truthy, and tokenizer claims ([9cb18ff](https://github.com/dcc-mcp/dcc-mcp-core/commit/9cb18ffad9f84e625a5d237b54bdf75fba9f1003))
* **readme:** host matrix and shared contracts on the first screen ([#2672](https://github.com/dcc-mcp/dcc-mcp-core/issues/2672)) ([fffb85e](https://github.com/dcc-mcp/dcc-mcp-core/commit/fffb85e738c2ecea48e77fb47741c4cee2996c2c))
* **workflow,transport:** pin the overhead gate's real coverage, record bench policy ([3f6307c](https://github.com/dcc-mcp/dcc-mcp-core/commit/3f6307c94c675de12a2ece064e4c3cef95eaea9a))

## [0.20.41](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.40...v0.20.41) (2026-10-02)


### Bug Fixes

* **ci:** repair generated lock metadata instead of losing it to the merge race ([#2605](https://github.com/dcc-mcp/dcc-mcp-core/issues/2605)) ([a35a054](https://github.com/dcc-mcp/dcc-mcp-core/commit/a35a05424d6d858a0023d37865b54cd4a2b8fdde))
* **gateway:** classify live-instance tool misses as unknown-slug and populate candidates ([b366108](https://github.com/dcc-mcp/dcc-mcp-core/commit/b3661082659bdcdb576434ea91e71157b0ed7b17))


### Code Refactoring

* **deployment:** rename INSTALL_SOP_SCHEMA_VERSION to INSTALL_SOP_SCHEMA_REVISION ([#2656](https://github.com/dcc-mcp/dcc-mcp-core/issues/2656)) ([b78f28c](https://github.com/dcc-mcp/dcc-mcp-core/commit/b78f28c1582eade2243fce4bea8f5812469e5915))

## [0.20.40](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.39...v0.20.40) (2026-10-01)


### Bug Fixes

* **gateway:** keep same-version standalone daemon and accept boolish env flags ([#2646](https://github.com/dcc-mcp/dcc-mcp-core/issues/2646)) ([ad10044](https://github.com/dcc-mcp/dcc-mcp-core/commit/ad10044c1478c219574e86f668bc7ae172348ba2))
* **lock:** classify marker-only relocks and word the refresh PR honestly ([#2645](https://github.com/dcc-mcp/dcc-mcp-core/issues/2645)) ([194990c](https://github.com/dcc-mcp/dcc-mcp-core/commit/194990c33ea33409ac02e7a6b999995d74658340))
* **lock:** fingerprint artifact drift so a relock is not called unchanged ([#2648](https://github.com/dcc-mcp/dcc-mcp-core/issues/2648)) ([6b597cd](https://github.com/dcc-mcp/dcc-mcp-core/commit/6b597cd0797cb0409b38028af80c1beeb155fb1f))
* **skills:** surface hard rediscover failures across the PyO3 boundary ([ed013f1](https://github.com/dcc-mcp/dcc-mcp-core/commit/ed013f15f8ac46e7cb3d4d33aa26a7080dd07033))


### Documentation

* **install-sop:** write down the schema versioning and no-rewrite policy ([0e2ac96](https://github.com/dcc-mcp/dcc-mcp-core/commit/0e2ac9647c6a225af9b4f100f3062932f71daf3b))

## [0.20.39](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.38...v0.20.39) (2026-09-30)


### Features

* **cli:** add open-source host self-provisioning with consent gating ([9c30930](https://github.com/dcc-mcp/dcc-mcp-core/commit/9c3093000cee41d413f8921ee06892c35d86a9bb))
* **cli:** add read-only host probing and a versioned host manifest ([cb5942e](https://github.com/dcc-mcp/dcc-mcp-core/commit/cb5942e0ab2887be0b52abebec12b039841521dc))


### Bug Fixes

* **bench:** record skills trend points weekly and keep the restore scan honest ([e8b02d0](https://github.com/dcc-mcp/dcc-mcp-core/commit/e8b02d01e11fb977092dacd9167b4eefa98cee98))
* **ci:** use the valid Actions OR operator in uv-lock-refresh job condition ([#2624](https://github.com/dcc-mcp/dcc-mcp-core/issues/2624)) ([c364e29](https://github.com/dcc-mcp/dcc-mcp-core/commit/c364e291de3126d4fe42c5a8a1bc54eb6477c795))
* **cli:** install hosts silently instead of raising MSI windows ([#2638](https://github.com/dcc-mcp/dcc-mcp-core/issues/2638)) ([425f796](https://github.com/dcc-mcp/dcc-mcp-core/commit/425f7967b94a8e57030ee261697cc0f462740e31))
* **cli:** use the published winget id for the Blender host channel ([#2637](https://github.com/dcc-mcp/dcc-mcp-core/issues/2637)) ([61441cb](https://github.com/dcc-mcp/dcc-mcp-core/commit/61441cbc7d106684d0d587b55185176443d1db7a))
* resolve SDK attribute namespaces for introspection ([#2640](https://github.com/dcc-mcp/dcc-mcp-core/issues/2640)) ([5d5661f](https://github.com/dcc-mcp/dcc-mcp-core/commit/5d5661f66c02d2f7493cfbc3a1d41f04ee099287))
* **tests:** stop workers test from depending on the runner process table ([#2625](https://github.com/dcc-mcp/dcc-mcp-core/issues/2625)) ([02fb69a](https://github.com/dcc-mcp/dcc-mcp-core/commit/02fb69a4ad15454ea16598619748d752121b3965))
* **winget:** leave the first-manifest validation step explicitly ([#2622](https://github.com/dcc-mcp/dcc-mcp-core/issues/2622)) ([5ff92b7](https://github.com/dcc-mcp/dcc-mcp-core/commit/5ff92b77d3e6944ed5dd7d2091400083e2ddbadf))


### Documentation

* **lint:** keep generated snapshot data out of the drift corpus ([8c0145c](https://github.com/dcc-mcp/dcc-mcp-core/commit/8c0145cc016b43148b43c1e1e6e531bcd43a2a56))
* **test:** correct lower-bound wording in observability query tests ([cffae09](https://github.com/dcc-mcp/dcc-mcp-core/commit/cffae09c0423ae86bc936d16054c7b635809c19e))

## [0.20.38](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.37...v0.20.38) (2026-09-28)


### Features

* **bench:** grow the skills corpus to 197 real seeds and raise the hit-rate gate ([#2606](https://github.com/dcc-mcp/dcc-mcp-core/issues/2606)) ([f5cfb64](https://github.com/dcc-mcp/dcc-mcp-core/commit/f5cfb6433a162f6de2cf6dad3fa1db7fd0c6f052))
* **bench:** latency regression alerts and a three-dimension trend report ([#2602](https://github.com/dcc-mcp/dcc-mcp-core/issues/2602)) ([4f9e69f](https://github.com/dcc-mcp/dcc-mcp-core/commit/4f9e69fe71f96d346d40503eeb7a5086b2f5ffe0))
* **search:** explicit dcc-cua fallback route for interface-less queries ([5d82fab](https://github.com/dcc-mcp/dcc-mcp-core/commit/5d82fab9207d6d14c7d6174354c23834f1f78f4a))


### Bug Fixes

* **ci:** make the release bump and the published uv.lock pins one change ([6ac4089](https://github.com/dcc-mcp/dcc-mcp-core/commit/6ac4089db944ec2f62d76a3f02f9cc5159d3eb3d))
* **cli:** keep self-update enabled for package-managed installs ([#2596](https://github.com/dcc-mcp/dcc-mcp-core/issues/2596)) ([451928c](https://github.com/dcc-mcp/dcc-mcp-core/commit/451928c415c78181fdb20bec7e6703c69aacc544))
* **models:** stop dropping enforce_thread_affinity on serialize ([#2608](https://github.com/dcc-mcp/dcc-mcp-core/issues/2608)) ([34136e5](https://github.com/dcc-mcp/dcc-mcp-core/commit/34136e571e7a44efd9351f7f169354f8f91684fe))


### Documentation

* point agent guide links at absolute URLs for files outside the docs root ([a3dd38e](https://github.com/dcc-mcp/dcc-mcp-core/commit/a3dd38ee7fc951008a1810cafce05f6eb8e5507f))
* single-source agent contract into AGENTS.md ([fcc9e62](https://github.com/dcc-mcp/dcc-mcp-core/commit/fcc9e622a76387338c7702b5f0b68f73305678ab))

## [0.20.37](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.36...v0.20.37) (2026-09-27)


### Bug Fixes

* **cli:** resolve current_exe symlinks before deriving install directories ([db9f37d](https://github.com/dcc-mcp/dcc-mcp-core/commit/db9f37d7d0c6037fef28ffe6891703f80ecd0acd))
* **gateway:** probe the PATH dcc-mcp-server binary for its real version ([61d779f](https://github.com/dcc-mcp/dcc-mcp-core/commit/61d779fd295b96d472e93f547702094a80ab7d31))
* **gateway:** treat an unresolvable core version as unknown, not 0.0.0-dev ([#2591](https://github.com/dcc-mcp/dcc-mcp-core/issues/2591)) ([a7d4ddd](https://github.com/dcc-mcp/dcc-mcp-core/commit/a7d4ddd6f8cb3ae152ddca73384b4edb5a2e880c))
* **marketplace:** align host-selection error text and merge dcc with targets ([d574d5a](https://github.com/dcc-mcp/dcc-mcp-core/commit/d574d5a56d568d3ef0ac00f5741ae6810f7494d0))

## [0.20.36](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.35...v0.20.36) (2026-09-26)


### Features

* **ci:** gate dependencies on the VFX Platform baseline ([761bae7](https://github.com/dcc-mcp/dcc-mcp-core/commit/761bae7f6ba4f78e5271e9cac41ffa452cc117a7))
* **marketplace:** install multi-host entries once into the shared directory ([#2582](https://github.com/dcc-mcp/dcc-mcp-core/issues/2582)) ([4911b4e](https://github.com/dcc-mcp/dcc-mcp-core/commit/4911b4ef6a84c613874053466fb62ce5bf788f97))


### Bug Fixes

* **ci:** allow one published release of lock drift on release-please PRs ([368553e](https://github.com/dcc-mcp/dcc-mcp-core/commit/368553e2e83497967425b7f9f692acb2a87a43f1))
* **gateway:** keep a live guardian patrol thread visible after stop ([#2581](https://github.com/dcc-mcp/dcc-mcp-core/issues/2581)) ([00ce3a2](https://github.com/dcc-mcp/dcc-mcp-core/commit/00ce3a2b001156b502bf98c07b568866926b6ad5))

## [0.20.35](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.34...v0.20.35) (2026-09-25)


### Features

* **cli:** probe adapter importability in doctor ([a0e754e](https://github.com/dcc-mcp/dcc-mcp-core/commit/a0e754e0421b58e09982b85b74df51b6be6c0a3e))
* **cli:** publish dcc-mcp-cli to PyPI as a three-platform wheel ([#2573](https://github.com/dcc-mcp/dcc-mcp-core/issues/2573)) ([859fb14](https://github.com/dcc-mcp/dcc-mcp-core/commit/859fb1497728a517007a0eb2f3893b209761470c))
* **release:** assert the published Release carries its full asset set ([#2558](https://github.com/dcc-mcp/dcc-mcp-core/issues/2558)) ([8ad1f75](https://github.com/dcc-mcp/dcc-mcp-core/commit/8ad1f75f187eccec74f8ac7b80c76d771788ce7c))
* **skills:** add reproducible skills benchmark with hit-rate and context gates ([#2553](https://github.com/dcc-mcp/dcc-mcp-core/issues/2553)) ([1fd8941](https://github.com/dcc-mcp/dcc-mcp-core/commit/1fd8941c39428ac038dcecde015e22fff135417b))


### Bug Fixes

* **gateway:** close remaining list_skills fan-out review findings ([c0074ca](https://github.com/dcc-mcp/dcc-mcp-core/commit/c0074ca88c390ec6af9b605153fc6df15609c8de))
* **gateway:** report server binary resolution once per process ([#2575](https://github.com/dcc-mcp/dcc-mcp-core/issues/2575)) ([5ead700](https://github.com/dcc-mcp/dcc-mcp-core/commit/5ead700e802b9d4a46229666f5f313c571042e10))
* **gateway:** resolve dcc-mcp-server from the managed environment ([#2572](https://github.com/dcc-mcp/dcc-mcp-core/issues/2572)) ([e1232ca](https://github.com/dcc-mcp/dcc-mcp-core/commit/e1232ca341817cbfaee2b910d5be6f3f67b43da2))
* **marketplace:** install host-neutral entries and report DCC mismatch ([2662478](https://github.com/dcc-mcp/dcc-mcp-core/commit/2662478f475ba574d41e8741ecf4ec7648681d38))
* **release:** let the asset backfill replace existing release assets ([#2559](https://github.com/dcc-mcp/dcc-mcp-core/issues/2559)) ([82cf2d6](https://github.com/dcc-mcp/dcc-mcp-core/commit/82cf2d62c2266324ae9c8859e599742cc8533b4e))
* **release:** upload GitHub Release assets with the release PAT ([#2557](https://github.com/dcc-mcp/dcc-mcp-core/issues/2557)) ([d79cf3e](https://github.com/dcc-mcp/dcc-mcp-core/commit/d79cf3efcfa04a309020dca78487dd66aef6ec7c))
* **skill-discovery:** discover host-neutral marketplace skills from &lt;root&gt;/any ([#2574](https://github.com/dcc-mcp/dcc-mcp-core/issues/2574)) ([141c901](https://github.com/dcc-mcp/dcc-mcp-core/commit/141c901447d017cc3263d46c20a6e0d61562aa58))
* **skills:** reject non-slug lines when parsing depends.md ([388741a](https://github.com/dcc-mcp/dcc-mcp-core/commit/388741ac3c2129d55b0b20539faa62104d3862fa))
* **skills:** reject prose lines when parsing metadata/depends.md ([68b5709](https://github.com/dcc-mcp/dcc-mcp-core/commit/68b570909e5fc565a862309d4a15381366c8c06d))
* **skills:** state the depends.md slug-check boundary, warn on dropped entries ([50e08be](https://github.com/dcc-mcp/dcc-mcp-core/commit/50e08be5e86a8836725a399163cae4471425c2d3))


### Code Refactoring

* **gateway:** move the guardian patrol loop into its own module ([70d9056](https://github.com/dcc-mcp/dcc-mcp-core/commit/70d905614211bc21c61f0a2f787c3cefc41ee0ad))


### Documentation

* add MCP 2026-07-28 migration guide ([#2564](https://github.com/dcc-mcp/dcc-mcp-core/issues/2564)) ([7fd29da](https://github.com/dcc-mcp/dcc-mcp-core/commit/7fd29da909de509345705e8e77ea9a9fc650ef61))
* **guide:** correct the core version floor for install SOP v2 ([#2552](https://github.com/dcc-mcp/dcc-mcp-core/issues/2552)) ([be97216](https://github.com/dcc-mcp/dcc-mcp-core/commit/be97216b0ee2988b849aa1f9e928b90bdd5adab8))
* **lint:** skip YAML frontmatter in the emoji rules ([b891a72](https://github.com/dcc-mcp/dcc-mcp-core/commit/b891a724678f49545a7855ea0f8c2c3bbbd6f53a))

## [0.20.34](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.33...v0.20.34) (2026-09-22)


### Features

* **catalog:** add sop_version and sop_schema_digest to CatalogInstall ([#2518](https://github.com/dcc-mcp/dcc-mcp-core/issues/2518)) ([b3180a3](https://github.com/dcc-mcp/dcc-mcp-core/commit/b3180a3941415e67520b10a5ad1eb4a625deea2b))
* **ci:** record install SOP version from the release-pinned runbook ([#2515](https://github.com/dcc-mcp/dcc-mcp-core/issues/2515)) ([6ffc10a](https://github.com/dcc-mcp/dcc-mcp-core/commit/6ffc10ad38d2c5804085bbeadac6ae8574a09993))
* **feedback:** dedup feedback ingest on fingerprint and persist the route ([b0e4286](https://github.com/dcc-mcp/dcc-mcp-core/commit/b0e4286c9053a35e22359e0754f422c5075221f7))
* **feedback:** persist agent feedback to gateway admin SQLite ([aa1a70c](https://github.com/dcc-mcp/dcc-mcp-core/commit/aa1a70c68dd68775cc5fd01b5c2f665835397ab5)), closes [#2253](https://github.com/dcc-mcp/dcc-mcp-core/issues/2253)
* **mcp:** serve skills over the io.modelcontextprotocol/skills extension ([48340d4](https://github.com/dcc-mcp/dcc-mcp-core/commit/48340d4642b43f591c05af66c136b0f2785cf814))
* **observability:** add structured SkillPromotionProposal payload ([#2523](https://github.com/dcc-mcp/dcc-mcp-core/issues/2523)) ([94a46ad](https://github.com/dcc-mcp/dcc-mcp-core/commit/94a46ad77ed2d50245effa973e4f1f365ceab786))
* **observability:** persist escape-hatch repeat counters with a configurable threshold ([7e7908c](https://github.com/dcc-mcp/dcc-mcp-core/commit/7e7908c898efda073eda88abfee2ec940537ac9d))
* **policy:** expose escape-hatch skill-promotion hints to agents ([#2513](https://github.com/dcc-mcp/dcc-mcp-core/issues/2513)) ([88a9171](https://github.com/dcc-mcp/dcc-mcp-core/commit/88a91714e46cc65403634e7a3b91d60480bb2216))
* **telemetry:** export trendable pipeline-bench.json with per-stage budgets ([#2516](https://github.com/dcc-mcp/dcc-mcp-core/issues/2516)) ([535ac3f](https://github.com/dcc-mcp/dcc-mcp-core/commit/535ac3f1fda3bbe28367f29884ec3f7aa9dd7c65))
* **transport:** add a Python write path for ServiceEntry.extras ([#2508](https://github.com/dcc-mcp/dcc-mcp-core/issues/2508)) ([cd1163d](https://github.com/dcc-mcp/dcc-mcp-core/commit/cd1163db4704ebdf0f6a69ce8aa209ba1cc96a9d)), closes [#2500](https://github.com/dcc-mcp/dcc-mcp-core/issues/2500)
* **workflow:** add host-free full-pipeline benchmark harness ([#2521](https://github.com/dcc-mcp/dcc-mcp-core/issues/2521)) ([f76defb](https://github.com/dcc-mcp/dcc-mcp-core/commit/f76defb577d1c2c569cfedd3c953a33e054e7449))


### Bug Fixes

* **exports:** remove duplicate DEFAULT_PROMOTION_THRESHOLD lazy export key ([9254937](https://github.com/dcc-mcp/dcc-mcp-core/commit/92549379ff64172fbd6b7bdaf3eb0ab70b3213eb))
* **observability:** reject non-integer query bounds instead of truncating ([0803942](https://github.com/dcc-mcp/dcc-mcp-core/commit/08039428f496366f0a81cd488e385c49d6881008))
* **policy:** reject non-integer promotion_threshold instead of truncating ([#2532](https://github.com/dcc-mcp/dcc-mcp-core/issues/2532)) ([5d4362c](https://github.com/dcc-mcp/dcc-mcp-core/commit/5d4362cf33a8b44f8e152e2d5d9da47207c111f0))
* **promotion:** reject non-integer threshold and echo promotion_threshold in query_params ([ebe62a7](https://github.com/dcc-mcp/dcc-mcp-core/commit/ebe62a74bbaec4a7831a8f0f4bd58d92f670619b))
* **schema:** restore released adapter-install-sop-v1 bytes ([dc9089f](https://github.com/dcc-mcp/dcc-mcp-core/commit/dc9089f48658d15abf00bfb5984587e9bbd979eb))


### Documentation

* **agents:** add an Iteration Playbook and surface workflows_resume ([#2517](https://github.com/dcc-mcp/dcc-mcp-core/issues/2517)) ([a36ddc1](https://github.com/dcc-mcp/dcc-mcp-core/commit/a36ddc1461116fa472ee49e636714fcfaa449811))
* **feedback:** correct the feedback_findings growth rationale and clean up leftovers ([#2545](https://github.com/dcc-mcp/dcc-mcp-core/issues/2545)) ([e1e6c38](https://github.com/dcc-mcp/dcc-mcp-core/commit/e1e6c3897ae020daf9ad77ec2a7b049b11e5bf26))
* **guide:** make the Install SOP version declaration recommended ([e677d95](https://github.com/dcc-mcp/dcc-mcp-core/commit/e677d959f8fa5bc0b895fa9ddbe0e9fef5fcc2e9))
* **lint:** gate agent-facing playbook coverage in CI ([#2512](https://github.com/dcc-mcp/dcc-mcp-core/issues/2512)) ([fc018d5](https://github.com/dcc-mcp/dcc-mcp-core/commit/fc018d5345b51b54671c1953d704334986a4b147))
* **observability:** document promotion proposals and register the ADR 031 root-module exception ([91b5dbc](https://github.com/dcc-mcp/dcc-mcp-core/commit/91b5dbc82dfe06ce3b1d53b33ee7257e0a8856cc))
* **release:** correct the scheduled-window caveats in the adapter checklist ([#2503](https://github.com/dcc-mcp/dcc-mcp-core/issues/2503)) ([0a003ef](https://github.com/dcc-mcp/dcc-mcp-core/commit/0a003efaf911d9d3a89f2652ed2ac905f0a21be0))
* **rfc:** add RFC 0004 modeling spec gate and acceptance contract ([#2511](https://github.com/dcc-mcp/dcc-mcp-core/issues/2511)) ([54adb70](https://github.com/dcc-mcp/dcc-mcp-core/commit/54adb70647122edaed3368efcd25a079a433cc29))
* **rfc:** align scene_spec docstring with evaluator behavior and pin euler to unavailable ([d1de0d1](https://github.com/dcc-mcp/dcc-mcp-core/commit/d1de0d1b558cb8d1f94898bab4427b72a47cf973))
* **rfc:** complete the model-spec and model-state contracts in RFC 0004 ([#2526](https://github.com/dcc-mcp/dcc-mcp-core/issues/2526)) ([9104f86](https://github.com/dcc-mcp/dcc-mcp-core/commit/9104f86eafaefbaa3273744ae976afea9691c5ce))
* **rfc:** rank the modeling quality capabilities and select the first experiment ([346fafc](https://github.com/dcc-mcp/dcc-mcp-core/commit/346fafc4d8854614c5e644cc160f7c8d11b81a43))
* **scripts:** add mechanical documentation contract linter ([#2502](https://github.com/dcc-mcp/dcc-mcp-core/issues/2502)) ([e0ccb17](https://github.com/dcc-mcp/dcc-mcp-core/commit/e0ccb174eda165004a61df53d81e520f9eb178ac))
* **workflow:** correct stale comments in the pipeline benchmark harness ([d74c52f](https://github.com/dcc-mcp/dcc-mcp-core/commit/d74c52f998a92150add3bf961e8fa6cf01b7845b))
* **workflow:** qualify host-dependent bench numbers in the harness comment ([d4f8cbe](https://github.com/dcc-mcp/dcc-mcp-core/commit/d4f8cbe1e4331a242992bef9e6623e2e181adda6))

## [0.20.33](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.32...v0.20.33) (2026-09-19)


### Bug Fixes

* **server:** bound translate stdio bridge waits and harden response correlation ([#2496](https://github.com/dcc-mcp/dcc-mcp-core/issues/2496)) ([8099504](https://github.com/dcc-mcp/dcc-mcp-core/commit/8099504fd9f8ae02d10e58747010fd5ab6751148))

## [0.20.32](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.31...v0.20.32) (2026-09-19)


### Bug Fixes

* **gateway-ensure:** report every PID sharing a listening socket ([#2495](https://github.com/dcc-mcp/dcc-mcp-core/issues/2495)) ([db2dd64](https://github.com/dcc-mcp/dcc-mcp-core/commit/db2dd646586e784211f0a2a9fb51d1fee81a99a8))

## [0.20.31](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.30...v0.20.31) (2026-09-19)


### Features

* **cli:** project-bound DCC launch and wait-ready workflow ([#2483](https://github.com/dcc-mcp/dcc-mcp-core/issues/2483)) ([bc9c31f](https://github.com/dcc-mcp/dcc-mcp-core/commit/bc9c31f5a60a77bfac0d64b5f7fa7fc0e99e0c9f))
* **core:** enforce post-condition readback for mutating tools ([b74daf5](https://github.com/dcc-mcp/dcc-mcp-core/commit/b74daf59eb65a6e2357e927eb4380bac26a13136)), closes [#2260](https://github.com/dcc-mcp/dcc-mcp-core/issues/2260)
* **job:** unified poller, honest --wait, disk-backed counters ([de3e5ae](https://github.com/dcc-mcp/dcc-mcp-core/commit/de3e5ae5ff5d6c8a2ce91f99935e17efc365a4b3)), closes [#2262](https://github.com/dcc-mcp/dcc-mcp-core/issues/2262)
* **skills:** add cross-adapter mesh-ops modeling recipe pack ([#2476](https://github.com/dcc-mcp/dcc-mcp-core/issues/2476)) ([477d57e](https://github.com/dcc-mcp/dcc-mcp-core/commit/477d57e36fdff727373592bb939b238d80089198)), closes [#2259](https://github.com/dcc-mcp/dcc-mcp-core/issues/2259)
* **validation:** add released-product production acceptance matrix ([#2478](https://github.com/dcc-mcp/dcc-mcp-core/issues/2478)) ([eb76412](https://github.com/dcc-mcp/dcc-mcp-core/commit/eb76412b44e031aab70c1b058e83a0e480a8b2d2)), closes [#2384](https://github.com/dcc-mcp/dcc-mcp-core/issues/2384)
* **verification:** add cross-DCC verification toolset ([50d62cb](https://github.com/dcc-mcp/dcc-mcp-core/commit/50d62cbb5fd0b87cf5e2ad8452de7b10a6f6e0e2))
* **verification:** behavior verification contract — state export and assertions ([8a86152](https://github.com/dcc-mcp/dcc-mcp-core/commit/8a8615228c054c4f3a520f5b0fa5e23c47947567))


### Bug Fixes

* **ci:** pin cargo-hakari to 0.9.38 across workflows ([4282632](https://github.com/dcc-mcp/dcc-mcp-core/commit/4282632d16ce98418eba18057d301282dd5bf3bd))
* **ci:** resolve the live pull request head before syncing generated locks ([#2489](https://github.com/dcc-mcp/dcc-mcp-core/issues/2489)) ([225dc4a](https://github.com/dcc-mcp/dcc-mcp-core/commit/225dc4ae7fcd1d2b7cc1f41d6b9f531c14154d12))
* **core:** lock durable checkpoint writes across processes ([1c5fafc](https://github.com/dcc-mcp/dcc-mcp-core/commit/1c5fafca75ebb298d57e9a8be967fa7cf41c59e0))
* **core:** make iteration state survive restarts ([eff9f98](https://github.com/dcc-mcp/dcc-mcp-core/commit/eff9f988079c33ccfbd81a1f9c7a38b96edab217))
* **core:** serialize namespace updates and batch embedding cache writes ([208e4ef](https://github.com/dcc-mcp/dcc-mcp-core/commit/208e4ef125d7280c7fcf774a03ef704468dd7a77))
* **core:** validate postcondition policy early and stop swallowing cancellation ([89bad21](https://github.com/dcc-mcp/dcc-mcp-core/commit/89bad215015e3bc3bba55e3b0c808af31ba877b5))
* **gateway:** recover from a live but service-dead port holder ([#2488](https://github.com/dcc-mcp/dcc-mcp-core/issues/2488)) ([faff5c5](https://github.com/dcc-mcp/dcc-mcp-core/commit/faff5c58b97eb4d89f847ab19961747dabdfc026)), closes [#2405](https://github.com/dcc-mcp/dcc-mcp-core/issues/2405)
* **test:** assert the final modern lifecycle wire contract ([f14b440](https://github.com/dcc-mcp/dcc-mcp-core/commit/f14b44020a1bcf53c16e1dfface82d6e2e83d568))
* **test:** report method, header, status, and body on lifecycle JSON parse failures ([eb53e4e](https://github.com/dcc-mcp/dcc-mcp-core/commit/eb53e4e5af72da2ba590dff26e48651d3bbf4a06))
* **tests:** guard pid-file reads against create-before-write races ([#2494](https://github.com/dcc-mcp/dcc-mcp-core/issues/2494)) ([1dcd668](https://github.com/dcc-mcp/dcc-mcp-core/commit/1dcd668243e27e844d885b210054b0f4c77abc70))
* **verification:** close four acceptance review findings ([#2493](https://github.com/dcc-mcp/dcc-mcp-core/issues/2493)) ([a9022a1](https://github.com/dcc-mcp/dcc-mcp-core/commit/a9022a12131040177e40e1d24c2719606d8ea6b9))


### Code Refactoring

* **core:** split script_execution into focused runtime modules ([d308cef](https://github.com/dcc-mcp/dcc-mcp-core/commit/d308cef49ad4ee8737e9fcad75bc43f0f82f922f))

## [0.20.30](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.29...v0.20.30) (2026-09-18)


### Features

* add Kdenlive adapter to the public catalog ([#2468](https://github.com/dcc-mcp/dcc-mcp-core/issues/2468)) ([bd09f6e](https://github.com/dcc-mcp/dcc-mcp-core/commit/bd09f6ed2fbc55538e597d803118fea0072c7a78))
* refresh verified installation catalogs ([7be466d](https://github.com/dcc-mcp/dcc-mcp-core/commit/7be466d412965c181b95f4b6d418bd494976d3be))


### Bug Fixes

* **job:** fail closed when SQLite job storage is read-only ([#2474](https://github.com/dcc-mcp/dcc-mcp-core/issues/2474)) ([fe16e6c](https://github.com/dcc-mcp/dcc-mcp-core/commit/fe16e6cc836d715224d3b3e7aa8d22c246641b28))

## [0.20.29](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.28...v0.20.29) (2026-09-13)


### Bug Fixes

* **ui-control:** disable legacy native confirmation prompts ([f9be377](https://github.com/dcc-mcp/dcc-mcp-core/commit/f9be37799408b8773ce791e772d70018c3b41505))

## [0.20.28](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.27...v0.20.28) (2026-09-13)


### Bug Fixes

* allow bounded native CUA confirmation waits ([#2465](https://github.com/dcc-mcp/dcc-mcp-core/issues/2465)) ([b286e09](https://github.com/dcc-mcp/dcc-mcp-core/commit/b286e09b9b2f6ee267e4ced8ceee4a73e57dec6a))
* **docs:** satisfy markdown lint ([0f148a8](https://github.com/dcc-mcp/dcc-mcp-core/commit/0f148a8ac76ad64913327fa3f0bc3ea43733d409))
* preserve foreground CUA action contracts ([#2464](https://github.com/dcc-mcp/dcc-mcp-core/issues/2464)) ([81069f9](https://github.com/dcc-mcp/dcc-mcp-core/commit/81069f9e20928359885aeb74e18a4cb510618932))
* retain completed pipeline timing measurements ([#2466](https://github.com/dcc-mcp/dcc-mcp-core/issues/2466)) ([a484e79](https://github.com/dcc-mcp/dcc-mcp-core/commit/a484e7978e3dcb8e1fcd10183eaadaadef3f4f67))


### Documentation

* record issue triage dispositions ([9c8b707](https://github.com/dcc-mcp/dcc-mcp-core/commit/9c8b70754144aaddae91efab8dadbad6ad37e865))

## [0.20.27](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.26...v0.20.27) (2026-09-12)


### Features

* support Adobe debug plugin links ([#2459](https://github.com/dcc-mcp/dcc-mcp-core/issues/2459)) ([88f6d98](https://github.com/dcc-mcp/dcc-mcp-core/commit/88f6d98a7da5669bf1bf7c7719b49fd5dc97ebab))

## [0.20.26](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.25...v0.20.26) (2026-09-10)


### Features

* add vendor-neutral memory providers ([#2457](https://github.com/dcc-mcp/dcc-mcp-core/issues/2457)) ([d6e9921](https://github.com/dcc-mcp/dcc-mcp-core/commit/d6e992174b495ee0848504db3079aad6e0593c69))

## [0.20.25](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.24...v0.20.25) (2026-09-09)


### Bug Fixes

* isolate update download redirect policy ([446f187](https://github.com/dcc-mcp/dcc-mcp-core/commit/446f18704d13cb774428d4f18e7b981b9ac66f5e))

## [0.20.24](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.23...v0.20.24) (2026-09-08)


### Features

* add consent-gated CLI update notices ([2a99af9](https://github.com/dcc-mcp/dcc-mcp-core/commit/2a99af9b9a7e1d4fc2ca1440ec74fa64e9efa413))
* add native Install SOP validation ([7a02c3e](https://github.com/dcc-mcp/dcc-mcp-core/commit/7a02c3e94b3c30071dcff42230fbf84eef244e65))


### Bug Fixes

* advertise only implemented stateless capabilities ([#2437](https://github.com/dcc-mcp/dcc-mcp-core/issues/2437)) ([9454fbd](https://github.com/dcc-mcp/dcc-mcp-core/commit/9454fbdffc03fa31f3d3f7cd6aee4f6744c95225))
* align async admission across REST and MCP ([4e0ee41](https://github.com/dcc-mcp/dcc-mcp-core/commit/4e0ee41620d64822b6eff59b89e64be0ea748008))
* align modern MCP response contracts ([0834c1b](https://github.com/dcc-mcp/dcc-mcp-core/commit/0834c1b8b90dfb410f4a4bafe4f284c6b053c82e))
* constrain modern discovery and repair result identity ([fc6edc4](https://github.com/dcc-mcp/dcc-mcp-core/commit/fc6edc4b55d9000e34337c79a8c5efa935fe14e0))
* consume DCC-CUA install plans ([#2453](https://github.com/dcc-mcp/dcc-mcp-core/issues/2453)) ([dde7388](https://github.com/dcc-mcp/dcc-mcp-core/commit/dde738847d645f36a2615708f9b22cb0711b8ec2))
* harden Install SOP validation ([842ecf7](https://github.com/dcc-mcp/dcc-mcp-core/commit/842ecf7a0f712f1bd185fecdbbc499381064064f))
* harden pagination cursor decoding and bounds ([b0914c1](https://github.com/dcc-mcp/dcc-mcp-core/commit/b0914c13275371cd842a95b5d2af4c3e555fada7))
* isolate generated lock workflow execution ([512f63f](https://github.com/dcc-mcp/dcc-mcp-core/commit/512f63ff0b419ff29c6533c75e27e6235556e66a))
* keep ingress errors small without changing wire responses ([fbb3848](https://github.com/dcc-mcp/dcc-mcp-core/commit/fbb38486953db4a3e04b9b85d986322f65101eaf))
* keep initialize on the legacy protocol lifecycle ([4f3cbad](https://github.com/dcc-mcp/dcc-mcp-core/commit/4f3cbad425602850877eddc83c5bcc7b5c90282f))
* mark stateless response conversion as must-use ([d5a05f3](https://github.com/dcc-mcp/dcc-mcp-core/commit/d5a05f35934b35738e52210efb1a9397ca5efe48))
* pin generated lock validator status handling ([20363a5](https://github.com/dcc-mcp/dcc-mcp-core/commit/20363a5568fd4930e77b6720152b82680d339ac7))
* preserve generated lock status paths ([b8e294e](https://github.com/dcc-mcp/dcc-mcp-core/commit/b8e294e8a64abba426871b1e86eb106e75aab075))
* preserve request routing and bounded transport failures ([a43cf86](https://github.com/dcc-mcp/dcc-mcp-core/commit/a43cf86457e4147169c101c1806534d4426d92cd))
* preserve stateless provider response origins ([9122c56](https://github.com/dcc-mcp/dcc-mcp-core/commit/9122c5660785f0f06284974f38261994f98e351f))
* stabilize Install SOP validation ([73e137d](https://github.com/dcc-mcp/dcc-mcp-core/commit/73e137d776dabfe95678fb6a8dadaeb0c083f4b7))
* validate modern MCP parameter headers ([fcefbb8](https://github.com/dcc-mcp/dcc-mcp-core/commit/fcefbb84bffaf51f73e34e19cceb6cdeefc6df59))
* validate modern MCP request boundaries ([9c241c5](https://github.com/dcc-mcp/dcc-mcp-core/commit/9c241c5b637c5d5737b64b30c376944159ee9043))
* wire stateless resource and prompt providers ([1782e39](https://github.com/dcc-mcp/dcc-mcp-core/commit/1782e392d3c3e7c9ab24c7d8a058bed99a6d1a19))


### Documentation

* clarify job admission and upgrade behavior ([181e4d5](https://github.com/dcc-mcp/dcc-mcp-core/commit/181e4d5b40d54889c88d41f3554badc573733a8f))

## [0.20.23](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.22...v0.20.23) (2026-09-06)


### Features

* add deterministic capture response contract ([a3779bb](https://github.com/dcc-mcp/dcc-mcp-core/commit/a3779bbbd5cb8761483a8eeb84c91092d5747b52))
* add opt-in MCP 2026 stateless service ([8e22580](https://github.com/dcc-mcp/dcc-mcp-core/commit/8e22580e7683d2c727a7dbb6fa96d3b48f96acca))
* add scene digest provider contract ([23a3fe1](https://github.com/dcc-mcp/dcc-mcp-core/commit/23a3fe121ddfc84c7cdd02ca89474ee44d5a5b3d))
* add selectable CLI MCP transport ([c1d5a76](https://github.com/dcc-mcp/dcc-mcp-core/commit/c1d5a76b84c06a05e73668e97e42bca7b898c4f5))
* add shared MCP HTTP protocol classifier ([7074e3f](https://github.com/dcc-mcp/dcc-mcp-core/commit/7074e3f5c47ec839b8f870b5d240b980d4c6cf4e))
* **catalog:** add OBS adapter install plan ([#2400](https://github.com/dcc-mcp/dcc-mcp-core/issues/2400)) ([f30a607](https://github.com/dcc-mcp/dcc-mcp-core/commit/f30a607b9e1bdbc5685125ac0b8de4f2776643b1))
* **catalog:** enable LiquiGen release install ([5a4e15a](https://github.com/dcc-mcp/dcc-mcp-core/commit/5a4e15aba0c152830049fc76c375efa35c302619))
* **catalog:** register LiquiGen adapter ([01b7317](https://github.com/dcc-mcp/dcc-mcp-core/commit/01b7317bc8dfda01ff441c51dd8b77e9150e3c41))
* **execution:** add split-phase in-process continuations ([5adbd6d](https://github.com/dcc-mcp/dcc-mcp-core/commit/5adbd6d27f56288e4a3fe649c1a28ad2d658be35))
* package MCP 2026 wheel feature ([7f196df](https://github.com/dcc-mcp/dcc-mcp-core/commit/7f196df7966b396f525f3d067fd8b024e7f71252))
* propose repeated script promotion candidates ([#2334](https://github.com/dcc-mcp/dcc-mcp-core/issues/2334)) ([742e1e2](https://github.com/dcc-mcp/dcc-mcp-core/commit/742e1e2c632119749813b3358234a63753050af1))
* route explicit MCP 2026 HTTP requests ([#2427](https://github.com/dcc-mcp/dcc-mcp-core/issues/2427)) ([ce68553](https://github.com/dcc-mcp/dcc-mcp-core/commit/ce68553954652f3384969204f648b53a873fa441))


### Bug Fixes

* align admin readiness with dispatch safety ([88c0f22](https://github.com/dcc-mcp/dcc-mcp-core/commit/88c0f2291f4e1c7f1a34d890d8dcc33b29d91c28))
* **async:** preserve split-phase error envelopes ([ff13c54](https://github.com/dcc-mcp/dcc-mcp-core/commit/ff13c543da3dc667df7305fc27f103914c4ea967))
* authenticate bounded scene digest evidence ([ae8ef8e](https://github.com/dcc-mcp/dcc-mcp-core/commit/ae8ef8e8c6f670d45c86a8edd7eb8da316a12f19))
* **catalog:** pin LiquiGen PyPI wheel ([#2412](https://github.com/dcc-mcp/dcc-mcp-core/issues/2412)) ([8f7254d](https://github.com/dcc-mcp/dcc-mcp-core/commit/8f7254d76356b3dee5705a1dc4d213acbedbbbcc))
* **ci:** contain Windows process descendants ([85143a1](https://github.com/dcc-mcp/dcc-mcp-core/commit/85143a1ae83a32133edf7aefc0278cfed5306b47))
* **ci:** isolate generated lock execution from write credentials ([#2390](https://github.com/dcc-mcp/dcc-mcp-core/issues/2390)) ([fe8971a](https://github.com/dcc-mcp/dcc-mcp-core/commit/fe8971a637df4bb309596f1bb1e71ae0187334b5))
* **ci:** isolate lock sync checkouts ([8450345](https://github.com/dcc-mcp/dcc-mcp-core/commit/8450345113745beebc36684316390f90e515c4a1))
* **ci:** materialize isolated uv config ([#2415](https://github.com/dcc-mcp/dcc-mcp-core/issues/2415)) ([3667e87](https://github.com/dcc-mcp/dcc-mcp-core/commit/3667e8786549cc890e701dffba6512b2f6a5b5e7))
* **ci:** pin trusted Windows job validator ([b121848](https://github.com/dcc-mcp/dcc-mcp-core/commit/b121848e0532c98bdfd93f0b13a9b36dbe7e03db))
* close persistence boundary review gaps ([3161bf5](https://github.com/dcc-mcp/dcc-mcp-core/commit/3161bf525e184b7045445120591a97ac45b8a4da))
* close post-merge gateway boundary gaps ([c4d3196](https://github.com/dcc-mcp/dcc-mcp-core/commit/c4d31964b06207846643f88e1a76cdf095843886))
* **continuation:** align REST lifecycle and error envelopes ([f25e5a0](https://github.com/dcc-mcp/dcc-mcp-core/commit/f25e5a0c2bcad3d1063b6800d0af2f92fc3da66c))
* **continuation:** cancel detached resolver workers ([3886f79](https://github.com/dcc-mcp/dcc-mcp-core/commit/3886f7967d7512876fe97c4bcad5ffc824cd592f))
* **continuation:** reject forged split-phase markers ([b98b1a7](https://github.com/dcc-mcp/dcc-mcp-core/commit/b98b1a781763766738ec916cfd0a4700711b4877))
* correlate local MCP responses ([#2420](https://github.com/dcc-mcp/dcc-mcp-core/issues/2420)) ([4b7045a](https://github.com/dcc-mcp/dcc-mcp-core/commit/4b7045a13c18f6de3dbd91795c4b1bae6ea3f072))
* echo request ids from HTTP responses ([#2429](https://github.com/dcc-mcp/dcc-mcp-core/issues/2429)) ([5e0b2a7](https://github.com/dcc-mcp/dcc-mcp-core/commit/5e0b2a7f31493f45a783222caf7b619f14282007))
* enforce portable recipe regex syntax ([c6a0d86](https://github.com/dcc-mcp/dcc-mcp-core/commit/c6a0d86df47371251875d1804e1c5599f201f004))
* **execution:** add cooperative continuation cancellation ([b2a3a1f](https://github.com/dcc-mcp/dcc-mcp-core/commit/b2a3a1f8bb0a9dc867247bc27be2b02c77e5a88c))
* **execution:** avoid stale ambient cancellation ([71b22e1](https://github.com/dcc-mcp/dcc-mcp-core/commit/71b22e1beb001ce6e390d292acb4a1f607dea591))
* **execution:** close continuation lifecycle races ([bb94abe](https://github.com/dcc-mcp/dcc-mcp-core/commit/bb94abeca6bb456301439a1bbaf9a800201e2ddf))
* **execution:** gate split-phase continuation publication ([f8b0248](https://github.com/dcc-mcp/dcc-mcp-core/commit/f8b02484c685a0bc0aaf9b29a6681a3857f316b3))
* **execution:** harden continuation cancellation and lifetime ([c7082de](https://github.com/dcc-mcp/dcc-mcp-core/commit/c7082de3e3acb903256f32cae6736bbc45fdeb71))
* **execution:** invalidate active split-phase continuations ([e5d6fe4](https://github.com/dcc-mcp/dcc-mcp-core/commit/e5d6fe421961816b5b107e8ae45d742855f300ff))
* **execution:** pass split-phase probes on every route ([93c6b9a](https://github.com/dcc-mcp/dcc-mcp-core/commit/93c6b9a01b5ef9b0a81f64db4d8f3b823cbfafb5))
* **execution:** unify split-phase cancellation probes ([64147f0](https://github.com/dcc-mcp/dcc-mcp-core/commit/64147f033b6b5cc7e7719614e2b632764edb644e))
* fail closed on contaminated scene digests ([009fef2](https://github.com/dcc-mcp/dcc-mcp-core/commit/009fef2216a8d7dcbf7d4fa6d3557ed12588aabf))
* harden recipe regex admission ([c047e3d](https://github.com/dcc-mcp/dcc-mcp-core/commit/c047e3df6ed82bee326349c1e64b2591239db6b5))
* harden recipe regex admission ([04a0642](https://github.com/dcc-mcp/dcc-mcp-core/commit/04a06427d52b5977836861849af50e5c5c5bb75c))
* harden recipe schema admission ([e6afa64](https://github.com/dcc-mcp/dcc-mcp-core/commit/e6afa64f033a7e2fdb13cfa6326cc2fa4e99cb25))
* harden scene digest evidence boundaries ([a48ec54](https://github.com/dcc-mcp/dcc-mcp-core/commit/a48ec5417aaea5f0c538b38a15ff4719f16c84e7))
* harden scene digest evidence contracts ([7f1df44](https://github.com/dcc-mcp/dcc-mcp-core/commit/7f1df44c6f87ffa721af41cc701a96893b7f389c))
* isolate scene digest execution evidence ([9509afa](https://github.com/dcc-mcp/dcc-mcp-core/commit/9509afa349bf30bf5ef87cdbe5327a25fd4b855b))
* **job:** harden SQLite persistence boundaries ([248444d](https://github.com/dcc-mcp/dcc-mcp-core/commit/248444d3e6bd9b45b51feaff1575cabf7f207144))
* **jobs:** preserve legacy error strings ([fae526a](https://github.com/dcc-mcp/dcc-mcp-core/commit/fae526a426e6bf8fd77826046f71444df5a89802))
* keep scene digest runtime within file limits ([fadb490](https://github.com/dcc-mcp/dcc-mcp-core/commit/fadb490ee2df442f7af9c813a2bfd4ecf612b2b8))
* keep script helpers in runtime namespace ([43f8419](https://github.com/dcc-mcp/dcc-mcp-core/commit/43f8419a6afb00ab879a317992d71527f4a7e0b3))
* move scene digest custody to native boundary ([133a42e](https://github.com/dcc-mcp/dcc-mcp-core/commit/133a42ed9760a868cb2847d083bcbf8312b3ff1e))
* pin scene digest transaction provider ([4e61147](https://github.com/dcc-mcp/dcc-mcp-core/commit/4e6114744eb1d6a5ca1f7aba76d8fe321ed96b5c))
* pin trusted lock validator after uv isolation ([ef68d60](https://github.com/dcc-mcp/dcc-mcp-core/commit/ef68d609cc5a5b311a48fcf9f3507de5fb4ec04c))
* preserve indeterminate scene readback ([ffa0659](https://github.com/dcc-mcp/dcc-mcp-core/commit/ffa06591995628d73020e93e3b64613b31e19e5e))
* preserve trusted UI scope with process names ([#2422](https://github.com/dcc-mcp/dcc-mcp-core/issues/2422)) ([ae559e8](https://github.com/dcc-mcp/dcc-mcp-core/commit/ae559e8f94bbad82bd6423bf5a5cd5dad1529a9c))
* **recipes:** allow linear regex alternations ([ec0a787](https://github.com/dcc-mcp/dcc-mcp-core/commit/ec0a78726422dab8675d776521e8aeeb2915d229))
* **recipes:** bound adjacent regex quantifiers ([4d4ff4e](https://github.com/dcc-mcp/dcc-mcp-core/commit/4d4ff4e6fdbdbf83c54ac80ec1a6775556e88b17))
* **recipes:** bound conditional schema evaluation ([1773025](https://github.com/dcc-mcp/dcc-mcp-core/commit/1773025b01f9550c3deb2fee7e2a23aa98381cce))
* **recipes:** bound input payload size ([d8c4b6b](https://github.com/dcc-mcp/dcc-mcp-core/commit/d8c4b6b7cc57607499ecfa054a5a218264fdf34e))
* **recipes:** bound quantified group regex backtracking ([6aa0de7](https://github.com/dcc-mcp/dcc-mcp-core/commit/6aa0de7f0d9f4e0b54cb9f1db27827b1820c4eab))
* **recipes:** close dynamic reference validation gaps ([9d66fca](https://github.com/dcc-mcp/dcc-mcp-core/commit/9d66fca0cef20186f1645feb28bf1721b1985177))
* **recipes:** close ref and nullable regex gaps ([0d0fe30](https://github.com/dcc-mcp/dcc-mcp-core/commit/0d0fe30ef29ba633da756122923a8ede2180bdae))
* **recipes:** close schema assertion and regex gaps ([90cc90f](https://github.com/dcc-mcp/dcc-mcp-core/commit/90cc90f96f7ae10c32ebb1073138a5b7d7da99be))
* **recipes:** close schema validation review gaps ([30a859a](https://github.com/dcc-mcp/dcc-mcp-core/commit/30a859ad144ba4992ae332b18339981715956127))
* **recipes:** discard failed condition annotations ([cb5ab27](https://github.com/dcc-mcp/dcc-mcp-core/commit/cb5ab273bb3024fdc941fccc83797fcc2c5e20bc))
* **recipes:** enforce published draft 2020-12 schemas ([c889554](https://github.com/dcc-mcp/dcc-mcp-core/commit/c88955417a131051d570eb1862ef6967d11df52d))
* **recipes:** harden regex and reference validation ([d99e7b9](https://github.com/dcc-mcp/dcc-mcp-core/commit/d99e7b90cf7ed9530f02a7502fc22a0b303a1b37))
* **recipes:** harden schema admission boundaries ([b029817](https://github.com/dcc-mcp/dcc-mcp-core/commit/b0298173d3ff6272441b94df7080e0cc8f2effe2))
* **recipes:** harden schema annotations and depth ([69c523c](https://github.com/dcc-mcp/dcc-mcp-core/commit/69c523c5b7c40229e8448c5d6eda882bc70af6d3))
* **recipes:** isolate subschema annotations ([79b3c0c](https://github.com/dcc-mcp/dcc-mcp-core/commit/79b3c0c52a2f44dc4ac132918977782896a9e527))
* **recipes:** keep validator in runtime namespace ([8bc7605](https://github.com/dcc-mcp/dcc-mcp-core/commit/8bc76057a7555ea8e5e9cdfc7d513f1587e8afdc))
* **recipes:** merge schema annotations safely ([6daf532](https://github.com/dcc-mcp/dcc-mcp-core/commit/6daf532c38ca23c62fc356bdb915ef9b4018c5dc))
* **recipes:** reject risky regex schemas ([01027eb](https://github.com/dcc-mcp/dcc-mcp-core/commit/01027eb8c8f027f704955deb493f4ef66646ecee))
* **recipes:** reject separated regex ambiguity ([2493bca](https://github.com/dcc-mcp/dcc-mcp-core/commit/2493bca2511925abcd7f2c338f76d71bdff51d3d))
* **recipes:** reject separated regex quantifiers ([12c2b8b](https://github.com/dcc-mcp/dcc-mcp-core/commit/12c2b8bb0b0204dfc63d8d2de119336b9190e89f))
* **recipes:** reject unsupported unevaluated compositions ([d4d1481](https://github.com/dcc-mcp/dcc-mcp-core/commit/d4d1481788e1efb54c8baeeeba8bd73171b33c8e))
* **recipes:** secure pattern property regexes ([1b479bf](https://github.com/dcc-mcp/dcc-mcp-core/commit/1b479bfa02915e7b93bac4ca26b17386b24627fc))
* **recipes:** structurally reject risky regex schemas ([2b96d84](https://github.com/dcc-mcp/dcc-mcp-core/commit/2b96d84baa26291a34bc6e94f67a3fbcf165ae42))
* recover gateway from service-dead port holders ([c1c26e2](https://github.com/dcc-mcp/dcc-mcp-core/commit/c1c26e2ebb36b59a141cc1153121ddc606531ab3))
* reject nonportable regex boundary semantics ([f21bc04](https://github.com/dcc-mcp/dcc-mcp-core/commit/f21bc04579a115b6efad5a00dbc4cbf25cc79baf))
* reject unsafe recipe regex groups ([e0fce18](https://github.com/dcc-mcp/dcc-mcp-core/commit/e0fce18c47e99b36f8dc8cc427aca15737aeee2d))
* reject unsupported scene digest values ([c7f1b9e](https://github.com/dcc-mcp/dcc-mcp-core/commit/c7f1b9e737881aea17f62aacef589ad66ac5a538))
* require verified digest evidence ([ad9cec8](https://github.com/dcc-mcp/dcc-mcp-core/commit/ad9cec8c344d47f3c4ecb7ca21b6018c8a4cee19))
* **runtime:** validate scene digest envelope integrity ([7ee6d32](https://github.com/dcc-mcp/dcc-mcp-core/commit/7ee6d3232ef1226e0da02dc76e402170bf594fd4))
* separate catalog support from live discovery ([d8524d6](https://github.com/dcc-mcp/dcc-mcp-core/commit/d8524d6ee52ee685a769cb87e376fcdf0da1ee33))
* split script execution helpers ([0c4792e](https://github.com/dcc-mcp/dcc-mcp-core/commit/0c4792e29b3999e65a248be13ff27a0ff7d301a9))
* stabilize discovery and preserve CLI errors ([#2407](https://github.com/dcc-mcp/dcc-mcp-core/issues/2407)) ([37f399f](https://github.com/dcc-mcp/dcc-mcp-core/commit/37f399fb6cc9657a18c833cd729f82c8c228ab60))


### Code Refactoring

* **execution:** isolate continuation lifecycle helper ([0125344](https://github.com/dcc-mcp/dcc-mcp-core/commit/0125344903703f1edf58af9c5fcc498550e591e4))
* isolate scene digest envelope handling ([690a156](https://github.com/dcc-mcp/dcc-mcp-core/commit/690a156cf0ba3cc4e4b2f177eedede8798a3d2e5))
* split recipe schema pattern validation ([c135ffb](https://github.com/dcc-mcp/dcc-mcp-core/commit/c135ffb359292cbc8a4d9314e7707d7bc62811a5))


### Documentation

* clarify digest capability discovery ([0a9de0a](https://github.com/dcc-mcp/dcc-mcp-core/commit/0a9de0abe6a9199248f70ac75694f531ddfef7d3))
* route OBS installs to root runbook ([fe65f7b](https://github.com/dcc-mcp/dcc-mcp-core/commit/fe65f7b48fb2379b33bf7c3b718b700935e3b118))

## [0.20.22](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.21...v0.20.22) (2026-08-28)


### Features

* support structured materialized script params ([ad35b90](https://github.com/dcc-mcp/dcc-mcp-core/commit/ad35b90c15e2af07949ede92ada13caa6b1a96cc))


### Bug Fixes

* clear stale materialized script schemas ([c889728](https://github.com/dcc-mcp/dcc-mcp-core/commit/c8897284163ffaa56c7d45246601e5e6ce962cbe))
* enforce structured script execution boundaries ([4ebcc50](https://github.com/dcc-mcp/dcc-mcp-core/commit/4ebcc500bb71896f61a6116eaa814dbb6d5ae942))
* enforce zero-backport compatibility contracts ([583cca8](https://github.com/dcc-mcp/dcc-mcp-core/commit/583cca815365ead72dce519f939c08606024a8de))
* harden Python 3.7 typing boundary ([ec5223b](https://github.com/dcc-mcp/dcc-mcp-core/commit/ec5223b1b1b9f93cf709b8630ee1076e48c303ed))
* harden structured script parameter contracts ([e60c016](https://github.com/dcc-mcp/dcc-mcp-core/commit/e60c016e301f78c3dad8d6ef13bd0aa79858e4a9))
* harden structured script validation ([2c4c411](https://github.com/dcc-mcp/dcc-mcp-core/commit/2c4c411d9d0039841c53c619e9ec634e682f27ac))
* harden typing and archive publication ([ddb36d4](https://github.com/dcc-mcp/dcc-mcp-core/commit/ddb36d4046f80d213f5456b498e66f4342545c18))
* isolate restricted script interfaces ([292b18f](https://github.com/dcc-mcp/dcc-mcp-core/commit/292b18f434f73d034cff836b2c6c6d1c19786d1a))
* preserve nominal checks for concrete protocol subclasses ([b8f7875](https://github.com/dcc-mcp/dcc-mcp-core/commit/b8f7875b16ab2681bc1d83493d1339237a6b262a))
* preserve standalone schema loading ([2f08fe6](https://github.com/dcc-mcp/dcc-mcp-core/commit/2f08fe684634407ffd72df60b5a0a5a150b004a4))
* preserve structured script execution contracts ([f91b654](https://github.com/dcc-mcp/dcc-mcp-core/commit/f91b654774e7e423c926b864cace82e856ffa75a))
* reject ambiguous script entrypoints ([2210a1f](https://github.com/dcc-mcp/dcc-mcp-core/commit/2210a1f220b1c6eb18fdbae99f5fc90632632ca8))
* reject non-json script schema values ([4967225](https://github.com/dcc-mcp/dcc-mcp-core/commit/4967225c9138d77c9bbddda75433ad995ba5675d))
* restore zero-dependency Python 3.7 typing ([7e55164](https://github.com/dcc-mcp/dcc-mcp-core/commit/7e5516410673fde8f65b49e0cebf6df3ec5c4023))
* support Python 3.7 script literals ([b352575](https://github.com/dcc-mcp/dcc-mcp-core/commit/b352575844a6b414b34a7dbaa418cafeaf240828))
* support typing extensions script schemas ([ff8a544](https://github.com/dcc-mcp/dcc-mcp-core/commit/ff8a54453366796e62cdf5d53bd283f6d9659391))

## [0.20.21](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.20...v0.20.21) (2026-08-26)


### Bug Fixes

* **job:** bound persistence cleanup and shutdown ([a909e9b](https://github.com/dcc-mcp/dcc-mcp-core/commit/a909e9b99dbc5ffac889e78571c9a876b45b4cdc))
* **job:** cancel persistence work after disable ([a099cf0](https://github.com/dcc-mcp/dcc-mcp-core/commit/a099cf0fb58dbc496e6f7fcde31f78ba880c5062))
* keep persistence health responsive ([315fdac](https://github.com/dcc-mcp/dcc-mcp-core/commit/315fdacc9e41db38ba0e755c2fab9a40d796e147))
* latch repeated job storage failures ([f66ffc6](https://github.com/dcc-mcp/dcc-mcp-core/commit/f66ffc693b916bbd7dea630eabdd8c2992cdeac9))
* serialize job persistence writes ([b6e7c95](https://github.com/dcc-mcp/dcc-mcp-core/commit/b6e7c958276aa0e6ca19109132973709408ae33e))


### Documentation

* document job persistence health state ([e1a2c36](https://github.com/dcc-mcp/dcc-mcp-core/commit/e1a2c360528258440378020387608113fc53d250))

## [0.20.20](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.19...v0.20.20) (2026-08-26)


### Features

* include install reports in feedback bundles ([614c1bd](https://github.com/dcc-mcp/dcc-mcp-core/commit/614c1bd0c1dac668605dc74f28b7c9b59156ea07))


### Bug Fixes

* enforce install report bundle contracts ([c5b06c2](https://github.com/dcc-mcp/dcc-mcp-core/commit/c5b06c2a1e2577c4a12ab2b165339c7c6910c151))
* isolate native pytest servers from gateway ([5d266b5](https://github.com/dcc-mcp/dcc-mcp-core/commit/5d266b59ae03811acfc940e04e3a4aa4386e661b))
* isolate pytest sessions from operator gateway ([06e68d8](https://github.com/dcc-mcp/dcc-mcp-core/commit/06e68d8468a4594dc5f9570111340d01e8942dc0))
* log registry membership changes only ([ddb772b](https://github.com/dcc-mcp/dcc-mcp-core/commit/ddb772bba1c0c757e263f8f2beef8a25f0cabf4e))
* preserve additive install report contracts ([5ae8c47](https://github.com/dcc-mcp/dcc-mcp-core/commit/5ae8c47987673e093d757c521a2ebf5f36c68ebb))

## [0.20.19](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.18...v0.20.19) (2026-08-25)


### Features

* **cli:** emit install execution reports ([2dc574c](https://github.com/dcc-mcp/dcc-mcp-core/commit/2dc574c1c655af5fc5506d97cb8bd42e372bf007))


### Bug Fixes

* **cli:** report manual registration as deferred ([34b324e](https://github.com/dcc-mcp/dcc-mcp-core/commit/34b324ee132e81769d0b765673b253e634608419))

## [0.20.18](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.17...v0.20.18) (2026-08-25)


### Bug Fixes

* harden readiness trace logging ([c6c1970](https://github.com/dcc-mcp/dcc-mcp-core/commit/c6c1970853d611d9d7bbba94000086065d9b87a1))

## [0.20.17](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.16...v0.20.17) (2026-08-25)


### Bug Fixes

* reduce idle HTTP log noise ([e1b88d3](https://github.com/dcc-mcp/dcc-mcp-core/commit/e1b88d3c9ac3a1e566dc68e07dcf2862d346225c))

## [0.20.16](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.15...v0.20.16) (2026-08-25)


### Features

* persist startup findings without request IDs ([7247033](https://github.com/dcc-mcp/dcc-mcp-core/commit/724703353604970ec875b98e491090b19f671bb2))


### Bug Fixes

* harden startup error capture ([35cf984](https://github.com/dcc-mcp/dcc-mcp-core/commit/35cf984e3ac86a47f0e35b18351d6f735a421e6d))
* preserve startup error identity ([349fbe0](https://github.com/dcc-mcp/dcc-mcp-core/commit/349fbe07645b2c093df6b06b42394de66ef3e71d))

## [0.20.15](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.14...v0.20.15) (2026-08-25)


### Features

* add authorized feedback filing ([#2355](https://github.com/dcc-mcp/dcc-mcp-core/issues/2355)) ([3fa9528](https://github.com/dcc-mcp/dcc-mcp-core/commit/3fa95286399653209248694079d3dea495f54fed))


### Bug Fixes

* harden introspection expression sandbox ([a2ef5c5](https://github.com/dcc-mcp/dcc-mcp-core/commit/a2ef5c586b4a847f7d093bf296aa09edb682ec88))
* prune logs across process lifetimes ([f0e6bec](https://github.com/dcc-mcp/dcc-mcp-core/commit/f0e6bec89e52e2c7c4f152318f0ac85bcc373732))
* suspend idle capability watchers ([ede6301](https://github.com/dcc-mcp/dcc-mcp-core/commit/ede6301dc6563ec4bc7c7210ad5eae8b064fc7aa))

## [0.20.14](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.13...v0.20.14) (2026-08-24)


### Features

* define adapter install SOP foundation ([#2320](https://github.com/dcc-mcp/dcc-mcp-core/issues/2320)) ([e43f907](https://github.com/dcc-mcp/dcc-mcp-core/commit/e43f9073abcb808444da5185574bf0bdc0dd52c6))


### Bug Fixes

* accept trusted scope for UI recording ([#2353](https://github.com/dcc-mcp/dcc-mcp-core/issues/2353)) ([dae7fcd](https://github.com/dcc-mcp/dcc-mcp-core/commit/dae7fcd82773e302348f6594655558e5b99b556c))
* preserve UI recording session scope ([#2356](https://github.com/dcc-mcp/dcc-mcp-core/issues/2356)) ([cff0695](https://github.com/dcc-mcp/dcc-mcp-core/commit/cff0695228c9510bc5d3a4c018db4741a15a5d19))

## [0.20.13](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.12...v0.20.13) (2026-08-24)


### Features

* add machine-readable feedback routing ([7d6fcb1](https://github.com/dcc-mcp/dcc-mcp-core/commit/7d6fcb167910301984b109eadb3b088f17323093))
* add public-safe feedback bundles ([9639ae0](https://github.com/dcc-mcp/dcc-mcp-core/commit/9639ae03ca0e7811f29b57cb9be4c6f33a1d6f8a))


### Bug Fixes

* redact public doctor endpoints ([c30d7bd](https://github.com/dcc-mcp/dcc-mcp-core/commit/c30d7bd3474b35583a402e851c7db0483725d644))

## [0.20.12](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.11...v0.20.12) (2026-08-24)


### Features

* add feedback finding schema v1 ([d18d2e0](https://github.com/dcc-mcp/dcc-mcp-core/commit/d18d2e00f879a68f6f7002eabaf1e33a17c8380f))
* expose verified tool postconditions ([#2340](https://github.com/dcc-mcp/dcc-mcp-core/issues/2340)) ([7ef03ae](https://github.com/dcc-mcp/dcc-mcp-core/commit/7ef03aeef15e9310f45f9aa221f69b09507c1f0d))
* persist accepted feedback reports ([76fda9f](https://github.com/dcc-mcp/dcc-mcp-core/commit/76fda9f1e92366834ba4d9a5dfc8db62fd941baf))
* query persisted feedback reports ([09ee788](https://github.com/dcc-mcp/dcc-mcp-core/commit/09ee788fa1094202efe74221809ac0ccdad6d264))


### Bug Fixes

* **ci:** bind backfills to release tags ([75be6f2](https://github.com/dcc-mcp/dcc-mcp-core/commit/75be6f2b211b61dc476cac95755162629f7e49c3))
* **ci:** rebuild missing release assets ([75576a4](https://github.com/dcc-mcp/dcc-mcp-core/commit/75576a4874facf00b8b9122569e3b8255c78f877))
* wait for verified adapter jobs ([#2345](https://github.com/dcc-mcp/dcc-mcp-core/issues/2345)) ([86906d1](https://github.com/dcc-mcp/dcc-mcp-core/commit/86906d1324d4d9ead6686c26e52356f0b43611dd))

## [0.20.11](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.10...v0.20.11) (2026-08-23)


### Bug Fixes

* provision Python 3.7 smoke dependencies ([44d0cbe](https://github.com/dcc-mcp/dcc-mcp-core/commit/44d0cbed11a78fbb3557f45388b7790237fc72f2))

## [0.20.10](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.9...v0.20.10) (2026-08-23)


### Bug Fixes

* add exact native menu invocation ([ed4861e](https://github.com/dcc-mcp/dcc-mcp-core/commit/ed4861ef42b24ce1ac1413262353cba698c62d3f))
* forward adapter feedback through gateway ([e5c97e0](https://github.com/dcc-mcp/dcc-mcp-core/commit/e5c97e00af36b4eab0980556ed32e0e5baed6b7f))
* preserve legacy marketplace ledgers ([3b7c761](https://github.com/dcc-mcp/dcc-mcp-core/commit/3b7c7618795bd39d517263d808d7e43899c2fe40))
* reject desynchronized tool responses ([be78562](https://github.com/dcc-mcp/dcc-mcp-core/commit/be7856247d209e26557505d96613f89e162b4695))
* remove UI control setup workarounds ([bd5c6eb](https://github.com/dcc-mcp/dcc-mcp-core/commit/bd5c6eb5ad53000613d4067e02b952e42dd0a5f8))
* surface gateway feedback and instance exits ([51e74bd](https://github.com/dcc-mcp/dcc-mcp-core/commit/51e74bd49c4fdb6bc8be6e518269614967df4581))
* validate skill execution contracts ([151d58a](https://github.com/dcc-mcp/dcc-mcp-core/commit/151d58a65ec33dd6b9383f579014876a0576036c))


### Code Refactoring

* split gateway feedback surfaces ([94612fc](https://github.com/dcc-mcp/dcc-mcp-core/commit/94612fc919f6f9c9ac62e67fad0aff4c9767690e))


### Documentation

* keep dcc control skill concise ([fe5de71](https://github.com/dcc-mcp/dcc-mcp-core/commit/fe5de71c2a1a791f33e9caf9b9c0efc12aea03c1))

## [0.20.9](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.8...v0.20.9) (2026-08-23)


### Features

* pin pip adapter artifacts ([ba031b7](https://github.com/dcc-mcp/dcc-mcp-core/commit/ba031b741e6cdcb1c2c81a4dd1ee68888812dd95))
* version DCC-Link frames ([f4be4ba](https://github.com/dcc-mcp/dcc-mcp-core/commit/f4be4baaf253380a29447c10de5d89d02fdc0907))
* version service registry entries ([2c6a96a](https://github.com/dcc-mcp/dcc-mcp-core/commit/2c6a96acc8eb4fe8c066db89ffd5a7599bf73b18))


### Bug Fixes

* **build:** stop default wheel compiling admin UI, bundled SQLite, and Prometheus ([46f4c93](https://github.com/dcc-mcp/dcc-mcp-core/commit/46f4c935998de4a381d4739279cd81e2e2723720)), closes [#2182](https://github.com/dcc-mcp/dcc-mcp-core/issues/2182)
* preserve immutable release artifacts ([4851b45](https://github.com/dcc-mcp/dcc-mcp-core/commit/4851b450d258dc23c6d5e8b935705e1bbb3b8ecb))
* require immutable marketplace sources ([6cf42d7](https://github.com/dcc-mcp/dcc-mcp-core/commit/6cf42d73c9ac442aeb712250df0d108f09adeb0e))
* require verified binary updates ([#2203](https://github.com/dcc-mcp/dcc-mcp-core/issues/2203)) ([e065015](https://github.com/dcc-mcp/dcc-mcp-core/commit/e0650154e6e277c8778735d398aefec551f20453))
* unify MCP protocol negotiation ([07c84d1](https://github.com/dcc-mcp/dcc-mcp-core/commit/07c84d1eb36df37a7eb064f93f565784fb77e2d9))
* unify tool result envelope contracts ([#2202](https://github.com/dcc-mcp/dcc-mcp-core/issues/2202)) ([8be66f4](https://github.com/dcc-mcp/dcc-mcp-core/commit/8be66f416442f93502fdb781216ef53c22f1fce9))
* verify official release metadata provenance ([c7bff3f](https://github.com/dcc-mcp/dcc-mcp-core/commit/c7bff3fc6f90298c5217cd65bb7f4f648ea7d94e))


### Performance Improvements

* avoid catalog clones before search pruning ([859c865](https://github.com/dcc-mcp/dcc-mcp-core/commit/859c865eec3fd61f321cdc9688860f45cf0e5ff0))
* preserve typed main-thread dispatch results ([5ea907d](https://github.com/dcc-mcp/dcc-mcp-core/commit/5ea907d01039f90d0fc6a670a3594a40ec4b3e5b))
* update skill search index incrementally ([3d19c6d](https://github.com/dcc-mcp/dcc-mcp-core/commit/3d19c6d44f2cd3cf9150a7fbb71868fd97304069))


### Code Refactoring

* adopt PyWrapper for nested configs ([5b6c905](https://github.com/dcc-mcp/dcc-mcp-core/commit/5b6c90592274b09f61f3615d133fc4c748ed7a57))
* centralize JSON-RPC envelopes ([dde3387](https://github.com/dcc-mcp/dcc-mcp-core/commit/dde3387ece7fc836a2b7f3706da4e3e8f9b808ef))
* centralize lifecycle path coercion ([c712663](https://github.com/dcc-mcp/dcc-mcp-core/commit/c7126633f3981fc135c7e650b1c23bdf5367e17e))
* centralize lifecycle registry path ([fd4b03d](https://github.com/dcc-mcp/dcc-mcp-core/commit/fd4b03df7f3fb0ede7746d8014daba5fa1e98c5c))
* centralize Python environment names ([5b4133a](https://github.com/dcc-mcp/dcc-mcp-core/commit/5b4133a48d3bf579610e6a826adcb77e5e65e8c0))
* centralize Python environment parsing ([0fe60c7](https://github.com/dcc-mcp/dcc-mcp-core/commit/0fe60c71fc37a2b7935ad08f5da090a10a673a54))
* centralize Python JSON backend selection ([bbd50d2](https://github.com/dcc-mcp/dcc-mcp-core/commit/bbd50d2c7c757526791abfefcd139b61d7b6ea50))
* centralize Python package version resolution ([fa31258](https://github.com/dcc-mcp/dcc-mcp-core/commit/fa31258aa5d3fd0405f0c7f6654a07fbf30df1fa))
* centralize Python semver parsing ([a026169](https://github.com/dcc-mcp/dcc-mcp-core/commit/a026169d03cd11f8ede3c7025f48a8230e3e17f9))
* centralize workspace dependencies ([01a22f3](https://github.com/dcc-mcp/dcc-mcp-core/commit/01a22f328de10e114ea395715d476b4eed9e6d56))
* clarify project ownership boundaries ([81d4d1e](https://github.com/dcc-mcp/dcc-mcp-core/commit/81d4d1e5af047114cf181a596cec1f850e864952))
* decouple executor errors from HTTP ([e756d7c](https://github.com/dcc-mcp/dcc-mcp-core/commit/e756d7c479717838f49c60517fdcfcd47d7eb672))
* decouple lite fallback from py37 ([b92b0e5](https://github.com/dcc-mcp/dcc-mcp-core/commit/b92b0e54d8603530b26709f43e99891a34378ac3))
* define Python API ownership ([c708cd5](https://github.com/dcc-mcp/dcc-mcp-core/commit/c708cd5e6cbb2b63563eefe994b382c9f0db69e7))
* disambiguate cancellation error ([fbd742d](https://github.com/dcc-mcp/dcc-mcp-core/commit/fbd742d6a376cb178701fe06d4708aa8912dcd46))
* distinguish catalog search hits ([3c914d3](https://github.com/dcc-mcp/dcc-mcp-core/commit/3c914d3eaed5f1cd72351cb235170a673db7cbbc))
* distinguish gateway capability naming ([72c4cd6](https://github.com/dcc-mcp/dcc-mcp-core/commit/72c4cd68f90b969e2b615922346ff90e4328581b))
* distinguish gateway settings ([b93463e](https://github.com/dcc-mcp/dcc-mcp-core/commit/b93463e856516117c7ab8037653f4a7cb313d737))
* distinguish skill tool annotations ([44d58e4](https://github.com/dcc-mcp/dcc-mcp-core/commit/44d58e46a2cb94ec8517a2ac5cc25c9862b761d7))
* distinguish tool call error envelopes ([18e4be8](https://github.com/dcc-mcp/dcc-mcp-core/commit/18e4be83509fe5627ae7ef0dad02684c0b9eeaa7))
* extract admin activity projection ([#2281](https://github.com/dcc-mcp/dcc-mcp-core/issues/2281)) ([0e27f35](https://github.com/dcc-mcp/dcc-mcp-core/commit/0e27f350b599169e8366b0961cbc2d332c40cffc))
* extract admin agent trace projection ([#2284](https://github.com/dcc-mcp/dcc-mcp-core/issues/2284)) ([816e080](https://github.com/dcc-mcp/dcc-mcp-core/commit/816e08050faf61d9715e33b4fc17862c8d00c402))
* extract admin artifact projection ([#2280](https://github.com/dcc-mcp/dcc-mcp-core/issues/2280)) ([61fb98d](https://github.com/dcc-mcp/dcc-mcp-core/commit/61fb98d5a1dcac8f0669b76f92fe06df0c800e71))
* extract admin debug projection ([#2283](https://github.com/dcc-mcp/dcc-mcp-core/issues/2283)) ([65d2b1e](https://github.com/dcc-mcp/dcc-mcp-core/commit/65d2b1e0b112edf067a160c1e254e5c25401427f))
* extract admin debug query contract ([#2295](https://github.com/dcc-mcp/dcc-mcp-core/issues/2295)) ([017b7ea](https://github.com/dcc-mcp/dcc-mcp-core/commit/017b7ea197718f78cab7274897b5ad28844efff2))
* extract admin durable audit store ([#2290](https://github.com/dcc-mcp/dcc-mcp-core/issues/2290)) ([7e4b4ec](https://github.com/dcc-mcp/dcc-mcp-core/commit/7e4b4ecca768a399d4091f42c915fb6d5cfee3b8))
* extract admin experiment projection ([#2287](https://github.com/dcc-mcp/dcc-mcp-core/issues/2287)) ([fd7779f](https://github.com/dcc-mcp/dcc-mcp-core/commit/fd7779ff79edb0183dd9f1cc56c1fffbc3adf90b))
* extract admin experiment validation ([#2288](https://github.com/dcc-mcp/dcc-mcp-core/issues/2288)) ([50e4c06](https://github.com/dcc-mcp/dcc-mcp-core/commit/50e4c06fb0a174094182862b06703b13e88ea578))
* extract admin health projection ([#2302](https://github.com/dcc-mcp/dcc-mcp-core/issues/2302)) ([0a0a2ac](https://github.com/dcc-mcp/dcc-mcp-core/commit/0a0a2aca5ae4f614f276c9a9bd2a1e50e00537f7))
* extract admin marketplace contracts ([#2304](https://github.com/dcc-mcp/dcc-mcp-core/issues/2304)) ([a41bc23](https://github.com/dcc-mcp/dcc-mcp-core/commit/a41bc23f55aebe202177f75fc9ce76f257021960))
* extract admin memory projection ([#2285](https://github.com/dcc-mcp/dcc-mcp-core/issues/2285)) ([5905f09](https://github.com/dcc-mcp/dcc-mcp-core/commit/5905f09fa1f6ff52af24918b7c714a8bd268e134))
* extract admin recording projection ([#2289](https://github.com/dcc-mcp/dcc-mcp-core/issues/2289)) ([12fa125](https://github.com/dcc-mcp/dcc-mcp-core/commit/12fa12564940648a40179c05ecbae3a2b06b7acc))
* extract admin session projections ([#2301](https://github.com/dcc-mcp/dcc-mcp-core/issues/2301)) ([c9b821c](https://github.com/dcc-mcp/dcc-mcp-core/commit/c9b821c1e2e212a75c5cf8fd2f1ed0e0dcd13ee2))
* extract admin skill health projection ([#2294](https://github.com/dcc-mcp/dcc-mcp-core/issues/2294)) ([403497a](https://github.com/dcc-mcp/dcc-mcp-core/commit/403497a777051b9468d581feefbf33dc66b3218d))
* extract admin skill path projection ([#2286](https://github.com/dcc-mcp/dcc-mcp-core/issues/2286)) ([29c728f](https://github.com/dcc-mcp/dcc-mcp-core/commit/29c728fea19a1abbcf27994bd14898f6c5869546))
* extract admin sqlite persistence lane ([#2291](https://github.com/dcc-mcp/dcc-mcp-core/issues/2291)) ([7213264](https://github.com/dcc-mcp/dcc-mcp-core/commit/72132649de989b7bc2c46cbd3544a2bc53febe13))
* extract admin task projection ([#2282](https://github.com/dcc-mcp/dcc-mcp-core/issues/2282)) ([ab4057f](https://github.com/dcc-mcp/dcc-mcp-core/commit/ab4057fee6f2bdfddda5095eb866bd46b9b2ab0b))
* extract admin traffic projection ([0e59f60](https://github.com/dcc-mcp/dcc-mcp-core/commit/0e59f60075c83cba26d11bb283f30389ae2ab720))
* extract admin update resolution ([#2305](https://github.com/dcc-mcp/dcc-mcp-core/issues/2305)) ([246928d](https://github.com/dcc-mcp/dcc-mcp-core/commit/246928d9ce696cb12c291be8328022ec3cc62a70))
* extract admin wecom policy ([#2293](https://github.com/dcc-mcp/dcc-mcp-core/issues/2293)) ([da7298e](https://github.com/dcc-mcp/dcc-mcp-core/commit/da7298e4c019537306cd961632c74ed8d0c7e508))
* extract admin worker projection ([#2303](https://github.com/dcc-mcp/dcc-mcp-core/issues/2303)) ([5ce47fc](https://github.com/dcc-mcp/dcc-mcp-core/commit/5ce47fc63411a1b5b920a984cffb8429b0b0ae49))
* extract gateway admin analytics ([f508bbd](https://github.com/dcc-mcp/dcc-mcp-core/commit/f508bbdc204f7787aa5895d26141a8a00fe73fcf))
* extract gateway admin audit domain ([0bdd735](https://github.com/dcc-mcp/dcc-mcp-core/commit/0bdd735ae3010457ba84884958e80f080cc3c1cb))
* extract gateway admin governance ([4473f91](https://github.com/dcc-mcp/dcc-mcp-core/commit/4473f91ca5a5285ed2f22d8b884d518d0a54d00f))
* extract gateway admin issue reports ([2a73ed5](https://github.com/dcc-mcp/dcc-mcp-core/commit/2a73ed5eedf3d443f2cabda9c98b972629e0cfb7))
* extract gateway admin links ([b91b5cc](https://github.com/dcc-mcp/dcc-mcp-core/commit/b91b5cc4e0bbb4d0a459b8b23416293cea718cb7))
* extract gateway admin projections ([807739a](https://github.com/dcc-mcp/dcc-mcp-core/commit/807739a0ca12fb83b723c8456446c3ce187f3d15))
* extract gateway admin statistics ([75f9251](https://github.com/dcc-mcp/dcc-mcp-core/commit/75f9251cbae5695f722130d5fdc195d19dc0bbe3))
* extract gateway admin trace domain ([3e394c3](https://github.com/dcc-mcp/dcc-mcp-core/commit/3e394c3d8bafb9e620e8b994e3547de3fb51cf2a))
* group admin endpoint adapters ([8a93d0b](https://github.com/dcc-mcp/dcc-mcp-core/commit/8a93d0b19cbf4e04897b3c23bc42c1a40c576676))
* group admin projection adapters ([13831e8](https://github.com/dcc-mcp/dcc-mcp-core/commit/13831e89137a618f698c73134248804a506d7d3f))
* group admin workflow adapters ([e306fe1](https://github.com/dcc-mcp/dcc-mcp-core/commit/e306fe19bf5f4e50fe1fa1b7a4ba01b33d43cd4d))
* isolate admin audit sink ([d3b632d](https://github.com/dcc-mcp/dcc-mcp-core/commit/d3b632d65bf6a7b14b882254510b8492f5812e74))
* isolate admin composition root ([f0f2047](https://github.com/dcc-mcp/dcc-mcp-core/commit/f0f2047853eedd99fb4af1932e5fbc3927109577))
* isolate diagnostic runtime state ([acb28c0](https://github.com/dcc-mcp/dcc-mcp-core/commit/acb28c067ef1780ee22bc6e4adef92f08f746389))
* isolate gateway admin asset build ([63cc222](https://github.com/dcc-mcp/dcc-mcp-core/commit/63cc2226ca0db07c496069bf8749b34374515913))
* isolate gateway ingress state ([5343aa7](https://github.com/dcc-mcp/dcc-mcp-core/commit/5343aa7e5bfc89d7f85ab7149068abc444815697))
* isolate gateway resilience state ([d4b8860](https://github.com/dcc-mcp/dcc-mcp-core/commit/d4b8860672225c2c4211aaec89b129a9086ddab0))
* isolate Python runtime state ([27d4ae4](https://github.com/dcc-mcp/dcc-mcp-core/commit/27d4ae4715604f05476f5199ff503495b52d6fb7))
* make REST tool invocation async ([9467907](https://github.com/dcc-mcp/dcc-mcp-core/commit/946790729a5d28e47907b4ac5969a5b74ae385f1))
* move admin stats adapter to infra ([6d9b2fe](https://github.com/dcc-mcp/dcc-mcp-core/commit/6d9b2fe91b29dc12136ce218af09dbbfa3e588b2))
* move capability builder to core ([1f85300](https://github.com/dcc-mcp/dcc-mcp-core/commit/1f85300b55c904afa77ee65dc72e0bce6ee5d1ac))
* move capability index state to core ([1f2d507](https://github.com/dcc-mcp/dcc-mcp-core/commit/1f2d507171df19e8faccac711b4091f7d6a8bb83))
* move capability refresh logic to core ([72b7bd8](https://github.com/dcc-mcp/dcc-mcp-core/commit/72b7bd88a78f5c12c405aed5635b13a3d2f27cd6))
* move instance status policy to models ([fdef4ea](https://github.com/dcc-mcp/dcc-mcp-core/commit/fdef4ea9ae73d45a88c9e1d45c0eb6b624d9f5ea))
* move registry I/O off async runtime ([b70d2bf](https://github.com/dcc-mcp/dcc-mcp-core/commit/b70d2bf0f216bf5b95ab66f540e882b3736c7ca3))
* move wire bindings out of host ([2d8acb9](https://github.com/dcc-mcp/dcc-mcp-core/commit/2d8acb9b7cd6af33f0d24f3265afce8fb793da73))
* remove admin compatibility shims ([6a237fc](https://github.com/dcc-mcp/dcc-mcp-core/commit/6a237fc5efbfa2775d9efe5335e9f344ea7b0c21))
* share main-thread queue statistics ([40821ef](https://github.com/dcc-mcp/dcc-mcp-core/commit/40821ef6bb8fff849f7dd6f7f598a41acfa1bb7f))
* share tunnel frame transport ([828e9b6](https://github.com/dcc-mcp/dcc-mcp-core/commit/828e9b6a9b316a8bcb1a882f9d188c5a9f1694eb))
* unify HTTP server feature flags ([7db5168](https://github.com/dcc-mcp/dcc-mcp-core/commit/7db51684c375240d4588bc23e514146847fb54fe))
* unify Python exception hierarchy ([c5b571e](https://github.com/dcc-mcp/dcc-mcp-core/commit/c5b571e4719fcec77da3281d34ff7196ee811f91))
* unify search scoring ([b5e3d76](https://github.com/dcc-mcp/dcc-mcp-core/commit/b5e3d76f3f925125285ae5770bb798152454277e))


### Documentation

* **build:** correct feature comments to reflect actual default wheel footprint ([20ba5dc](https://github.com/dcc-mcp/dcc-mcp-core/commit/20ba5dc5397c5d8e16dcba4740d08d629d8c7411))

## [0.20.8](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.7...v0.20.8) (2026-08-18)


### Features

* **release:** add auditable PyPI cleanup planner ([#2179](https://github.com/dcc-mcp/dcc-mcp-core/issues/2179)) ([164337c](https://github.com/dcc-mcp/dcc-mcp-core/commit/164337cfee00122fcaaf549243575fd60fdd19c8))


### Bug Fixes

* **ci:** gate PyPI publish on project size budget preflight ([#2174](https://github.com/dcc-mcp/dcc-mcp-core/issues/2174)) ([10f377d](https://github.com/dcc-mcp/dcc-mcp-core/commit/10f377db26418f53b8d276f9b4c1443c4c719731))


### Documentation

* **catalog:** refresh ComfyUI TouchDesigner and Shogun ([#2173](https://github.com/dcc-mcp/dcc-mcp-core/issues/2173)) ([332274d](https://github.com/dcc-mcp/dcc-mcp-core/commit/332274db71c43434094e7f24281cc3852a253db4))

## [0.20.7](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.6...v0.20.7) (2026-08-16)


### Documentation

* register dcc-mcp-office + dcc-mcp-PowerPoint in ecosystem catalog ([#2175](https://github.com/dcc-mcp/dcc-mcp-core/issues/2175)) ([096b1f4](https://github.com/dcc-mcp/dcc-mcp-core/commit/096b1f4efb527d334bd757dd478a71c8bf99a349))

## [0.20.6](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.5...v0.20.6) (2026-08-13)


### Features

* add content-addressed asset sync ([39712bc](https://github.com/dcc-mcp/dcc-mcp-core/commit/39712bc28896c8ac66a49bf183c6e502f0967396))
* **skills:** add fail-closed dcc-cua router ([#2166](https://github.com/dcc-mcp/dcc-mcp-core/issues/2166)) ([1e3d67a](https://github.com/dcc-mcp/dcc-mcp-core/commit/1e3d67a7d52afb6b16ff23db405d85425c6daf7b))


### Bug Fixes

* **cua:** accept standalone binary output path ([#2170](https://github.com/dcc-mcp/dcc-mcp-core/issues/2170)) ([58689c2](https://github.com/dcc-mcp/dcc-mcp-core/commit/58689c272925cb3e6dd7e3f97e06348fc3941a45))
* **cua:** route restore through exact target operation ([#2171](https://github.com/dcc-mcp/dcc-mcp-core/issues/2171)) ([8ffd481](https://github.com/dcc-mcp/dcc-mcp-core/commit/8ffd4817b080ae2b0de1d2f54da366d7773cf531))
* **skills:** preserve attached Python for subprocess scripts ([#2169](https://github.com/dcc-mcp/dcc-mcp-core/issues/2169)) ([575b9fb](https://github.com/dcc-mcp/dcc-mcp-core/commit/575b9fbdcf44752217fca4705d3e938fab7f819d))


### Documentation

* **catalog:** refresh recent adapter releases ([#2167](https://github.com/dcc-mcp/dcc-mcp-core/issues/2167)) ([6459221](https://github.com/dcc-mcp/dcc-mcp-core/commit/645922134cab758ae3984fa586ed35544233b6bd))

## [0.20.5](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.4...v0.20.5) (2026-08-12)


### Features

* install CUA profiles from marketplace ([#2160](https://github.com/dcc-mcp/dcc-mcp-core/issues/2160)) ([ba59a8c](https://github.com/dcc-mcp/dcc-mcp-core/commit/ba59a8c8aca7011e5cf0beae87fd34f239360b95))


### Bug Fixes

* **marketplace:** fetch GitHub archives from codeload ([#2162](https://github.com/dcc-mcp/dcc-mcp-core/issues/2162)) ([bb42569](https://github.com/dcc-mcp/dcc-mcp-core/commit/bb425696d64b6fa12375528d6ed699b8d4e0a318))

## [0.20.4](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.3...v0.20.4) (2026-08-12)


### Features

* install verified dcc-cua component ([#2157](https://github.com/dcc-mcp/dcc-mcp-core/issues/2157)) ([98f0e3c](https://github.com/dcc-mcp/dcc-mcp-core/commit/98f0e3c8c547305b78bb91bc91cdd651f9bdc022))
* support host-neutral marketplace skills ([32f0b79](https://github.com/dcc-mcp/dcc-mcp-core/commit/32f0b79e09175175166b47b51db0c46cc0c5ca74))

## [0.20.3](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.2...v0.20.3) (2026-08-12)


### Features

* catalog new production adapters ([#2155](https://github.com/dcc-mcp/dcc-mcp-core/issues/2155)) ([f939ac8](https://github.com/dcc-mcp/dcc-mcp-core/commit/f939ac8af5ad5ba6158c72d4f12ccea86f697131))

## [0.20.2](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.1...v0.20.2) (2026-08-12)


### Bug Fixes

* keep local CLI catalog state coherent ([e96ca0e](https://github.com/dcc-mcp/dcc-mcp-core/commit/e96ca0ea095480436523a6303ce7afdba77f48d7))
* refresh bundled adapter catalog ([bb777c7](https://github.com/dcc-mcp/dcc-mcp-core/commit/bb777c7d81e0d9d3f8656fec812529a80acdc4bf))

## [0.20.1](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.20.0...v0.20.1) (2026-08-12)


### Bug Fixes

* enforce current dcc-cua scope metadata ([#2145](https://github.com/dcc-mcp/dcc-mcp-core/issues/2145)) ([594477d](https://github.com/dcc-mcp/dcc-mcp-core/commit/594477d268224663ea64b18b6674939724c13593))


### Documentation

* align UI Control migration guidance ([#2144](https://github.com/dcc-mcp/dcc-mcp-core/issues/2144)) ([208ba07](https://github.com/dcc-mcp/dcc-mcp-core/commit/208ba072656f4910c1cf79dde899ed34191d5f3d))

## [0.20.0](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.94...v0.20.0) (2026-08-11)


### ⚠ BREAKING CHANGES

* Native UI Control now requires dcc-cua 0.4.0 or newer. Raw input is enabled by default inside the exact bound PID/HWND scope and can be disabled with DCC_MCP_CUA_ALLOW_RAW_INPUT=false. The embedded UI Control Host, Computer Use crates, GDI PrintWindow capture backend, HwndPrintWindow enum, legacy recording calls, and Core-owned capture worker are removed.

### Features

* migrate UI Control to dcc-cua 0.4.0 ([810aafd](https://github.com/dcc-mcp/dcc-mcp-core/commit/810aafdb0abf037b8fd0638401e3345e895b208f))

## [0.19.94](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.93...v0.19.94) (2026-08-11)


### Features

* catalog production Adobe adapters ([#2137](https://github.com/dcc-mcp/dcc-mcp-core/issues/2137)) ([c739e91](https://github.com/dcc-mcp/dcc-mcp-core/commit/c739e91772ebf46da08ee6ee67b4c3215ec1d0ed))


### Bug Fixes

* avoid blocking on hung DCC windows ([#2139](https://github.com/dcc-mcp/dcc-mcp-core/issues/2139)) ([5b8a3fc](https://github.com/dcc-mcp/dcc-mcp-core/commit/5b8a3fc19f7422fb11dc9e92e9c4a34414c2f90e))
* fall back when PrintWindow hangs ([#2141](https://github.com/dcc-mcp/dcc-mcp-core/issues/2141)) ([4d46b58](https://github.com/dcc-mcp/dcc-mcp-core/commit/4d46b585c04337e14d871ef72894c579ae902bbd))
* preserve screenshots when UIA stalls ([#2142](https://github.com/dcc-mcp/dcc-mcp-core/issues/2142)) ([8848ebb](https://github.com/dcc-mcp/dcc-mcp-core/commit/8848ebbeab4fff3ec9feb26adee3f556f35646eb))

## [0.19.93](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.92...v0.19.93) (2026-08-10)


### Features

* catalog new production adapters ([#2135](https://github.com/dcc-mcp/dcc-mcp-core/issues/2135)) ([573e60e](https://github.com/dcc-mcp/dcc-mcp-core/commit/573e60e6ce9c0e07963058143d592e29c665f7f9))

## [0.19.92](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.91...v0.19.92) (2026-08-07)


### Features

* add spatial interchange skill ([68803b7](https://github.com/dcc-mcp/dcc-mcp-core/commit/68803b7942c55ddcc0e1da3cc5af03d31f6b9dad))
* support agent plugin marketplace packages ([dfcec56](https://github.com/dcc-mcp/dcc-mcp-core/commit/dfcec56b0a597d176af512f70daa9fe8a279115d))


### Bug Fixes

* keep dcc-mcp skill within size limit ([973295f](https://github.com/dcc-mcp/dcc-mcp-core/commit/973295fefb0ddff29a742e1ce9fc2b9ead70d55f))
* recover interrupted gateway recordings ([1c5742a](https://github.com/dcc-mcp/dcc-mcp-core/commit/1c5742a4d00d21c67b5c1fa0adceeaed05a8cac6))

## [0.19.91](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.90...v0.19.91) (2026-08-04)


### Features

* improve UI control and skill lifecycle ([0ef63b3](https://github.com/dcc-mcp/dcc-mcp-core/commit/0ef63b35e79a67a704eed6333c1e650cda077ab6))


### Bug Fixes

* honor UI Control task preapproval ([8a54d61](https://github.com/dcc-mcp/dcc-mcp-core/commit/8a54d61d24605c627aab76aaf214aef870402a2e))
* keep CLI presentation files within size limits ([be0d6bb](https://github.com/dcc-mcp/dcc-mcp-core/commit/be0d6bbe1b5aa3b34797d7f755f57d2e1da89d63))
* keep DCC skill guide within size limit ([d4896e1](https://github.com/dcc-mcp/dcc-mcp-core/commit/d4896e10ae68f903efcf3a379ae4d403ea6aace7))
* satisfy clippy install verification ([196b151](https://github.com/dcc-mcp/dcc-mcp-core/commit/196b1518024f365da87928ae3bbb0b1a1602ed73))

## [0.19.90](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.89...v0.19.90) (2026-07-31)


### Performance Improvements

* reuse UIA worker per control session ([3be8de6](https://github.com/dcc-mcp/dcc-mcp-core/commit/3be8de65b08162f57411028907cc00f898df7cd9))

## [0.19.89](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.88...v0.19.89) (2026-07-31)


### Bug Fixes

* harden gateway recovery and binding ([152a94e](https://github.com/dcc-mcp/dcc-mcp-core/commit/152a94ee46cfdd55ae0e55a8b5a74bbe1052d54d))

## [0.19.88](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.87...v0.19.88) (2026-07-30)


### Features

* add marketplace install reload option ([08c7aa0](https://github.com/dcc-mcp/dcc-mcp-core/commit/08c7aa009fec8e477bb6dc7a37e5918e7e4c2970))
* add token-efficient CLI TOON output ([9bc3b0d](https://github.com/dcc-mcp/dcc-mcp-core/commit/9bc3b0de47ea2de34b1873b3d549907dcd342545))
* capture DCC host errors ([5ac9465](https://github.com/dcc-mcp/dcc-mcp-core/commit/5ac9465224a53073cd5b9f723ba6ff5ce51d0327))
* refresh live DCC instance context ([ccb7fd0](https://github.com/dcc-mcp/dcc-mcp-core/commit/ccb7fd0c40391d1974dc1bcbb6979be67924948f))


### Bug Fixes

* improve cross-DCC skill dispatch and job progress ([1b735d4](https://github.com/dcc-mcp/dcc-mcp-core/commit/1b735d40acbf971fb6485d3f0785477867931626))
* report gateway skill adoption accurately ([ca07208](https://github.com/dcc-mcp/dcc-mcp-core/commit/ca07208dba00161b857e21864253b681f180c50a))


### Documentation

* add an open container MCP lab ([1d99cac](https://github.com/dcc-mcp/dcc-mcp-core/commit/1d99cac35af41dfe4be86a59d545bff07ac7832b))
* support private standalone MCP services ([58c1814](https://github.com/dcc-mcp/dcc-mcp-core/commit/58c1814d5bf862eb977af7c91dbd645f0cdb2f6d))

## [0.19.87](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.86...v0.19.87) (2026-07-29)


### Features

* add Marmoset adapter catalog entry ([#2112](https://github.com/dcc-mcp/dcc-mcp-core/issues/2112)) ([f3c4f5f](https://github.com/dcc-mcp/dcc-mcp-core/commit/f3c4f5fef6492292ab3bed33f0a985478d934a33))


### Bug Fixes

* **cli:** route local discovery through discovery MCP URL ([58a4021](https://github.com/dcc-mcp/dcc-mcp-core/commit/58a40217f1e6c7802b06f94e5ced70fd21a2bf2d))
* **runtime:** preserve DCC discovery and capture fidelity ([#2114](https://github.com/dcc-mcp/dcc-mcp-core/issues/2114)) ([4489f0f](https://github.com/dcc-mcp/dcc-mcp-core/commit/4489f0f8b334990c0cbc298dcf0fa57bcdf47148))


### Documentation

* link unified website ([a4365a0](https://github.com/dcc-mcp/dcc-mcp-core/commit/a4365a06d8e00f8afa6cfe80b661ed8e2cd02746))
* publish agent indexes ([#2108](https://github.com/dcc-mcp/dcc-mcp-core/issues/2108)) ([39f4ae9](https://github.com/dcc-mcp/dcc-mcp-core/commit/39f4ae9b0b934fa774d5a2ca940468577f282a61))

## [0.19.86](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.85...v0.19.86) (2026-07-28)


### Documentation

* improve agent onboarding and recovery ([#2106](https://github.com/dcc-mcp/dcc-mcp-core/issues/2106)) ([c685e52](https://github.com/dcc-mcp/dcc-mcp-core/commit/c685e521a2bd9f08832344d1d97507444b31eb19))

## [0.19.85](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.84...v0.19.85) (2026-07-28)


### Bug Fixes

* label generic UI Control targets ([24ebc75](https://github.com/dcc-mcp/dcc-mcp-core/commit/24ebc75ac8e4144726d5a1ee26b471cdebe2e1db))
* reap idle UI Control sessions ([ac71a58](https://github.com/dcc-mcp/dcc-mcp-core/commit/ac71a58b17860befb8d1619170794da979e62727))

## [0.19.84](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.83...v0.19.84) (2026-07-28)


### Features

* unify agent observability workflows ([61ed56a](https://github.com/dcc-mcp/dcc-mcp-core/commit/61ed56af368a29e259bec29d4f99b381e8d2d96a))


### Performance Improvements

* add discovery benchmark trends ([91d2dfc](https://github.com/dcc-mcp/dcc-mcp-core/commit/91d2dfc7fc14a7e3658bbe1629bddeb22d223169))
* add opt-in Tracy discovery profiling ([3ec686b](https://github.com/dcc-mcp/dcc-mcp-core/commit/3ec686be595d21594ed1fb81d3b5dde405f37ab8))

## [0.19.83](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.82...v0.19.83) (2026-07-27)


### Bug Fixes

* **catalog:** report current Unity adapter version ([#2095](https://github.com/dcc-mcp/dcc-mcp-core/issues/2095)) ([75f2a3f](https://github.com/dcc-mcp/dcc-mcp-core/commit/75f2a3f0baa595c8886a88fdbba878f271f28a4f))
* **cli:** allow confirmed non-interactive installs ([#2093](https://github.com/dcc-mcp/dcc-mcp-core/issues/2093)) ([6ca63db](https://github.com/dcc-mcp/dcc-mcp-core/commit/6ca63dbcd2f482ea749f1d70ce5f9f6649cdbb0f))
* **cli:** pin requested adapter versions ([#2094](https://github.com/dcc-mcp/dcc-mcp-core/issues/2094)) ([dd6c0f7](https://github.com/dcc-mcp/dcc-mcp-core/commit/dd6c0f7b8812928ffd1924e795d94ee55888487f))


### Performance Improvements

* streamline capability discovery ([6caee25](https://github.com/dcc-mcp/dcc-mcp-core/commit/6caee252760be77ce1e3a484590b468d5e217193))

## [0.19.82](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.81...v0.19.82) (2026-07-26)


### Bug Fixes

* **cli:** upgrade installed pip adapters ([#2091](https://github.com/dcc-mcp/dcc-mcp-core/issues/2091)) ([0a37047](https://github.com/dcc-mcp/dcc-mcp-core/commit/0a3704754e8c4276ffda75dec54ebbe35e8c088b))

## [0.19.81](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.80...v0.19.81) (2026-07-26)


### Bug Fixes

* **skills:** filter reserved metadata from subprocess scripts ([#2089](https://github.com/dcc-mcp/dcc-mcp-core/issues/2089)) ([b6abf85](https://github.com/dcc-mcp/dcc-mcp-core/commit/b6abf851331af6e368071e9c42b5b1fa142082ac))

## [0.19.80](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.79...v0.19.80) (2026-07-26)


### Features

* package UI Control Host as zip ([5c9e65b](https://github.com/dcc-mcp/dcc-mcp-core/commit/5c9e65b4a1e0ac71de2b5988461439cec2585f37))


### Bug Fixes

* gate Windows capture mapping by target ([d0146c7](https://github.com/dcc-mcp/dcc-mcp-core/commit/d0146c7a2a35a2e77af348ddfa53c22a0405ef14))
* harden Windows capture diagnostics ([35325cf](https://github.com/dcc-mcp/dcc-mcp-core/commit/35325cf8b6e52c1204eb8b1dd1a7b054a8820975))

## [0.19.79](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.78...v0.19.79) (2026-07-26)


### Bug Fixes

* expose registered server instance id ([#2082](https://github.com/dcc-mcp/dcc-mcp-core/issues/2082)) ([142747f](https://github.com/dcc-mcp/dcc-mcp-core/commit/142747fbe4861b46d8b76a2e4cd30ce7339c076a))
* fail closed on incomplete task workflows ([#2080](https://github.com/dcc-mcp/dcc-mcp-core/issues/2080)) ([173e357](https://github.com/dcc-mcp/dcc-mcp-core/commit/173e35701587399bd04a3a9f81b461f51734fe21))
* **gateway:** keep job polling available during reload ([#2084](https://github.com/dcc-mcp/dcc-mcp-core/issues/2084)) ([1578481](https://github.com/dcc-mcp/dcc-mcp-core/commit/15784818bef74fcdb147f712cdc33e06bdf5007c))
* **server:** publish pid file after cleanup watcher ([#2086](https://github.com/dcc-mcp/dcc-mcp-core/issues/2086)) ([d2ef1db](https://github.com/dcc-mcp/dcc-mcp-core/commit/d2ef1dba9a29ff7433941f4f6d5c57bd690b0aa0))

## [0.19.78](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.77...v0.19.78) (2026-07-26)


### Features

* ADR-018 unified instance status vocabulary (PIP-2895) ([11468f6](https://github.com/dcc-mcp/dcc-mcp-core/commit/11468f6da5b9845f477f01c23b819f0ada2bc607))
* ADR-018 unified instance status vocabulary (PIP-2895) ([dc44db7](https://github.com/dcc-mcp/dcc-mcp-core/commit/dc44db7cc71424359dc2ba3cf9a0000e8490eb3d))
* **cli:** wait for asynchronous job completion ([#2079](https://github.com/dcc-mcp/dcc-mcp-core/issues/2079)) ([390187f](https://github.com/dcc-mcp/dcc-mcp-core/commit/390187f9e51e19128c7ec74d05f06bdd4a6f894b))
* **gateway:** add instance_status to compact_instance_json (ADR-018 Phase 2) ([1258574](https://github.com/dcc-mcp/dcc-mcp-core/commit/1258574793104b73d35b00c28d54be127d6430a8))
* **skills:** add task-oriented domain skills (verify/debug/build/ui/asset) ([#2076](https://github.com/dcc-mcp/dcc-mcp-core/issues/2076)) ([7f13075](https://github.com/dcc-mcp/dcc-mcp-core/commit/7f1307562c51ac06774b3c818a812d500be611f3))


### Bug Fixes

* align ADR-018 actionability messages with E2E test contract ([7bb9254](https://github.com/dcc-mcp/dcc-mcp-core/commit/7bb9254ec2a756fd9537117fac5dd60ecdf90d44))
* **cli:** preserve backward compat for direct MCP dispatch readiness ([d81fcf6](https://github.com/dcc-mcp/dcc-mcp-core/commit/d81fcf6de20efa09eaaa67ca2cfbdb1474533182))
* **cli:** replace removed DISPATCH_STATUS_READY with DispatchStatus::Ready in tests ([5ecad5c](https://github.com/dcc-mcp/dcc-mcp-core/commit/5ecad5c5b7632084e98ae02c45ce84a8ebeb9dcf))
* **cli:** update e2e test assertions for ADR-018 instance status vocabulary ([ce3946c](https://github.com/dcc-mcp/dcc-mcp-core/commit/ce3946c514853038456e3a7d8f0f9860352bb21e))
* regenerate _core.pyi stub after ADR-018 transport type changes ([26c742e](https://github.com/dcc-mcp/dcc-mcp-core/commit/26c742ef990183c6d0e979d68373db53c058db05))
* resolve CI failures — DISPATCH_STATUS_READY compile error and stub drift ([534ea4d](https://github.com/dcc-mcp/dcc-mcp-core/commit/534ea4d12267f0fc977c5499bf8af37979f73a48))
* restore Unknown dispatch_status fallback for non-sidecar direct control (ADR-018) ([8255d05](https://github.com/dcc-mcp/dcc-mcp-core/commit/8255d05ac044a3578cb4466222e0544086da9b07))


### Documentation

* **adr:** add ADR-018 instance status vocabulary unification ([a0cb4b5](https://github.com/dcc-mcp/dcc-mcp-core/commit/a0cb4b5145fbeb44dc61aae1a5d89f830cd9d5fc))

## [0.19.77](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.76...v0.19.77) (2026-07-25)


### Bug Fixes

* **capture:** avoid redundant recording encodes ([#2072](https://github.com/dcc-mcp/dcc-mcp-core/issues/2072)) ([4add917](https://github.com/dcc-mcp/dcc-mcp-core/commit/4add91773a60fdc6c64c146f70017d6364e408f3))
* **ui-control:** allow exact Unity pane navigation ([a3d31a7](https://github.com/dcc-mcp/dcc-mcp-core/commit/a3d31a727d33dc5efdc7d99fb50bb58d092f7149))
* **ui-control:** allow explicit resume after escape ([#2070](https://github.com/dcc-mcp/dcc-mcp-core/issues/2070)) ([f0cae9d](https://github.com/dcc-mcp/dcc-mcp-core/commit/f0cae9d7026cfd2fbf4e0627c5d62878845c1d1b))

## [0.19.76](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.75...v0.19.76) (2026-07-25)


### Features

* **cli:** implement ADR 018 P0 CLI output contract (PIP-2894) ([285428a](https://github.com/dcc-mcp/dcc-mcp-core/commit/285428a7dfa63303d8f3e6076e5a5fdf3d6413b5))


### Bug Fixes

* **state:** align UIA and scene nodes by identity ([#2066](https://github.com/dcc-mcp/dcc-mcp-core/issues/2066)) ([3d09bf1](https://github.com/dcc-mcp/dcc-mcp-core/commit/3d09bf15dd57b631ab8a2d480de01b696bda62aa))
* **ui-control:** acknowledge barrier before cosmetic refresh ([#2060](https://github.com/dcc-mcp/dcc-mcp-core/issues/2060)) ([16dc55b](https://github.com/dcc-mcp/dcc-mcp-core/commit/16dc55ba7cd8c3c452b3d572c4aeaf2e5bdb4a9d))


### Documentation

* add app-ui-workflows.md entry-point survey (PIP-2910) ([8cb96f3](https://github.com/dcc-mcp/dcc-mcp-core/commit/8cb96f300cb8ad148320936533ef2bb87359fc06))
* highlight skill-driven ecosystem ([#2065](https://github.com/dcc-mcp/dcc-mcp-core/issues/2065)) ([90b8ea4](https://github.com/dcc-mcp/dcc-mcp-core/commit/90b8ea4607d1d1082e8248cd60103f3f0567c1fe))

## [0.19.75](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.74...v0.19.75) (2026-07-24)


### Bug Fixes

* **gateway:** accept params alias in REST calls ([#2058](https://github.com/dcc-mcp/dcc-mcp-core/issues/2058)) ([f5f92fa](https://github.com/dcc-mcp/dcc-mcp-core/commit/f5f92fac88a0fe70903acd3e2850a3511e7522b8))

## [0.19.74](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.73...v0.19.74) (2026-07-24)


### Features

* expand UI Control input, feedback, and state tracing ([#2055](https://github.com/dcc-mcp/dcc-mcp-core/issues/2055)) ([f0a2aec](https://github.com/dcc-mcp/dcc-mcp-core/commit/f0a2aec097d829d338dae3ff6877418a6c0d6850))


### Bug Fixes

* cap capability manifest records and skill stub budgets ([#2053](https://github.com/dcc-mcp/dcc-mcp-core/issues/2053)) ([b1864d3](https://github.com/dcc-mcp/dcc-mcp-core/commit/b1864d3c2c8c93b47d2a7c2fb4273bde201e35cf))

## [0.19.73](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.72...v0.19.73) (2026-07-24)


### Features

* add dcc_diagnostics__get_instance_info builtin tool ([92330f0](https://github.com/dcc-mcp/dcc-mcp-core/commit/92330f0ccefb7ce5fd1901eab2a8cd1bd15e6920))
* **ui-control:** add desktop automation test harness ([685316f](https://github.com/dcc-mcp/dcc-mcp-core/commit/685316f96ed107c119e5c08a085ebb59e80bc333))


### Bug Fixes

* **lint:** apply ruff check --fix and ruff format to _scenario.py ([724f3cc](https://github.com/dcc-mcp/dcc-mcp-core/commit/724f3ccd53a6fb05cdcd6e628d7bdc64dba4ae74))
* **lint:** apply ruff check --fix and ruff format to test_ui_control_desktop_automation ([f42959e](https://github.com/dcc-mcp/dcc-mcp-core/commit/f42959e849f6eb2b49035f3d0ff33c4d4d920f17))
* resolve ruff lint errors in dcc_server.py (SIM105 + D417) ([34d5c8c](https://github.com/dcc-mcp/dcc-mcp-core/commit/34d5c8c2bc19bf595c5241abae991438eb250eed))


### Documentation

* explain production framework positioning ([3a89341](https://github.com/dcc-mcp/dcc-mcp-core/commit/3a8934186fcb80f1ce7498c791a4d6ec78f5f934))

## [0.19.72](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.71...v0.19.72) (2026-07-23)


### Bug Fixes

* ruff lint + format — RUF036, RUF063 suppression, and SKILL.md formatting ([#2046](https://github.com/dcc-mcp/dcc-mcp-core/issues/2046)) ([c79db80](https://github.com/dcc-mcp/dcc-mcp-core/commit/c79db805941cd170e2242f8cce59dfe152af2b0e))
* simplify ClawHub publish conditions to use inputs.publish ([#2040](https://github.com/dcc-mcp/dcc-mcp-core/issues/2040)) ([d537dfd](https://github.com/dcc-mcp/dcc-mcp-core/commit/d537dfda544ba2874d05932b2c00d86d3aa3dd45))
* **ui-control:** fall back when host env is blank ([#2048](https://github.com/dcc-mcp/dcc-mcp-core/issues/2048)) ([d0267de](https://github.com/dcc-mcp/dcc-mcp-core/commit/d0267deee685b6190dab0a5ada6245da28a56d85))

## [0.19.71](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.70...v0.19.71) (2026-07-23)


### Features

* add UI Control capture provenance ([d8a6611](https://github.com/dcc-mcp/dcc-mcp-core/commit/d8a661177dbc8921d9d043bef57d014c38457222))


### Documentation

* explain UI Control evidence workflow ([2907383](https://github.com/dcc-mcp/dcc-mcp-core/commit/29073839981fa548a5e95e89478409eea94a7e5e))

## [0.19.70](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.69...v0.19.70) (2026-07-23)


### Features

* Add recoverable DCC job strategies ([#2036](https://github.com/dcc-mcp/dcc-mcp-core/issues/2036)) ([9955608](https://github.com/dcc-mcp/dcc-mcp-core/commit/9955608cf4e2cb91a840ad7e9873343409d4b341))


### Bug Fixes

* keep ClawHub release manifest valid ([bedd354](https://github.com/dcc-mcp/dcc-mcp-core/commit/bedd354f36cbeca69f8a90e2ff044d3220e30d6f))

## [0.19.69](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.68...v0.19.69) (2026-07-23)


### Features

* add live instance context ([0673fe5](https://github.com/dcc-mcp/dcc-mcp-core/commit/0673fe5ddba99f4a4a651f95edc4b0e00d497ac0))
* chunked main-affinity execution for cancellable DCC jobs ([#2035](https://github.com/dcc-mcp/dcc-mcp-core/issues/2035)) ([3d3b5fa](https://github.com/dcc-mcp/dcc-mcp-core/commit/3d3b5fad3f7e9275fbff1188c33aaff601bde792))

## [0.19.68](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.67...v0.19.68) (2026-07-23)


### Features

* add safe record and replay workflows ([#2027](https://github.com/dcc-mcp/dcc-mcp-core/issues/2027)) ([c91ab36](https://github.com/dcc-mcp/dcc-mcp-core/commit/c91ab366890435c358b0bac54d67e031b93475f6))
* **computer-use:** add session color coding, last-action dot, and scope animation ([f338fcb](https://github.com/dcc-mcp/dcc-mcp-core/commit/f338fcbc7757a9d26bfee05380579207b138a7e3))


### Bug Fixes

* keep dcc mcp skill within budget ([#2029](https://github.com/dcc-mcp/dcc-mcp-core/issues/2029)) ([e38e8e9](https://github.com/dcc-mcp/dcc-mcp-core/commit/e38e8e97b1dd995e6b4b9196f303f668d6816634))
* make EventBus::subscribe_event and unsubscribe_event always available ([0cf5640](https://github.com/dcc-mcp/dcc-mcp-core/commit/0cf5640d339c8a514048b91a546fb758af65060e))
* own Windows DCC process trees ([863583e](https://github.com/dcc-mcp/dcc-mcp-core/commit/863583ea49126296b77bce719c1ba0e8b687d6a9))

## [0.19.67](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.66...v0.19.67) (2026-07-22)


### Bug Fixes

* ignore superseded release guard runs ([#2024](https://github.com/dcc-mcp/dcc-mcp-core/issues/2024)) ([5746f6d](https://github.com/dcc-mcp/dcc-mcp-core/commit/5746f6d132bc419bc3c9848280a7fb2d6593d74d))

## [0.19.66](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.65...v0.19.66) (2026-07-22)


### Bug Fixes

* route async job polling through gateway ([#2022](https://github.com/dcc-mcp/dcc-mcp-core/issues/2022)) ([c422a40](https://github.com/dcc-mcp/dcc-mcp-core/commit/c422a40914daf46fd8c8a87df163927bbbe6c30e))

## [0.19.65](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.64...v0.19.65) (2026-07-22)


### Features

* add attributable gateway control route ([#2015](https://github.com/dcc-mcp/dcc-mcp-core/issues/2015)) ([d0a9a1c](https://github.com/dcc-mcp/dcc-mcp-core/commit/d0a9a1cbbe001941301e29e73e748a9632653c8b))
* **ui-control:** add exact-version host delivery and game navigation ([#2018](https://github.com/dcc-mcp/dcc-mcp-core/issues/2018)) ([a8df43a](https://github.com/dcc-mcp/dcc-mcp-core/commit/a8df43aef1a5f04456dc502766af0d8304e87aa2))
* **ui-control:** add exact-window recording and scoped sessions ([#2017](https://github.com/dcc-mcp/dcc-mcp-core/issues/2017)) ([4f460d7](https://github.com/dcc-mcp/dcc-mcp-core/commit/4f460d7fde4d12963749355b7d44ef5819f65eb5))


### Bug Fixes

* verify cli release installs ([412a7fb](https://github.com/dcc-mcp/dcc-mcp-core/commit/412a7fbf778b85713db80bd98ef6b8b3294595b4))

## [0.19.64](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.63...v0.19.64) (2026-07-21)


### Features

* unify skill discovery and instance lifecycle ([640ed10](https://github.com/dcc-mcp/dcc-mcp-core/commit/640ed10295cd7ae0100c92a32841c2cf408902da))


### Bug Fixes

* decouple ClawHub Skill releases ([498f623](https://github.com/dcc-mcp/dcc-mcp-core/commit/498f623c1b4291b16124247894781e718fe18dc3))
* keep skill search compatible with released CLI ([62a2768](https://github.com/dcc-mcp/dcc-mcp-core/commit/62a27685be95fd2bf1674efbc66ba838d8588de5))
* preserve shell hook line endings ([1dc533b](https://github.com/dcc-mcp/dcc-mcp-core/commit/1dc533bfb6aa15164031b8f334a36927d5da358e))
* refresh generated Python stubs ([94c9fc2](https://github.com/dcc-mcp/dcc-mcp-core/commit/94c9fc24636fd3096e924652559bcbc38b3bbe59))
* **ui-control:** preserve stateful Windows sessions and bound target lifecycle ([#2011](https://github.com/dcc-mcp/dcc-mcp-core/issues/2011)) ([309451f](https://github.com/dcc-mcp/dcc-mcp-core/commit/309451f19e26121bf8d8771088319aaf1df1a296))
* verify pending ClawHub releases ([a1a8957](https://github.com/dcc-mcp/dcc-mcp-core/commit/a1a89576fa61380b9d370909950cb3541b7c6c50))


### Code Refactoring

* isolate registry liveness checks ([789904f](https://github.com/dcc-mcp/dcc-mcp-core/commit/789904fc3d49be530ae8137e943c7f95ecccb42d))

## [0.19.63](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.62...v0.19.63) (2026-07-21)


### Features

* add ChunkedRunner for main-affinity bounded-step execution ([#1997](https://github.com/dcc-mcp/dcc-mcp-core/issues/1997)) ([e85606f](https://github.com/dcc-mcp/dcc-mcp-core/commit/e85606f122d87947e72482d193f5429e9e459c16))
* add Unity adapter to public catalog ([#2004](https://github.com/dcc-mcp/dcc-mcp-core/issues/2004)) ([b743c62](https://github.com/dcc-mcp/dcc-mcp-core/commit/b743c623b0ab629b12b606aa1080f3d98cc04ff2))
* **docs:** add DCC UI Control section to README, enhance SKILL.md triggers ([2a2954f](https://github.com/dcc-mcp/dcc-mcp-core/commit/2a2954f31a09dc7e0e6b74d5c3881c705119f148))
* **docs:** replace UI Control screenshots with real PNG images ([2503639](https://github.com/dcc-mcp/dcc-mcp-core/commit/250363944fe644b1cce6ea99bddb6180a2019b93))
* expand and unify UI Control ([#1995](https://github.com/dcc-mcp/dcc-mcp-core/issues/1995)) ([29e1b91](https://github.com/dcc-mcp/dcc-mcp-core/commit/29e1b91a37eb77dc0fe4ad4c1e37b20dc0b18b85))
* improve UI control cancellation and output ([e7947dd](https://github.com/dcc-mcp/dcc-mcp-core/commit/e7947dd0265d94cf62332a21b6f6cfc13ae34cca))
* make UI control startup notice-only ([6427cc9](https://github.com/dcc-mcp/dcc-mcp-core/commit/6427cc9c3813bcc1a0a642ea205f4e01f0533e5f))


### Bug Fixes

* **cli:** extract lint module to pass file size gate (1534→1424 lines) ([#1993](https://github.com/dcc-mcp/dcc-mcp-core/issues/1993)) ([49ff096](https://github.com/dcc-mcp/dcc-mcp-core/commit/49ff096470c5cd95bc191212942d76b7e603fa41))
* unify async job cancellation across DCC handlers ([#2005](https://github.com/dcc-mcp/dcc-mcp-core/issues/2005)) ([8fa4705](https://github.com/dcc-mcp/dcc-mcp-core/commit/8fa4705381afde7ce2796d7469165008a3c43389))


### Code Refactoring

* satisfy UI control CI gates ([7167eaa](https://github.com/dcc-mcp/dcc-mcp-core/commit/7167eaa0deb68cf302b20a623ae35790eb8cddd7))


### Documentation

* regenerate UI Control screenshots ([8b2c35f](https://github.com/dcc-mcp/dcc-mcp-core/commit/8b2c35f6b0425c27798ddf7dd03baa2e243ad848))
* update all references from Ctrl+Alt+Esc to plain Esc ([43baae0](https://github.com/dcc-mcp/dcc-mcp-core/commit/43baae0e0b98b049d7f0fff0e21997be4c3c18ac))
* update UI Control docs to use plain Esc as stop key ([55b0ba2](https://github.com/dcc-mcp/dcc-mcp-core/commit/55b0ba2fdc44823e238b03b8557e295422db90c0))

## [0.19.62](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.61...v0.19.62) (2026-07-20)


### Features

* **observability:** wire real runtime metrics and traces ([#1989](https://github.com/dcc-mcp/dcc-mcp-core/issues/1989)) ([843465b](https://github.com/dcc-mcp/dcc-mcp-core/commit/843465b91bf9437a97b127a49659d2b49f555414))

## [0.19.61](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.60...v0.19.61) (2026-07-20)


### Features

* **admin-ui:** add reliability panel with gateway health and circuit breakers ([2d39470](https://github.com/dcc-mcp/dcc-mcp-core/commit/2d394707dd6c79a9ea0cea1a777b9e4a4123dc89))
* **admin-ui:** add sessions panel with parent-child tree and status badges ([7f5f3c5](https://github.com/dcc-mcp/dcc-mcp-core/commit/7f5f3c5bd13798cbba9d435045c992c68bd62a01))
* **admin-ui:** add SSE-based real-time data hook with polling fallback ([0073b57](https://github.com/dcc-mcp/dcc-mcp-core/commit/0073b572f07feb5679af58f1932eeae4588585b5))
* **admin-ui:** register sessions and reliability panels in navigation and types ([487ee33](https://github.com/dcc-mcp/dcc-mcp-core/commit/487ee33778a81fe565162488a07c03a091f03690))
* **admin:** add Sessions and Reliability panels with realtime hook ([9d9e42f](https://github.com/dcc-mcp/dcc-mcp-core/commit/9d9e42f82f7069e55c58ed302b3ece92b595da0b))
* **admin:** add sessions API, SSE events endpoint, and artifact verification ([e2108d8](https://github.com/dcc-mcp/dcc-mcp-core/commit/e2108d83da7f1891f4462a168711354b61795cff))
* **gateway:** add admin sessions API endpoint ([992225a](https://github.com/dcc-mcp/dcc-mcp-core/commit/992225a8a2f7e1e3dcd8188f12be83cad95eeec9))
* isolate UI control host ([d95c4c6](https://github.com/dcc-mcp/dcc-mcp-core/commit/d95c4c6d24959675cd6dd118b74b69d1d2cb6101))


### Bug Fixes

* **admin-ui:** add sessions mock data to dev-mocks and fix realtime E2E test routes ([aefd5d9](https://github.com/dcc-mcp/dcc-mcp-core/commit/aefd5d97cdb3157be77b0308238bf7b058f02706))
* **admin-ui:** fix ReliabilityPanel API paths and sessions test selectors ([0e5405c](https://github.com/dcc-mcp/dcc-mcp-core/commit/0e5405cf084169caea784ce78ac44a54abc3d150))
* **admin-ui:** fix sessions test to only check root-level sessions ([c9aa04c](https://github.com/dcc-mcp/dcc-mcp-core/commit/c9aa04c69980685a619720c401eb173978b0c1aa))
* **admin-ui:** fix SessionsPanel API path to use relative path instead of full API_BASE ([1757673](https://github.com/dcc-mcp/dcc-mcp-core/commit/1757673e57cb858eb975832f67ea1b1e3fec3edb))
* **admin-ui:** move test helpers to fixtures, pass file size gate ([71d9440](https://github.com/dcc-mcp/dcc-mcp-core/commit/71d9440d439b031a11e619fda288282f82e06586))
* **admin-ui:** remove duplicate panel imports and fix prop types after rebase ([d137555](https://github.com/dcc-mcp/dcc-mcp-core/commit/d137555de53bca90931acf2a00372179a957e1bf))
* **admin-ui:** remove duplicate panel rendering and navigation entries ([9f2161c](https://github.com/dcc-mcp/dcc-mcp-core/commit/9f2161c8f10b497f11e663ebb942040f9d712d0d))
* apply cargo fmt to artifacts.rs to fix CI fmt-check ([6958e72](https://github.com/dcc-mcp/dcc-mcp-core/commit/6958e72e5428a60417e4a58ffea7e9e4da344952))
* collapse nested if blocks to satisfy clippy::collapsible_if ([66e1e6a](https://github.com/dcc-mcp/dcc-mcp-core/commit/66e1e6a600b56e3c0107376653332d40fe8918de))
* **docs:** remove internal references from observability schema ([cccc470](https://github.com/dcc-mcp/dcc-mcp-core/commit/cccc4706dc06e4eef91bf4a0e177792941b5d2a7))
* **gateway:** remove duplicate sessions module and route declaration after rebase ([4f265bb](https://github.com/dcc-mcp/dcc-mcp-core/commit/4f265bb582a2aef8a305ed7d5ac241b3d1979403))


### Documentation

* **observability:** add metric dictionary, schema docs, usage guide, and troubleshooting runbook ([a0d7aa6](https://github.com/dcc-mcp/dcc-mcp-core/commit/a0d7aa6f103128a4fd76c78d61b99b5c4bf80d71))

## [0.19.60](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.59...v0.19.60) (2026-07-19)


### Features

* add DCC UI Control entrypoint ([b2ee1e5](https://github.com/dcc-mcp/dcc-mcp-core/commit/b2ee1e55bbe51d39c0fb999a8945f2fc14d77004))
* **observability:** session lifecycle, tool-call attribution, and metrics data model ([53917aa](https://github.com/dcc-mcp/dcc-mcp-core/commit/53917aa7e449eef7bb2abef38a76a013a1f6bdfa))
* refine UI Control visual language ([5f33c83](https://github.com/dcc-mcp/dcc-mcp-core/commit/5f33c835afd96d7c35c408c89ee769220d204f0b))
* soften UI Control glow animation ([a696a6d](https://github.com/dcc-mcp/dcc-mcp-core/commit/a696a6db275ffeeb6da2aaf6050acc36fac1fa0e))


### Bug Fixes

* **computer-use:** isolate unrelated UI overlays ([06e3e78](https://github.com/dcc-mcp/dcc-mcp-core/commit/06e3e78573ef7eff749cb1de9fd32e2c9f586e87))
* **observability:** pass SQL named params to query backend ([8b7ba2c](https://github.com/dcc-mcp/dcc-mcp-core/commit/8b7ba2c2c14c968cc7f8a783c80379416c47b07a))
* preserve process-scoped app-ui sessions ([375a400](https://github.com/dcc-mcp/dcc-mcp-core/commit/375a400f19aee548a01b65dfe703f579db343a1b))
* refine DCC UI Control feedback ([6e41fc5](https://github.com/dcc-mcp/dcc-mcp-core/commit/6e41fc50b8d20d6d815544855f1527a789cd61a0))
* strengthen UI Control corner indicators ([b1554d0](https://github.com/dcc-mcp/dcc-mcp-core/commit/b1554d0ce4752e5b9c050be8520a801d87644fee))


### Code Refactoring

* split Windows overlay lifecycle ([19b8e2a](https://github.com/dcc-mcp/dcc-mcp-core/commit/19b8e2a67376f0bdb39218720d624961b593b39e))


### Documentation

* make dcc-mcp-cli the default agent path ([e1e02f3](https://github.com/dcc-mcp/dcc-mcp-core/commit/e1e02f3bf88ecb8229d51e4f331ae1796f0ac5af))

## [0.19.59](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.58...v0.19.59) (2026-07-19)


### Features

* add DCC discovery and skill reflection workflow ([6ee34dd](https://github.com/dcc-mcp/dcc-mcp-core/commit/6ee34dd047c7021ab6fd280f991f840ca5b9f520))


### Bug Fixes

* **computer-use:** recover scoped DCC foreground ([#1969](https://github.com/dcc-mcp/dcc-mcp-core/issues/1969)) ([7ae9781](https://github.com/dcc-mcp/dcc-mcp-core/commit/7ae97819ae662685b2e9214faae224f253f9b59c))

## [0.19.58](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.57...v0.19.58) (2026-07-18)


### Bug Fixes

* **computer-use:** identify input blockers ([524facd](https://github.com/dcc-mcp/dcc-mcp-core/commit/524facd55a8da758cc8583b539378cae3f9b28b2))
* **computer-use:** isolate overlay capture and input ([cca1411](https://github.com/dcc-mcp/dcc-mcp-core/commit/cca141187796b1b60a9e0d002370fadc24b4d7c7))
* **computer-use:** recover from ordinary window occlusion ([090c630](https://github.com/dcc-mcp/dcc-mcp-core/commit/090c63097c12b6a75a7a1ef4e337df3e2a274da9))
* **computer-use:** smooth scoped control feedback ([941fee1](https://github.com/dcc-mcp/dcc-mcp-core/commit/941fee1972ff34fd96f76ed3b4faae46f08338b2))


### Code Refactoring

* **computer-use:** extract window geometry ([fc9b8fa](https://github.com/dcc-mcp/dcc-mcp-core/commit/fc9b8fac1c070334162536638e52d055961f7a3c))

## [0.19.57](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.56...v0.19.57) (2026-07-18)


### Bug Fixes

* **gateway:** refresh cold capability index for batch calls ([#1963](https://github.com/dcc-mcp/dcc-mcp-core/issues/1963)) ([69712b5](https://github.com/dcc-mcp/dcc-mcp-core/commit/69712b5d9bb2982dc50ee666d225982c601b3bd4))
* improve instance and log diagnostics ([9fddc91](https://github.com/dcc-mcp/dcc-mcp-core/commit/9fddc917f5c9aff6664126a8bcb43060d31dbc58))

## [0.19.56](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.55...v0.19.56) (2026-07-18)


### Features

* **marketplace:** support animated showcase media ([#1961](https://github.com/dcc-mcp/dcc-mcp-core/issues/1961)) ([4a75c38](https://github.com/dcc-mcp/dcc-mcp-core/commit/4a75c388ffb30444b2b67cbb9af0c6e31a51596c))

## [0.19.55](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.54...v0.19.55) (2026-07-17)


### Bug Fixes

* **http:** allow long-running worker dispatch ([#1959](https://github.com/dcc-mcp/dcc-mcp-core/issues/1959)) ([d5d5c87](https://github.com/dcc-mcp/dcc-mcp-core/commit/d5d5c87806fe74cf19a33aa3009f7ca8d1d6e1ea))

## [0.19.54](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.53...v0.19.54) (2026-07-17)


### Features

* **process:** support isolated child launch settings ([#1956](https://github.com/dcc-mcp/dcc-mcp-core/issues/1956)) ([96e9549](https://github.com/dcc-mcp/dcc-mcp-core/commit/96e9549592819249b3f6b0c2669016de5017b75e))
* **skills:** rename default agent entry to dcc-mcp ([#1957](https://github.com/dcc-mcp/dcc-mcp-core/issues/1957)) ([b41569d](https://github.com/dcc-mcp/dcc-mcp-core/commit/b41569de814086b6c14a8905ae8dfb554bc9bfb8))

## [0.19.53](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.52...v0.19.53) (2026-07-17)


### Features

* **gateway:** add persistent filterable call statistics ([#1954](https://github.com/dcc-mcp/dcc-mcp-core/issues/1954)) ([94251d9](https://github.com/dcc-mcp/dcc-mcp-core/commit/94251d99ac97a4fb3326fbb8f6b52bd2cacf394a))

## [0.19.52](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.51...v0.19.52) (2026-07-17)


### Bug Fixes

* scope skill imports for custom runners ([#1952](https://github.com/dcc-mcp/dcc-mcp-core/issues/1952)) ([2575565](https://github.com/dcc-mcp/dcc-mcp-core/commit/2575565ebf3b7925e84f3f0e0e9d04cb4175c846))

## [0.19.51](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.50...v0.19.51) (2026-07-17)


### Bug Fixes

* **capture:** select main process window deterministically ([#1948](https://github.com/dcc-mcp/dcc-mcp-core/issues/1948)) ([9c5050d](https://github.com/dcc-mcp/dcc-mcp-core/commit/9c5050dd2eb6accd869026160967d8813cb7ddcd))
* tolerate malformed gateway health responses ([#1946](https://github.com/dcc-mcp/dcc-mcp-core/issues/1946)) ([0c4780a](https://github.com/dcc-mcp/dcc-mcp-core/commit/0c4780adda8770f06f712d12a4360c6ac6312491))

## [0.19.50](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.49...v0.19.50) (2026-07-17)


### Bug Fixes

* **capture:** enforce HWND capture timeout without quality loss ([#1940](https://github.com/dcc-mcp/dcc-mcp-core/issues/1940)) ([c1dbfe9](https://github.com/dcc-mcp/dcc-mcp-core/commit/c1dbfe94c03d4dcd4525964f627de7f23d11c7b4))

## [0.19.49](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.48...v0.19.49) (2026-07-17)


### Features

* add scoped Windows computer use ([2d62e86](https://github.com/dcc-mcp/dcc-mcp-core/commit/2d62e860ebd65244d67e3dec2e8eefaf3994934f))


### Bug Fixes

* **cli:** call core tools through MCP fallback ([#1942](https://github.com/dcc-mcp/dcc-mcp-core/issues/1942)) ([1153f66](https://github.com/dcc-mcp/dcc-mcp-core/commit/1153f662a1ccdf695ab9d3107e591c3d3e9daf91))

## [0.19.48](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.47...v0.19.48) (2026-07-17)


### Bug Fixes

* **job:** preserve lifecycle timestamps ([#1938](https://github.com/dcc-mcp/dcc-mcp-core/issues/1938)) ([c7b19c9](https://github.com/dcc-mcp/dcc-mcp-core/commit/c7b19c9e56e9cb27c680028a8340eaed1b3d5772))

## [0.19.47](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.46...v0.19.47) (2026-07-17)


### Bug Fixes

* **host:** stop pumps before dispatcher shutdown ([#1937](https://github.com/dcc-mcp/dcc-mcp-core/issues/1937)) ([458912f](https://github.com/dcc-mcp/dcc-mcp-core/commit/458912f59d7536380ffa85de9ff107b7cdbaa7be))


### Documentation

* make dynamic instance ports the default ([#1933](https://github.com/dcc-mcp/dcc-mcp-core/issues/1933)) ([96cc8b8](https://github.com/dcc-mcp/dcc-mcp-core/commit/96cc8b865f8e69d4ab94015a300f4baa92e4c624))

## [0.19.46](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.45...v0.19.46) (2026-07-16)


### Bug Fixes

* prefer current environment server binary ([#1932](https://github.com/dcc-mcp/dcc-mcp-core/issues/1932)) ([8123901](https://github.com/dcc-mcp/dcc-mcp-core/commit/812390176b95e35f1fe79e5cd2b8a95c20f41481))

## [0.19.45](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.44...v0.19.45) (2026-07-16)


### Features

* default DCC instances to OS-assigned ports ([#1927](https://github.com/dcc-mcp/dcc-mcp-core/issues/1927)) ([f805d75](https://github.com/dcc-mcp/dcc-mcp-core/commit/f805d75aa18879839c75d3ec9e52715eb9b67d7d))


### Bug Fixes

* **capture:** release GIL during window capture ([fcc3ebe](https://github.com/dcc-mcp/dcc-mcp-core/commit/fcc3ebeb7875b70120df8487bfc03e221426357e))

## [0.19.44](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.43...v0.19.44) (2026-07-16)


### Bug Fixes

* preserve refreshed registry rows during probes ([#1923](https://github.com/dcc-mcp/dcc-mcp-core/issues/1923)) ([3397276](https://github.com/dcc-mcp/dcc-mcp-core/commit/3397276be643cfb8aa2118e6ced275df780f06a4))

## [0.19.43](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.42...v0.19.43) (2026-07-16)


### Bug Fixes

* **ci:** disable sccache in manylinux builds ([#1920](https://github.com/dcc-mcp/dcc-mcp-core/issues/1920)) ([82679ee](https://github.com/dcc-mcp/dcc-mcp-core/commit/82679eebfde19b9f39ca080fe28d00ec5228e5cd))


### Performance Improvements

* **gateway:** coalesce registry heartbeat snapshot ([#1921](https://github.com/dcc-mcp/dcc-mcp-core/issues/1921)) ([dc710e0](https://github.com/dcc-mcp/dcc-mcp-core/commit/dc710e0f957dcbd9c4619fc07ba251eb545e15a9))

## [0.19.42](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.41...v0.19.42) (2026-07-16)


### Bug Fixes

* enforce active instance leases on routed calls ([#1918](https://github.com/dcc-mcp/dcc-mcp-core/issues/1918)) ([6f0df3a](https://github.com/dcc-mcp/dcc-mcp-core/commit/6f0df3a2d2096433051407aebde37dddfa9ec4a5))

## [0.19.41](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.40...v0.19.41) (2026-07-16)


### Performance Improvements

* **gateway:** skip unchanged registry metadata writes ([#1916](https://github.com/dcc-mcp/dcc-mcp-core/issues/1916)) ([6517c3d](https://github.com/dcc-mcp/dcc-mcp-core/commit/6517c3d4d9c2dd5044518cc228ae8d0952d7827f))

## [0.19.40](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.39...v0.19.40) (2026-07-16)


### Features

* **cli:** accept call arguments from files ([4f2de0d](https://github.com/dcc-mcp/dcc-mcp-core/commit/4f2de0d57b62e3cc30aabd7e8b8d69b7a0512064))


### Bug Fixes

* preserve bridge fallback connection ([9b4eb38](https://github.com/dcc-mcp/dcc-mcp-core/commit/9b4eb3818e38cec5e6ff420bac0845f5bd50818e))
* preserve legacy gateway heartbeat age ([536aaa7](https://github.com/dcc-mcp/dcc-mcp-core/commit/536aaa7daf25d43f4cec173cf808cd86c1158cd2))
* preserve registry rows across legacy guardian writes ([8155f02](https://github.com/dcc-mcp/dcc-mcp-core/commit/8155f02b5c6d8dd7d31fce0f872fe05079ec26d8))

## [0.19.39](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.38...v0.19.39) (2026-07-14)


### Bug Fixes

* allow long gateway backend calls ([#1910](https://github.com/dcc-mcp/dcc-mcp-core/issues/1910)) ([879e4ca](https://github.com/dcc-mcp/dcc-mcp-core/commit/879e4ca9f1660708cb1620022f5fa5ee4b722281))

## [0.19.38](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.37...v0.19.38) (2026-07-14)


### Bug Fixes

* shut down DCC bridge event loop gracefully ([#1908](https://github.com/dcc-mcp/dcc-mcp-core/issues/1908)) ([0924388](https://github.com/dcc-mcp/dcc-mcp-core/commit/09243886b86e2b296fddef166764dadd7ea05134))

## [0.19.37](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.36...v0.19.37) (2026-07-14)


### Features

* **gateway:** add compact filtered instance query  ([12ce29e](https://github.com/dcc-mcp/dcc-mcp-core/commit/12ce29ee24605910673e85f01b15f8ca88c0e74f))


### Bug Fixes

* **gateway:** include metadata in compact instance projection ([55ad0e4](https://github.com/dcc-mcp/dcc-mcp-core/commit/55ad0e43f11cc7d066d0ab2ac427d88bf0023a79))
* **gateway:** resolve clippy lints in instances.rs  ([2aa27cb](https://github.com/dcc-mcp/dcc-mcp-core/commit/2aa27cbb59c8faeb878636b36a384893c7684b19))
* **gateway:** use verbose instance query in rez fixture test to include metadata ([58c92b1](https://github.com/dcc-mcp/dcc-mcp-core/commit/58c92b17704225c81e2b07405d9fdf45c2da3372))
* return jobs for async REST calls ([bdffc95](https://github.com/dcc-mcp/dcc-mcp-core/commit/bdffc950cc811e33716e074fdb7bbe198863bd24))
* unify log level environment variable ([2d607e2](https://github.com/dcc-mcp/dcc-mcp-core/commit/2d607e22f7490e0670c7c749fbd50057684aeda8))

## [0.19.36](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.35...v0.19.36) (2026-07-14)


### Bug Fixes

* load ABI3 wheels in embedded Windows Python ([#1901](https://github.com/dcc-mcp/dcc-mcp-core/issues/1901)) ([a5943ad](https://github.com/dcc-mcp/dcc-mcp-core/commit/a5943ad188be6109b475052fe6d5aa9fdbaf9ea8))

## [0.19.35](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.34...v0.19.35) (2026-07-14)


### Bug Fixes

* make wheel release upload repository explicit ([#1900](https://github.com/dcc-mcp/dcc-mcp-core/issues/1900)) ([92c84f4](https://github.com/dcc-mcp/dcc-mcp-core/commit/92c84f47d9876594b4780a9daaf5313e02c5156e))
* route sidecar app ui calls through discovery ([#1898](https://github.com/dcc-mcp/dcc-mcp-core/issues/1898)) ([3973db5](https://github.com/dcc-mcp/dcc-mcp-core/commit/3973db53876b829702ff168dc9ac51c850714020))
* stabilize Qt widget identifiers ([#1897](https://github.com/dcc-mcp/dcc-mcp-core/issues/1897)) ([1575fd9](https://github.com/dcc-mcp/dcc-mcp-core/commit/1575fd91e567bd615998010dd0a20a8631367968))

## [0.19.34](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.33...v0.19.34) (2026-07-13)


### Bug Fixes

* serialize wheel release publication ([#1893](https://github.com/dcc-mcp/dcc-mcp-core/issues/1893)) ([acfefdc](https://github.com/dcc-mcp/dcc-mcp-core/commit/acfefdc36ebabb0de5e81556f7438324e10e0a30))
* support in-process app ui calls ([#1894](https://github.com/dcc-mcp/dcc-mcp-core/issues/1894)) ([cf5d64e](https://github.com/dcc-mcp/dcc-mcp-core/commit/cf5d64e78ba941830c670e9cfc58763f8fff629b))

## [0.19.33](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.32...v0.19.33) (2026-07-13)


### Bug Fixes

* expose canonical OpenAPI arguments ([#1890](https://github.com/dcc-mcp/dcc-mcp-core/issues/1890)) ([5609df8](https://github.com/dcc-mcp/dcc-mcp-core/commit/5609df8131949e5cce7f3ccbfdeb521f6d152e33))
* route host UI affinity calls ([342e7b4](https://github.com/dcc-mcp/dcc-mcp-core/commit/342e7b46896ffacc4e4ef4c20858cfb7804dbae3))

## [0.19.32](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.31...v0.19.32) (2026-07-13)


### Bug Fixes

* forward subprocess skill parameters ([#1888](https://github.com/dcc-mcp/dcc-mcp-core/issues/1888)) ([beeb151](https://github.com/dcc-mcp/dcc-mcp-core/commit/beeb151c15ceb608cb75a59867b36e134f173c21))

## [0.19.31](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.30...v0.19.31) (2026-07-13)


### Bug Fixes

* propagate reload skill failures ([#1886](https://github.com/dcc-mcp/dcc-mcp-core/issues/1886)) ([113f09b](https://github.com/dcc-mcp/dcc-mcp-core/commit/113f09b4c482084faf8d5ccfa79ee41ffede0c07))

## [0.19.30](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.29...v0.19.30) (2026-07-12)


### Bug Fixes

* prune gateway sentinel after stop ([#1884](https://github.com/dcc-mcp/dcc-mcp-core/issues/1884)) ([6295ab8](https://github.com/dcc-mcp/dcc-mcp-core/commit/6295ab811eee7fb81c0db902cd40c3db96fda799))

## [0.19.29](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.28...v0.19.29) (2026-07-12)


### Bug Fixes

* ignore transport metadata in Qt inspector calls ([#1882](https://github.com/dcc-mcp/dcc-mcp-core/issues/1882)) ([fe176d8](https://github.com/dcc-mcp/dcc-mcp-core/commit/fe176d8e6b3484f3034803d625960369e106f812))

## [0.19.28](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.27...v0.19.28) (2026-07-12)


### Bug Fixes

* apply staged CLI updates before parsing ([#1880](https://github.com/dcc-mcp/dcc-mcp-core/issues/1880)) ([fd47091](https://github.com/dcc-mcp/dcc-mcp-core/commit/fd470917f4fb81983cf89bb7449a9d57c5bc9528))

## [0.19.27](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.26...v0.19.27) (2026-07-12)


### Bug Fixes

* keep update e2e offline ([#1878](https://github.com/dcc-mcp/dcc-mcp-core/issues/1878)) ([e72bcbc](https://github.com/dcc-mcp/dcc-mcp-core/commit/e72bcbc6fbe677e3d037468407d3a9bb89ec3fe3))

## [0.19.26](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.25...v0.19.26) (2026-07-12)


### Features

* enable cli self updates by default ([#1875](https://github.com/dcc-mcp/dcc-mcp-core/issues/1875)) ([a715828](https://github.com/dcc-mcp/dcc-mcp-core/commit/a715828480a9927855c750900b94595c92a67362))
* modernize marketplace cards ([a856d6a](https://github.com/dcc-mcp/dcc-mcp-core/commit/a856d6a78b88a6f671fb47e906640a5940759bdb))
* unify admin dcc icons ([7df20e8](https://github.com/dcc-mcp/dcc-mcp-core/commit/7df20e82fa9eddce5a53fbca1f1a573ba5458232))


### Bug Fixes

* recreate missing registry sentinels ([#1876](https://github.com/dcc-mcp/dcc-mcp-core/issues/1876)) ([36e8449](https://github.com/dcc-mcp/dcc-mcp-core/commit/36e8449ae79a206721007b27b127286bba547f9e))
* register adapter skill reload tool ([#1873](https://github.com/dcc-mcp/dcc-mcp-core/issues/1873)) ([776d652](https://github.com/dcc-mcp/dcc-mcp-core/commit/776d652ce1546634be95b56c7cf2050477b5d400))
* resolve gateway pid from live sentinel ([#1874](https://github.com/dcc-mcp/dcc-mcp-core/issues/1874)) ([e8b60fc](https://github.com/dcc-mcp/dcc-mcp-core/commit/e8b60fc4b5852ac7493886b350bc2555eee3522c))


### Performance Improvements

* deduplicate marketplace catalog fetches ([#1877](https://github.com/dcc-mcp/dcc-mcp-core/issues/1877)) ([2846432](https://github.com/dcc-mcp/dcc-mcp-core/commit/2846432b2286a8d28d654a7c177ec19e91d2a2fd))

## [0.19.25](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.24...v0.19.25) (2026-07-11)


### Bug Fixes

* reuse owned registry sentinel on republish ([#1870](https://github.com/dcc-mcp/dcc-mcp-core/issues/1870)) ([e2a819c](https://github.com/dcc-mcp/dcc-mcp-core/commit/e2a819c6d95a038d8e15258aa8db98dcde5e601c))

## [0.19.24](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.23...v0.19.24) (2026-07-11)


### Bug Fixes

* reregister live instances after registry loss ([#1868](https://github.com/dcc-mcp/dcc-mcp-core/issues/1868)) ([642f2a4](https://github.com/dcc-mcp/dcc-mcp-core/commit/642f2a415bd9b653689fc6f715a6c26ff4c55741))

## [0.19.23](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.22...v0.19.23) (2026-07-11)


### Features

* surface marketplace dependencies ([#1863](https://github.com/dcc-mcp/dcc-mcp-core/issues/1863)) ([f4872c5](https://github.com/dcc-mcp/dcc-mcp-core/commit/f4872c53b74d41c01c1aa2682a7a074e7a2f4e4a))


### Bug Fixes

* audit healthy gateway versions in guardian ([#1867](https://github.com/dcc-mcp/dcc-mcp-core/issues/1867)) ([8685149](https://github.com/dcc-mcp/dcc-mcp-core/commit/868514996d3d28e7d487b428c1fceedce9c7fcdf))
* describe loaded tools and execute skill scripts ([11f54ef](https://github.com/dcc-mcp/dcc-mcp-core/commit/11f54ef1707e5dbe1ad4971a96a15183f8a3efb7))
* make CLI call timeout configurable ([#1866](https://github.com/dcc-mcp/dcc-mcp-core/issues/1866)) ([29f736b](https://github.com/dcc-mcp/dcc-mcp-core/commit/29f736b0c877d267927328246e9ffe0de7a80f7c))


### Documentation

* clarify README and documentation contracts ([f745d5a](https://github.com/dcc-mcp/dcc-mcp-core/commit/f745d5a8f51a3e3778d053cc14687dd959ed1a17))

## [0.19.22](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.21...v0.19.22) (2026-07-10)


### Features

* enforce marketplace core version requirements ([a11a28f](https://github.com/dcc-mcp/dcc-mcp-core/commit/a11a28f185d02eb2464341229a469a9a6c864681))
* harden marketplace catalog contracts ([ab64433](https://github.com/dcc-mcp/dcc-mcp-core/commit/ab64433223c34935a231c96bc765d2bc05bbc8b1))
* install declared marketplace skill roots ([dd5ef77](https://github.com/dcc-mcp/dcc-mcp-core/commit/dd5ef777b5f252d30fbb5cb96bac5e0737c72864))


### Bug Fixes

* add marketplace/service.rs to file-size-exemptions ([#1858](https://github.com/dcc-mcp/dcc-mcp-core/issues/1858)) ([917aaa7](https://github.com/dcc-mcp/dcc-mcp-core/commit/917aaa71ad893bd6310c2b1683ea0da801ef304a))
* add missing service_internals.rs file ([bb84949](https://github.com/dcc-mcp/dcc-mcp-core/commit/bb849495b65fa82e695ff2aac940c3718b9d1bae))
* enforce marketplace install availability ([#1860](https://github.com/dcc-mcp/dcc-mcp-core/issues/1860)) ([b3780a7](https://github.com/dcc-mcp/dcc-mcp-core/commit/b3780a77bb1bc3686f500ce9e7a49a8a0a368e81))


### Code Refactoring

* split service.rs free functions into service_internals.rs ([b925129](https://github.com/dcc-mcp/dcc-mcp-core/commit/b925129b8915dacef402a3c6c016476bdfdde2c1))

## [0.19.21](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.20...v0.19.21) (2026-07-10)


### Features

* harden Python 3.7 compatibility gates ([fe8b945](https://github.com/dcc-mcp/dcc-mcp-core/commit/fe8b945ced087bc081ff2fe42ce273ba9c0cf2c7))


### Bug Fixes

* align lite skill parsing ([ed13c95](https://github.com/dcc-mcp/dcc-mcp-core/commit/ed13c9522f7c38f9c6838d4c07f9e305a8e1ea60))
* close Python compatibility gaps ([ae9b3cc](https://github.com/dcc-mcp/dcc-mcp-core/commit/ae9b3ccfd3fc75217bc23f9b08dff12f31aab09d))
* forward **kw through the lambda to the original probe_once. ([7cbf397](https://github.com/dcc-mcp/dcc-mcp-core/commit/7cbf397ebe72c7e20e5c7f238b8087b8d4b3def9))
* **gateway-ensure:** distinguish OpenProcess failure reasons in stop_process ([87d3dd4](https://github.com/dcc-mcp/dcc-mcp-core/commit/87d3dd45c6d3b2912d0d60382bc5d52baeb62cae))
* **gateway-ensure:** make stop_process idempotent on Unix for non-existent/invalid PIDs ([1d59410](https://github.com/dcc-mcp/dcc-mcp-core/commit/1d59410d3d2c6a754b87ab43b0d8a061e6be852b))
* **gateway-ensure:** remove orphaned #[cfg(windows)] guarding cross-platform constants ([47ae0d4](https://github.com/dcc-mcp/dcc-mcp-core/commit/47ae0d4f22d77295bd7a10da5d338256c74b44c2))
* **gateway-ensure:** use libc::kill() for Unix stop_process with ESRCH guard ([e25ffdd](https://github.com/dcc-mcp/dcc-mcp-core/commit/e25ffdd732952df32eac821e5cb321ff2d80b597))
* preserve standalone Python compatibility ([984cb14](https://github.com/dcc-mcp/dcc-mcp-core/commit/984cb146c3ce4d73cac070d314fcc8ecaf5e9050))
* **test:** accept kwargs in probe_once mock lambda for guardian watchdog test ([7cbf397](https://github.com/dcc-mcp/dcc-mcp-core/commit/7cbf397ebe72c7e20e5c7f238b8087b8d4b3def9))
* **test:** replace time.sleep(2.2) with _wait_for_forwarded_backend_resources polling ([2520034](https://github.com/dcc-mcp/dcc-mcp-core/commit/2520034fceff347686b48ca8d0ea42670e405629))


### Code Refactoring

* **gateway-ensure:** replace tasklist.exe shell-out with Windows API ([7d39e4d](https://github.com/dcc-mcp/dcc-mcp-core/commit/7d39e4dd25c48e88d3ecc1eedc973c7eac38165a))

## [0.19.20](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.19...v0.19.20) (2026-07-09)


### Bug Fixes

* **admin-ui:** fix missing admin instance information and layout misalignment ([9b56b5a](https://github.com/dcc-mcp/dcc-mcp-core/commit/9b56b5a2f1485ddcaa3175172c287fed42552670))
* **gateway-ensure:** remove dead non-Windows hide_command_window no-op ([41a1142](https://github.com/dcc-mcp/dcc-mcp-core/commit/41a1142e4383809431bd1c979fd41639bdfd9f35))
* **gateway:** hide Windows taskkill helper windows ([6d5be7e](https://github.com/dcc-mcp/dcc-mcp-core/commit/6d5be7e7ef6e83ad11e7dc41b90a520bd91e4f7c))

## [0.19.19](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.18...v0.19.19) (2026-07-08)


### Features

* **semantic:** add Python 3.7 cp37 wheels for dcc-mcp-core-semantic ([1ceb5eb](https://github.com/dcc-mcp/dcc-mcp-core/commit/1ceb5eba459b6a8b68058f62601e87283d90cb1d))

## [0.19.18](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.17...v0.19.18) (2026-07-08)


### Bug Fixes

* **gateway:** replace stale cross-registry daemon ([a2bc73d](https://github.com/dcc-mcp/dcc-mcp-core/commit/a2bc73d3095bd06b34ba8285e0557fb07aca28d9))

## [0.19.17](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.16...v0.19.17) (2026-07-08)


### Bug Fixes

* **release-probe:** preserve quoted json args on windows ([b6b1231](https://github.com/dcc-mcp/dcc-mcp-core/commit/b6b1231008beede51542e083af58149540b40761))

## [0.19.16](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.15...v0.19.16) (2026-07-08)


### Features

* restore native Python 3.7 wheel build support ([419c863](https://github.com/dcc-mcp/dcc-mcp-core/commit/419c863fdbe0c600de0f141f521edfd36c3c907e))


### Bug Fixes

* pin pyo3 to 0.28.3 for Python 3.7 compatibility and fix ruff import ordering ([4a47bfd](https://github.com/dcc-mcp/dcc-mcp-core/commit/4a47bfd3eaaee65417d81537051c3bfff3b11b3d))

## [0.19.15](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.14...v0.19.15) (2026-07-07)


### Bug Fixes

* **ci:** add Sync ClawHub Skills to release guard workflow_run triggers ([6cf77c7](https://github.com/dcc-mcp/dcc-mcp-core/commit/6cf77c7cddc2fa6b91cfa7b06f113b44683bc541))
* handle stale gateway takeover ([f05dcdd](https://github.com/dcc-mcp/dcc-mcp-core/commit/f05dcdd3576cb428d6796db03149784e705ad175))


### Documentation

* propagate Python 3.7 support policy to agent guidance layer ([c4b3c3f](https://github.com/dcc-mcp/dcc-mcp-core/commit/c4b3c3f1dc76dffe9c7cd8557992e005eeba5355))

## [0.19.14](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.13...v0.19.14) (2026-07-06)


### Bug Fixes

* **py37-lite:** add ReadinessProbe pure-Python fallback ([5e6d9a1](https://github.com/dcc-mcp/dcc-mcp-core/commit/5e6d9a1576c64940546cf8cec45980d73a5dec90))
* **readiness:** prefer _core ReadinessProbe for PyO3 server wiring ([871ed90](https://github.com/dcc-mcp/dcc-mcp-core/commit/871ed907a45bdbc73d22199f2344f678ad498fd2))
* **tests:** reset py37 fallback cache to avoid xdist probe pollution ([9ec9add](https://github.com/dcc-mcp/dcc-mcp-core/commit/9ec9add82a0fee30ba6a67a78d7ba4b5976f1600))

## [0.19.13](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.12...v0.19.13) (2026-07-06)


### Bug Fixes

* **host:** re-export _fallback dispatchers on ImportError ([#1826](https://github.com/dcc-mcp/dcc-mcp-core/issues/1826)) ([7a13528](https://github.com/dcc-mcp/dcc-mcp-core/commit/7a1352801a9519fe5a4be42e3ec9b12ff018cc12))

## [0.19.12](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.11...v0.19.12) (2026-07-06)


### Bug Fixes

* **py37-lite:** add gui executable fallbacks for mayapy import chain ([7923613](https://github.com/dcc-mcp/dcc-mcp-core/commit/7923613d33ef6874857c175fd1bf7fea4619e7d8))

## [0.19.11](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.10...v0.19.11) (2026-07-06)


### Features

* **py37-lite:** add scan_and_load_strict pure-Python fallback ([1236ccd](https://github.com/dcc-mcp/dcc-mcp-core/commit/1236ccda26e7c0f0e8806dffd124a10aa43aa17e))


### Bug Fixes

* guard TelemetryConfig setup with is_telemetry_initialized check ([fa257a5](https://github.com/dcc-mcp/dcc-mcp-core/commit/fa257a59c047b8af425a7144d6628ff18a0ceb8f))
* make OTel tracer test self-contained for xdist process isolation ([eb012b2](https://github.com/dcc-mcp/dcc-mcp-core/commit/eb012b2f878c43d3c70bb04ce10e6f1f38a71221))
* resolve test isolation CI failures — teardown hook and py37 skip ([39613de](https://github.com/dcc-mcp/dcc-mcp-core/commit/39613dee75bfcffaae6e3077f4140aa565aaaa13))
* **telemetry:** replace OnceLock with Mutex so init after shutdown works ([82cdb59](https://github.com/dcc-mcp/dcc-mcp-core/commit/82cdb596260c2b62351b96600ab3beb2ad2524e3))
* **telemetry:** replace OnceLock with Mutex so init after shutdown works ([62c5283](https://github.com/dcc-mcp/dcc-mcp-core/commit/62c52830bbef120d46551c387591b358bfa67c67))
* **tests:** centralize port allocation, add xdist CI isolation, and plug env-var leaks ([3b41c09](https://github.com/dcc-mcp/dcc-mcp-core/commit/3b41c09cce2fc9ef24caa0c8f15306277923246b))
* **tests:** resolve ruff lint, format, and syntax errors blocking CI ([5dfaeb9](https://github.com/dcc-mcp/dcc-mcp-core/commit/5dfaeb9cd3584d5b4811e46c94cd77b654221a09))

## [0.19.10](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.9...v0.19.10) (2026-07-05)


### Features

* add marketplace pack publish commands ([7c526e1](https://github.com/dcc-mcp/dcc-mcp-core/commit/7c526e1fcd5dd76b586e56e6cf985ea6fe8d66e7))
* py37-lite pure-Python fallbacks for _core-only exports ([9b7ee27](https://github.com/dcc-mcp/dcc-mcp-core/commit/9b7ee27e1b9dcbe94f6c5b3208a19eb19348244b))


### Bug Fixes

* apply ruff format to _py37_fallback.py and test file ([4feb68f](https://github.com/dcc-mcp/dcc-mcp-core/commit/4feb68ffa550f7b7344d4d77e8230e5714bf262d))
* install marketplace skills without git ([836617e](https://github.com/dcc-mcp/dcc-mcp-core/commit/836617e915a2fc6c74f1a39829ff06b5c9d3a5e0))
* ruff lint violations in _py37_fallback.py ([851ee23](https://github.com/dcc-mcp/dcc-mcp-core/commit/851ee23f6a796402a07cf39775d8a5329921214a))


### Documentation

* add py37-lite architecture decision runbook ([16d2fa9](https://github.com/dcc-mcp/dcc-mcp-core/commit/16d2fa90b754a467d2a229393202e7c2f6439952))
* fix dead links in py37-lite-architecture runbook ([e802b16](https://github.com/dcc-mcp/dcc-mcp-core/commit/e802b16ef23802764afaf494df02951ecd73b5b6))

## [0.19.9](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.8...v0.19.9) (2026-07-05)


### Bug Fixes

* **ci:** build py37-lite wheel without just on Python 3.7 ([3690f26](https://github.com/dcc-mcp/dcc-mcp-core/commit/3690f26db279a91f479b33003a3de1e22257ff96))

## [0.19.8](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.7...v0.19.8) (2026-07-05)


### Features

* add py37-lite Python fallbacks ([db602a1](https://github.com/dcc-mcp/dcc-mcp-core/commit/db602a1f8f8acef2cdd362cb8a0559fcb5a40b4f))
* **py37-lite:** add pure-Python wheel for Python 3.7 compatibility ([5a0b996](https://github.com/dcc-mcp/dcc-mcp-core/commit/5a0b9969ac15a4b1c704677855a4d606c49086fa))
* **py37-lite:** route DccServerBase HTTP/MCP through sidecar when _core absent ([3168c7d](https://github.com/dcc-mcp/dcc-mcp-core/commit/3168c7d0e9da956d890b4154c5d35e570d7628e6))
* **py37-lite:** wire sidecar options and lazy execution_bridge _core ([4ed92d0](https://github.com/dcc-mcp/dcc-mcp-core/commit/4ed92d0f8540cd896b0bf9740cbf9f3a21222746))


### Bug Fixes

* accept accumulated kwarg in create_skill_server ([df5b8ed](https://github.com/dcc-mcp/dcc-mcp-core/commit/df5b8eddc75be365d2ac0f11fcc5b36ecb25de85))
* align py37 sidecar factory test ([6dff80e](https://github.com/dcc-mcp/dcc-mcp-core/commit/6dff80e5822b9594f615eafbeb0243bd86cc6237))
* align py37-lite fallback contracts ([448ea92](https://github.com/dcc-mcp/dcc-mcp-core/commit/448ea921d89b4f2af3bcde6b32c5f3a0e65ea859))
* align py37-lite host smoke test ([d8c58d1](https://github.com/dcc-mcp/dcc-mcp-core/commit/d8c58d1501191c3fc4b61c0ae519367f51577206))
* **ci:** repair py37-lite job YAML quoting in ci.yml ([9e7defb](https://github.com/dcc-mcp/dcc-mcp-core/commit/9e7defba08276650630ff036aca6e527cdd67d5c))
* fall back package version when metadata lookup raises ([8afdc45](https://github.com/dcc-mcp/dcc-mcp-core/commit/8afdc45d954bf66b9884b07fd0ce430626a13456))
* **lint:** resolve McpHttpConfig forward ref and import order ([abf5f40](https://github.com/dcc-mcp/dcc-mcp-core/commit/abf5f40c7f8f668eb1f1d021ba3de66c03e16da7))
* **py37-lite:** add typing compat for _server import chain ([0a97775](https://github.com/dcc-mcp/dcc-mcp-core/commit/0a97775b94de8a133b7e087ed033ff6837bc135b))
* **py37-lite:** add typing.Protocol fallback for host _protocols ([079fdb7](https://github.com/dcc-mcp/dcc-mcp-core/commit/079fdb715adb7cf8fe3efbae416e767b9296cf4a))
* **py37-lite:** address PR [#1806](https://github.com/dcc-mcp/dcc-mcp-core/issues/1806) NACK — wheel tag, tests, lint ([0a40a5a](https://github.com/dcc-mcp/dcc-mcp-core/commit/0a40a5a0d135bfc3e069599389757949b28cc650))
* **py37-lite:** assemble py3-none-any wheel without maturin ([2a8b3d1](https://github.com/dcc-mcp/dcc-mcp-core/commit/2a8b3d1ca931ea5b8c10066793e11fcd153a78df))
* **py37-lite:** build py3-none-any wheel without cdylib artifact ([b790994](https://github.com/dcc-mcp/dcc-mcp-core/commit/b79099437ef61c805ec2568b5c78b0b2a8670d33))
* **py37-lite:** make Literal fallback subscriptable on 3.7 ([19d4ee1](https://github.com/dcc-mcp/dcc-mcp-core/commit/19d4ee12ee6276ac6687f09e42f950ebfeaa5206))
* **py37-lite:** route cancellation Protocol through typing compat ([583460b](https://github.com/dcc-mcp/dcc-mcp-core/commit/583460bcf380156626b70779e37b7d38411a802f))
* resolve CI failures in py37-lite fallback PR ([60052b9](https://github.com/dcc-mcp/dcc-mcp-core/commit/60052b9d2ca647c702557b540c2f60e2501bd6de))
* restore create_skill_server compatibility ([ba6f1ee](https://github.com/dcc-mcp/dcc-mcp-core/commit/ba6f1eef85a68bde0d9a0326bab035c4c840b81e))
* restore create_skill_server compatibility ([3adf5ae](https://github.com/dcc-mcp/dcc-mcp-core/commit/3adf5ae111c8d83ef8fbabc80429911788fd2644))
* restore package version and skill discovery seams ([653aec5](https://github.com/dcc-mcp/dcc-mcp-core/commit/653aec50a62776c53f1a3d4fdd62bf6ec7451fb6))
* restore server_base core availability hook ([1bf680c](https://github.com/dcc-mcp/dcc-mcp-core/commit/1bf680ce3cc787023ff1b2f56021aef2889c036b))
* wrap QueueDispatcher test in StandaloneHost for py37-lite CI ([63a3353](https://github.com/dcc-mcp/dcc-mcp-core/commit/63a335345cef1e3ffbadeacb9e83d448bf304812))

## [0.19.7](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.6...v0.19.7) (2026-07-04)


### Features

* improve admin observability workflow ([2a49db2](https://github.com/dcc-mcp/dcc-mcp-core/commit/2a49db2fd6fa655e5f03e552540e9fdfc07bbe07))


### Bug Fixes

* **ci:** restore Python 3.7 syntax gate and requires-python constraint ([3a19664](https://github.com/dcc-mcp/dcc-mcp-core/commit/3a19664305d76bdbdd7fdc28184cb91e43c8846f))
* split admin observability styles ([2ecdbf8](https://github.com/dcc-mcp/dcc-mcp-core/commit/2ecdbf8e7ffed2ce01048d4144733b1b76a9e0a1))

## [0.19.6](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.5...v0.19.6) (2026-07-04)


### Bug Fixes

* **ci:** ensure Windows abi3 wheel is built without --find-interpreter ([#1792](https://github.com/dcc-mcp/dcc-mcp-core/issues/1792)) ([f7abfb5](https://github.com/dcc-mcp/dcc-mcp-core/commit/f7abfb5370c6086b6cb82cb4650b06b259a360cf))
* formalize Maya 2022 / Python 3.7 support baseline through end of 2026 ([#1799](https://github.com/dcc-mcp/dcc-mcp-core/issues/1799)) ([3eefda1](https://github.com/dcc-mcp/dcc-mcp-core/commit/3eefda1835abd08e16ec6c1e10bb219af52d1178))

## [0.19.5](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.4...v0.19.5) (2026-07-04)


### Bug Fixes

* **ci:** remove Python 3.7 from CI matrix ([fc7cbf0](https://github.com/dcc-mcp/dcc-mcp-core/commit/fc7cbf0fd3a78f76b8e0af59dc846584de685033))
* remove outdated Python 3.7 version guards (UP036) ([3c0c4a0](https://github.com/dcc-mcp/dcc-mcp-core/commit/3c0c4a0dec91649bd4f679ca986821bd1bd39db7))

## [0.19.4](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.3...v0.19.4) (2026-07-04)


### Bug Fixes

* **gateway:** coexist with external daemon when registry sentinel missing ([#1794](https://github.com/dcc-mcp/dcc-mcp-core/issues/1794)) ([92da072](https://github.com/dcc-mcp/dcc-mcp-core/commit/92da072c983dff03e463b94b06d8f8f213131623))

## [0.19.3](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.2...v0.19.3) (2026-07-03)


### Features

* **gateway:** add LRU cache for hot search queries ([b745642](https://github.com/dcc-mcp/dcc-mcp-core/commit/b7456427802a462a229ab35d3c4b8835f9cb2ab5))
* **search:** add Hybrid search mode and semantic_search_enabled config (Phase 1) ([6ba8a74](https://github.com/dcc-mcp/dcc-mcp-core/commit/6ba8a741e6e13a0fa44d87984b93990467eb31d9))
* **skills:** add inverted index for sub-linear skill search (PIP-2469) ([a5fdf99](https://github.com/dcc-mcp/dcc-mcp-core/commit/a5fdf99298d71a2989372d7f9510344433fbffe3))
* **skills:** partition skill catalog by dcc_type (PIP-2470) ([1f58e98](https://github.com/dcc-mcp/dcc-mcp-core/commit/1f58e984cc18d1f9b47229dff0f2ef552b9ff7f9))


### Bug Fixes

* add missing semantic_search_enabled in dcc-mcp-cli GatewayArgs test constructor ([b07c270](https://github.com/dcc-mcp/dcc-mcp-core/commit/b07c2700ab970b7b556bcdc637e1ce83470a77a3))
* add missing semantic_search_enabled in GatewayArgs test constructors ([ef32af1](https://github.com/dcc-mcp/dcc-mcp-core/commit/ef32af116722dc4813100b841afaac3033a4c37a))
* align phase hook signature test ([35d27ee](https://github.com/dcc-mcp/dcc-mcp-core/commit/35d27eefa50337e6611778ca1eb4938effd86473))
* avoid runtime schema introspection ([df291d8](https://github.com/dcc-mcp/dcc-mcp-core/commit/df291d889bde20064a94ed1feca650b70004c08f))
* **ci:** remove auto-format bot commits with [skip ci] ([5cc805d](https://github.com/dcc-mcp/dcc-mcp-core/commit/5cc805d96e068226cfd9d1fb56741f0acdbac95b))
* **ci:** resolve PR [#1772](https://github.com/dcc-mcp/dcc-mcp-core/issues/1772) CI test failures ([7a1c59c](https://github.com/dcc-mcp/dcc-mcp-core/commit/7a1c59c0fbd9b425ca1be929809ac25c7251505d))
* **clippy:** replace or_insert_with(DashSet::new) with or_default() ([233f93a](https://github.com/dcc-mcp/dcc-mcp-core/commit/233f93a11d387ed4477e0bdc3ad44dedfec43711))
* **core:** strip _meta from params before Python handler dispatch ([d5a0392](https://github.com/dcc-mcp/dcc-mcp-core/commit/d5a0392ac934c0c34827918a11913002dbf1492f))
* **pipeline:** strip _-prefixed internal keys before calling Python handlers ([5e1f7c4](https://github.com/dcc-mcp/dcc-mcp-core/commit/5e1f7c489dff48a07abbd603daf87dfc47fd3939))
* **python:** strip _-prefixed internal keys before calling Python handlers ([e7dad71](https://github.com/dcc-mcp/dcc-mcp-core/commit/e7dad712a2e86fbd3e4b27071f90562a35d4612c))
* review feedback — MCP/REST search parity, env wiring, dedup tests ([e0991f0](https://github.com/dcc-mcp/dcc-mcp-core/commit/e0991f0f06a98cb8df6010fe0ea0e63f3363e58a))
* ruff format in test_phase_hook_signature_consistency.py ([b3598d0](https://github.com/dcc-mcp/dcc-mcp-core/commit/b3598d0d0c9b2de3a446c9e0214e99d353254888))
* suppress cargo-deny advisory RUSTSEC-2026-{0002,0176,0177} blocking release ([97545b0](https://github.com/dcc-mcp/dcc-mcp-core/commit/97545b0e5e2fd162c3ac6819408d79fd066ce0d5))
* **test:** apply ruff format to phase hook signature test ([301771d](https://github.com/dcc-mcp/dcc-mcp-core/commit/301771d75976dad300a267d57b7f4527de397abb))
* **test:** relax phase hook signature assertion for optional context params ([be1cf8b](https://github.com/dcc-mcp/dcc-mcp-core/commit/be1cf8b5cc3f83dad42027ab1c06e38d27640835))
* unify registration hook contract — all phase helpers accept optional context ([95cdd41](https://github.com/dcc-mcp/dcc-mcp-core/commit/95cdd4101aaa6d5e90a5c576b79d8470740c2df5))
* update MockServer hook signatures to accept context ([d565cf0](https://github.com/dcc-mcp/dcc-mcp-core/commit/d565cf0138dd35a153841c2cefbbf14302d4fec7))


### Performance Improvements

* **catalog:** score by index, clone only final search page ([1e1e8b6](https://github.com/dcc-mcp/dcc-mcp-core/commit/1e1e8b63e00d4df750ad2815ca3dadba69077678))
* **scoring:** precompute FieldTokens at catalog load time ([#1774](https://github.com/dcc-mcp/dcc-mcp-core/issues/1774)) ([e25aa6f](https://github.com/dcc-mcp/dcc-mcp-core/commit/e25aa6f095ae15bbda8c417abfd64ffc13bf9972))


### Code Refactoring

* abstract host common modules ([045b508](https://github.com/dcc-mcp/dcc-mcp-core/commit/045b508ea704ca085e7d4249746be603b7f1e0b1))
* **gateway:** extract tools tests to tools_tests.rs to stay under 1500-line limit ([6504427](https://github.com/dcc-mcp/dcc-mcp-core/commit/6504427f86f18386006b13380aaf96a26a820a3b))
* shared builtin action registration pipeline ([298d8cc](https://github.com/dcc-mcp/dcc-mcp-core/commit/298d8cc5dbe7581ae6c67cbd6b9434fb4842e9b3))


### Documentation

* add phase hook signature consistency check to code-review checklist ([2270123](https://github.com/dcc-mcp/dcc-mcp-core/commit/2270123acee12fccb6c913fe24d9cded44423d26))

## [0.19.2](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.1...v0.19.2) (2026-06-30)


### Bug Fixes

* **ci:** retry ClawHub skill publish on transient embedding failures ([#1769](https://github.com/dcc-mcp/dcc-mcp-core/issues/1769)) ([7417966](https://github.com/dcc-mcp/dcc-mcp-core/commit/7417966d233f82f8f6e443e8412ce3f66566a6bf))
* **gateway:** compact kind=all search to stay within MCP token limits ([#1767](https://github.com/dcc-mcp/dcc-mcp-core/issues/1767)) ([6388695](https://github.com/dcc-mcp/dcc-mcp-core/commit/6388695cba09975bc37b85c09e6fc8ba036fa5ce))
* **introspect:** strip _meta from tool arguments ([#1768](https://github.com/dcc-mcp/dcc-mcp-core/issues/1768)) ([e0ada6f](https://github.com/dcc-mcp/dcc-mcp-core/commit/e0ada6f148cfb7c4f3f5990c1527550a91811c87))


### Code Refactoring

* shared builtin action registration pipeline ([#1771](https://github.com/dcc-mcp/dcc-mcp-core/issues/1771)) ([055439a](https://github.com/dcc-mcp/dcc-mcp-core/commit/055439a5d36358b47449a1a86915ba9088907be4))

## [0.19.1](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.19.0...v0.19.1) (2026-06-28)


### Features

* **gateway:** add marketplace WS bridge with JSON-RPC 2.0 protocol ([f7a03a9](https://github.com/dcc-mcp/dcc-mcp-core/commit/f7a03a925b68081bb10e220e88eed9d87268d2bb))
* **marketplace:** split skills marketplace into standalone web app ([#1762](https://github.com/dcc-mcp/dcc-mcp-core/issues/1762)) ([526d480](https://github.com/dcc-mcp/dcc-mcp-core/commit/526d4804aeddb9be5d5026d91dfa9fe3489d9426))


### Bug Fixes

* **gateway:** resolve gateway/app-ui DCC tool contract bugs (PIP-2420) ([#1759](https://github.com/dcc-mcp/dcc-mcp-core/issues/1759)) ([26a0543](https://github.com/dcc-mcp/dcc-mcp-core/commit/26a054381d22e36e5179637ee7622e7e54d66b32))
* **gateway:** resolve P1-P3 review findings on marketplace WS bridge ([e762f9e](https://github.com/dcc-mcp/dcc-mcp-core/commit/e762f9e57c90abb7b0807e021a82bc171e8a329f))


### Code Refactoring

* **admin-ui:** split large App.tsx and admin-ui-core.tsx into feature modules ([#1763](https://github.com/dcc-mcp/dcc-mcp-core/issues/1763)) ([96c8a60](https://github.com/dcc-mcp/dcc-mcp-core/commit/96c8a60bb3c5e3a1f70d068f9eaa94afa69e0520))


### Documentation

* document asset-import-contract in docs/guide (PIP-1824) ([479bd10](https://github.com/dcc-mcp/dcc-mcp-core/commit/479bd104880612d96c79ac325d02638084762b59))
* fix markdownlint errors in asset-import-contract.md (PIP-2433) ([2cbc49f](https://github.com/dcc-mcp/dcc-mcp-core/commit/2cbc49f7e21a57bff3f2b3f60329ba3cd1272259))
* fix markdownlint link fragments in asset-import-contract.md ([01c0467](https://github.com/dcc-mcp/dcc-mcp-core/commit/01c0467f2ed1c4d3c66a12eba45bc9a3e8b7104e))

## [0.19.0](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.39...v0.19.0) (2026-06-27)

### Features

* add ADR-010 Phase 1 jsonrpc wire types and stateless MCP service ([#1735](https://github.com/dcc-mcp/dcc-mcp-core/issues/1735)) ([a5ac3f2](https://github.com/dcc-mcp/dcc-mcp-core/commit/a5ac3f299039588e2c5b1ce81de52933fd4946c4))
* add gateway-controlled auto-update support across updater, gateway, CLI, and server ([de524a9](https://github.com/dcc-mcp/dcc-mcp-core/commit/de524a97999591506ceb80139669d48314bfe8c4))
* add shared gateway ensure primitives and gateway daemon restart support ([e21ab0f](https://github.com/dcc-mcp/dcc-mcp-core/commit/e21ab0f231600e339c61da57144545827d95861e), [de26e50](https://github.com/dcc-mcp/dcc-mcp-core/commit/de26e502700984a73ea4ed78432a8c687851ccb1))
* add cargo fmt pre-push hook and CI auto-fix for unformatted Rust ([#1744](https://github.com/dcc-mcp/dcc-mcp-core/issues/1744)) ([e1e9cb6](https://github.com/dcc-mcp/dcc-mcp-core/commit/e1e9cb620d4de7376e001d5bf54a0690f9dfeb37))

### Bug Fixes

* recover repository metadata to the published 0.18.39 state before the 0.19.0 release train ([#1752](https://github.com/dcc-mcp/dcc-mcp-core/issues/1752)) ([b3aaab1](https://github.com/dcc-mcp/dcc-mcp-core/commit/b3aaab1ed52b8d0f09c867d54a7f12efe694897b))
* hide Windows tasklist/taskkill console windows in gateway ensure process checks ([#1738](https://github.com/dcc-mcp/dcc-mcp-core/issues/1738)) ([ea94543](https://github.com/dcc-mcp/dcc-mcp-core/commit/ea94543b4506a6bebcc0e5f414cc546936d5636f))
* make cargo-deny advisory checks non-blocking while keeping bans, licenses, and sources blocking ([#1742](https://github.com/dcc-mcp/dcc-mcp-core/issues/1742)) ([045bc9d](https://github.com/dcc-mcp/dcc-mcp-core/commit/045bc9dab43da1089662a73d88bf9ff9e10ee848))
* install maturin before `vx just build` in the full Python matrix ([#1746](https://github.com/dcc-mcp/dcc-mcp-core/issues/1746)) ([1e36d27](https://github.com/dcc-mcp/dcc-mcp-core/commit/1e36d27a0ad8ab94a4cca64ad4ddc7907de542bd))
* upgrade pip before macOS Python 3.7 wheel smoke installs ([#1740](https://github.com/dcc-mcp/dcc-mcp-core/issues/1740)) ([d88d763](https://github.com/dcc-mcp/dcc-mcp-core/commit/d88d763ce2f70989cb37dfdf448159aa12cb14de))
* add release-please divergence and version-consistency gates to catch stale release branches ([d708a4f](https://github.com/dcc-mcp/dcc-mcp-core/commit/d708a4f36d97e602b5e62f4a7ec8a03eb135e115))

## [0.18.39](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.38...v0.18.39) (2026-06-22)


### Bug Fixes

* **gateway:** strip meta from mcp.arguments in suggested_post_load_next_step ([#1719](https://github.com/dcc-mcp/dcc-mcp-core/issues/1719)) ([efe83da](https://github.com/dcc-mcp/dcc-mcp-core/commit/efe83da7affa289b932b9f2adb9c00937cc68ffa)), closes [#1717](https://github.com/dcc-mcp/dcc-mcp-core/issues/1717)

## [0.18.38](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.37...v0.18.38) (2026-06-20)


### Bug Fixes

* support nested marketplace skills ([6d0a682](https://github.com/dcc-mcp/dcc-mcp-core/commit/6d0a6822db33fca18d12affb3be8bb3f14b7b2e4))


### Documentation

* guide skill dependency authoring ([cc48bef](https://github.com/dcc-mcp/dcc-mcp-core/commit/cc48bef7f67b6cebde6dc652372122e93d2e75e0))

## [0.18.37](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.36...v0.18.37) (2026-06-20)


### Features

* add admin memory management ([e1493eb](https://github.com/dcc-mcp/dcc-mcp-core/commit/e1493ebb5ec67cc7803c1faacbdc174cc95edc93))

## [0.18.36](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.35...v0.18.36) (2026-06-19)


### Features

* add asset-source skill and demo docs for cross-DCC asset import (PIP-1833) ([44495be](https://github.com/dcc-mcp/dcc-mcp-core/commit/44495bed99653ad9065cb7ab86f3a585d6f67bb4))
* implement asset_import contract module (GH-1698) ([13a004b](https://github.com/dcc-mcp/dcc-mcp-core/commit/13a004be2d104bf79f11f6c79d905c76e596a268))


### Bug Fixes

* add CREATE_NO_WINDOW to subprocess calls that spawn console-subsystem binaries ([3cab75a](https://github.com/dcc-mcp/dcc-mcp-core/commit/3cab75a139a600b0c938c68af67b124eb2bb9947))
* **gateway:** route skill lifecycle dispatch through MCP URL when discovery URL is missing ([#1701](https://github.com/dcc-mcp/dcc-mcp-core/issues/1701)) ([195e734](https://github.com/dcc-mcp/dcc-mcp-core/commit/195e73417b67522794201798b1740f8aa0669baf))
* increase timing tolerance in test_guardian_run_continues_after_exception for slow macOS ARM runners ([0c5e2dd](https://github.com/dcc-mcp/dcc-mcp-core/commit/0c5e2dd5803f3a0d84447286152643e03345f4de))
* replace _wait_until busy-polling with Event.wait() in guardian test ([1f1f621](https://github.com/dcc-mcp/dcc-mcp-core/commit/1f1f6218665f4dbac3cef484a8b0c7c2d02cd115))
* resolve ruff lint issues in asset_import.py ([a604299](https://github.com/dcc-mcp/dcc-mcp-core/commit/a60429904b68e28115ad648222714cb3547af04f))
* resolve ruff lint issues in test_asset_import_contract.py ([d5cc2d9](https://github.com/dcc-mcp/dcc-mcp-core/commit/d5cc2d9208a1b2f5959f070a5ce365b7261c269d))
* ruff format asset_import.py ([9891e23](https://github.com/dcc-mcp/dcc-mcp-core/commit/9891e237ce75b8b4c5e8e05ad4948a91f429abdd))


### Code Refactoring

* split oversized cleanup targets ([b43114a](https://github.com/dcc-mcp/dcc-mcp-core/commit/b43114a50eb2321be12867ce32aef786c7b4230e))

## [0.18.35](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.34...v0.18.35) (2026-06-18)


### Bug Fixes

* cache generated skill schemas ([0646863](https://github.com/dcc-mcp/dcc-mcp-core/commit/0646863836476d248549a12a9f887a2f358c539a))
* **core:** prevent YAML skill overwrite of builtin diagnostic tools ([#1703](https://github.com/dcc-mcp/dcc-mcp-core/issues/1703)) ([22cebef](https://github.com/dcc-mcp/dcc-mcp-core/commit/22cebef2c38c7a5ca6169d00605beb2afa749fc4)), closes [#1696](https://github.com/dcc-mcp/dcc-mcp-core/issues/1696)
* deduplicate schema-generation warnings to prevent log flooding ([#1700](https://github.com/dcc-mcp/dcc-mcp-core/issues/1700)) ([30992b2](https://github.com/dcc-mcp/dcc-mcp-core/commit/30992b264f7a7d8bfa92c50a3534b9c9f3c98e3e)), closes [#1695](https://github.com/dcc-mcp/dcc-mcp-core/issues/1695)
* **skills:** remove unused find_helper_script that caused compilation error ([96e98bd](https://github.com/dcc-mcp/dcc-mcp-core/commit/96e98bd08b9f7ccffa830302b28dd399c9023e68))

## [0.18.34](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.33...v0.18.34) (2026-06-18)


### Bug Fixes

* **gateway:** prevent discovery queries to dispatch-only sidecars ([2a6333a](https://github.com/dcc-mcp/dcc-mcp-core/commit/2a6333a6e0afb6f022a5ff21dbd9a9c85686ba50))

## [0.18.33](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.32...v0.18.33) (2026-06-17)


### Bug Fixes

* **skills:** fix flaky embedded helper fallback test by removing global state manipulation ([9cc9283](https://github.com/dcc-mcp/dcc-mcp-core/commit/9cc9283992f7c4e37a594bbc232c93a6d9af40a3))

## [0.18.32](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.31...v0.18.32) (2026-06-16)


### Documentation

* fix stale package counts, Python version range, and version examples ([#1688](https://github.com/dcc-mcp/dcc-mcp-core/issues/1688)) ([0d4aa69](https://github.com/dcc-mcp/dcc-mcp-core/commit/0d4aa690070c06cd310468ac2d2896a5fcbd2546))
* sync README_zh bundled skills table and remove stale pip install -e . hints ([#1690](https://github.com/dcc-mcp/dcc-mcp-core/issues/1690)) ([01f9b03](https://github.com/dcc-mcp/dcc-mcp-core/commit/01f9b03617d3c25ece73efce9e76c0a7f78155dc))

## [0.18.31](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.30...v0.18.31) (2026-06-16)


### Bug Fixes

* **skills:** embed generate_input_schema.py into binary to fix schema gen in production ([#1687](https://github.com/dcc-mcp/dcc-mcp-core/issues/1687)) ([30249bb](https://github.com/dcc-mcp/dcc-mcp-core/commit/30249bb49ea9ded8463d39f245f17d4c219f597f))


### Documentation

* **catalog:** update photoshop adapter entry with setup tag and installer docs URL ([076145b](https://github.com/dcc-mcp/dcc-mcp-core/commit/076145bd2cccc4c935eb7950d02f2f76c12ec5e4))

## [0.18.30](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.29...v0.18.30) (2026-06-16)


### Bug Fixes

* **release:** isolate release workflow concurrency from other CI ([e3ea411](https://github.com/dcc-mcp/dcc-mcp-core/commit/e3ea4115dcbb43793d825fe304583fc1e945cf02))
* run ruff format on test_gateway_facade_aggregation.py ([8a62e08](https://github.com/dcc-mcp/dcc-mcp-core/commit/8a62e085934f4a73e105819e65f8543066614ff6))
* **test:** replace fixed sleep with polling in facade_cluster fixture ([9e22fa2](https://github.com/dcc-mcp/dcc-mcp-core/commit/9e22fa25f79851c5a24caf685d5847d8f13ceb40))

## [0.18.29](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.28...v0.18.29) (2026-06-15)


### Documentation

* document search_tools multi-word phrase matching ([fbbf8e4](https://github.com/dcc-mcp/dcc-mcp-core/commit/fbbf8e45b9545c4a3af38f5752c8cf84a13412e8))

## [0.18.28](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.27...v0.18.28) (2026-06-15)


### Bug Fixes

* align skill version diagnostics ([06a156c](https://github.com/dcc-mcp/dcc-mcp-core/commit/06a156cb2829395971dfb23fb6f1836ecf468a91))

## [0.18.27](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.26...v0.18.27) (2026-06-15)


### Bug Fixes

* preserve sidecar discovery endpoint ([513c5bb](https://github.com/dcc-mcp/dcc-mcp-core/commit/513c5bbe3005495641f07983449d86deb5ab45ee))

## [0.18.26](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.25...v0.18.26) (2026-06-14)


### Bug Fixes

* accept **kwargs in infra skill wrappers for in-process execution ([ef60f0b](https://github.com/dcc-mcp/dcc-mcp-core/commit/ef60f0b83ed613db79464f112373f28fb67a0398))
* cargo fmt --check compliance for discovery.rs ([ed7062c](https://github.com/dcc-mcp/dcc-mcp-core/commit/ed7062cab08b0c7614c00b267106219c64bcd73a))
* **http-server:** search_tools natural-language phrase matching ([#1667](https://github.com/dcc-mcp/dcc-mcp-core/issues/1667)) ([30e522a](https://github.com/dcc-mcp/dcc-mcp-core/commit/30e522a652888b65b589cf6289f1172be3fadf6a))
* remove stale args.* references in dcc-diagnostics kwargs path ([fb3d436](https://github.com/dcc-mcp/dcc-mcp-core/commit/fb3d4363dd02df3b1f186ba7bf1b4ceca3acc6dc))
* skip guardian test on Windows + py3.14 to unblock PR ([561258d](https://github.com/dcc-mcp/dcc-mcp-core/commit/561258d432b832c75df5184293f7fd2a1e8b64b3))


### Documentation

* document CLI standalone ZIP bundle ([#1651](https://github.com/dcc-mcp/dcc-mcp-core/issues/1651) follow-up) ([d296337](https://github.com/dcc-mcp/dcc-mcp-core/commit/d2963377603e663b46599f1a788d6658f4cad591))

## [0.18.25](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.24...v0.18.25) (2026-06-14)


### Bug Fixes

* index loaded skill tools after gateway load ([706eb20](https://github.com/dcc-mcp/dcc-mcp-core/commit/706eb203f131e1a52983e8aab366d8834ee1e4bc))

## [0.18.24](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.23...v0.18.24) (2026-06-14)


### Bug Fixes

* cargo fmt formatting in skill_mgmt.rs and refresh.rs ([56e86cc](https://github.com/dcc-mcp/dcc-mcp-core/commit/56e86cc92a4f5ef4a847be4cbee2cd6b484b293c))
* cargo fmt import ordering in buffer.rs ([346fad7](https://github.com/dcc-mcp/dcc-mcp-core/commit/346fad7d10fcd0d1180a3b5134e1a6dca1987f3c))
* cargo fmt in tests.rs from regresion test commit ([1b2925e](https://github.com/dcc-mcp/dcc-mcp-core/commit/1b2925e1f53418808705562c2255a480c4616bc2))
* gate admin-only gateway code ([a20e27e](https://github.com/dcc-mcp/dcc-mcp-core/commit/a20e27e427bb2c4e3160babdafef16bcb2c093dc))
* **gateway:** inject load_skill tools directly into capability index ([#1659](https://github.com/dcc-mcp/dcc-mcp-core/issues/1659)) ([fa309ef](https://github.com/dcc-mcp/dcc-mcp-core/commit/fa309ef63efed7c74aa362cc75b3d1ebf1986021))
* make release webhook notification optional ([62482f1](https://github.com/dcc-mcp/dcc-mcp-core/commit/62482f18cf270d428938e0ed77e01e04d2a174cc))
* preserve index on refresh_instance error, add regression test ([ae648e2](https://github.com/dcc-mcp/dcc-mcp-core/commit/ae648e2b2501f7342f4cc5e648e828d10e64f9e5)), closes [#1659](https://github.com/dcc-mcp/dcc-mcp-core/issues/1659)
* regenerate workspace-hack after bytemuck dependency introduction ([14229ea](https://github.com/dcc-mcp/dcc-mcp-core/commit/14229ea26f16fa2137c6c7ff22517d702bd4a019))
* remove deprecated Python::is_initialized() for pyo3 0.28 compat ([8c477c6](https://github.com/dcc-mcp/dcc-mcp-core/commit/8c477c64bb605650d37bf7383d5d2a92dee5263e))
* suppress clippy too_many_arguments on refresh_instance (8 params) ([1b8b69c](https://github.com/dcc-mcp/dcc-mcp-core/commit/1b8b69c905e5d5a08ef33d3b1b7e5050e4983f6c))


### Code Refactoring

* Phase 1 unsafe cleanup — shared test-utils crate, bytemuck shm, safe pyo3 API ([8090d55](https://github.com/dcc-mcp/dcc-mcp-core/commit/8090d559eedd5923c0af40d5f6f2d504880acac5))
* Phase 2 unsafe cleanup — Send/Sync derive, EnvVarsGuard shared ([#1660](https://github.com/dcc-mcp/dcc-mcp-core/issues/1660)) ([d1a5a95](https://github.com/dcc-mcp/dcc-mcp-core/commit/d1a5a9554e390d46fbfe37079134155cbb583b9b))

## [0.18.23](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.22...v0.18.23) (2026-06-13)


### Bug Fixes

* harden admin integrations ([f319719](https://github.com/dcc-mcp/dcc-mcp-core/commit/f3197195eb84511a791b03b33b783934cf3a0110))
* preserve wecom webhook on partial save ([8441f9f](https://github.com/dcc-mcp/dcc-mcp-core/commit/8441f9ffeadabd506178f0b9fe240d4fd3391cb5))
* resolve ruff lint violations in _registration.py ([9de2827](https://github.com/dcc-mcp/dcc-mcp-core/commit/9de2827d6e0847088389637bbe27d1fb9b87ab00))
* split admin integration module ([8830544](https://github.com/dcc-mcp/dcc-mcp-core/commit/8830544cf588208ecaf30cc0273ca47dc77b6805))
* surface gateway load skill backend failures ([0df8e56](https://github.com/dcc-mcp/dcc-mcp-core/commit/0df8e56dfa9cf11c1c6cf1ee6b5495baffd9d1bc))

## [0.18.22](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.21...v0.18.22) (2026-06-13)


### Features

* add CLI standalone ZIP bundle and update manifest to release pipeline ([92fbd5a](https://github.com/dcc-mcp/dcc-mcp-core/commit/92fbd5a6f8a95250a4ac54037f06b5df7d1b260d))


### Bug Fixes

* apply ruff format to generate_update_manifest.py ([1447f03](https://github.com/dcc-mcp/dcc-mcp-core/commit/1447f03aff3d74b3efa13dfd759fad6344b82994))
* auto-ensure gateway for cli control ([d67af5a](https://github.com/dcc-mcp/dcc-mcp-core/commit/d67af5af6e4aa592346d8e468ebb5dfcdf7ea398))
* **ci:** add retry with exponential backoff for Multica 429 in publish workflow ([7e6f52f](https://github.com/dcc-mcp/dcc-mcp-core/commit/7e6f52f28f2b677ac1d826993b9a40fd92416c68))
* ensure gateway before local cli list ([80e8699](https://github.com/dcc-mcp/dcc-mcp-core/commit/80e8699bab3e967f7af1663cd04cdc89afd8333b))
* polish admin select controls ([1935f58](https://github.com/dcc-mcp/dcc-mcp-core/commit/1935f5833ce512660dd8fb0221b2c0f7fac77075))
* resolve ruff lint issues in update manifest generator ([c018300](https://github.com/dcc-mcp/dcc-mcp-core/commit/c018300fa28f4c7f89285e6f5c708167d13420a7))
* ruff D413 - blank line after Returns section content ([eebff1d](https://github.com/dcc-mcp/dcc-mcp-core/commit/eebff1d599d0d537c8012982398592224120698e))
* stabilize cli registry e2e ([540fd3d](https://github.com/dcc-mcp/dcc-mcp-core/commit/540fd3d392bbf30d5a297d2fb8af9492e4f2bccc))
* use instance server version for updates ([009ee8a](https://github.com/dcc-mcp/dcc-mcp-core/commit/009ee8aa8d3bbbca1d421df44167ed4867739870))

## [0.18.21](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.20...v0.18.21) (2026-06-12)


### Features

* **cli:** add local-first gateway control ([0ef32f9](https://github.com/dcc-mcp/dcc-mcp-core/commit/0ef32f906a128b30f51b9ca4d3ca2f4b98a87baf))
* improve admin control plane ([dc45ce1](https://github.com/dcc-mcp/dcc-mcp-core/commit/dc45ce1be775c9b2bc31d69d6a32eda31f2d6a13))


### Bug Fixes

* harden cli gateway stop and local search ([2517ebd](https://github.com/dcc-mcp/dcc-mcp-core/commit/2517ebdc267934efd92f06be15f8d0f447dbfeaa))
* isolate sidecar early-exit log tails ([12007f8](https://github.com/dcc-mcp/dcc-mcp-core/commit/12007f89cad40c836ed129ca46e1d4a604ea6820))
* resolve admin ci failures ([e15362b](https://github.com/dcc-mcp/dcc-mcp-core/commit/e15362b3159147f2a60cb89b038e8b72d362c810))
* surface sidecar early-exit diagnostics ([0d5c01d](https://github.com/dcc-mcp/dcc-mcp-core/commit/0d5c01d756058f5caf80983d166921d7a111f425))
* validate sidecar instance ids ([51ce6eb](https://github.com/dcc-mcp/dcc-mcp-core/commit/51ce6ebe8f9eb2c1fdfbeb0cc007918cfe41790a))

## [0.18.20](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.19...v0.18.20) (2026-06-11)


### Features

* add server release bundles ([2139b01](https://github.com/dcc-mcp/dcc-mcp-core/commit/2139b01a5fa7c920df593092b2b85d27c368c087))


### Bug Fixes

* improve gateway sidecar diagnostics ([6045d19](https://github.com/dcc-mcp/dcc-mcp-core/commit/6045d19eadc06bcb309027c2002098d6b829b996))

## [0.18.19](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.18...v0.18.19) (2026-06-11)


### Bug Fixes

* resolve packaged gateway binary ([039c062](https://github.com/dcc-mcp/dcc-mcp-core/commit/039c062bc036543f0ac8be899ddeb5db7b84190a))

## [0.18.18](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.17...v0.18.18) (2026-06-11)


### Features

* **marketplace:** add add-repo command for direct GitHub install (PIP-1377) ([e892e48](https://github.com/dcc-mcp/dcc-mcp-core/commit/e892e480b0059a62268d6a6dac610b7a372b7c0c))


### Bug Fixes

* clippy warnings for Rust 1.96 — needless_borrows_for_generic_args and let_and_return ([30a39ad](https://github.com/dcc-mcp/dcc-mcp-core/commit/30a39ad984c451b66bbe61f0d683c7cbc5e3370f))


### Documentation

* document auto-update, --restart, install --execute, gateway-ensure crate, and marketplace slide-out ([232479c](https://github.com/dcc-mcp/dcc-mcp-core/commit/232479c28eda613ea51e13cb1e17ae8f0a11f387))

## [0.18.17](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.16...v0.18.17) (2026-06-10)


### Features

* **dcc-mcp-updater, gateway, cli, server:** add gateway-controlled auto-update mechanism ([4d10fd1](https://github.com/dcc-mcp/dcc-mcp-core/commit/4d10fd19273fcac1a6507eae9fccd2f3da2762e3))


### Bug Fixes

* **ci, media:** add py314 coverage and portable ffmpeg flags ([b40dfda](https://github.com/dcc-mcp/dcc-mcp-core/commit/b40dfda22c8d1cf50b359d77351f76717de83fe2))
* **ci:** explicitly install lightningcss native module after npm ci ([a906380](https://github.com/dcc-mcp/dcc-mcp-core/commit/a906380d307e2aae792e540d70dccd86737436f2))
* **cli, fmt, clippy:** fix lint errors and apply cargo fmt ([5609cbf](https://github.com/dcc-mcp/dcc-mcp-core/commit/5609cbf046825469549a78e8aa8d4e8592d9aef3))
* **gateway:** align daemon keepalive liveness ([eb1f92d](https://github.com/dcc-mcp/dcc-mcp-core/commit/eb1f92d3c1c7dbd97201825cd434ae096ff30448))
* **updater, gateway, cli:** address PR review issues ([a9b0279](https://github.com/dcc-mcp/dcc-mcp-core/commit/a9b02798bc198d31fc36a7ba065d2440952a506d))

## [0.18.16](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.15...v0.18.16) (2026-06-10)


### Features

* add --restart flag to dcc-mcp-server gateway daemon ([bd94731](https://github.com/dcc-mcp/dcc-mcp-core/commit/bd947310b07089b8b4c145efe8c0950765fe50ad))
* **admin-ui:** Phase 1 panel consolidation — Discover/Overview/Traces sub-tabs ([9ec9d75](https://github.com/dcc-mcp/dcc-mcp-core/commit/9ec9d75689306c9b30f1bface1cdf4807ff102c8))
* **admin:** slide-out detail panel for installed marketplace packages ([bc3863f](https://github.com/dcc-mcp/dcc-mcp-core/commit/bc3863f610211227170de60c8c0a527908db765c))
* **cli:** implement install --execute with consent gating and rollback ([c60d2f0](https://github.com/dcc-mcp/dcc-mcp-core/commit/c60d2f0d4188adcfaf260e3252299f51ea289b2f))
* **cli:** implement install --execute with InstallStepAction, consent gating, and rollback ([e30db34](https://github.com/dcc-mcp/dcc-mcp-core/commit/e30db3484b8fbd311d175530589bf4eebfef8339))
* **cli:** implement three-layer gateway binary discovery ([9a0e600](https://github.com/dcc-mcp/dcc-mcp-core/commit/9a0e600e0b668f034c84204f68d7b7c8b805efbf))
* **core:** add exception protection and watchdog for gateway guardian ([134e783](https://github.com/dcc-mcp/dcc-mcp-core/commit/134e783654ce45590319b40f43c764082a192434))
* **core:** add watchdog for Rust gateway guardian in sidecar ([6646eb8](https://github.com/dcc-mcp/dcc-mcp-core/commit/6646eb877dbf0171981d78ab814770690e43edb1))
* extract shared gateway ensure crate ([efe247f](https://github.com/dcc-mcp/dcc-mcp-core/commit/efe247f6bcdd2d06993d99ead3e06d7e39f61c2f))
* reduce gateway guardian watchdog interval from 60s to 15s with immediate retry ([9db3af7](https://github.com/dcc-mcp/dcc-mcp-core/commit/9db3af76d5b3ef9c6e8ed6ceaf8f977f3c6a09da))
* **skills:** integrate gateway ensure into dcc-cli-gateway skill ([d8e0c3b](https://github.com/dcc-mcp/dcc-mcp-core/commit/d8e0c3b7ff448b13657c4f3dfbc3a0125101776b))


### Bug Fixes

* **admin-ui:** resolve TypeScript errors in panel consolidation ([1d8095d](https://github.com/dcc-mcp/dcc-mcp-core/commit/1d8095d03cc90a94949b1b006411a04b9f7cd2fd))
* apply cargo fmt and ruff format for CI formatting checks ([706bc06](https://github.com/dcc-mcp/dcc-mcp-core/commit/706bc06780151659a1864cdf2ff61a4cc782f52a))
* cargo fmt formatting for gateway_discovery.rs ([ad02358](https://github.com/dcc-mcp/dcc-mcp-core/commit/ad02358467ef2c7f334c26cf96f88e75d1e7ef23))
* cargo fmt formatting for install.rs ([106a686](https://github.com/dcc-mcp/dcc-mcp-core/commit/106a6868ea2c60f447af59f74ec3badd7da38384))
* **ci:** pin build-wheel windows runner to windows-2022 ([66bcb33](https://github.com/dcc-mcp/dcc-mcp-core/commit/66bcb33455668b260bb204b7b9a9d695dc8699dd))
* **ci:** use any() in release asset pattern matching to fix false timeout ([bfc05d8](https://github.com/dcc-mcp/dcc-mcp-core/commit/bfc05d86e5597b1ebdc4dff9364802b37f78973f))
* collapse nested if-let in rollback_all (clippy::collapsible_if) ([a184acc](https://github.com/dcc-mcp/dcc-mcp-core/commit/a184acc7eb2641b4a264c3d44e5836621a21fac9))
* **gateway-ensure:** collapse nested if to fix clippy collapsible_if ([cdf8961](https://github.com/dcc-mcp/dcc-mcp-core/commit/cdf8961ef176fecdcd90b1ea159243c212296777))
* **gateway:** restructure _LaunchLock.acquire to reduce TOCTOU windows ([45f83e4](https://github.com/dcc-mcp/dcc-mcp-core/commit/45f83e430d1e17e085d4c7090ce615d275467b82))
* increase probe wait time in flaky test to avoid macOS CI timing ([2949828](https://github.com/dcc-mcp/dcc-mcp-core/commit/294982875760afaa486e3e1c96ad3c3d8fe37e05))
* lint errors in Maya E2E tests (D403 docstring caps + F841 unused var) ([77bb21c](https://github.com/dcc-mcp/dcc-mcp-core/commit/77bb21c34551aceb1e04133080aecd8b8b1c7dd1))
* **p0-3:** add Python-side version-aware gateway takeover ([37a2cf3](https://github.com/dcc-mcp/dcc-mcp-core/commit/37a2cf3cb51e6783df47d8ee0d56be404816925a))
* **p0-3:** resolve merge conflict and ruff format ([9895e24](https://github.com/dcc-mcp/dcc-mcp-core/commit/9895e24e40cf22d53eed6768c5969417c43bf199))
* pivot install --execute to marketplace.json data source ([16b8d69](https://github.com/dcc-mcp/dcc-mcp-core/commit/16b8d697868dddec0006af87a92bbbfe7d4bd01c))
* prevent silent embedded-fallback after gateway daemon ensure fails ([e01d06d](https://github.com/dcc-mcp/dcc-mcp-core/commit/e01d06d33562df2e14776eac6c06e396bf74fc7f))
* remove trailing blank line to satisfy cargo fmt ([de967d7](https://github.com/dcc-mcp/dcc-mcp-core/commit/de967d76fda7d6e15360390cbf2cff5a752a1e73))
* remove trailing semicolon in AlreadyExists branch to return Result ([0104f35](https://github.com/dcc-mcp/dcc-mcp-core/commit/0104f35d5937c4f3e2fa167e888194f676d9a1ca))
* replace unwrap_or_else closure with block in sidecar launcher ([2ffe396](https://github.com/dcc-mcp/dcc-mcp-core/commit/2ffe396d7941f9720671d309ad73b54124d9fc5d))
* replace unwrap_or_else with unwrap_or in gateway_launch_lock_stale_after ([ba4024d](https://github.com/dcc-mcp/dcc-mcp-core/commit/ba4024d0e7d00d7d0e7af864ec90e744f0b7af1b))
* resolve clippy warnings — unneeded return and unnecessary closure ([e3d367b](https://github.com/dcc-mcp/dcc-mcp-core/commit/e3d367baed2ff8e2f1afc982b82a80fae8a145a6))
* resolve E402 lint errors by moving imports to top of file ([76ae900](https://github.com/dcc-mcp/dcc-mcp-core/commit/76ae900d38d72b4e4700bcfc9f90751b900546d8))
* restore return keyword in lock-acquire double-check block ([dba8811](https://github.com/dcc-mcp/dcc-mcp-core/commit/dba8811ee75f763e80096821de11ca501a742611))
* restore return keywords for early health-check returns ([04a1c0d](https://github.com/dcc-mcp/dcc-mcp-core/commit/04a1c0d6b7f8a59ed935f23fd3aea9562c9e7518))
* restore version to 0.18.15 (x-release-please-version) ([e50eb6f](https://github.com/dcc-mcp/dcc-mcp-core/commit/e50eb6f89e86d9ca055cb87f05963c4356a5d6b7))
* ruff format on Maya E2E tests ([6807f85](https://github.com/dcc-mcp/dcc-mcp-core/commit/6807f85e877a4696736bf6fd727a55f091ad2f8e))
* rustfmt, rename push_arg, remove restart_spawn_fresh, add pre-push fmt ([941621d](https://github.com/dcc-mcp/dcc-mcp-core/commit/941621d21292807af74ef10bcfcc2b4a402e4bd8))
* set DCC_MCP_MARKETPLACE_NO_DEFAULT_SOURCES=1 in ScopedMarketplaceInstallRoot ([6f83f56](https://github.com/dcc-mcp/dcc-mcp-core/commit/6f83f5649aea9dfac76416d14f56affdfd0d686d))
* **sidecar:** abort old guardian before replacing in watchdog restart ([010d198](https://github.com/dcc-mcp/dcc-mcp-core/commit/010d198362c4413753bbc49bb581aa534403cb45))
* **skills:** eliminate env var race condition in resolve_registry_dcc_type tests ([8803a86](https://github.com/dcc-mcp/dcc-mcp-core/commit/8803a86f962df09c45b3900f4c491bf46e13174e))
* **skills:** eliminate env var race condition in resolve_registry_dcc_type tests ([598361d](https://github.com/dcc-mcp/dcc-mcp-core/commit/598361dd188cd9f3befe75ccb160873e531c7393))
* **transport:** add dual-format SystemTime deserializer and defensive parse fallback ([68cafc2](https://github.com/dcc-mcp/dcc-mcp-core/commit/68cafc2fb453a958e7c2ce9caedb4ad5b4753c47))
* unify concurrent gateway ensure timeout and lock-loser wait logic ([bd7504f](https://github.com/dcc-mcp/dcc-mcp-core/commit/bd7504f0d8e032b126243cd6460ac83d498ceadc))
* update bundled catalog test to use photoshop (infra-only, no install metadata) ([a6c5117](https://github.com/dcc-mcp/dcc-mcp-core/commit/a6c51174122540aec3f42ab3799020e52960ef79))


### Documentation

* add gateway ensure lifecycle commands, marketplace source management, and AGENTS marketplace skill references ([07de3e1](https://github.com/dcc-mcp/dcc-mcp-core/commit/07de3e1fda867df39f2900dc04ba45b655b22f95))

## [0.18.15](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.14...v0.18.15) (2026-06-08)


### Bug Fixes

* **ci:** increase release asset verification retries to 20 and add diagnostic logging ([ed91306](https://github.com/dcc-mcp/dcc-mcp-core/commit/ed913068b0e2102afaf56faed0387407f08379c3))

## [0.18.14](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.13...v0.18.14) (2026-06-08)


### Features

* **core:** extract shared registration phase pipeline from Maya adapter ([99bb2ef](https://github.com/dcc-mcp/dcc-mcp-core/commit/99bb2ef62134ecd0246e383794853c67a80f71c5))


### Bug Fixes

* resolve ruff lint/format errors in _registration.py ([74dac34](https://github.com/dcc-mcp/dcc-mcp-core/commit/74dac3450fe3e7b9ea7c9037a7dec02d717023db))

## [0.18.13](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.12...v0.18.13) (2026-06-08)


### Features

* **admin-ui:** add marketplace source management, update flow, force install, and structured error display ([83d3b5f](https://github.com/dcc-mcp/dcc-mcp-core/commit/83d3b5f1acb8a385fa354a7dda686abdfbea90db))


### Bug Fixes

* **admin-ui:** replace isLoading with isPending for mutation result ([80ac6cf](https://github.com/dcc-mcp/dcc-mcp-core/commit/80ac6cf93dd0b769417aed9ff14f8d621229fdee))
* **ci:** skip npm ci on macOS rust-check — use prebuilt admin UI artifact ([4670ea1](https://github.com/dcc-mcp/dcc-mcp-core/commit/4670ea10d09ad6692370dd994d158b769b6e49b1))
* **ci:** upload build-wheels artifacts directly to GitHub Release ([ed6fe5b](https://github.com/dcc-mcp/dcc-mcp-core/commit/ed6fe5b26d69adeb8b6b022c1e7c42e8d8ba68e9))
* **release:** upload dcc_mcp_core wheels to GitHub Release per-platform ([39e1662](https://github.com/dcc-mcp/dcc-mcp-core/commit/39e16629c380c080b9ca77906abcf0bd87db7f0b))


### Code Refactoring

* **core:** extract shared _lazy.py helper for lazy-import scaffolding ([3df68c3](https://github.com/dcc-mcp/dcc-mcp-core/commit/3df68c3e680fa8eeaa0d2a5c8a5d8a54d6fc85d6))
* **core:** split DccServerBase into 4 seam controllers (PIP-688) ([1e470ff](https://github.com/dcc-mcp/dcc-mcp-core/commit/1e470ff1d926c949f69aa07706f911ba1b2dded9))

## [0.18.12](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.11...v0.18.12) (2026-06-08)


### Features

* **admin-ui:** add Panel type extension, URL alias infrastructure, and tab query readers ([fd18d89](https://github.com/dcc-mcp/dcc-mcp-core/commit/fd18d89ac88984d2cd8a2e71f2298b929eb77d25))
* **catalog:** extend install schema with pip package support ([04a3f27](https://github.com/dcc-mcp/dcc-mcp-core/commit/04a3f27d4222053d7d88800de5b5215281dc44d4))
* **cli:** add `gateway ensure|start|stop|status` lifecycle commands ([ee342bc](https://github.com/dcc-mcp/dcc-mcp-core/commit/ee342bc48085f641da7e3b095cbeb525aa2bfe12))
* **skills:** add marketplace-publish-extension skill package ([6d9894f](https://github.com/dcc-mcp/dcc-mcp-core/commit/6d9894fff675111889965ac672d280974036451d))
* **skills:** add marketplace-publish-extension skill package ([278918d](https://github.com/dcc-mcp/dcc-mcp-core/commit/278918da8a2d31e3ca9372df291ee1250637df75))
* **skills:** add marketplace-publish-extension skill package ([a63b4f4](https://github.com/dcc-mcp/dcc-mcp-core/commit/a63b4f4cf4a679725014b856e9d0c013b89801c5))
* **skills:** formalize marketplace-create-extension and marketplace-publish-extension to skills/ ([a9633d7](https://github.com/dcc-mcp/dcc-mcp-core/commit/a9633d7066c255bdbc6295894378df887ef62cb7))
* **skills:** formalize marketplace-create-extension and marketplace-publish-extension to skills/ ([f096d21](https://github.com/dcc-mcp/dcc-mcp-core/commit/f096d210876d7812391f91369cebdcca90104047))
* **skills:** formalize marketplace-create-extension and marketplace-publish-extension to skills/ ([cb13d83](https://github.com/dcc-mcp/dcc-mcp-core/commit/cb13d83e48f2f37453472b436878896c4d8b426f))


### Bug Fixes

* cargo fmt import ordering in capability/index.rs ([e4b3c9e](https://github.com/dcc-mcp/dcc-mcp-core/commit/e4b3c9e32c80c185bbd1022aa71d4c957893f437))
* **ci:** remove continue-on-error from reusable workflow job in release.yml ([fd00c37](https://github.com/dcc-mcp/dcc-mcp-core/commit/fd00c37cfd7742522181a7542959362c5492cdef))
* **test:** set is_gateway=True in crash_recovery_loop on_promote callback ([4545577](https://github.com/dcc-mcp/dcc-mcp-core/commit/4545577c3a10426dcb8933e00d3e78416e739ae2))


### Code Refactoring

* **capability:** consolidate dual compute_fingerprint into gateway-core ([467f0f7](https://github.com/dcc-mcp/dcc-mcp-core/commit/467f0f749d673b71367b91729ee1c7db300d2ca3))


### Documentation

* add Marketplace Panel and Admin Workflow sections to docs ([a165134](https://github.com/dcc-mcp/dcc-mcp-core/commit/a165134b0863559848772096e38c43b141586f93))
* align CLI references to CLI-first narrative with Python fallback positioning ([11b3d68](https://github.com/dcc-mcp/dcc-mcp-core/commit/11b3d688ac2defcfa74300eb6f5d70c07762b35c))
* **gateway:** add Maya rendering intent routing table to agent-workflows guide ([d41a736](https://github.com/dcc-mcp/dcc-mcp-core/commit/d41a736b4e826c3d8ad079ca3ecd0df6d35fbdc6))

## [0.18.11](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.10...v0.18.11) (2026-06-07)


### Features

* add marketplace-create-extension and formalize publish-extension skills ([#1564](https://github.com/dcc-mcp/dcc-mcp-core/issues/1564)) ([e5816b9](https://github.com/dcc-mcp/dcc-mcp-core/commit/e5816b9455cd1ef49eccfd6195594473c16e67c1))

## [0.18.10](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.9...v0.18.10) (2026-06-07)


### Features

* **admin-ui:** add marketplace detail modal and platform module ([262bf4d](https://github.com/dcc-mcp/dcc-mcp-core/commit/262bf4de5f9d27ada5faf9f294aa9385ccf8da83))
* **admin-ui:** add marketplace Playwright E2E test specs ([347389a](https://github.com/dcc-mcp/dcc-mcp-core/commit/347389aeb1d4a6655eb74cec6818b8c6f6498505))
* **catalog:** add dcc-mcp-maya-mgear entry ([676b1d8](https://github.com/dcc-mcp/dcc-mcp-core/commit/676b1d8c59a42756896eac9e6df94d1d55db1620))
* **gateway:** add dcc_types[] + tags_any OR filters to search ([b778a9e](https://github.com/dcc-mcp/dcc-mcp-core/commit/b778a9e42c199f05da2e782cc25567faa1ca6297))
* **skills:** add marketplace-publish-extension skill package ([500a010](https://github.com/dcc-mcp/dcc-mcp-core/commit/500a010cf637ea7adbb5fdc1a2e5271553b8fdb9))


### Bug Fixes

* deduplicate Qt dispatcher Python implementation ([d203895](https://github.com/dcc-mcp/dcc-mcp-core/commit/d2038954c31d7ef47bc0ddfb8f1e7e68f0896166))
* resolve TypeScript and markdown lint issues ([cffa316](https://github.com/dcc-mcp/dcc-mcp-core/commit/cffa316bba0c58ea22e07b2280a7cc422dcbb08e))
* sort imports in clawhub_sync.py (ruff I001) ([5f62525](https://github.com/dcc-mcp/dcc-mcp-core/commit/5f62525c23e2db7d976152c86bb831111da39b8a))
* tolerate versioned ClawHub duplicate error messages ([a44f7c2](https://github.com/dcc-mcp/dcc-mcp-core/commit/a44f7c2edc1018a4eb0e84697ab26687983705a6))
* tolerate versioned ClawHub duplicate errors ([b3483ad](https://github.com/dcc-mcp/dcc-mcp-core/commit/b3483adee9394a6ab1d988a78c4917434eb23b7d))

## [0.18.9](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.8...v0.18.9) (2026-06-07)


### Features

* extract shared dcc-mcp-marketplace crate ([#1537](https://github.com/dcc-mcp/dcc-mcp-core/issues/1537)) ([b6c3560](https://github.com/dcc-mcp/dcc-mcp-core/commit/b6c3560e982b1debd7002b980a2e4087785eb4d1))


### Bug Fixes

* disable gateway election for job persistence probe server ([56a5bf2](https://github.com/dcc-mcp/dcc-mcp-core/commit/56a5bf28f4ccccfff54d9cebbb85e32a2a10c34f))


### Documentation

* **adr:** add ADR-010 MCP 2026-07-28 dual-protocol migration strategy ([c7a61c2](https://github.com/dcc-mcp/dcc-mcp-core/commit/c7a61c251fb77fcb7db25a08ceccc8822d3bc112))
* **skills-creator:** correct tags_any/dcc_types as planned fields, not current ([966286c](https://github.com/dcc-mcp/dcc-mcp-core/commit/966286ca5c579e10a24cd56965ae5c7e07986d8b))

## [0.18.8](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.7...v0.18.8) (2026-06-07)


### Bug Fixes

* **ci:** add npm ci retry in build-wheel action for transient network errors ([cd020e2](https://github.com/dcc-mcp/dcc-mcp-core/commit/cd020e2e9b084594a2c088793cf6647855ccbc51))
* **gateway:** add abort_and_wait to GatewayHandle to prevent SIGABRT on shutdown ([5e152f8](https://github.com/dcc-mcp/dcc-mcp-core/commit/5e152f8a28a709a583a88c8e8cdd6ce09ff21dbb))
* **gateway:** add abort_and_wait to GatewayHandle to prevent SIGABRT on shutdown ([99eb553](https://github.com/dcc-mcp/dcc-mcp-core/commit/99eb553cf6aae0b87062fcd27d816a45a9e678de))

## [0.18.7](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.6...v0.18.7) (2026-06-06)


### Bug Fixes

* increase SSE notification budget for prompts watcher on slow CI runners ([#1542](https://github.com/dcc-mcp/dcc-mcp-core/issues/1542)) ([6f34229](https://github.com/dcc-mcp/dcc-mcp-core/commit/6f3422959ea9d5ab6fce69af36d236858788f04e))
* make --source exclusive and add icon to marketplace schema ([#1541](https://github.com/dcc-mcp/dcc-mcp-core/issues/1541)) ([8fb01f2](https://github.com/dcc-mcp/dcc-mcp-core/commit/8fb01f262e9ba722275ea5c6c30fd967b869e5ba))

## [0.18.6](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.5...v0.18.6) (2026-06-06)


### Features

* **marketplace:** CLI read-only commands with schema validation and multi-source merge ([beeea34](https://github.com/dcc-mcp/dcc-mcp-core/commit/beeea34e7a19dde49a4a0e20290a30ac99e3f5e6))


### Bug Fixes

* add icon field to CatalogEntry for compatibility with feat/marketplace-icon ([336a0fc](https://github.com/dcc-mcp/dcc-mcp-core/commit/336a0fc68dc25b25d1f548287e431aeb931b56e8))
* **ci:** isolate workflow_dispatch from push concurrency in release workflow ([792a1f7](https://github.com/dcc-mcp/dcc-mcp-core/commit/792a1f752a149e3db7bf3c56eee6d92cd50060e8))
* **ci:** scope cancel-in-progress to push events only in release concurrency ([588455f](https://github.com/dcc-mcp/dcc-mcp-core/commit/588455f4105148c77a7aeefb05e4e84e63333451))
* **ci:** set cancel-in-progress to true in release workflow concurrency ([a273a25](https://github.com/dcc-mcp/dcc-mcp-core/commit/a273a250294ebac7d2b545d4c79a25c6e20d2100))

## [0.18.5](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.4...v0.18.5) (2026-06-06)


### Bug Fixes

* **ci:** remove pull_request_target workflow for Sentry E2E on fork PRs ([#1535](https://github.com/dcc-mcp/dcc-mcp-core/issues/1535)) ([fa44899](https://github.com/dcc-mcp/dcc-mcp-core/commit/fa44899caaa6401bf7364449390549375d05b27c))

## [0.18.4](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.3...v0.18.4) (2026-06-06)


### Features

* **marketplace:** add icon field to CatalogEntry and admin UI cards ([3b40e89](https://github.com/dcc-mcp/dcc-mcp-core/commit/3b40e89016a55bb6b742fd28cad2290df8ff3e26))


### Bug Fixes

* **ci:** add pull_request_target workflow for Sentry E2E on fork PRs ([0db35c7](https://github.com/dcc-mcp/dcc-mcp-core/commit/0db35c799690fe8dee4c08e468b19449c4a82735))
* **marketplace:** cargo fmt ([03a3646](https://github.com/dcc-mcp/dcc-mcp-core/commit/03a36464d1fd7943c1aaeb7d7a8dafdd805cf8c1))
* **marketplace:** compact icon CSS to stay under 3000-line file-size gate ([2ad39b9](https://github.com/dcc-mcp/dcc-mcp-core/commit/2ad39b9517f21e5674e8f643d350112893229c94))
* **marketplace:** extract CSS to feature directory to stay under file-size gate ([fc645aa](https://github.com/dcc-mcp/dcc-mcp-core/commit/fc645aa50a3493810b662df0ffd22a4173e1efd5))
* **marketplace:** remove blank lines to pass 3000-line file-size gate ([ee1222c](https://github.com/dcc-mcp/dcc-mcp-core/commit/ee1222cb33dae8a414d94c4f8dd5ffa77fd5da92))
* **marketplace:** switch to letter fallback when icon image fails to load ([6d896bd](https://github.com/dcc-mcp/dcc-mcp-core/commit/6d896bdb295a0fbf5d311acd3e0315b07125ddfd))

## [0.18.3](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.2...v0.18.3) (2026-06-06)


### Features

* **admin-ui:** add integrations panel ([6e493a0](https://github.com/dcc-mcp/dcc-mcp-core/commit/6e493a0a1aca59d55b817aa6ff7957f39baf85a7))
* **gateway:** optimize discovery workflow ([880cc63](https://github.com/dcc-mcp/dcc-mcp-core/commit/880cc632422f586fc974f15b98b1cb8fd702ca83))
* **models:** add call_examples to describe responses ([ee534c4](https://github.com/dcc-mcp/dcc-mcp-core/commit/ee534c41d12c1d0667f3b7250af47a20f2014b68))


### Documentation

* add Admin Integrations configuration docs ([ee5bc18](https://github.com/dcc-mcp/dcc-mcp-core/commit/ee5bc18acffbbcc2bdb05ac20b3c5ed768629e7f))
* add FPT to compatibility matrix, mark pending adapter tags ([898ba2c](https://github.com/dcc-mcp/dcc-mcp-core/commit/898ba2c31deec2fb43c1ba74db1a4f270f933685))
* **skills-creator:** document gateway-facing tag taxonomy ([1755018](https://github.com/dcc-mcp/dcc-mcp-core/commit/1755018eaa5ee9e386d652d9df6ff3b35d7b8736))

## [0.18.2](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.1...v0.18.2) (2026-06-05)


### Bug Fixes

* **ci:** install Windows Python 3.7 for release wheels ([#1520](https://github.com/dcc-mcp/dcc-mcp-core/issues/1520)) ([a9e8ddd](https://github.com/dcc-mcp/dcc-mcp-core/commit/a9e8dddee03fbb6a5a2c739145fc6dcd3658f8f8))

## [0.18.1](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.18.0...v0.18.1) (2026-06-05)


### Bug Fixes

* remove openssl from server binary graph ([169283c](https://github.com/dcc-mcp/dcc-mcp-core/commit/169283c4160c59cf35e677f3b45fc3a9a1c82786))

## [0.18.0](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.17.56...v0.18.0) (2026-06-05)


### Features

* **admin-ui:** add Marketplace panel with per-DCC install/uninstall ([9bff7e5](https://github.com/dcc-mcp/dcc-mcp-core/commit/9bff7e5b44b8c6788d5e4e5e8a23de9e9fb93013))
* **daemon:** refactor gateway guardian to use launch_detached, add build_gateway_daemon_command ([#1509](https://github.com/dcc-mcp/dcc-mcp-core/issues/1509)) ([3a14199](https://github.com/dcc-mcp/dcc-mcp-core/commit/3a141992f83ef37006c0acc73bf146b53085444d))
* **gateway:** add _meta passthrough to adapter skill params + marketplace admin API endpoints ([6dca6ad](https://github.com/dcc-mcp/dcc-mcp-core/commit/6dca6ad71f8f875f2463a0960c23790f331bb1ee))
* **gateway:** passthrough bounded request meta ([bfbbd0a](https://github.com/dcc-mcp/dcc-mcp-core/commit/bfbbd0a241042779d30d6328f5c3faf3ee0bf0b9))
* **server:** add Sentry real-ingest E2E tests and CI job ([e63b4cc](https://github.com/dcc-mcp/dcc-mcp-core/commit/e63b4ccede62d6f1709e210d55e73b10ddedc2a8))
* **server:** Sentry error monitoring and webhook analytics documentation ([1010bb8](https://github.com/dcc-mcp/dcc-mcp-core/commit/1010bb84782247d38a4592375a7fe6527528e08b))


### Bug Fixes

* **gateway:** harden meta passthrough for CI ([8e063d2](https://github.com/dcc-mcp/dcc-mcp-core/commit/8e063d2590f9f5559b044dde8bda3ba21b8b2a3c))


### Documentation

* add adapter release train onboarding docs ([197d124](https://github.com/dcc-mcp/dcc-mcp-core/commit/197d1240efcdf390f4ce79aabf310624ab59286a))
* add Autodesk Product Help catalog connector ([c320fac](https://github.com/dcc-mcp/dcc-mcp-core/commit/c320facd0ebeb42543a334c5fd9c3d69db194d45))
* add marketplace, analytics dashboard, and sentry monitoring docs ([b006143](https://github.com/dcc-mcp/dcc-mcp-core/commit/b006143ad70798525e4886ffa35c07020bfb4318))
* **release:** document 0.18.0 minor rationale ([5428b7b](https://github.com/dcc-mcp/dcc-mcp-core/commit/5428b7bb69635c72df5e3ab63fa4e872cddb8cff))

## [0.17.56](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.17.55...v0.17.56) (2026-06-04)


### Features

* **marketplace:** install zip skill packages ([0e0ab4b](https://github.com/dcc-mcp/dcc-mcp-core/commit/0e0ab4b9a70673b0b5b95675df094ca4c5c9faaf))

## [0.17.55](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.17.54...v0.17.55) (2026-06-04)


### Features

* **cli:** add marketplace catalog discovery ([fb38554](https://github.com/dcc-mcp/dcc-mcp-core/commit/fb385540fbbd3b380810e6c89ecd9f0b1108975c))
* **cli:** install marketplace skill packages ([221cd36](https://github.com/dcc-mcp/dcc-mcp-core/commit/221cd3645e0d392d87185abf9fe8a93212492bad))
* **gateway:** add daemon mode support for gateway server and Python API ([2145b91](https://github.com/dcc-mcp/dcc-mcp-core/commit/2145b9144daf43ba8e3b3698ac0b57229e150863))
* **marketplace:** add update/outdated commands and migrate gateway catalog ([3f46148](https://github.com/dcc-mcp/dcc-mcp-core/commit/3f461489ff328368147bb88e75b7fc5e2ea17ee0))


### Bug Fixes

* **cli:** harden marketplace package installs ([2c7e839](https://github.com/dcc-mcp/dcc-mcp-core/commit/2c7e8397d8e8614ee4980cf9fd34c5afbc8a3930))
* **daemon:** address review feedback for PIP-513 daemon mode ([9580852](https://github.com/dcc-mcp/dcc-mcp-core/commit/95808525e0f93c3953efcb53a838c65ed4ad9f48))
* **daemon:** harden gateway detach semantics ([156ba2d](https://github.com/dcc-mcp/dcc-mcp-core/commit/156ba2d7e66f5805a30e29a499d04200cb6a8fce))
* **marketplace:** update packages from latest catalog refs ([7c2a7c4](https://github.com/dcc-mcp/dcc-mcp-core/commit/7c2a7c4af37cf1ef1995fc12e2e2b6827bd103b8))


### Documentation

* add built-in skills, Qt inspector, capability graph, dispatch readiness documentation ([ece42cf](https://github.com/dcc-mcp/dcc-mcp-core/commit/ece42cf2a4c9603b599e50637b7d4c785a114075))
* update cli-reference.md with outdated/update commands ([3f46148](https://github.com/dcc-mcp/dcc-mcp-core/commit/3f461489ff328368147bb88e75b7fc5e2ea17ee0))

## [0.17.54](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.17.53...v0.17.54) (2026-06-04)


### Features

* **admin:** add P1 analytics dashboard with daily aggregation API ([38ea196](https://github.com/dcc-mcp/dcc-mcp-core/commit/38ea19649a35e87496e1c6be17a3ed397d77ecf2))
* **gateway:** add idle lifecycle policy ([d425305](https://github.com/dcc-mcp/dcc-mcp-core/commit/d4253059448cd241797f7bee845eba26a03e9758))
* **gateway:** add status tracking and handle to Rust gateway guardian ([65d7dc4](https://github.com/dcc-mcp/dcc-mcp-core/commit/65d7dc45136102a4e160925470ded271d160bb28))
* **gateway:** publish guardian watchdog status to sidecar registry metadata ([afccb4d](https://github.com/dcc-mcp/dcc-mcp-core/commit/afccb4dcb8297798053edf4e653136c667d1679f))
* **gateway:** wire gateway ensure into Python DccServerBase default startup ([72f1ed6](https://github.com/dcc-mcp/dcc-mcp-core/commit/72f1ed64e5d7dba90e03cf1ee0d392a86223563b))


### Bug Fixes

* **admin-ui:** wire refresh buttons to query refetch, fix i18n key and unused imports ([2e2d678](https://github.com/dcc-mcp/dcc-mcp-core/commit/2e2d678810022f6e12cb2c7dc6072b7159867ac9))
* **gateway:** activate skill groups by default ([98959e1](https://github.com/dcc-mcp/dcc-mcp-core/commit/98959e18712912586a2a4ad16688ddfbd3c97fa1))
* **gateway:** update admin HTML test to match @tanstack/query template literal URL ([3c09c30](https://github.com/dcc-mcp/dcc-mcp-core/commit/3c09c301a2528235e775e956a0b1556602a25579))


### Code Refactoring

* **admin-ui:** replace manual fetch/polling with @tanstack/react-query ([95a676c](https://github.com/dcc-mcp/dcc-mcp-core/commit/95a676c11646177a757b0b1886906c6c64a9e28c))


### Documentation

* **gateway:** document runtime supervisor topology + add cross-DCC regression tests ([2b603da](https://github.com/dcc-mcp/dcc-mcp-core/commit/2b603da7164b1859b83c864b56440e657931bc5d))

## [0.17.53](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.17.52...v0.17.53) (2026-06-03)


### Features

* **gateway:** add LLM usage header support and token visibility plumbing ([fdbe4c6](https://github.com/dcc-mcp/dcc-mcp-core/commit/fdbe4c66995ff1cb21a7efa7b30a2291354da732))


### Bug Fixes

* **gateway:** project llm_usage into admin API rows and SQLite persistence ([44f7a3d](https://github.com/dcc-mcp/dcc-mcp-core/commit/44f7a3d13e05e9a8d8da04279e71edcd3711680f))
* **release:** retry flaky admin-ui npm ci on release builds ([#1486](https://github.com/dcc-mcp/dcc-mcp-core/issues/1486)) ([6e699c0](https://github.com/dcc-mcp/dcc-mcp-core/commit/6e699c05805753caf812ead8bee0714990cf184e))

## [0.17.52](https://github.com/dcc-mcp/dcc-mcp-core/compare/v0.17.51...v0.17.52) (2026-06-03)


### Documentation

* **gateway:** define daemon runtime vocabulary ([d89537b](https://github.com/dcc-mcp/dcc-mcp-core/commit/d89537bb47859b687fa5df5bce6f3c6678c51a20))

## [0.17.51](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.50...v0.17.51) (2026-06-02)


### Features

* **admin:** refresh dcc mcp logo ([af801de](https://github.com/loonghao/dcc-mcp-core/commit/af801de093e564f1c140b5d3bae12b2081be6b5d))
* **brand:** refresh DCC MCP logo ([f646252](https://github.com/loonghao/dcc-mcp-core/commit/f646252e9940fe846ce12f3f275b4997599c0393))
* **gateway:** expose dispatch readiness in instances ([7ec2f46](https://github.com/loonghao/dcc-mcp-core/commit/7ec2f46d3318d733f4d0cb3f612735f496a4b65b))
* **gateway:** expose dispatch readiness in readyz ([a4387d6](https://github.com/loonghao/dcc-mcp-core/commit/a4387d66576f680cacaf64059845a85d7b6c6f65))
* **gateway:** expose recovery diagnostics ([6d5ecfa](https://github.com/loonghao/dcc-mcp-core/commit/6d5ecfa5fa64acd23fb40c937baaeedded4a49a1))
* **gateway:** publish live guardian metadata ([167263b](https://github.com/loonghao/dcc-mcp-core/commit/167263b9edefe6fdd6fe2cd5bc22d23cbc6bedde))
* **install:** classify sidecar dispatch capability ([3b09a32](https://github.com/loonghao/dcc-mcp-core/commit/3b09a3233e9967ac51a127c11530660130d452d1))
* **install:** expose sidecar dispatch contract ([c8def96](https://github.com/loonghao/dcc-mcp-core/commit/c8def96b232d01c1d728882bd6fe3e94d32220d4))
* **server:** publish gateway guardian metadata ([4b53056](https://github.com/loonghao/dcc-mcp-core/commit/4b53056d62b3ad4e13a60be87dd7d6d43fbdd3a7))
* **sidecar:** add launch readiness contract ([e227eae](https://github.com/loonghao/dcc-mcp-core/commit/e227eaeb5cf949755587642e4af26be551be620c))
* **sidecar:** reconnect delayed host rpc ([9039c25](https://github.com/loonghao/dcc-mcp-core/commit/9039c2581f0277668a9df322de07db592667956f))
* **sidecar:** surface gateway guardian mode ([33f871a](https://github.com/loonghao/dcc-mcp-core/commit/33f871a46ed1228c874669c99ccf0e49882bea3d))


### Bug Fixes

* **admin:** expose sidecar dispatch state ([1df91e5](https://github.com/loonghao/dcc-mcp-core/commit/1df91e5db566f2ad1156dc96331ae9d4e57d9d23))
* **gateway:** evict host-died instances immediately ([8b577e0](https://github.com/loonghao/dcc-mcp-core/commit/8b577e0fa70e7b48b200f478162d6a4a58daa26d))
* **gateway:** ignore stale rows in fingerprints ([193e5ab](https://github.com/loonghao/dcc-mcp-core/commit/193e5abafde44fae449c5859ea75befbebccfe02))
* **gateway:** reject ambiguous instance resource prefixes ([450e672](https://github.com/loonghao/dcc-mcp-core/commit/450e672f9d4c526c2b158450ecaa4392c81de85c))
* **gateway:** summarize daemon recovery readiness ([6170652](https://github.com/loonghao/dcc-mcp-core/commit/6170652a340228f6181ffce1afe721d98efeb872))
* **host-rpc:** surface Maya sidecar bootstrap failures ([90b195d](https://github.com/loonghao/dcc-mcp-core/commit/90b195d6cfcc686cac98a3a0d0c81604a1c5b8bb))
* **install:** validate sidecar host rpc uri ([dadaecc](https://github.com/loonghao/dcc-mcp-core/commit/dadaecc11b0c624c5749c6a3f35156381cdd561f))
* **python:** add sidecar readiness verdict ([712a02b](https://github.com/loonghao/dcc-mcp-core/commit/712a02b807ae5fd604d5995ed9c01049abe6fb24))
* **python:** expose sidecar dispatch readiness ([c2e2b80](https://github.com/loonghao/dcc-mcp-core/commit/c2e2b805b5a108c47987750c884bd17daa6a14fb))
* **python:** probe sidecar tool readiness ([998be07](https://github.com/loonghao/dcc-mcp-core/commit/998be077120cc045743a09b376ebb20e245ba4c6))
* **server:** expose sidecar diagnostics listener ([dfa6b69](https://github.com/loonghao/dcc-mcp-core/commit/dfa6b6916d6332d61c73c1a35cdf08cf80b77508))
* **server:** expose sidecar dispatch readiness ([b4286f4](https://github.com/loonghao/dcc-mcp-core/commit/b4286f4ff3dc9319e837518ff0566cb3b2b77191))
* **server:** guard auto gateway daemon ([cc8d5a8](https://github.com/loonghao/dcc-mcp-core/commit/cc8d5a895196363569b0cad952346949f5c3a5e1))
* **server:** guard translate gateway daemon ([39a9d74](https://github.com/loonghao/dcc-mcp-core/commit/39a9d74ba93c300985657af62034a512f21c6b95))
* **sidecar:** keep stub host rpc non-routable ([1211c77](https://github.com/loonghao/dcc-mcp-core/commit/1211c77f4f1ea9d98f17da897077a8a1bf8b7bbe))
* **sidecar:** make launch readiness explicit ([8bacd85](https://github.com/loonghao/dcc-mcp-core/commit/8bacd857ccd5bb9f99ddd838b249ddc44ce88371))
* **sidecar:** reject ambiguous readiness selectors ([3b24bc5](https://github.com/loonghao/dcc-mcp-core/commit/3b24bc5ef4746efc9d723967001f7ebdd0f76ffb))
* **sidecar:** respect legacy gateway mode ([fa1d798](https://github.com/loonghao/dcc-mcp-core/commit/fa1d7986ce70a81dbc83dc93f1966c877e838636))


### Code Refactoring

* **sidecar:** split gateway daemon modules ([7397539](https://github.com/loonghao/dcc-mcp-core/commit/73975399febd3fed12317789d11117ed49ece1e2))
* **sidecar:** split MCP listener modules ([d81a0fa](https://github.com/loonghao/dcc-mcp-core/commit/d81a0faf21c01e3d76916913d691693d538bce42))
* **sidecar:** split runtime modules ([0bc7f4b](https://github.com/loonghao/dcc-mcp-core/commit/0bc7f4bc87125a5ca5d7279cf894cb3e02193f70))
* **sidecar:** split sidecar runtime crate ([5ca4311](https://github.com/loonghao/dcc-mcp-core/commit/5ca431181bd2c110501d0e669491b97c0aeb82e8))


### Documentation

* **gateway:** clarify daemon-backed auto mode ([79ae717](https://github.com/loonghao/dcc-mcp-core/commit/79ae717eda17172d01a3e89e3be0cbf7ae5b23f5))

## [0.17.50](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.49...v0.17.50) (2026-06-01)


### Features

* add import-light sidecar launch helper ([ca89a05](https://github.com/loonghao/dcc-mcp-core/commit/ca89a05be4705b764656113fe636010dadf0c16b))
* **gateway:** expose progressive tool-group active state in capability search ([f9a1dc9](https://github.com/loonghao/dcc-mcp-core/commit/f9a1dc981b6b6f468d5b183a07e4078c282cec75))
* **gateway:** support calls[] batch on REST /v1/call ([d38b615](https://github.com/loonghao/dcc-mcp-core/commit/d38b61537b620a2797a3dbc4286f47390837eada))
* **server:** ensure Python adapters start gateway daemon ([55b8704](https://github.com/loonghao/dcc-mcp-core/commit/55b8704e2806252c4d90dba24e9319d7bc4f2490))
* **server:** ensure standalone gateway by default ([e953f60](https://github.com/loonghao/dcc-mcp-core/commit/e953f6088daea346f6a4d49dcd65e5b822e6272c))


### Bug Fixes

* **gateway:** address review feedback on progressive group search ([22b5910](https://github.com/loonghao/dcc-mcp-core/commit/22b5910bb2e1fd3f3fc751847f6c3150311c0b55))
* **mcp:** simplify exposed input schemas ([095c548](https://github.com/loonghao/dcc-mcp-core/commit/095c5482067de4d4d0bb7543c614ba0a905e7ba8))
* **server:** guard sidecar gateway daemon ([6b4b125](https://github.com/loonghao/dcc-mcp-core/commit/6b4b12532af616fc7fb6b1aa9f29baf95a91e77f))
* **server:** recover stale gateway launch locks ([f7c07a2](https://github.com/loonghao/dcc-mcp-core/commit/f7c07a22750dea108c6e7a45d4c9063ddee3541d))
* **server:** report daemon gateway diagnostic modes ([bdc2024](https://github.com/loonghao/dcc-mcp-core/commit/bdc2024d5c671c7b6a16f88b5ab2d211a1efc10b))
* **server:** restart gateway daemon from Python guardian ([#1439](https://github.com/loonghao/dcc-mcp-core/issues/1439)) ([cfc7e8c](https://github.com/loonghao/dcc-mcp-core/commit/cfc7e8c5a9624b1a55cba55bd08e3ea5bacd2445))
* **skill-rest:** generate inputSchema from Python signatures in describe for unloaded skills ([dbbaf0e](https://github.com/loonghao/dcc-mcp-core/commit/dbbaf0e6f87cd25f187fc42040163dd89cbf1595))


### Documentation

* add DCC MCP brand logo ([8e3045f](https://github.com/loonghao/dcc-mcp-core/commit/8e3045f666d9667fd9b93180c738014df3d137bf))
* add skill persistence, semantic search, lifecycle hooks, and agent memory documentation ([12e1524](https://github.com/loonghao/dcc-mcp-core/commit/12e152495ddb18fc3ae0c881f7614a7943447af5))
* **server:** document daemon-backed gateway default mode ([f496d51](https://github.com/loonghao/dcc-mcp-core/commit/f496d5166ce79af0e14c463c673d1f87cafaaae3))

## [0.17.49](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.48...v0.17.49) (2026-05-31)


### Features

* **ci:** add macOS cp37 wheel via Rosetta 2 cross-compilation ([6a14902](https://github.com/loonghao/dcc-mcp-core/commit/6a14902c09e3f3bc23283ac592f6c460b3978256))

## [0.17.48](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.47...v0.17.48) (2026-05-31)


### Documentation

* add lifecycle hooks, agent memory, built-in skills, and readiness documentation ([#1427](https://github.com/loonghao/dcc-mcp-core/issues/1427)) ([eee3f35](https://github.com/loonghao/dcc-mcp-core/commit/eee3f35780c5003295c0d19a81112ab2d368a3f5))
* fix dead link in Chinese skill-maintenance translation ([1019a21](https://github.com/loonghao/dcc-mcp-core/commit/1019a2169b328222d4b413156c9020be6d3906bd))
* update sidebar navigation and add missing Chinese translations ([4632f9e](https://github.com/loonghao/dcc-mcp-core/commit/4632f9ebde6c0c111d9134364b7eb8fdf72873e4))

## [0.17.47](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.46...v0.17.47) (2026-05-30)


### Bug Fixes

* **semantic:** switch fastembed to rustls and ship aarch64-only macOS wheel ([a60cff1](https://github.com/loonghao/dcc-mcp-core/commit/a60cff10962919341794b40909dc2cea8e6f3c15))

## [0.17.46](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.45...v0.17.46) (2026-05-30)


### Bug Fixes

* **ci:** unblock v0.17.45 wheel builds and Rust coverage ([558648d](https://github.com/loonghao/dcc-mcp-core/commit/558648d6377abeda6f30b00c2e889b5c69e21592))
* **semantic:** align embedder with pyo3 0.28 and fastembed 5 APIs ([1813e2d](https://github.com/loonghao/dcc-mcp-core/commit/1813e2ddc06a52fc4777984d696f7d29f38c331c))

## [0.17.45](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.44...v0.17.45) (2026-05-30)


### Bug Fixes

* **ci:** override maturin docker entrypoint and bump vx to 0.9.11 ([a5c203c](https://github.com/loonghao/dcc-mcp-core/commit/a5c203cd91e46efcc785528080afdffce6521ad6))

## [0.17.44](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.43...v0.17.44) (2026-05-30)


### Bug Fixes

* **ci:** install openssl-devel in manylinux semantic wheel build ([7526c01](https://github.com/loonghao/dcc-mcp-core/commit/7526c019a381a3a96dab1ec13de2ae7e4a6f8cb3))
* **ci:** install openssl-devel in manylinux semantic wheel build ([7526c01](https://github.com/loonghao/dcc-mcp-core/commit/7526c019a381a3a96dab1ec13de2ae7e4a6f8cb3))
* **ci:** install openssl-devel in manylinux semantic wheel build ([5ae67e0](https://github.com/loonghao/dcc-mcp-core/commit/5ae67e0b9aa8c8d283f088f91f1045b70ac2893f))

## [0.17.43](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.42...v0.17.43) (2026-05-29)


### Bug Fixes

* **skills:** pass skills to register_recipes_tools in builtin registration ([05c79c2](https://github.com/loonghao/dcc-mcp-core/commit/05c79c2379bf6381a3121c67fad60f4f85784cdd))

## [0.17.42](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.41...v0.17.42) (2026-05-29)


### Bug Fixes

* **ci:** add execute permission to build_manylinux_semantic_wheel.sh ([245be73](https://github.com/loonghao/dcc-mcp-core/commit/245be7390ea7595c70ebb197bb3cbbd8806fadef))

## [0.17.41](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.40...v0.17.41) (2026-05-29)


### Features

* **admin-ui:** default to dark scheme, unify accent colors, add responsive nav ([97a518d](https://github.com/loonghao/dcc-mcp-core/commit/97a518d279e3e8bf579d8f156670da257d4ee72f))
* **admin-ui:** equal-height skill cards + light/dark theme switcher ([a93e6db](https://github.com/loonghao/dcc-mcp-core/commit/a93e6db01adad73e532dcf36c2e4c617acdf1b05))
* **admin-ui:** TokenTracker-style redesign + richer stats/workflow/task metrics ([f8922a0](https://github.com/loonghao/dcc-mcp-core/commit/f8922a08826b9e13be45976f65e543a4b39d00eb))


### Bug Fixes

* **admin:** green CI rust tests + split styles.css under size cap ([696a1ab](https://github.com/loonghao/dcc-mcp-core/commit/696a1ab649d0818cb99e570c2c186266ca92bcbf))

## [0.17.40](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.39...v0.17.40) (2026-05-29)


### Features

* **skill-rest:** surface next-tools at describe-time ([c204901](https://github.com/loonghao/dcc-mcp-core/commit/c2049016d5422ce2a536dee631e366dcdb18e14f)), closes [#1408](https://github.com/loonghao/dcc-mcp-core/issues/1408)

## [0.17.39](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.38...v0.17.39) (2026-05-28)


### Features

* **admin-ui:** marketplace skill cards with branding, links, and modal drill-down ([2da992a](https://github.com/loonghao/dcc-mcp-core/commit/2da992a9a8b8bcf6b017b31bdddb5a2354ea5066))
* **server:** pick up admin-UI-added skill paths without restart ([#1400](https://github.com/loonghao/dcc-mcp-core/issues/1400)) ([e83b9e0](https://github.com/loonghao/dcc-mcp-core/commit/e83b9e0416df997f2408f011c5ed580849b305b7))
* **skills:** de-prioritise infrastructure / example layers in search ([#1398](https://github.com/loonghao/dcc-mcp-core/issues/1398)) ([a8918de](https://github.com/loonghao/dcc-mcp-core/commit/a8918de3b6eb14f9c3cd6bcb1ed722d10c09623d))
* **skills:** persist loaded skills + active groups across restarts ([#1405](https://github.com/loonghao/dcc-mcp-core/issues/1405)) ([51a1ce0](https://github.com/loonghao/dcc-mcp-core/commit/51a1ce0f63ed33c24b0de57184addfe5a5bff362))
* **skills:** rank user-curated skill paths above bundled material ([#1403](https://github.com/loonghao/dcc-mcp-core/issues/1403)) ([a87bad2](https://github.com/loonghao/dcc-mcp-core/commit/a87bad2513989a572de3c67c17fbdb54cae328a8))


### Bug Fixes

* **models:** add branding/links/example_prompts to PyO3 constructor and regenerate stubs ([162e4a2](https://github.com/loonghao/dcc-mcp-core/commit/162e4a2f2e0d62f8d3160a3c8dc446c87c2e549a))
* **tests:** remaining exact-name queries for layer=example bypass ([dc03795](https://github.com/loonghao/dcc-mcp-core/commit/dc037951ac2b95042d078c8d9ee7febfda2c273c))
* **tests:** use exact skill names to bypass layer=example exclusion ([ed27c7a](https://github.com/loonghao/dcc-mcp-core/commit/ed27c7a13c24d90a61527133d0adb6b493ec23fa))


### Code Refactoring

* **skills:** drop example skills, lower thin-harness rank ([#1398](https://github.com/loonghao/dcc-mcp-core/issues/1398)) ([abeb0f7](https://github.com/loonghao/dcc-mcp-core/commit/abeb0f7120b9864dc05c4774ea9759c1fd7ca1af))

## [0.17.38](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.37...v0.17.38) (2026-05-28)


### Features

* add HTTP instance registration ([34c0181](https://github.com/loonghao/dcc-mcp-core/commit/34c0181d5fcdd863a8d1c3180911737fff47c15e)), closes [#1361](https://github.com/loonghao/dcc-mcp-core/issues/1361)
* add optional mDNS instance discovery ([4b26827](https://github.com/loonghao/dcc-mcp-core/commit/4b2682717385195140a8f53656d92dfd2be7f22d))
* add relay-backed gateway discovery ([#1385](https://github.com/loonghao/dcc-mcp-core/issues/1385)) ([8b639ce](https://github.com/loonghao/dcc-mcp-core/commit/8b639cec5f73bf0a9990a3991a5890e4f2aa8c74))
* capability graph skeleton for cross-skill agent reasoning ([#1336](https://github.com/loonghao/dcc-mcp-core/issues/1336)) ([5696533](https://github.com/loonghao/dcc-mcp-core/commit/5696533f747b195e9a561b094b3011a59015601a))
* demote scripting tools to explicit escape hatches ([#1325](https://github.com/loonghao/dcc-mcp-core/issues/1325)) ([269e32c](https://github.com/loonghao/dcc-mcp-core/commit/269e32c14a6a0eee1fe26950d528bb616c0a2c43))
* **diagnostics:** add dcc_diagnostics__gateway_failover tool ([#1355](https://github.com/loonghao/dcc-mcp-core/issues/1355)) ([e1d76ec](https://github.com/loonghao/dcc-mcp-core/commit/e1d76ec3fcdf5606b77f24131c7b4618667b715c))
* dispatch lifecycle hooks from public APIs ([13d2491](https://github.com/loonghao/dcc-mcp-core/commit/13d24912d49329e885ef3a554eff2fae73ba273e)), closes [#1337](https://github.com/loonghao/dcc-mcp-core/issues/1337)
* **gateway:** enforce bearer-token auth and per-token DCC scope on registration plane ([bfc2812](https://github.com/loonghao/dcc-mcp-core/commit/bfc2812e6592cac6bc37076e732e33c39f39b0bd))
* **gateway:** surface host execution readiness in admin and selection ([#1331](https://github.com/loonghao/dcc-mcp-core/issues/1331)) ([0d41d86](https://github.com/loonghao/dcc-mcp-core/commit/0d41d866797957121a12969659a8cb0714047eb9))
* inject bounded agent memory summaries ([bf72891](https://github.com/loonghao/dcc-mcp-core/commit/bf728917e04322e191d472284685741e850ce057)), closes [#1334](https://github.com/loonghao/dcc-mcp-core/issues/1334)
* **models:** standardize skill metadata for intelligent recall ([#1335](https://github.com/loonghao/dcc-mcp-core/issues/1335)) ([ef2cc75](https://github.com/loonghao/dcc-mcp-core/commit/ef2cc75dc907e6eabee9fdd79f51e36b858bba90))
* **qt-ui-inspector:** expose as default capability via register_qt_ui_inspector ([#1332](https://github.com/loonghao/dcc-mcp-core/issues/1332)) ([9757b08](https://github.com/loonghao/dcc-mcp-core/commit/9757b08f739b3b7716486d04ec3dcd7ce0b75f44))
* semantic skill index with BM25 + RRF fusion ([#1333](https://github.com/loonghao/dcc-mcp-core/issues/1333)) ([007b712](https://github.com/loonghao/dcc-mcp-core/commit/007b712f40bcd1282469a45cdf4fd7a140b71f95))
* **semantic:** add VectorSkillIndex with zero-dep default + optional ONNX extra ([#1393](https://github.com/loonghao/dcc-mcp-core/issues/1393)) ([0e67740](https://github.com/loonghao/dcc-mcp-core/commit/0e677407f1d135d2c30010da517f1aae35f27738))
* **semantic:** wire OnnxEmbedder to fastembed with env-var model loading ([#1393](https://github.com/loonghao/dcc-mcp-core/issues/1393)) ([24c03c9](https://github.com/loonghao/dcc-mcp-core/commit/24c03c9216cc39e188162dd1f720a9d5235f2be2))
* **server:** incorporate default built-in skills and unify registration ([#1332](https://github.com/loonghao/dcc-mcp-core/issues/1332))\n\nPromotes infrastructure tools to first-class built-ins registered\nautomatically by DccServerBase.\n\n* New module dcc_mcp_core.skills.builtin: centralizes registration\n  of diagnostics, introspect, feedback, recipes, and qt-ui-inspector.\n* DccServerBase registers these in-process tools during __init__,\n  ensuring they are always available and highly efficient.\n* qt-ui-inspector moved to dcc_mcp_core.skills and added as a\n  bundled SKILL.md package for discovery.\n* dcc_server.py diagnostic tools unified under dcc_diagnostics__ prefix.\n* Redundant registration logic removed from ServerRuntimeController.\n* Deduplication handled via idempotent ToolRegistry and path filtering\n  in collect_skill_search_paths. ([6de7317](https://github.com/loonghao/dcc-mcp-core/commit/6de7317c9de0dd211f6ee5ff4939c65660581128))
* **server:** typed lifecycle-hook framework for DCC adapters ([#1337](https://github.com/loonghao/dcc-mcp-core/issues/1337)) ([3ebbb00](https://github.com/loonghao/dcc-mcp-core/commit/3ebbb0090771d0de56e4c4d70a1bd23d1cb2bdf5))
* **skill:** qt-ui-inspector skill for DCC-agnostic Qt introspection ([#1332](https://github.com/loonghao/dcc-mcp-core/issues/1332)) ([c5e54a6](https://github.com/loonghao/dcc-mcp-core/commit/c5e54a6345856e81ee56951ef2547d5de07c10ae))
* three-tier agent memory layers for DCC adapters ([#1334](https://github.com/loonghao/dcc-mcp-core/issues/1334)) ([81230a4](https://github.com/loonghao/dcc-mcp-core/commit/81230a4d02d53aedaf39ee4c099db87e3e9b59b3))
* unify gateway instance source metadata ([#1386](https://github.com/loonghao/dcc-mcp-core/issues/1386)) ([3a910fe](https://github.com/loonghao/dcc-mcp-core/commit/3a910fe0a700e7a30c3c1da6c715b57a9b40bffb))


### Bug Fixes

* change default standalone registry DCC type from generic to python ([db3a6bd](https://github.com/loonghao/dcc-mcp-core/commit/db3a6bd9d4b780d93702bb4e4a0e655fb466d927))
* **ci:** unblock lint, stub-gen, and wheel-build for the qt-ui-inspector stack ([#1332](https://github.com/loonghao/dcc-mcp-core/issues/1332)) ([b5f4ffd](https://github.com/loonghao/dcc-mcp-core/commit/b5f4ffdd47925f83b6da663cbe18427ec2bae368))
* **compat:** backport typing.Protocol for Python 3.7 wheel parity ([86f951f](https://github.com/loonghao/dcc-mcp-core/commit/86f951fc67ade6936ddf46582e33959edfedc6f5))
* honor no-log-file in idle smoke ([3cbfd1e](https://github.com/loonghao/dcc-mcp-core/commit/3cbfd1ea5f82e02002b932a70d0c99237849616b)), closes [#1354](https://github.com/loonghao/dcc-mcp-core/issues/1354)


### Code Refactoring

* add explicit server run modes ([9041fee](https://github.com/loonghao/dcc-mcp-core/commit/9041feedac26ee968de4ace8ea1e3ded6f18d995)), closes [#1360](https://github.com/loonghao/dcc-mcp-core/issues/1360)
* **gateway-core:** sink namespace pure helpers ([#1368](https://github.com/loonghao/dcc-mcp-core/issues/1368)) ([206860d](https://github.com/loonghao/dcc-mcp-core/commit/206860d35af7735e24f9c07a9ee6c11338dabc82))
* **gateway:** drop `gateway::namespace` facade ([#1368](https://github.com/loonghao/dcc-mcp-core/issues/1368)) ([94f6959](https://github.com/loonghao/dcc-mcp-core/commit/94f69592e3f8f07eb83275c10da610555dffafa8))
* **gateway:** formalise standalone gateway daemon mode ([#1358](https://github.com/loonghao/dcc-mcp-core/issues/1358)) ([84000f2](https://github.com/loonghao/dcc-mcp-core/commit/84000f204a79c544fb3b31a0dc082d44ed0cd12d))
* **http:** gate auto-gateway bootstrap behind a cargo feature ([#1357](https://github.com/loonghao/dcc-mcp-core/issues/1357)) ([0545077](https://github.com/loonghao/dcc-mcp-core/commit/05450775ee96f3d588159c72c706e1f7eacd1851))
* **server:** add Cargo features for composition binary ([#1359](https://github.com/loonghao/dcc-mcp-core/issues/1359)) ([c05b7c7](https://github.com/loonghao/dcc-mcp-core/commit/c05b7c7422345dd239297ae3e88e4bb38ddd0287))
* split admin ui structure ([ac39390](https://github.com/loonghao/dcc-mcp-core/commit/ac393901437d126be5216cb6f34078b26eb65426))


### Documentation

* add migration guide and topology recipes ([#1366](https://github.com/loonghao/dcc-mcp-core/issues/1366)) ([169a44b](https://github.com/loonghao/dcc-mcp-core/commit/169a44bab8f127a1dc97dee77ba62d469fc24ac8))
* **agents:** note OnnxEmbedder env-var overrides in decision table ([f265eb2](https://github.com/loonghao/dcc-mcp-core/commit/f265eb23f1fa8fbe17f632270b888bf9dd4a226e))
* **gateway:** use dash bullets to match file style ([#1358](https://github.com/loonghao/dcc-mcp-core/issues/1358)) ([36a03a3](https://github.com/loonghao/dcc-mcp-core/commit/36a03a3f82738ef1a22f0f3ba71123f30084be09))

## [0.17.37](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.36...v0.17.37) (2026-05-27)


### Features

* add admin skill adoption health ([b1ef40d](https://github.com/loonghao/dcc-mcp-core/commit/b1ef40df7e57e2b22ad4ac14e01b5d6b6599a496))
* add admin workflow graph detail ([1dd4b6c](https://github.com/loonghao/dcc-mcp-core/commit/1dd4b6c6c53193ea616c9eaaea7e0ccafa7a6bb7))
* group admin tasks by outcome ([0fe71dd](https://github.com/loonghao/dcc-mcp-core/commit/0fe71dd80440c991d109332aaa2c79be27f5e5cd))


### Bug Fixes

* clarify admin traffic capture state ([2dca8e7](https://github.com/loonghao/dcc-mcp-core/commit/2dca8e70c09ed4e62220afd108e9d8c1ea8cd080))
* populate admin client attribution ([fe07677](https://github.com/loonghao/dcc-mcp-core/commit/fe07677c2a423334dc753aaf278e0a1dd0722319))
* request JSON for CLI gateway REST calls ([21e19b5](https://github.com/loonghao/dcc-mcp-core/commit/21e19b5ccb2e586f43252bfd5300090d9adbfed5))


### Documentation

* clarify DCC discovery workflow ([9a1f819](https://github.com/loonghao/dcc-mcp-core/commit/9a1f819be7c7e8e4e6b9f049b299709227e79e4b)), closes [#1318](https://github.com/loonghao/dcc-mcp-core/issues/1318) [#1319](https://github.com/loonghao/dcc-mcp-core/issues/1319)

## [0.17.36](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.35...v0.17.36) (2026-05-26)


### Features

* add agent trace packets ([9fb0286](https://github.com/loonghao/dcc-mcp-core/commit/9fb02868d37752e06279980b5f5a002f0f9e2f6a))
* highlight slow gateway calls ([2fdd54e](https://github.com/loonghao/dcc-mcp-core/commit/2fdd54e8e0af6ff06e6b79f9fc9a229a81c37e12))
* improve skill detail rendering ([083972d](https://github.com/loonghao/dcc-mcp-core/commit/083972d44b89eae39882e2dbbb1b81c8e1e6e0f0))
* make debug endpoints compact-aware ([112a450](https://github.com/loonghao/dcc-mcp-core/commit/112a4506bc120cf6be4a0d93658f840654d22ede))


### Bug Fixes

* add public-safe admin issue reports ([c67b3f6](https://github.com/loonghao/dcc-mcp-core/commit/c67b3f6351973c767c6775229005b3f2ad66f545))
* align setup ide card actions ([f92bd0d](https://github.com/loonghao/dcc-mcp-core/commit/f92bd0d0202fb002c5be4856f52c04335f2639a0))
* clarify admin token accounting ([94567c0](https://github.com/loonghao/dcc-mcp-core/commit/94567c0e44fad477bbffa5285830b7f6624f0420))

## [0.17.35](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.34...v0.17.35) (2026-05-26)


### Features

* add admin attribution filters ([39f32e2](https://github.com/loonghao/dcc-mcp-core/commit/39f32e2b6f67485b5487076983fe85148b5804b3))
* add attribution trust guardrails ([6fd6970](https://github.com/loonghao/dcc-mcp-core/commit/6fd6970c957a840de6af2edf3bccb9953fe94cbe))
* add host pump controller ([ac49b3e](https://github.com/loonghao/dcc-mcp-core/commit/ac49b3e99317fbbe452f7f12f3f8d748167094a9))
* add sidecar action dispatcher ([9ee9d9f](https://github.com/loonghao/dcc-mcp-core/commit/9ee9d9fa7e1e38cea3c263876b882de9e8045354))
* add skill file helper APIs ([d17f8e8](https://github.com/loonghao/dcc-mcp-core/commit/d17f8e8312bf77bb227d929def6f9fab8a29e94f))
* add skill http helpers ([b01890c](https://github.com/loonghao/dcc-mcp-core/commit/b01890c9f9c865ea30cbe544c5bc4f610fc1b96f))
* add skills helper namespace ([4263a72](https://github.com/loonghao/dcc-mcp-core/commit/4263a7263c6983d59d4ebb8749cbe723df6fdf1a))
* define caller attribution schema ([f84211c](https://github.com/loonghao/dcc-mcp-core/commit/f84211cf8aca07101a438a841923ed4e7e897289))
* expand skill data codec helpers ([b39161b](https://github.com/loonghao/dcc-mcp-core/commit/b39161bb0bb91813c38b42a21e9c2343cac03f09))
* improve admin observability ui ([570c77f](https://github.com/loonghao/dcc-mcp-core/commit/570c77fc7415c7ec9797c9c52b32e3147dd9cf47))
* promote skill helper adoption ([5511774](https://github.com/loonghao/dcc-mcp-core/commit/5511774e3c22873fa834adf69ad1eeb26c7aab51))
* propagate caller attribution ([1b81092](https://github.com/loonghao/dcc-mcp-core/commit/1b8109279ff7f27eb4d6b34fdc308a7b4268cdfe))
* publish qt dispatcher api ([4493e7f](https://github.com/loonghao/dcc-mcp-core/commit/4493e7f3c1244c62719f0bc2f26c205c57ad19ee))


### Bug Fixes

* encode async main-thread dispatch output ([d13f2da](https://github.com/loonghao/dcc-mcp-core/commit/d13f2da94353c5374996596e0438afb2a88b601d))
* keep host pump aliases python37-compatible ([7b2a12c](https://github.com/loonghao/dcc-mcp-core/commit/7b2a12c09e6b4c51e6806e465f80940048e0afae))
* keep skill result fallback source-only ([4e12911](https://github.com/loonghao/dcc-mcp-core/commit/4e129118a42c81b616406f4f4084ea47290621aa))


### Code Refactoring

* add host ui dispatcher hooks ([102a3c8](https://github.com/loonghao/dcc-mcp-core/commit/102a3c858f510a2f1d0ef84e08c1688d14a2f2b5))
* split gateway admin modules ([9a24360](https://github.com/loonghao/dcc-mcp-core/commit/9a2436009695146a79e12177de1a0d95a5e5cf30))


### Documentation

* add dispatcher migration fixtures ([7fefa0b](https://github.com/loonghao/dcc-mcp-core/commit/7fefa0bc00a40484cb8def1a2211277a0a3034ac))

## [0.17.34](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.33...v0.17.34) (2026-05-25)


### Features

* add admin ui i18n runtime ([350b3e5](https://github.com/loonghao/dcc-mcp-core/commit/350b3e5595c4dd42b3edb8f95b451b4d8ec1dee2))
* add metadata-driven registration helper ([aedaced](https://github.com/loonghao/dcc-mcp-core/commit/aedaced8a47801e2b2ec52f8c05690dec43c2817))
* localize admin ui copy ([5db7fa9](https://github.com/loonghao/dcc-mcp-core/commit/5db7fa980204e4b214b87fb8d7a285f41a128b42))
* namespace admin ui translations ([a1b2937](https://github.com/loonghao/dcc-mcp-core/commit/a1b2937cf875f43775ee68bcc635fcc2ea7996ef))


### Bug Fixes

* derive prompts from skill metadata ([73bc467](https://github.com/loonghao/dcc-mcp-core/commit/73bc46711187d63adc2b7d86a093f4f9e3c11b53))
* support standalone main-affinity execution ([26f55ea](https://github.com/loonghao/dcc-mcp-core/commit/26f55ea30c10e0802b421b0158d5fa3a2b11d964))


### Code Refactoring

* clean up admin ui instance naming ([3c6093e](https://github.com/loonghao/dcc-mcp-core/commit/3c6093e5899bf2375e79fb0be9ca42ae63adf87f))

## [0.17.33](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.32...v0.17.33) (2026-05-25)


### Features

* add admin live traffic capture ([a4fa359](https://github.com/loonghao/dcc-mcp-core/commit/a4fa35912e5486699aca858eec3749c2e8b70da7))
* **admin:** improve debug triage telemetry ([8ffa011](https://github.com/loonghao/dcc-mcp-core/commit/8ffa011ee69125515c7dd4bb2190a3f801664ba4))


### Bug Fixes

* compact materialize script tool listing ([891d357](https://github.com/loonghao/dcc-mcp-core/commit/891d357853532125e08a8462321f81198d5e01fa))

## [0.17.32](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.31...v0.17.32) (2026-05-25)


### Features

* add adapter readiness binder ([a133696](https://github.com/loonghao/dcc-mcp-core/commit/a1336968808db7d99b221e650ffccedfe9c8f859))
* add script materialization store ([21aac24](https://github.com/loonghao/dcc-mcp-core/commit/21aac243da0f80373c6056da3ac1f5f898eb1315))
* add skill load transform hooks ([889d657](https://github.com/loonghao/dcc-mcp-core/commit/889d657e5c37f108852a89586a5b79e5ab2eadd7))
* enforce file-backed script execution ([eba909c](https://github.com/loonghao/dcc-mcp-core/commit/eba909ca9760783c0d466a000fc51173bbec00d5))
* expose materialized script agent APIs ([f287637](https://github.com/loonghao/dcc-mcp-core/commit/f2876372da2f895898c3bfbd63838bc5596af775))

## [0.17.31](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.30...v0.17.31) (2026-05-25)


### Features

* add optional runtime metadata ([63b6911](https://github.com/loonghao/dcc-mcp-core/commit/63b69110313ef97e165e0e33b42d0dbebf2001b2))
* add traffic capture replay tools ([08a938e](https://github.com/loonghao/dcc-mcp-core/commit/08a938ef4a76f0921abeb6db8d602cc109fce131))
* add unified dcc mcp creator skills ([bb3aeeb](https://github.com/loonghao/dcc-mcp-core/commit/bb3aeeb5df0f7731e4a93a1da2288cea21cd1a27))
* add usd project resource conventions ([eb7b0d2](https://github.com/loonghao/dcc-mcp-core/commit/eb7b0d22bdaa9aed09811bc7182bfb3f2265653b))
* capture bounded agent turn context ([4bc3fcb](https://github.com/loonghao/dcc-mcp-core/commit/4bc3fcbb1d10d56206c3352896e004c9d73abd4b)), closes [#1198](https://github.com/loonghao/dcc-mcp-core/issues/1198)
* default gateway REST to compact responses ([fb24c75](https://github.com/loonghao/dcc-mcp-core/commit/fb24c75ddbfeee307587de54c4ccf7cc01c93e80)), closes [#1157](https://github.com/loonghao/dcc-mcp-core/issues/1157)
* emit gateway handoff notifications ([ee1b427](https://github.com/loonghao/dcc-mcp-core/commit/ee1b427abf8c6f41d602b825a784e88ba5390d1a))
* expose server resource helpers ([7b2264c](https://github.com/loonghao/dcc-mcp-core/commit/7b2264cd6e7b2737150720040008512ceadb0364))
* record token savings telemetry ([ea72a41](https://github.com/loonghao/dcc-mcp-core/commit/ea72a41c7cec26a0bdb6b7ed778efcfeec3ea9af)), closes [#1155](https://github.com/loonghao/dcc-mcp-core/issues/1155)
* show admin token savings ([9b030b2](https://github.com/loonghao/dcc-mcp-core/commit/9b030b2e4f4c40d49592ba1fe3fe60a0827deed6)), closes [#1156](https://github.com/loonghao/dcc-mcp-core/issues/1156)


### Documentation

* clarify skill metadata layout ([b5cc3ae](https://github.com/loonghao/dcc-mcp-core/commit/b5cc3ae8015f781610c825ad8f1d4d62ad82a0ba))

## [0.17.30](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.29...v0.17.30) (2026-05-25)


### Features

* add admin traffic governance view ([89f7fb9](https://github.com/loonghao/dcc-mcp-core/commit/89f7fb963eb5c990b26e23b7c9a852c6a458bbd3))
* add admin workflow view ([77e69f2](https://github.com/loonghao/dcc-mcp-core/commit/77e69f25cf4a8e5798f4ebb422372ab8529d2afd))
* add gateway agent workflow spans ([90939b5](https://github.com/loonghao/dcc-mcp-core/commit/90939b53d81b331baeb5d652ed2603e122823e76))
* add gateway agent workflow spans ([90939b5](https://github.com/loonghao/dcc-mcp-core/commit/90939b53d81b331baeb5d652ed2603e122823e76)), closes [#1180](https://github.com/loonghao/dcc-mcp-core/issues/1180)
* add gateway openapi contract ([3188afd](https://github.com/loonghao/dcc-mcp-core/commit/3188afd4dceb1a73ede617136624cdce8e3a2e84))
* add gateway policy gating ([#1188](https://github.com/loonghao/dcc-mcp-core/issues/1188)) ([121b2dc](https://github.com/loonghao/dcc-mcp-core/commit/121b2dc2e93bb669712da996e174c6459f65ca61))
* add gateway search quality telemetry ([4f9d02c](https://github.com/loonghao/dcc-mcp-core/commit/4f9d02ccbaee7a423d31d5caa8ea809c2ec094cb)), closes [#1179](https://github.com/loonghao/dcc-mcp-core/issues/1179)
* add hybrid capability ranking explanations ([73abf8f](https://github.com/loonghao/dcc-mcp-core/commit/73abf8f583a549533988afc345238046c0ef0fb3)), closes [#1177](https://github.com/loonghao/dcc-mcp-core/issues/1177)
* add MCP compact response mode ([8b6c86c](https://github.com/loonghao/dcc-mcp-core/commit/8b6c86cce394ca13dbe107c1d08712b6cba02f2c)), closes [#1154](https://github.com/loonghao/dcc-mcp-core/issues/1154)
* index capability aliases and schema tokens ([0be6ec6](https://github.com/loonghao/dcc-mcp-core/commit/0be6ec6b993f17843c33167c85f9eda5e15d35ef))
* normalize gateway rest metadata ([#1187](https://github.com/loonghao/dcc-mcp-core/issues/1187)) ([28cf92d](https://github.com/loonghao/dcc-mcp-core/commit/28cf92d17b8bcca2a1b6b2118b4fdb328314c8f8))

## [0.17.29](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.28...v0.17.29) (2026-05-24)


### Features

* add compact search response codec ([1c1fd0b](https://github.com/loonghao/dcc-mcp-core/commit/1c1fd0b90b1fc97be1612cc34b69bcd532155343))
* expose canonical gateway MCP tools ([f38d433](https://github.com/loonghao/dcc-mcp-core/commit/f38d43393697e13ae6edef23b63e1c2650220686))
* extend compact REST responses ([be79fb4](https://github.com/loonghao/dcc-mcp-core/commit/be79fb4114d479bc13fbd985e5776eae24b7fdc5)), closes [#1153](https://github.com/loonghao/dcc-mcp-core/issues/1153)
* make skill loading self describing ([e6556c1](https://github.com/loonghao/dcc-mcp-core/commit/e6556c1f3ffd0def7c195378e733819384c50fb1))
* streamline gateway MCP surface and admin UI ([f0fc1d1](https://github.com/loonghao/dcc-mcp-core/commit/f0fc1d11fdd7882c63a5463504108abfad72fd1a))


### Bug Fixes

* update clawhub publish cli ([1b4cba6](https://github.com/loonghao/dcc-mcp-core/commit/1b4cba6ade64e951578ace9b4ce096231431bd0b))

## [0.17.28](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.27...v0.17.28) (2026-05-24)


### Features

* add mutable skill object loading ([ea5e7be](https://github.com/loonghao/dcc-mcp-core/commit/ea5e7bef7acd995afc7caeba076cbf5a1e0e2453))
* add release smoke instance targeting ([67c7385](https://github.com/loonghao/dcc-mcp-core/commit/67c7385fb468c4503d1899cd3dbbd006b4ec1ce8)), closes [#1158](https://github.com/loonghao/dcc-mcp-core/issues/1158)

## [0.17.27](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.26...v0.17.27) (2026-05-24)


### Features

* add windows uia app ui backend ([8b02c64](https://github.com/loonghao/dcc-mcp-core/commit/8b02c64b93d44fddf3c6576040242bf78568cebe))
* expose app ui gateway metadata ([d0d62ff](https://github.com/loonghao/dcc-mcp-core/commit/d0d62ffa7ce260a85a73cedaed4d6a7ac5dd42c6))
* harden app ui policy audit controls ([eda87a3](https://github.com/loonghao/dcc-mcp-core/commit/eda87a33c86f3ff26edb2a08f0c5cfe6f81edd4b))


### Bug Fixes

* align cli smoke mcp accept headers ([c6982eb](https://github.com/loonghao/dcc-mcp-core/commit/c6982eb33837a53db9ba76ea9ce0ce7021805ed8))
* keep healthy gateway residents active ([cd3a6a0](https://github.com/loonghao/dcc-mcp-core/commit/cd3a6a04d8cf55182a980dea094c86b18dcc05bc))
* preserve host failure envelopes through gateway ([3fc266b](https://github.com/loonghao/dcc-mcp-core/commit/3fc266bb6943f27df46cbdfcc29c553e6066365a)), closes [#1160](https://github.com/loonghao/dcc-mcp-core/issues/1160)


### Documentation

* add app ui workflow examples ([26baee9](https://github.com/loonghao/dcc-mcp-core/commit/26baee97a28251e0cc86e0dabc541abb2cba66c6))

## [0.17.26](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.25...v0.17.26) (2026-05-24)


### Features

* add event bus veto hooks ([a34e58c](https://github.com/loonghao/dcc-mcp-core/commit/a34e58cb11c5176313d81023498a505b3850d312))
* add event webhook delivery ([2f5d4c3](https://github.com/loonghao/dcc-mcp-core/commit/2f5d4c314ad8fb8713846f82b616f08e0e1bc673))
* add gateway traffic JSONL capture ([2f0fb56](https://github.com/loonghao/dcc-mcp-core/commit/2f0fb56e1697805183b9ae210846afa5a0ffd61d))
* add traffic capture sqlite filters ([740963c](https://github.com/loonghao/dcc-mcp-core/commit/740963c713bae08705269e356a61de13db395599))

## [0.17.25](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.24...v0.17.25) (2026-05-23)


### Features

* add app ui cdp backend presets ([4760bb7](https://github.com/loonghao/dcc-mcp-core/commit/4760bb7bd12e8ba2bf1ae6e133e7105a0b01e84c))
* add app ui contract and mock skill ([2bd442d](https://github.com/loonghao/dcc-mcp-core/commit/2bd442dbd85cb96cbf0578f93a74f4807a1e29d9))
* add edge and agent browser app ui presets ([f920bbe](https://github.com/loonghao/dcc-mcp-core/commit/f920bbe8144ca9d3d134105f33521f8d7cc4217a))


### Bug Fixes

* repair diagnostics routing and CLI load-skill ([fe878cd](https://github.com/loonghao/dcc-mcp-core/commit/fe878cda82be3b629c225bef2b1da42a5e1f19c5))


### Code Refactoring

* split app ui contracts into crate ([208abb1](https://github.com/loonghao/dcc-mcp-core/commit/208abb18b91c303910a47016877b7955f6b7a1b3))

## [0.17.24](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.23...v0.17.24) (2026-05-23)


### Features

* add event bus lifecycle hooks ([d6efc03](https://github.com/loonghao/dcc-mcp-core/commit/d6efc0361e04eb7ec015d47decf80e816292edb6))
* log server version on startup ([5593210](https://github.com/loonghao/dcc-mcp-core/commit/55932102a173ad127e7ba27d5c2584062fcde5ee))


### Bug Fixes

* correct tool lifecycle event outcomes ([3b9648b](https://github.com/loonghao/dcc-mcp-core/commit/3b9648b8439d71c359e4f3babd0aa9eaca99f6c4))
* keep soft dependency skills discoverable ([1957ad4](https://github.com/loonghao/dcc-mcp-core/commit/1957ad46c05601409845cd01db4ec9c13b8d44da))
* preserve action result context envelopes ([3d6e802](https://github.com/loonghao/dcc-mcp-core/commit/3d6e802cfe08972bd8ebbe27da00fc07a3d37828))

## [0.17.23](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.22...v0.17.23) (2026-05-23)


### Features

* add gateway lifecycle diagnostics and IDE setup ([42f93bf](https://github.com/loonghao/dcc-mcp-core/commit/42f93bff1cf83527f221762a0473f55b86109a55))
* show admin skill markdown details ([960106e](https://github.com/loonghao/dcc-mcp-core/commit/960106e1a14aec1c95648f18d421b6ccb301b969))
* update dcc skills creator templates ([c613d60](https://github.com/loonghao/dcc-mcp-core/commit/c613d60bd1a96ea1f25993068edda323b5385248))


### Bug Fixes

* address client-safe tool regressions ([63cf209](https://github.com/loonghao/dcc-mcp-core/commit/63cf209c86a6636518ca51405d81035aa5247f01))
* address gateway admin review feedback ([641c969](https://github.com/loonghao/dcc-mcp-core/commit/641c9691eda9aef7e5d8fb1d051edb1c8bc42b78))
* align admin debug docs and codex setup ([cbf5770](https://github.com/loonghao/dcc-mcp-core/commit/cbf57703f76ba0c59fd171dda62be2da1da7ef4b))
* enforce client-safe core tool names ([f0f68ec](https://github.com/loonghao/dcc-mcp-core/commit/f0f68ecfcc21b1029f99c28fbcfa3ea281866b79))
* point admin docs nav to github docs ([f519b25](https://github.com/loonghao/dcc-mcp-core/commit/f519b25c6cae4d50773c008ed2dbc7c0cca01092))
* refresh admin skill inventory ([0e5ebce](https://github.com/loonghao/dcc-mcp-core/commit/0e5ebce9d1df7dd9c8270f5e799d54dcad836966))
* show platform-specific ide config paths ([31dc525](https://github.com/loonghao/dcc-mcp-core/commit/31dc5250141a501580555ad0f92e3d76211356ad))
* stabilize gateway debug and admin time display ([2a062c7](https://github.com/loonghao/dcc-mcp-core/commit/2a062c79b9bf4d7f1af9e4a0d2236aef29d7198f))
* use gateway url in admin ide setup ([83fd5c6](https://github.com/loonghao/dcc-mcp-core/commit/83fd5c66658eed157b9180c362b16ba700ec1e0c))


### Documentation

* add admin update screenshots ([07182a3](https://github.com/loonghao/dcc-mcp-core/commit/07182a3252fc127809784e557af75735f5867bca))
* add gateway RFC proposals ([bac4ff7](https://github.com/loonghao/dcc-mcp-core/commit/bac4ff7ccd916024f6d80cfcf641ebbc057e9590))
* remove RFC source references ([b118ec3](https://github.com/loonghao/dcc-mcp-core/commit/b118ec3de3746dc5d38cab17414faeb2660b72a2))

## [0.17.22](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.21...v0.17.22) (2026-05-22)


### Features

* add import-light install lifecycle helpers ([7dbadae](https://github.com/loonghao/dcc-mcp-core/commit/7dbadaee224a57fb83e0126a6d037a15b0f9b8d7))


### Bug Fixes

* fsync FileRegistry snapshots before rename ([fd3b8d6](https://github.com/loonghao/dcc-mcp-core/commit/fd3b8d6c0e65aff7b5944963d956ea84ae35adc9))
* recover zero-padded FileRegistry snapshots ([9c2e67d](https://github.com/loonghao/dcc-mcp-core/commit/9c2e67d902f0f08aff39c358780365cfd3f7ddec))

## [0.17.21](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.20...v0.17.21) (2026-05-22)


### Features

* add gateway trace context ([0b8c771](https://github.com/loonghao/dcc-mcp-core/commit/0b8c77155eac6ee95bd92e32f66cc7559eee669b))
* expose stable gateway debug api ([96b66e1](https://github.com/loonghao/dcc-mcp-core/commit/96b66e11b375fa5e9f420e1e3b4a4c10c73eec27))


### Bug Fixes

* honor debug list limits ([dd9491f](https://github.com/loonghao/dcc-mcp-core/commit/dd9491f3b4ccfd4d178c17408e24c8d76b85866a))
* normalize debug bundle links ([1788975](https://github.com/loonghao/dcc-mcp-core/commit/1788975fc1cb00fa8568789409414abda616901e))


### Documentation

* fix debug api table lint ([3585ffb](https://github.com/loonghao/dcc-mcp-core/commit/3585ffbb6f6aa58af8bec19fe524fa240981a5ed))
* sync zh rest debug api ([b3b87a1](https://github.com/loonghao/dcc-mcp-core/commit/b3b87a1511e37f09a4ba433ebfee474f4b3efd8a))

## [0.17.20](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.19...v0.17.20) (2026-05-21)


### Bug Fixes

* **gateway:** keep health endpoints in unreachable error ([b1b4ce1](https://github.com/loonghao/dcc-mcp-core/commit/b1b4ce17e65327f26975b10953a316442c5267d5))
* harden registry write transactions ([f04305f](https://github.com/loonghao/dcc-mcp-core/commit/f04305f646bd64545eed5c766fb0e8ea078b4a1d))
* recreate registry dir before registry writes ([a56e5aa](https://github.com/loonghao/dcc-mcp-core/commit/a56e5aa53fdca8dd7a5f2981be4a01ace9f1cc53))
* reduce cooperative yield fallback log noise ([9f25084](https://github.com/loonghao/dcc-mcp-core/commit/9f25084f8e3ddd5652787c6f11b67255ed8342cc))


### Code Refactoring

* extract server config resolution ([56554a2](https://github.com/loonghao/dcc-mcp-core/commit/56554a2e91a131a5c340de4b7786fbfe1fd5cd7a))
* slim Python server facade ([9471664](https://github.com/loonghao/dcc-mcp-core/commit/947166440ef76798c93c25d41c9d99886d593301))

## [0.17.19](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.18...v0.17.19) (2026-05-20)


### Features

* add adapter runtime observation contracts ([60c6733](https://github.com/loonghao/dcc-mcp-core/commit/60c67331196f6e1f2ae53c5e1693fda840f6739e))
* add admin agent telemetry context ([0155560](https://github.com/loonghao/dcc-mcp-core/commit/0155560d74d619510f29445f6b02cd1d3668da15))
* add admin postmortem debug context ([3515295](https://github.com/loonghao/dcc-mcp-core/commit/35152956245afc12ad4e2171dcea6a4608cc3e84))
* add admin trace share links ([9a3c365](https://github.com/loonghao/dcc-mcp-core/commit/9a3c365099e3ba2e0e934c05047da45c89514c9c))
* add dcc skill developer guidance ([10f37a9](https://github.com/loonghao/dcc-mcp-core/commit/10f37a97fdc6322130dd7aeff7cb82aa452353c0))
* add openapi inspector dashboard panel ([cbd4361](https://github.com/loonghao/dcc-mcp-core/commit/cbd4361046fbf1325c64164be6e93bc855ab7036))
* add per-instance openapi dashboard links ([88033d8](https://github.com/loonghao/dcc-mcp-core/commit/88033d8a33c31b60dd892c410e34e1529f27b698))
* export admin issue report json ([099eea9](https://github.com/loonghao/dcc-mcp-core/commit/099eea99d18173fa8ec94ebd767560fabe2369ce))


### Bug Fixes

* address dcc skill guidance review ([f58d7aa](https://github.com/loonghao/dcc-mcp-core/commit/f58d7aa36194ff4e6e088822e4cfcd5ae20c4aa3))
* keep skill helpers importable without core ([457b441](https://github.com/loonghao/dcc-mcp-core/commit/457b441c849cf4c0d717b4692e2ae102e2bfdf98))
* prefer core json dumps in skill fallback ([f59e346](https://github.com/loonghao/dcc-mcp-core/commit/f59e346ed35a7dca4945e61649f0d48550aaa6b2))
* respect middleware mutations in admin traces ([e7adc38](https://github.com/loonghao/dcc-mcp-core/commit/e7adc383ecec976d3a13e735c68ea7363efdb01f))


### Documentation

* add skill developer sync guidance ([f085a48](https://github.com/loonghao/dcc-mcp-core/commit/f085a48b16cdaddabdf06558cedb55168aebbeb1))

## [0.17.18](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.17...v0.17.18) (2026-05-20)


### Bug Fixes

* address PR review for affinity and gateway diagnostics ([29fb2bc](https://github.com/loonghao/dcc-mcp-core/commit/29fb2bc6d33c8938025c00042e33b3d915d0a22b))
* improve thread-affinity and gateway backend diagnostics ([#1075](https://github.com/loonghao/dcc-mcp-core/issues/1075), [#1076](https://github.com/loonghao/dcc-mcp-core/issues/1076)) ([bbebae6](https://github.com/loonghao/dcc-mcp-core/commit/bbebae627f2b3bbe25db47302f97b713e1b413ec))

## [0.17.17](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.16...v0.17.17) (2026-05-19)


### Bug Fixes

* clarify gateway mcp auth hints ([5b94b4b](https://github.com/loonghao/dcc-mcp-core/commit/5b94b4b189a59b20ad5341e5737e4734b4a7113e))

## [0.17.16](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.15...v0.17.16) (2026-05-19)


### Features

* add standalone gateway diagnostics ([508e043](https://github.com/loonghao/dcc-mcp-core/commit/508e043823d0f153f5f39306da4c8f15202c170a))
* add websocket host rpc client ([cebd688](https://github.com/loonghao/dcc-mcp-core/commit/cebd68890c32796df2a15188359fbb41da90d6a1))

## [0.17.15](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.14...v0.17.15) (2026-05-19)


### Bug Fixes

* **ci:** prebuild admin ui before release binaries ([4887c75](https://github.com/loonghao/dcc-mcp-core/commit/4887c754d479d6501a7a951c601cbb58ef21be4b))

## [0.17.14](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.13...v0.17.14) (2026-05-19)


### Bug Fixes

* **ci:** disable vx cache in wheel action ([276ca42](https://github.com/loonghao/dcc-mcp-core/commit/276ca420ab437d83048ce6c7f733da195653ee03))
* **ci:** restore manylinux wheel ownership ([0a1a001](https://github.com/loonghao/dcc-mcp-core/commit/0a1a00139634fb58ae1139e32b814e75c025948a))

## [0.17.13](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.12...v0.17.13) (2026-05-19)


### Bug Fixes

* **ci:** extract release wheel scripts ([893df3a](https://github.com/loonghao/dcc-mcp-core/commit/893df3a74c6e23600c104c6a67b75d3387b1b023))

## [0.17.12](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.11...v0.17.12) (2026-05-19)


### Bug Fixes

* **ci:** prebuild admin ui for manylinux release ([cc0df46](https://github.com/loonghao/dcc-mcp-core/commit/cc0df46aa9fa0bf4f911cf1f02cb30ef20a1a33b))

## [0.17.11](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.10...v0.17.11) (2026-05-19)


### Bug Fixes

* fall back to release with cli asset ([d877a7b](https://github.com/loonghao/dcc-mcp-core/commit/d877a7b51f1ef7f22a251df21db5c1436b022030))
* isolate manylinux release target dir ([47583b6](https://github.com/loonghao/dcc-mcp-core/commit/47583b65b987d17aca2d8ada849f53c1824d71b5))

## [0.17.10](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.9...v0.17.10) (2026-05-19)


### Features

* add admin activity ledger ([d327e15](https://github.com/loonghao/dcc-mcp-core/commit/d327e1546b56fadfc19c5681a3b7cad0578634bc))


### Bug Fixes

* align async host busy handling ([5780fa0](https://github.com/loonghao/dcc-mcp-core/commit/5780fa074b116f137750e4c10a8fa50b477d7ea9))
* build server linux wheel for manylinux2014 ([35560fc](https://github.com/loonghao/dcc-mcp-core/commit/35560fc49294429dfa1cdd7053f7378c31c897b1))
* **http-server:** block REST dispatch on host-bridge runtime from OS thread ([c1f34cd](https://github.com/loonghao/dcc-mcp-core/commit/c1f34cd1c0dd885a1adfd6eb406a22199a4a4370))
* **http-server:** preserve REST dispatch errors and validation_skipped ([004d781](https://github.com/loonghao/dcc-mcp-core/commit/004d78175d2f1ef0269538d356249cf5121d8781))
* **http-server:** safe REST routing on current_thread Tokio runtime ([c10c046](https://github.com/loonghao/dcc-mcp-core/commit/c10c0469fc23159d29fe014b471f0d052a929ca0))
* **http:** keep with_executor() startable without host_bridge_runtime ([cd9631a](https://github.com/loonghao/dcc-mcp-core/commit/cd9631abf6b264357153b1097eacd54b429aaf63))
* **http:** route REST /v1/call through main-thread executor ([99085b1](https://github.com/loonghao/dcc-mcp-core/commit/99085b1bd60beb2e36550b1eb39827844722ed5a))
* reject unavailable main affinity dispatch ([b156044](https://github.com/loonghao/dcc-mcp-core/commit/b15604427e60835b943f6bfe16d750464ec612ec))


### Code Refactoring

* **http-server:** split rmcp_tool_call_dispatch for file-size limit ([5e49e9d](https://github.com/loonghao/dcc-mcp-core/commit/5e49e9d160fd87eddc060fad8ca2649e3efef396))


### Documentation

* add admin ui screenshots ([af5dd7b](https://github.com/loonghao/dcc-mcp-core/commit/af5dd7b0b90ac3c9174041388ea17a070024d8e8))
* add architecture diagram ([16bcdb3](https://github.com/loonghao/dcc-mcp-core/commit/16bcdb38b6092939ed0994ee7cefab7574b50d2e))
* improve readme onboarding flow ([691b242](https://github.com/loonghao/dcc-mcp-core/commit/691b242591d8f5f5828523cd7148a57d6a2620db))
* simplify architecture readme section ([2dbd4d1](https://github.com/loonghao/dcc-mcp-core/commit/2dbd4d1657286df152af6933988cef339c2795ad))

## [0.17.9](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.8...v0.17.9) (2026-05-18)


### Features

* add gateway smoke command ([27bbecd](https://github.com/loonghao/dcc-mcp-core/commit/27bbecd1527e0bc503056286d4e8ef28b89345a3))
* add remote gateway listener ([14e989d](https://github.com/loonghao/dcc-mcp-core/commit/14e989d6d625c3e226f251b18751b6b15c258503))
* complete rest progressive loading ([bfb8e11](https://github.com/loonghao/dcc-mcp-core/commit/bfb8e11bc3327e639f4efdf1de18ccbce8a04987))


### Bug Fixes

* harden gateway initialization ([67d11f3](https://github.com/loonghao/dcc-mcp-core/commit/67d11f3c1a3943549e89b2c2dc153e97e05be56d))
* keep unloaded capabilities instance scoped ([3126347](https://github.com/loonghao/dcc-mcp-core/commit/3126347807196fead7cbbfe79baca41014e8c358))
* publish challenger sentinel during gateway takeover ([0df3adf](https://github.com/loonghao/dcc-mcp-core/commit/0df3adf6059b6f144ac4fe0f7f51636188c7a4fa))
* retry gateway cooperative yield ([ef6fccb](https://github.com/loonghao/dcc-mcp-core/commit/ef6fccb0566af44da827c9fe224a2396f06f5434))


### Code Refactoring

* split skill rest service tests ([62f0b48](https://github.com/loonghao/dcc-mcp-core/commit/62f0b4895200bb1be04ea636204efe6259f24bcc))

## [0.17.8](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.7...v0.17.8) (2026-05-18)


### Features

* add skill lint command ([aa71cab](https://github.com/loonghao/dcc-mcp-core/commit/aa71cab6e6518ad78fee53588c1f831759ab1e93))
* **admin-ui:** improve gateway dashboard interactions ([67ce886](https://github.com/loonghao/dcc-mcp-core/commit/67ce886d8202d809ef7e61f4ea27dc7110ec41e0))


### Bug Fixes

* default affinity enforcement from declarations ([0f1d2e9](https://github.com/loonghao/dcc-mcp-core/commit/0f1d2e93cf0dad52534b921bcfcf7f6fd6f6eab4))

## [0.17.7](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.6...v0.17.7) (2026-05-17)


### Features

* add cli gateway clawhub skill ([d6446be](https://github.com/loonghao/dcc-mcp-core/commit/d6446be710fec202354585836fbadcfee5ac64ef))
* structure gateway yield fallback ([e026dca](https://github.com/loonghao/dcc-mcp-core/commit/e026dcad95487a7999d14ed4135c02d4b9ba1387))

## [0.17.6](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.5...v0.17.6) (2026-05-17)


### Bug Fixes

* retag server binary wheels as py3-none ([5d98fcc](https://github.com/loonghao/dcc-mcp-core/commit/5d98fcca4daad36d53ea593567e2fd1580cca8e3))
* surface gateway host death metadata ([6beb173](https://github.com/loonghao/dcc-mcp-core/commit/6beb17345ceafef920ae287f8bc96cb78b58271f))

## [0.17.5](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.4...v0.17.5) (2026-05-17)


### Features

* **cli:** add dcc-mcp control plane ([605ae03](https://github.com/loonghao/dcc-mcp-core/commit/605ae0371fbb88e8483c0f4a33c79f76d5ef5763))
* **cli:** add one-click install and release assets ([edc5a90](https://github.com/loonghao/dcc-mcp-core/commit/edc5a9079c48f366dd68561afb8b05d7ced0394e))
* **skills:** add dcc-rest-gateway ClawHub skill for REST-only DCC control ([8c9c39f](https://github.com/loonghao/dcc-mcp-core/commit/8c9c39ff6dc47ad84eb2ffaae81341e3d11bfd27))


### Bug Fixes

* **release:** support Python 3.7 server wheels ([6540efb](https://github.com/loonghao/dcc-mcp-core/commit/6540efb1827f3805bcb45421b30ede40d7becaf3))
* **transport:** force registry reload before ghost pruning ([6af8160](https://github.com/loonghao/dcc-mcp-core/commit/6af8160d113c0233617c381959f87585e0585001))

## [0.17.4](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.3...v0.17.4) (2026-05-17)


### Bug Fixes

* **dispatcher:** use typing aliases for Python 3.7 wheel import ([222aee3](https://github.com/loonghao/dcc-mcp-core/commit/222aee36254326a2fbd24925bb11c86b867f6287))

## [0.17.3](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.2...v0.17.3) (2026-05-17)


### Features

* **dispatcher:** add HostUiDispatcherBase and tools/list stub policy ([11a1251](https://github.com/loonghao/dcc-mcp-core/commit/11a1251b662973e966dcc156b67939b664f34c7a))
* **sandbox:** wire SandboxPolicy into in-process executor ([70bc970](https://github.com/loonghao/dcc-mcp-core/commit/70bc970731acdd5b87f86cc3ebc0bd4968e4dc26))
* **sidecar:** gateway health probe and election failover ([1b996a1](https://github.com/loonghao/dcc-mcp-core/commit/1b996a1d492919a7669ca1bc5b74488efdc14b62))


### Bug Fixes

* **test:** patch _is_port_free in election e2e to avoid TIME_WAIT flake ([4ca228a](https://github.com/loonghao/dcc-mcp-core/commit/4ca228a3685b34fb85d5d720ec7b8f9482ff2bd4))

## [0.17.2](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.1...v0.17.2) (2026-05-16)


### Features

* **commandport:** dynamic Python-module bootstrap on connect (RFC [#998](https://github.com/loonghao/dcc-mcp-core/issues/998)) ([#1008](https://github.com/loonghao/dcc-mcp-core/issues/1008)) ([8bfcca3](https://github.com/loonghao/dcc-mcp-core/commit/8bfcca3018fb6cfca2369a69a7562bca109783f2))
* **gateway:** progressive list_skills and instance-offline provenance ([88b6b5f](https://github.com/loonghao/dcc-mcp-core/commit/88b6b5fd6d7f88f6abaf1a85f35342f4b3defb8f))
* **host-rpc:** CommandPortClient + URI scheme registry, sidecar wires HostRpcClient on startup (RFC [#998](https://github.com/loonghao/dcc-mcp-core/issues/998) Phase 2) ([30411c6](https://github.com/loonghao/dcc-mcp-core/commit/30411c6b181b4c596b6b80cb0b34e80308f9f186))
* **host-rpc:** qtserver:// scheme + universal dcc_qt_dispatcher (RFC [#998](https://github.com/loonghao/dcc-mcp-core/issues/998)) ([a930e23](https://github.com/loonghao/dcc-mcp-core/commit/a930e236c574e4df51842f9c7316085176f13848))
* **sidecar:** MCP HTTP listener inside the sidecar process (RFC [#998](https://github.com/loonghao/dcc-mcp-core/issues/998) Phase 2, closes the dispatch loop) ([#1010](https://github.com/loonghao/dcc-mcp-core/issues/1010)) ([ff3dd84](https://github.com/loonghao/dcc-mcp-core/commit/ff3dd848de89d69654e4f82bb0ef5e4d8d91e489))
* **transport:** ServiceEntry::display_id() + expose on gateway://instances (RFC [#998](https://github.com/loonghao/dcc-mcp-core/issues/998)) ([2616546](https://github.com/loonghao/dcc-mcp-core/commit/2616546d868d5f49076ad59ca2d568f54a08b1d6))


### Bug Fixes

* **gateway:** cap initialize latency and log slow MCP dispatch ([#1009](https://github.com/loonghao/dcc-mcp-core/issues/1009)) ([40d8d88](https://github.com/loonghao/dcc-mcp-core/commit/40d8d889ec8b736a56d3745a8bc1ce386ce94ab5))
* **gateway:** consolidate MCP meta-tools to 6 verbs and preserve describe schemas ([e7e3c7e](https://github.com/loonghao/dcc-mcp-core/commit/e7e3c7ec5f36a174a6eeb8d24ff13fd32197d649))
* **gateway:** make failover work after a gateway crashes (TIME_WAIT recovery) ([1226ce3](https://github.com/loonghao/dcc-mcp-core/commit/1226ce391c962ec4f8c1319cfb126d4d83d540b7))
* **gateway:** sweep stale __gateway__ sentinels on every win (rotation pollution) ([e52ba8f](https://github.com/loonghao/dcc-mcp-core/commit/e52ba8f3624abd50db0223c99ec4f1ae8ce75b22))
* **inprocess:** plumb timeout_hint_secs into dispatcher timeout_ms ([ed9f52e](https://github.com/loonghao/dcc-mcp-core/commit/ed9f52e7f4a3de9c23d787119808a8c8f63c7672))
* **sidecar:** align `default_registry_dir` with `GatewayRunner::new` ([ed49194](https://github.com/loonghao/dcc-mcp-core/commit/ed49194648be51c2d98f74994060e5dae407b60c))

## [Unreleased]

## [0.17.1](https://github.com/loonghao/dcc-mcp-core/compare/v0.17.0...v0.17.1) (2026-05-16)


### Features

* **admin:** add SQLite persistence, skill-path CRUD, and AdminPersistConfig refactor ([3735162](https://github.com/loonghao/dcc-mcp-core/commit/37351624137f01492b3b5181521a612a2313f3f6))
* **host-rpc:** new crate `dcc-mcp-host-rpc` — HostRpcClient trait + HostDied envelope (RFC [#998](https://github.com/loonghao/dcc-mcp-core/issues/998)) ([8e66787](https://github.com/loonghao/dcc-mcp-core/commit/8e667874690ee2766522ae31f816c26c027d188f))
* **models:** add `risk_class` to ToolDeclaration (RFC [#998](https://github.com/loonghao/dcc-mcp-core/issues/998) Phase 1, schema only) ([c71cab7](https://github.com/loonghao/dcc-mcp-core/commit/c71cab78858a19111f9e558d3f558e4f030eaed6))
* **server:** add `sidecar` subcommand + PyPI binary distribution ([#998](https://github.com/loonghao/dcc-mcp-core/issues/998), [#1002](https://github.com/loonghao/dcc-mcp-core/issues/1002)) ([7ed63a3](https://github.com/loonghao/dcc-mcp-core/commit/7ed63a3e770d99a28f31c84075b804c913b8f4a1))


### Bug Fixes

* **gateway:** preserve full inputSchema, index unloaded skills, demote meta-tools ([#992](https://github.com/loonghao/dcc-mcp-core/issues/992), [#993](https://github.com/loonghao/dcc-mcp-core/issues/993), [#994](https://github.com/loonghao/dcc-mcp-core/issues/994)) ([7eb72ef](https://github.com/loonghao/dcc-mcp-core/commit/7eb72ef94c6aac040ff8a3dce3d92120f1a13fc4))
* **search:** strengthen meta-tool exclusion — zero score when query doesn't target tool name ([c14657b](https://github.com/loonghao/dcc-mcp-core/commit/c14657b948fc175d0a06fdc7b1bdb03347d5a445))
* **test:** mark regression tests as xfail for [#992](https://github.com/loonghao/dcc-mcp-core/issues/992)/[#993](https://github.com/loonghao/dcc-mcp-core/issues/993)/[#995](https://github.com/loonghao/dcc-mcp-core/issues/995)/[#996](https://github.com/loonghao/dcc-mcp-core/issues/996) ([2a8b403](https://github.com/loonghao/dcc-mcp-core/commit/2a8b4035822a49f656308c717bbc01b14d9aee33))


### Code Refactoring

* **release:** fold dcc-mcp-server wheel build into release.yml (no second cargo build) ([695fd03](https://github.com/loonghao/dcc-mcp-core/commit/695fd0329647944e2b3e2ecfb589e8348133a702))

## [0.17.0](https://github.com/loonghao/dcc-mcp-core/compare/v0.16.0...v0.17.0) (2026-05-15)


### Features

* **mcp:** migrate MCP transport to rmcp SDK ([#985](https://github.com/loonghao/dcc-mcp-core/issues/985)) ([27a4b44](https://github.com/loonghao/dcc-mcp-core/commit/27a4b4400be8d5cded2f276d499c1ce54d9a228a))
* **mcp:** add rmcp SDK integration spike behind feature flag ([#985](https://github.com/loonghao/dcc-mcp-core/issues/985)) ([88a28ce](https://github.com/loonghao/dcc-mcp-core/commit/88a28ce6b4eb0db395fb24e36d069358ee6faf98))
* **skills:** auto-generate inputSchema from Python script signatures (closes [#978](https://github.com/loonghao/dcc-mcp-core/issues/978)) ([d6fa942](https://github.com/loonghao/dcc-mcp-core/commit/d6fa94231df67e5b3bee6370d8294afa3ad7e822))


### Bug Fixes

* **admin:** inline DCC icons, enable admin feature, migrate to cargo-llvm-cov ([#974](https://github.com/loonghao/dcc-mcp-core/issues/974)) ([05bfc0f](https://github.com/loonghao/dcc-mcp-core/commit/05bfc0f1f0947fdfed0bf4263dcbe245f8b3115b))
* **ci:** add Python setup to rust-check job and fix cargo-clippy conflict ([1bde6c8](https://github.com/loonghao/dcc-mcp-core/commit/1bde6c8cd74181f2103f36d71636964fd0441b64))
* **ci:** add cargo PATH verification before maturin build (macOS) ([73cfa7f](https://github.com/loonghao/dcc-mcp-core/commit/73cfa7f8092e4789f44bd3ae8b436bdf907a7a41))
* **ci:** make schema_gen test resilient + bypass cargo subcommand on macOS ([c7dc8d9](https://github.com/loonghao/dcc-mcp-core/commit/c7dc8d9c0d5d9beb33cafb0029b9ae8e6a098efd))
* **ci:** unblock Windows wheel build (admin-ui npm + stubgen order) ([2f75655](https://github.com/loonghao/dcc-mcp-core/commit/2f756555a1a59f916dcc9efc84a4081fbdf7bc8e))
* **ci:** use vx cargo in stubgen recipe to ensure correct cargo in PATH ([a64d04e](https://github.com/loonghao/dcc-mcp-core/commit/a64d04e7d44b2ee249055a984b511347750ba427))
* **ci:** verify cargo is in PATH after Rust toolchain setup (macOS fix) ([d473662](https://github.com/loonghao/dcc-mcp-core/commit/d4736626c9587a5fce4c6202eed19e239531c830))
* **docs:** repair skill ownership links ([0aef2fe](https://github.com/loonghao/dcc-mcp-core/commit/0aef2fe0207f0f196c1fb20408e7f861fde6ffdd))
* **mcp:** adapt tests for rmcp stateless mode and fix CHANGELOG ordering ([a8bcfbd](https://github.com/loonghao/dcc-mcp-core/commit/a8bcfbdf48373540700552c776fad3946af7337f))
* **mcp:** restore full rmcp tools/list and tools/call parity ([eac90bc](https://github.com/loonghao/dcc-mcp-core/commit/eac90bc4a593da84b9fbf923a37112e4821eed0f))
* **mcp:** restore async job dispatch and satisfy clippy ([77a5276](https://github.com/loonghao/dcc-mcp-core/commit/77a52766381ef2b17b2840284fa832dc19d2b032))
* **mcp:** split async dispatch, emit isError=false, run rustfmt ([05f3fce](https://github.com/loonghao/dcc-mcp-core/commit/05f3fce43dbbefb69b6b254faee23cb96196e1ed))
* **mcp:** restore async meta opt-in and gateway SSE Accept ([1290e75](https://github.com/loonghao/dcc-mcp-core/commit/1290e754bb3a2c3fde322686b40d6cd418f7f60b))
* **mcp:** restore initialize negotiation and protocol JSON-RPC errors ([bc669f0](https://github.com/loonghao/dcc-mcp-core/commit/bc669f02402ae706ca53eee15bfbc6274dd89c35))
* **release:** align gateway dependency version ([39e3fc7](https://github.com/loonghao/dcc-mcp-core/commit/39e3fc7b3f423b188478ddeba8c2f7c1378194ce))
* **skills:** skip *args/**kwargs by kind in input-schema helper ([727736b](https://github.com/loonghao/dcc-mcp-core/commit/727736b0c1fa1f953f0557eac549362addbcf05c))
* **tests:** align rmcp async/job assertions with sync fallback ([ed8643c](https://github.com/loonghao/dcc-mcp-core/commit/ed8643cd51c62a1c68ac184b0611a84a1f0bd957))
* **tests:** handle missing properties in schema_gen test ([c1e1bab](https://github.com/loonghao/dcc-mcp-core/commit/c1e1baba14ed749b12737259a8d65dd0022ee064))
* update Cargo.lock with corrected dependencies ([#977](https://github.com/loonghao/dcc-mcp-core/issues/977)) ([9dff49a](https://github.com/loonghao/dcc-mcp-core/commit/9dff49a0b92f06b708872888dc4e1aea82a5d2b2))


### Code Refactoring

* **mcp:** drop bare-name fallback in rmcp tools/call ([de4c2a1](https://github.com/loonghao/dcc-mcp-core/commit/de4c2a11df3e52db0bf17612b4d50d4696bfb971))
* **mcp:** replace tool_list_legacy with mcp_tool_catalog ([54b9a61](https://github.com/loonghao/dcc-mcp-core/commit/54b9a61bcf3736825c8bdf80c9188903f8254d24))


### Documentation

* refresh AI agent gateway references ([69b57e8](https://github.com/loonghao/dcc-mcp-core/commit/69b57e83e3c73d2e61a567aabc86a6c65aa860e0))

## [0.16.0](https://github.com/loonghao/dcc-mcp-core/compare/v0.15.9...v0.16.0) (2026-05-13)


### ⚠ BREAKING CHANGES

* Clients must use i_<id8>__<escaped> for gateway-prefixed MCP tool/prompt names. SKILL tools must use canonical YAML keys.

### Features

* **admin-ui:** expand call trace details ([#961](https://github.com/loonghao/dcc-mcp-core/issues/961)) ([0a2a888](https://github.com/loonghao/dcc-mcp-core/commit/0a2a8882e26f82af37a3af7c8b05cfb038df1315))
* **admin-ui:** refresh embedded gateway console theme ([ed83dac](https://github.com/loonghao/dcc-mcp-core/commit/ed83daca724d049d92a859b7d5596f55e00a8a9f))
* **admin:** add DCC-type icons + on-disk log rendering ([3c5146f](https://github.com/loonghao/dcc-mcp-core/commit/3c5146f720a4fb2b6c6afb17286b8f94ea19c96b)), closes [#963](https://github.com/loonghao/dcc-mcp-core/issues/963)
* **admin:** add maya icon (autodesk.svg) to DCC_ICON_MAP ([e79bd55](https://github.com/loonghao/dcc-mcp-core/commit/e79bd558d197bd5fa625573d13e82976c667f179))
* **admin:** persist audit traces as jsonl ([#964](https://github.com/loonghao/dcc-mcp-core/issues/964)) ([fac89f6](https://github.com/loonghao/dcc-mcp-core/commit/fac89f600830bbfb947079d8edde80ade31415b5))
* **admin:** ship Vite/React admin SPA and wire release-please ([bc3d980](https://github.com/loonghao/dcc-mcp-core/commit/bc3d980da59e2835924f46230de6042b9dbeecdc))
* core iteration - gateway search refactor + write_temp_file skill ([0d94c6d](https://github.com/loonghao/dcc-mcp-core/commit/0d94c6dbe4ce134586ba97ef30b9badb0110d629))
* **gateway:** add call_tools MCP and POST /v1/call_batch ([3ade6b2](https://github.com/loonghao/dcc-mcp-core/commit/3ade6b2a08d44dabb2edae8b02cb0c4790fee3bc))


### Bug Fixes

* add canonical MCP wire crate ([689e5e3](https://github.com/loonghao/dcc-mcp-core/commit/689e5e3d69b6368ad3d0c28f698c6020c4c9c7cb))
* **admin-ui:** add data-panel attrs so admin HTML passes gateway tests ([a18158d](https://github.com/loonghao/dcc-mcp-core/commit/a18158d156acb91472482cb465a7d289394bfcdf))
* **admin:** generate embedded UI during cargo build ([dcf7496](https://github.com/loonghao/dcc-mcp-core/commit/dcf7496e00a387b4d1ec51873c745154f7379832))
* **admin:** maya icon matching + default log dir in tests ([fd134cf](https://github.com/loonghao/dcc-mcp-core/commit/fd134cfac2e1fd69f9c788e4ab40b47e3fb09d60))
* **ci:** manylinux wheel build without vx in Docker ([e0f7cf7](https://github.com/loonghao/dcc-mcp-core/commit/e0f7cf70d70d857cf61a6fa2c2e4510d204412cb))
* **gateway:** include resilience modules and normalize tool arguments ([2a2ab1b](https://github.com/loonghao/dcc-mcp-core/commit/2a2ab1be28b45c876d88ef25bf53cf0cbfe81510))
* **gateway:** refresh FileRegistry before pool lease mutations ([59eced9](https://github.com/loonghao/dcc-mcp-core/commit/59eced923d63f78aecaf204c4c55c74f54ba5252))
* **gateway:** remove cursor-safe toggles; pin just dev to .venv ([a025899](https://github.com/loonghao/dcc-mcp-core/commit/a025899a4f08ba9f8268ea5956af7010c2e0b245))
* **gateway:** repair GatewayState construction after Default removal ([e06063b](https://github.com/loonghao/dcc-mcp-core/commit/e06063b355f4d4b4d01618db6723cba063ccbbf6))
* **models:** add SkillMetadata.stage for dcc-mcp.skills loader ([36b6ef0](https://github.com/loonghao/dcc-mcp-core/commit/36b6ef0ad231a08fbcb5fa0c1ec1e7d70eb5fef6))


### Code Refactoring

* **python:** remove legacy server compatibility paths ([ef385ed](https://github.com/loonghao/dcc-mcp-core/commit/ef385ed2f9b8329e13aceb12df8acdfa27d5fde2))
* tighten gateway routing and skill YAML surface ([017fdeb](https://github.com/loonghao/dcc-mcp-core/commit/017fdeb96ba9ac2eb349ba158883a1e05ead9c6e))


### Documentation

* add skill ownership policy for bundled adapter skills ([200f810](https://github.com/loonghao/dcc-mcp-core/commit/200f810e382f29f1d2280412ff00005b66b39440)), closes [#967](https://github.com/loonghao/dcc-mcp-core/issues/967)
* document gateway call_tool wrapper payloads and object-shaped arguments ([3a3bdb6](https://github.com/loonghao/dcc-mcp-core/commit/3a3bdb6423db0a896f8d3a0af1c1fa91b4739a7b))
* document gateway call_tool wrapper payloads and object-shaped arguments ([f7b60e5](https://github.com/loonghao/dcc-mcp-core/commit/f7b60e5cd9fc789b1606a6cd60cf6775b8af2407)), closes [#968](https://github.com/loonghao/dcc-mcp-core/issues/968)
* enforce skill ownership policy for bundled adapter skills ([f115d03](https://github.com/loonghao/dcc-mcp-core/commit/f115d03ad1a6416eceeb2a28d1cac0f52c9fdccb))
* refresh gateway admin observability docs ([2c714b0](https://github.com/loonghao/dcc-mcp-core/commit/2c714b06fde6527b4828fa91b6506d662a4a4f3f))
* remove legacy server construction references ([2988314](https://github.com/loonghao/dcc-mcp-core/commit/29883142b48a1e97c6c9aa523ed13d3a31dfb286))
* **zh:** sync admin ui guide ([#962](https://github.com/loonghao/dcc-mcp-core/issues/962)) ([77a1165](https://github.com/loonghao/dcc-mcp-core/commit/77a1165128201e9e321bf9b1a72624d2f1653d93))

## [0.15.9](https://github.com/loonghao/dcc-mcp-core/compare/v0.15.8...v0.15.9) (2026-05-12)


### Features

* add VRS HTTP trace replayer and CI validation ([50dfa58](https://github.com/loonghao/dcc-mcp-core/commit/50dfa58fbef3f46f9d378fa8112ad4f64d45e437))
* **admin-ui:** add traces and stats panels ([#958](https://github.com/loonghao/dcc-mcp-core/issues/958)) ([263aa38](https://github.com/loonghao/dcc-mcp-core/commit/263aa38b8bce0753d80d1985b1d47d0175cd9372))
* **admin-ui:** infer DCC for gateway calls ([#960](https://github.com/loonghao/dcc-mcp-core/issues/960)) ([56bb832](https://github.com/loonghao/dcc-mcp-core/commit/56bb8329fb1074878f420e333e99fdc180bbb782))
* **admin-ui:** show call request ids and errors ([#959](https://github.com/loonghao/dcc-mcp-core/issues/959)) ([b5766ab](https://github.com/loonghao/dcc-mcp-core/commit/b5766abb6a49861c08944f4e2b8efe97e3dbd021))
* **skills:** enforce thread affinity opt-in ([#957](https://github.com/loonghao/dcc-mcp-core/issues/957)) ([3dd7fbb](https://github.com/loonghao/dcc-mcp-core/commit/3dd7fbbeec48a387c630d8d1e25a1455553fa160))


### Bug Fixes

* **gateway:** exclude status-stale instances ([#951](https://github.com/loonghao/dcc-mcp-core/issues/951)) ([f049a00](https://github.com/loonghao/dcc-mcp-core/commit/f049a00e104f16ba13a24d94625980583583bb05))
* **gateway:** find short capability queries ([#955](https://github.com/loonghao/dcc-mcp-core/issues/955)) ([17c6df7](https://github.com/loonghao/dcc-mcp-core/commit/17c6df7b3b9fedfcfbd40d83a62cb5997874c1c4))
* **gateway:** share instance id resolution ([#956](https://github.com/loonghao/dcc-mcp-core/issues/956)) ([1948602](https://github.com/loonghao/dcc-mcp-core/commit/1948602882e3a6dc7e6499867e2b1b533f4d58c3))
* **skills:** activate groups when loading skills ([#954](https://github.com/loonghao/dcc-mcp-core/issues/954)) ([1b913f5](https://github.com/loonghao/dcc-mcp-core/commit/1b913f5d0894589c0053d9630d8c3023cfd2efa9))
* **transport:** expose stale service status to Python ([#953](https://github.com/loonghao/dcc-mcp-core/issues/953)) ([5697752](https://github.com/loonghao/dcc-mcp-core/commit/5697752ffd530769522863a7b92f56586b0a158a))


### Documentation

* expand VRS guidance and gateway REST trace catalog ([2b6b9f8](https://github.com/loonghao/dcc-mcp-core/commit/2b6b9f8ae1e99a3aab22cf952da3b6ad71be81bb))
* refresh agent architecture indexes ([d1cf57f](https://github.com/loonghao/dcc-mcp-core/commit/d1cf57f44cc63f0bb5f2198c7dec3764e89e7e42))

## [0.15.8](https://github.com/loonghao/dcc-mcp-core/compare/v0.15.7...v0.15.8) (2026-05-11)


### Features

* **admin:** Phase 2 per-call dispatch traces with payload capture ([#863](https://github.com/loonghao/dcc-mcp-core/issues/863)) ([b87c94a](https://github.com/loonghao/dcc-mcp-core/commit/b87c94a1ac67621b292cee5e02901e950f7dbea9))
* **admin:** Phase 3 statistics dashboard — GET /admin/api/stats ([#863](https://github.com/loonghao/dcc-mcp-core/issues/863)) ([1178135](https://github.com/loonghao/dcc-mcp-core/commit/11781353a3e6d54f267234360e4365b7e69287cd))
* **admin:** Phase 4 — per-instance Worker cards ([#863](https://github.com/loonghao/dcc-mcp-core/issues/863)) ([#883](https://github.com/loonghao/dcc-mcp-core/issues/883)) ([418686a](https://github.com/loonghao/dcc-mcp-core/commit/418686a219f39965d56dc4f8d967c74b161caf17))


### Bug Fixes

* **election:** faster failover + bind-based port probe for Windows TIME_WAIT ([#855](https://github.com/loonghao/dcc-mcp-core/issues/855)) ([002abbf](https://github.com/loonghao/dcc-mcp-core/commit/002abbf2eaf788e7f6699eb2536c449055fdab1d))
* **errors:** add #[must_use] to all error types and Result aliases ([#844](https://github.com/loonghao/dcc-mcp-core/issues/844)) ([10cdf86](https://github.com/loonghao/dcc-mcp-core/commit/10cdf862ff8c1918b58852b21031a11369c3dfbe))
* **errors:** remove #[must_use] from type aliases — not valid in Rust 1.95 ([f62acaf](https://github.com/loonghao/dcc-mcp-core/commit/f62acaf8c72b5094f9f880f0bfb3377d5385d589))
* **gateway:** add circuit-breaker to SSE reconnect loop to stop reconnect storm ([#861](https://github.com/loonghao/dcc-mcp-core/issues/861)) ([34f9edc](https://github.com/loonghao/dcc-mcp-core/commit/34f9edc01cea5fc7b1b2c7393f0ba72defc0d33a))
* **gateway:** fix clippy::unused_mut and useless_conversion in tasks.rs ([ab591b7](https://github.com/loonghao/dcc-mcp-core/commit/ab591b7bd55a57c8f2a32bd6f74ef78b4c61e71b))
* **gateway:** reduce eviction window from ~60s to ~7s and probe concurrently ([#854](https://github.com/loonghao/dcc-mcp-core/issues/854)) ([fc95884](https://github.com/loonghao/dcc-mcp-core/commit/fc958848dba7d90c315fece09a81ee08215e04fe))
* **gateway:** replace production unwrap() calls with safe alternatives ([#840](https://github.com/loonghao/dcc-mcp-core/issues/840)) ([f1f7a81](https://github.com/loonghao/dcc-mcp-core/commit/f1f7a8178e7655d691819a9e484811434a7e89d1))
* **gateway:** surface unloaded-skill tools in search_tools ([#858](https://github.com/loonghao/dcc-mcp-core/issues/858)) ([4ab1647](https://github.com/loonghao/dcc-mcp-core/commit/4ab16474c4f7fccf58e4d148c2f49d3f607700fd))
* **gateway:** wire AuditMiddleware into default chain — Admin UI Calls tab now populated ([#864](https://github.com/loonghao/dcc-mcp-core/issues/864)) ([#869](https://github.com/loonghao/dcc-mcp-core/issues/869)) ([24b3874](https://github.com/loonghao/dcc-mcp-core/commit/24b3874f1caf8081e67a990659bee94cc54ac0d1))
* **http-py:** register WorkspaceRoots in _core ([#852](https://github.com/loonghao/dcc-mcp-core/issues/852)) ([#922](https://github.com/loonghao/dcc-mcp-core/issues/922)) ([3f0fc7d](https://github.com/loonghao/dcc-mcp-core/commit/3f0fc7df9a3696869ec8b02b90351c74a3ff81b9))
* **http:** add missing health_check_interval_secs/failures fields to GatewayConfig ([#854](https://github.com/loonghao/dcc-mcp-core/issues/854)) ([49f4d6f](https://github.com/loonghao/dcc-mcp-core/commit/49f4d6f1bf876c9cde9e26101383938bc205383a))
* **lint:** ruff fixes for DccServerOptions PR ([#850](https://github.com/loonghao/dcc-mcp-core/issues/850)) ([f9b9adc](https://github.com/loonghao/dcc-mcp-core/commit/f9b9adc1bacf84c5a28a89454eab1046a45e6676))
* **models:** accept inputSchema/outputSchema camelCase in tools.yaml ([#857](https://github.com/loonghao/dcc-mcp-core/issues/857)) ([0b46f66](https://github.com/loonghao/dcc-mcp-core/commit/0b46f66f7dad8151e6b48bedc3ecca1e1142acfd))
* **output:** pause OutputCapture during execute_python to stop stdout double-capture ([#856](https://github.com/loonghao/dcc-mcp-core/issues/856)) ([bb9786f](https://github.com/loonghao/dcc-mcp-core/commit/bb9786fe6094daff17a2dbdf96959794eac18749))
* **server:** add missing health_check_interval_secs/failures to GatewayConfig ([#854](https://github.com/loonghao/dcc-mcp-core/issues/854)) ([1f9f0e1](https://github.com/loonghao/dcc-mcp-core/commit/1f9f0e13da3e3c4f2bf80e2ed53bfd0b58104223))
* **skills:** migrate dcc-diagnostics SKILL.md to nested dcc-mcp: metadata format ([#859](https://github.com/loonghao/dcc-mcp-core/issues/859)) ([2120ed5](https://github.com/loonghao/dcc-mcp-core/commit/2120ed5064fdae718d184063fe909d0d1d4b7aa3))
* **transport:** stable write_atomic temp filename eliminates AV/EDR churn on Windows ([#853](https://github.com/loonghao/dcc-mcp-core/issues/853)) ([b590e40](https://github.com/loonghao/dcc-mcp-core/commit/b590e40c9d2f3e45fe7bb1dfc43d52e2d2317aef))


### Code Refactoring

* **gateway:** introduce dcc-mcp-gateway-core domain crate ([#845](https://github.com/loonghao/dcc-mcp-core/issues/845)) ([#894](https://github.com/loonghao/dcc-mcp-core/issues/894)) ([d5c7981](https://github.com/loonghao/dcc-mcp-core/commit/d5c7981f0a34d07faefa9ba0ce024dcb261c3937))
* **gateway:** introduce SRP sub-state views on GatewayState ([#839](https://github.com/loonghao/dcc-mcp-core/issues/839)) ([#893](https://github.com/loonghao/dcc-mcp-core/issues/893)) ([c7761d7](https://github.com/loonghao/dcc-mcp-core/commit/c7761d7b869956c9339ff7d37e8bacd91a0e9975))
* **gateway:** migrate CapabilityRecord + slug helpers to gateway-core ([#845](https://github.com/loonghao/dcc-mcp-core/issues/845)) ([#896](https://github.com/loonghao/dcc-mcp-core/issues/896)) ([99eca5a](https://github.com/loonghao/dcc-mcp-core/commit/99eca5a580977d11aaa4c8898c9fc42bfaa70c3e))
* **gateway:** migrate IndexSnapshot + InstanceFingerprint to gateway-core ([#845](https://github.com/loonghao/dcc-mcp-core/issues/845)) ([#900](https://github.com/loonghao/dcc-mcp-core/issues/900)) ([25d857b](https://github.com/loonghao/dcc-mcp-core/commit/25d857b0bc4c8dfc14401ced3558edc81705e20b))
* **gateway:** migrate RefreshReason + BuildOutcome to gateway-core ([#845](https://github.com/loonghao/dcc-mcp-core/issues/845)) ([#903](https://github.com/loonghao/dcc-mcp-core/issues/903)) ([a8c92d4](https://github.com/loonghao/dcc-mcp-core/commit/a8c92d4c3e99ba4d5ec670bf27d72789d91b8cbd))
* **gateway:** migrate search_ranking scorers to gateway-core ([#845](https://github.com/loonghao/dcc-mcp-core/issues/845)) ([#905](https://github.com/loonghao/dcc-mcp-core/issues/905)) ([a2c09e0](https://github.com/loonghao/dcc-mcp-core/commit/a2c09e0231d8ca40a97588a3f66e9b9239373b46))
* **gateway:** migrate SearchQuery/Hit/Page/Mode wire types to gateway-core ([#845](https://github.com/loonghao/dcc-mcp-core/issues/845)) ([#898](https://github.com/loonghao/dcc-mcp-core/issues/898)) ([5d6d9a9](https://github.com/loonghao/dcc-mcp-core/commit/5d6d9a99696139fe00e7dbe1bd4dbfaf5844c53c))
* **gateway:** move event wire types to core ([c575701](https://github.com/loonghao/dcc-mcp-core/commit/c575701860174fdde982c03be6c399930a145ccc))
* **gateway:** move OpenAPI auth types to core ([0b4115a](https://github.com/loonghao/dcc-mcp-core/commit/0b4115a9c9c93affc6150d489907431974bdb6f1))
* **gateway:** move resource URI domain helpers to core ([00ccf78](https://github.com/loonghao/dcc-mcp-core/commit/00ccf789aba42e1ec813b73790b6a82ebb5c7b2f))
* **gateway:** move search ranking loop to gateway-core ([#845](https://github.com/loonghao/dcc-mcp-core/issues/845)) ([9bcc67f](https://github.com/loonghao/dcc-mcp-core/commit/9bcc67f91dbb89b78b470bdee56467f70e398a66))
* **gateway:** split backend client tests ([bd0b4e7](https://github.com/loonghao/dcc-mcp-core/commit/bd0b4e78f69e4a78d5448c03d5a295db0431b246))
* **gateway:** split backend_client.rs (1491 lines) into focused submodules ([#841](https://github.com/loonghao/dcc-mcp-core/issues/841)) ([#870](https://github.com/loonghao/dcc-mcp-core/issues/870)) ([72fa312](https://github.com/loonghao/dcc-mcp-core/commit/72fa3123d87d5291dbc0ecc28207f0f35c78fe13))
* **gateway:** split state view modules ([b2fc838](https://github.com/loonghao/dcc-mcp-core/commit/b2fc838f1622cecb98f22b8c7942464b88f9cf7e))
* **gateway:** split task supervisors ([546a2a6](https://github.com/loonghao/dcc-mcp-core/commit/546a2a617baa25083925adf7c6142a5397ad357a))
* **http-py:** move remaining Python bindings from http crate ([#852](https://github.com/loonghao/dcc-mcp-core/issues/852)) ([#921](https://github.com/loonghao/dcc-mcp-core/issues/921)) ([613570e](https://github.com/loonghao/dcc-mcp-core/commit/613570e5580875586c331c987d6a2f46001de25e))
* **http-py:** move WorkspaceRoots binding out of http crate ([#852](https://github.com/loonghao/dcc-mcp-core/issues/852)) ([#920](https://github.com/loonghao/dcc-mcp-core/issues/920)) ([8d54fe8](https://github.com/loonghao/dcc-mcp-core/commit/8d54fe8decabca6eee5f10d1636e22eed0ed6c23))
* **http-py:** split config support modules ([f9ce1af](https://github.com/loonghao/dcc-mcp-core/commit/f9ce1af425afa03e2d3a1ecd8ee6f657e9ecc5b1))
* **http-py:** use http-types for config bindings ([fadb318](https://github.com/loonghao/dcc-mcp-core/commit/fadb318f08f6035e286c07e317e874e8e31753d9))
* **http-server:** split executor tests ([587911b](https://github.com/loonghao/dcc-mcp-core/commit/587911b4414d7918e15334b6d9089d67395e3263))
* **http-types:** split config aggregate module ([13cf9b7](https://github.com/loonghao/dcc-mcp-core/commit/13cf9b75eabe20225d8c847fc8896566b49a6a4b))
* **http-types:** split config value modules ([0054c79](https://github.com/loonghao/dcc-mcp-core/commit/0054c793cc54110ac152c0abcf04ef853382dd8d))
* **http:** centralize ServerState construction ([#852](https://github.com/loonghao/dcc-mcp-core/issues/852)) ([#916](https://github.com/loonghao/dcc-mcp-core/issues/916)) ([3d36571](https://github.com/loonghao/dcc-mcp-core/commit/3d365713040e55827d65348468b4005ca95e7027))
* **http:** extract server support crate ([#852](https://github.com/loonghao/dcc-mcp-core/issues/852)) ([6199573](https://github.com/loonghao/dcc-mcp-core/commit/6199573c17899066a156f3a801105c619bf8af18))
* **http:** introduce dcc-mcp-http-types crate ([#852](https://github.com/loonghao/dcc-mcp-core/issues/852)) ([#895](https://github.com/loonghao/dcc-mcp-core/issues/895)) ([4ee7c2c](https://github.com/loonghao/dcc-mcp-core/commit/4ee7c2c71e4fef5c878ad77ae19cdcccebef33cd))
* **http:** introduce http-py facade crate ([#852](https://github.com/loonghao/dcc-mcp-core/issues/852)) ([#919](https://github.com/loonghao/dcc-mcp-core/issues/919)) ([6cc6d7e](https://github.com/loonghao/dcc-mcp-core/commit/6cc6d7ecbab1c0502cdb5a9ca9af183cdee2a063))
* **http:** migrate HttpError + HttpResult to dcc-mcp-http-types ([#852](https://github.com/loonghao/dcc-mcp-core/issues/852)) ([#897](https://github.com/loonghao/dcc-mcp-core/issues/897)) ([d31f74c](https://github.com/loonghao/dcc-mcp-core/commit/d31f74ce70cd864f00a81a9e47c0e777e5bea411))
* **http:** migrate InstanceConfig to http-types ([#852](https://github.com/loonghao/dcc-mcp-core/issues/852)) ([05d5e8f](https://github.com/loonghao/dcc-mcp-core/commit/05d5e8f8e7edeecc0bc2c34347ed8b6a28300329))
* **http:** migrate JobConfig + WorkflowConfig to http-types ([#852](https://github.com/loonghao/dcc-mcp-core/issues/852)) ([c408a04](https://github.com/loonghao/dcc-mcp-core/commit/c408a047ca8a4073bd0906cc6db91d8c3a43b2a5))
* **http:** migrate output wire types to http-types ([#852](https://github.com/loonghao/dcc-mcp-core/issues/852)) ([05e4f77](https://github.com/loonghao/dcc-mcp-core/commit/05e4f773359e57af38fd6d14c5d5d253cd715d32))
* **http:** migrate prompt spec types to http-types ([#852](https://github.com/loonghao/dcc-mcp-core/issues/852)) ([7a50be3](https://github.com/loonghao/dcc-mcp-core/commit/7a50be3a1b64a68224601c5d75e14f37fd3944f9))
* **http:** migrate QueueConfig to http-types ([#852](https://github.com/loonghao/dcc-mcp-core/issues/852)) ([#917](https://github.com/loonghao/dcc-mcp-core/issues/917)) ([cd41557](https://github.com/loonghao/dcc-mcp-core/commit/cd41557e9aaee110b3349b04c0f71ef6ae2de1cf))
* **http:** migrate resource value types to http-types ([#852](https://github.com/loonghao/dcc-mcp-core/issues/852)) ([d78d0d8](https://github.com/loonghao/dcc-mcp-core/commit/d78d0d84cbb535eb247de83375f10f8dfcae015c))
* **http:** migrate server/session/gateway config to http-types ([#852](https://github.com/loonghao/dcc-mcp-core/issues/852)) ([#918](https://github.com/loonghao/dcc-mcp-core/issues/918)) ([82627a1](https://github.com/loonghao/dcc-mcp-core/commit/82627a1b09a481340ee9993e68154bf8d0ada1a9))
* **http:** migrate ServerSpawnMode + JobRecoveryPolicy to http-types ([#852](https://github.com/loonghao/dcc-mcp-core/issues/852)) ([5737aed](https://github.com/loonghao/dcc-mcp-core/commit/5737aedbf6ace8833c39a510056facf80e899d90))
* **http:** migrate session log types to http-types ([#852](https://github.com/loonghao/dcc-mcp-core/issues/852)) ([690f7ab](https://github.com/loonghao/dcc-mcp-core/commit/690f7ab95824c2a6f0451ab05af11f29c6a3b2ef))
* **http:** migrate TelemetryConfig + FeatureFlags to http-types ([#852](https://github.com/loonghao/dcc-mcp-core/issues/852)) ([#902](https://github.com/loonghao/dcc-mcp-core/issues/902)) ([f4252c9](https://github.com/loonghao/dcc-mcp-core/commit/f4252c95c2c1c6564964a0d32903c6dc919d3124))
* **http:** move AppState runtime fields into http-server ([#852](https://github.com/loonghao/dcc-mcp-core/issues/852)) ([#914](https://github.com/loonghao/dcc-mcp-core/issues/914)) ([6644465](https://github.com/loonghao/dcc-mcp-core/commit/6644465489c0e288601efa03a3caae7f632245ae))
* **http:** move core tool builder to http-server ([#852](https://github.com/loonghao/dcc-mcp-core/issues/852)) ([75281d3](https://github.com/loonghao/dcc-mcp-core/commit/75281d33eef5e7ec548ee9b087a70c2cd131abef))
* **http:** move dynamic tool spec to types ([7500bb4](https://github.com/loonghao/dcc-mcp-core/commit/7500bb4189677f316f6c967adb5e6071c9718497))
* **http:** move McpHttpConfig aggregate to types ([a5d52d0](https://github.com/loonghao/dcc-mcp-core/commit/a5d52d0b88f874bd80af05ac31e8203457d65410))
* **init:** replace eager imports with __getattr__ lazy loading ([#849](https://github.com/loonghao/dcc-mcp-core/issues/849)) ([c020e65](https://github.com/loonghao/dcc-mcp-core/commit/c020e6539189b8b885712d25092b113c78e11750))
* **protocols:** split DccSceneManager into DccSceneQuery+DccFileIO+DccSelection ([#843](https://github.com/loonghao/dcc-mcp-core/issues/843)) ([5075d8c](https://github.com/loonghao/dcc-mcp-core/commit/5075d8cf5525c7965f784a9e5791f688fc4237ab))
* **python:** apply SOLID + Clean Architecture improvements ([f99d168](https://github.com/loonghao/dcc-mcp-core/commit/f99d168bc7d8e5ea4406ac367ae26a1665214ac5))
* **server_base:** drop test-double __getattr__ fallback, add _testing helper ([#851](https://github.com/loonghao/dcc-mcp-core/issues/851)) ([#882](https://github.com/loonghao/dcc-mcp-core/issues/882)) ([d514e7c](https://github.com/loonghao/dcc-mcp-core/commit/d514e7cc5297520f9b6d61f6d9847233c84cd21d))
* **server:** collapse GatewayConfig literals to ..default() ([#854](https://github.com/loonghao/dcc-mcp-core/issues/854)) ([1735d20](https://github.com/loonghao/dcc-mcp-core/commit/1735d20ef0be4d9d1f9f2273100cbb53e01eaec5))


### Documentation

* **gateway:** document admin public API + fix pre-existing CI gates ([#847](https://github.com/loonghao/dcc-mcp-core/issues/847)) ([#887](https://github.com/loonghao/dcc-mcp-core/issues/887)) ([64b074b](https://github.com/loonghao/dcc-mcp-core/commit/64b074b23133313610e6e36f3c8a4162b36606ed))
* **gateway:** document middleware/namespace/event_log public API ([#847](https://github.com/loonghao/dcc-mcp-core/issues/847)) ([047fd3e](https://github.com/loonghao/dcc-mcp-core/commit/047fd3eae22696dd057236a41edb3219a2dca158))
* refresh agent-facing project guidance ([1105708](https://github.com/loonghao/dcc-mcp-core/commit/1105708398a5b5573eeec350682cc962e546e99c))
* refresh interface architecture indexes ([53bd32c](https://github.com/loonghao/dcc-mcp-core/commit/53bd32c14c5117b82f791faeb12b3df30d9a1b70))
* refresh REST gateway agent guidance ([073f2bc](https://github.com/loonghao/dcc-mcp-core/commit/073f2bc278555b0ec1abeaf443393d6fed5c3086))
* refresh workspace architecture map ([7db5503](https://github.com/loonghao/dcc-mcp-core/commit/7db55034be4be7aa4b90672060d169e8f38bab25))

## [0.15.7](https://github.com/loonghao/dcc-mcp-core/compare/v0.15.6...v0.15.7) (2026-05-08)


### Bug Fixes

* **ci:** sync generated cargo metadata for bot PRs ([37101db](https://github.com/loonghao/dcc-mcp-core/commit/37101dbdd140c4af95fb0619ac5b605e32db7590))
* **ci:** sync workspace-hack after tokio update ([14f5377](https://github.com/loonghao/dcc-mcp-core/commit/14f53770235418d9698e2c8974decabf67911350))
* **gateway:** annotate gateway meta tools ([37cb668](https://github.com/loonghao/dcc-mcp-core/commit/37cb668896108c06dea558aea9a04ce46e62f266))


### Code Refactoring

* **types:** canonicalize tool terminology ([fcfd427](https://github.com/loonghao/dcc-mcp-core/commit/fcfd427797ad177ea991b54709a2dde70141d984))

## [0.15.6](https://github.com/loonghao/dcc-mcp-core/compare/v0.15.5...v0.15.6) (2026-05-08)


### Features

* **gateway:** promote DCC instance registry to gateway://instances MCP resource ([#813](https://github.com/loonghao/dcc-mcp-core/issues/813) phase 1 / [#818](https://github.com/loonghao/dcc-mcp-core/issues/818) phase 0) ([f7ab97d](https://github.com/loonghao/dcc-mcp-core/commit/f7ab97d3826d0a91c8a165477c2bc27e05be2283))
* **gateway:** promote diagnostics + catalog to MCP resources, refactor native_resources into SOLID submodules ([#813](https://github.com/loonghao/dcc-mcp-core/issues/813) phase 2 / [#818](https://github.com/loonghao/dcc-mcp-core/issues/818) phase 0) ([8c880f0](https://github.com/loonghao/dcc-mcp-core/commit/8c880f0a47498b150639da01d5617ae4dccdf39c))
* **http:** wire ResourceRegistry + PromptRegistry into SkillRestService ([#818](https://github.com/loonghao/dcc-mcp-core/issues/818) bridge) ([56a09f4](https://github.com/loonghao/dcc-mcp-core/commit/56a09f403afb33aafc5cb07a57603bc737511807))
* **skill-rest:** add SSE job/resource event streams + job cancel ([#818](https://github.com/loonghao/dcc-mcp-core/issues/818) phase 1b) ([de069ec](https://github.com/loonghao/dcc-mcp-core/commit/de069eceb753019d60cead2e58101d26962d562c))
* **skill-rest:** expose MCP resources & prompts over REST ([#818](https://github.com/loonghao/dcc-mcp-core/issues/818) phase 1a) ([8700d76](https://github.com/loonghao/dcc-mcp-core/commit/8700d761b1f96f961136d0c10edebfd93166a2bd))


### Bug Fixes

* **ci:** quiet pytest failure logs ([1cd7dc5](https://github.com/loonghao/dcc-mcp-core/commit/1cd7dc5464397e442056a18246a930ad8ed6fd86))
* **gateway:** forward prompt arguments over REST ([4c5d260](https://github.com/loonghao/dcc-mcp-core/commit/4c5d26058ecaa92d1d9b8d09b7aa1a2f6cc57cca))
* **gateway:** route skill management via MCP ([c8e926e](https://github.com/loonghao/dcc-mcp-core/commit/c8e926e980f539d26b4a67d7eaa30e793191a561))
* **tests:** fix integration test mock backends and try_fetch_tools for REST migration ([#818](https://github.com/loonghao/dcc-mcp-core/issues/818) phase 2) ([640d222](https://github.com/loonghao/dcc-mcp-core/commit/640d2226c806044be92531e5c22e22c2c99c8877))
* **tests:** skip gateway-native URIs in resource-prefixing test ([#813](https://github.com/loonghao/dcc-mcp-core/issues/813) phase 2) ([9145d8a](https://github.com/loonghao/dcc-mcp-core/commit/9145d8a1c92e990894f8d59ce101385acb07b668))


### Code Refactoring

* **gateway:** switch backend communication from MCP JSON-RPC to REST ([#818](https://github.com/loonghao/dcc-mcp-core/issues/818) phase 2) ([cfff2af](https://github.com/loonghao/dcc-mcp-core/commit/cfff2af20a889f01a39ee946eb15f88fd4228efe))
* **types:** collapse jsonrpc::McpToolAnnotations into protocols::ToolAnnotations ([#812](https://github.com/loonghao/dcc-mcp-core/issues/812) part 1) ([5652b9b](https://github.com/loonghao/dcc-mcp-core/commit/5652b9b618db8aafdeca7a960a3266f4c2d1ae04))


### Documentation

* fix markdown lint after gateway resource update ([80d0c48](https://github.com/loonghao/dcc-mcp-core/commit/80d0c48956f1eb002da493e0361ed0e264798e57))
* refresh gateway instance resource guidance ([7c41d97](https://github.com/loonghao/dcc-mcp-core/commit/7c41d9755e212377121a146bdde96834815ff755))

## [0.15.5](https://github.com/loonghao/dcc-mcp-core/compare/v0.15.4...v0.15.5) (2026-05-07)


### Bug Fixes

* **http:** make McpHttpConfig::set_host return Result instead of panicking ([fc15902](https://github.com/loonghao/dcc-mcp-core/commit/fc15902426d8d459846c8be7c1f47ab9e01465de)), closes [#811](https://github.com/loonghao/dcc-mcp-core/issues/811)

## [0.15.4](https://github.com/loonghao/dcc-mcp-core/compare/v0.15.3...v0.15.4) (2026-05-07)


### Bug Fixes

* cover py37 import compatibility ([62286d3](https://github.com/loonghao/dcc-mcp-core/commit/62286d3b6f337764d4aafe1fe149ae5abfd74d59))

## [0.15.3](https://github.com/loonghao/dcc-mcp-core/compare/v0.15.2...v0.15.3) (2026-05-07)


### Bug Fixes

* **release:** sync Cargo.lock package versions ([635b179](https://github.com/loonghao/dcc-mcp-core/commit/635b179c97dbdb585d9932c04cc46b8d15979ed8))

## [0.15.2](https://github.com/loonghao/dcc-mcp-core/compare/v0.15.1...v0.15.2) (2026-05-07)


### Documentation

* refresh agent and operations guidance ([42030c5](https://github.com/loonghao/dcc-mcp-core/commit/42030c5ff04c16b44164be26addc2e4702a40fde))

## [0.15.1](https://github.com/loonghao/dcc-mcp-core/compare/v0.15.0...v0.15.1) (2026-05-06)


### Features

* **gateway:** enable admin by default ([4253e73](https://github.com/loonghao/dcc-mcp-core/commit/4253e7345136822733a35de6e543d7fed688ce69))
* **http:** expose prompts registration on Python McpHttpServer ([#792](https://github.com/loonghao/dcc-mcp-core/issues/792)) ([cdf31ae](https://github.com/loonghao/dcc-mcp-core/commit/cdf31ae96943fa99450a7cba36c46aa59fe1bbd7))
* **server:** rename CLI dcc flags to app ([0f04f87](https://github.com/loonghao/dcc-mcp-core/commit/0f04f87455bcb124ac570c974b4d9f60b30d4c59))


### Bug Fixes

* **#793:** isolate test registry dirs and add FileRegistry drop cleanup ([cb88af3](https://github.com/loonghao/dcc-mcp-core/commit/cb88af3e9bb4215e62cad49d8843581ccc1ebcd9)), closes [#793](https://github.com/loonghao/dcc-mcp-core/issues/793)
* **http:** tighten Python prompt registration API ([5ce717b](https://github.com/loonghao/dcc-mcp-core/commit/5ce717b3794acdb89993aa21bd02095dfb3ca9ba))
* remove FileRegistry::Drop to fix test_read_alive_instances_prunes_dead_pid ([d47de8a](https://github.com/loonghao/dcc-mcp-core/commit/d47de8adb4aa1f056fa93ba4bd7ca263dceeb9a0))


### Documentation

* refresh gateway agent guidance ([fb9f7ab](https://github.com/loonghao/dcc-mcp-core/commit/fb9f7abc4943e1b90cc316e1e76304423cffc583))

## [0.15.0](https://github.com/loonghao/dcc-mcp-core/compare/v0.14.28...v0.15.0) (2026-05-05)


### ⚠ BREAKING CHANGES

* **skills:** align fixtures with nested metadata.dcc-mcp.* contract
* **skills:** SKILL.md authors using the flat-form shorthand must migrate to the nested form. The flat-form keys will still parse as YAML (the loader does not reject them) but they stop populating the typed SkillMetadata fields, so meta.dcc, meta.layer, meta.tags, etc. will all fall back to their serde defaults.
* **gateway:**
* **adapter:** `DccApiDocEntry`, `DccApiDocIndex`, and `register_dcc_api_docs` are removed from the public Python API (`dcc_mcp_core.adapter_context` and `dcc_mcp_core.__all__`). No known downstream consumer imports these symbols.
* **skills:** SKILL.md files that declare dcc-mcp-core extensions (dcc, version, tags, tools, groups, depends, search-hint, next-tools, policy, products, external_deps, allow_implicit_invocation) at the YAML frontmatter root are no longer accepted. Move these keys under `metadata.dcc-mcp.*` (nested or flat form) per agentskills.io 1.0. The PyO3 surface `SkillMetadata.is_spec_compliant()` and `SkillMetadata.legacy_extension_fields` are removed; a successful parse now implies spec compliance, and `validate_skill()` reports any non-spec top-level key as a frontmatter error.

### Features

* **catalog:** public DCC-MCP catalog + dcc_catalog__search/describe MCP tools + CLI ([64ac075](https://github.com/loonghao/dcc-mcp-core/commit/64ac075b3fb857c16ab5c3160aaef40f8948311c))
* **gateway:** bundled zero-build /admin web UI (read-only instances/tools/calls/logs/sessions/health) ([b805db6](https://github.com/loonghao/dcc-mcp-core/commit/b805db6bd64be5268b023f487f707dc8765ccaef))
* **gateway:** pluggable BeforeCall/AfterCall middleware chain for cross-cutting policies ([710af57](https://github.com/loonghao/dcc-mcp-core/commit/710af57b692fdde52752b5201946bffc27561bac))
* **http:** framework-enforced payload size limits + SSE chunking + truncation envelope ([#780](https://github.com/loonghao/dcc-mcp-core/issues/780)) ([81cbeb2](https://github.com/loonghao/dcc-mcp-core/commit/81cbeb2c1c07381da1b6fff96e0f35737acfd91c))
* **observability:** export gateway contention events as resources + metrics ([b616bd6](https://github.com/loonghao/dcc-mcp-core/commit/b616bd60f687db99c35eb11974a227ef1fc68905))
* **rest:** OpenAPI-to-MCP mount helper — auto-expose REST endpoints as MCP tools ([6e9306b](https://github.com/loonghao/dcc-mcp-core/commit/6e9306bb7daf2c4e28b60245f0d6d2ea18a3d119))
* **server:** add 'translate' subcommand to expose any stdio MCP server over HTTP/SSE/Streamable-HTTP ([87d0fb1](https://github.com/loonghao/dcc-mcp-core/commit/87d0fb12705906672e60dbbe0745cecd7e7c0bf4))
* **telemetry:** wire OTLP gRPC exporter behind existing otlp-exporter feature ([e935b4f](https://github.com/loonghao/dcc-mcp-core/commit/e935b4fd3f194240df5028ccd19a718dfd6cc877))
* **tunnel:** add dcc-mcp-tunnel-relay and dcc-mcp-tunnel-agent CLI binaries ([daa0231](https://github.com/loonghao/dcc-mcp-core/commit/daa023148b5f668862a6726bc1953f829ffc9ff3))


### Bug Fixes

* **admin:** add middleware_chain to all GatewayState test constructors ([2869bbb](https://github.com/loonghao/dcc-mcp-core/commit/2869bbb0eadff83108748111eb3d348edf077522))
* **admin:** add missing middleware_chain+admin fields in translate.rs GatewayConfig ([76c05e9](https://github.com/loonghao/dcc-mcp-core/commit/76c05e9b90a2d13f5acf2f2fad3f5831e775edfa))
* **http:** correct field path after McpHttpConfig sub-config split ([2385a97](https://github.com/loonghao/dcc-mcp-core/commit/2385a97486ac184da98aba9488dff41f32f71774))
* **http:** correct field path after McpHttpConfig sub-config split ([#788](https://github.com/loonghao/dcc-mcp-core/issues/788)) ([d3e8a0a](https://github.com/loonghao/dcc-mcp-core/commit/d3e8a0a503054a390b16c4111724215775ae5f24))
* **http:** fix field-to-method access in background_impl.rs for prometheus feature ([825361c](https://github.com/loonghao/dcc-mcp-core/commit/825361c41da233adccf9eb080d455d715d287334))
* **observability:** use OnceLock singletons for Prometheus counters to prevent AlreadyReg panic on multi-gateway process ([e995509](https://github.com/loonghao/dcc-mcp-core/commit/e995509245cebe2bc00775a5c96ac1bacc72a307))
* **test:** allow resources://gateway/ URIs without 8-hex prefix in resources forwarding test ([bdd1d7d](https://github.com/loonghao/dcc-mcp-core/commit/bdd1d7dc639f15109e9c8397df8c8dbdc6e1e220))


### Code Refactoring

* **adapter:** drop unused register_dcc_api_docs helper and DccApiDoc types ([f86214b](https://github.com/loonghao/dcc-mcp-core/commit/f86214b930fdc8f7e4d58b34f1156c8f34c231ea))
* **gateway:** converge MCP surface to discover+dispatch primitives ([396ec68](https://github.com/loonghao/dcc-mcp-core/commit/396ec6834da2434f705b280769eb1829b41c3a85))
* **http:** split McpHttpConfig into cohesive sub-configs (closes [#764](https://github.com/loonghao/dcc-mcp-core/issues/764)) ([6f1b55c](https://github.com/loonghao/dcc-mcp-core/commit/6f1b55c82c3d4a08f5eb03259086849b02d589f1))
* **search:** strategy-pattern for SearchMode + Scorer ([5e146bc](https://github.com/loonghao/dcc-mcp-core/commit/5e146bca7a71dfeccdcc4c66a28cc63360f6e202))
* **skills:** drop flat-form SKILL.md metadata parser ([69ff3a9](https://github.com/loonghao/dcc-mcp-core/commit/69ff3a9d7b5ed45196df1dc37feb6bfb3a925046))
* **skills:** reject legacy top-level SKILL.md keys; drop compat API ([591b936](https://github.com/loonghao/dcc-mcp-core/commit/591b936fd3d58e28a5e04c85c1bf5ab1b147f4fe))


### Documentation

* add REST, CLI, and gateway-diagnostics guides (zh+en) ([9a213c5](https://github.com/loonghao/dcc-mcp-core/commit/9a213c5cf1eac6fbd176cf8db03dffc7fb598d9e))
* **agents:** steer custom-resource callers to helpers before server.resources() ([2542744](https://github.com/loonghao/dcc-mcp-core/commit/2542744fb831cd038d96db855ff9290c09623aea))
* **guide:** rewrite what-is-dcc-mcp-core around gateway MCP + DCC REST ([b235412](https://github.com/loonghao/dcc-mcp-core/commit/b235412e736913a7dd6508a3d83dc0a74ff66251))
* **llms:** refresh llms.txt and llms-full.txt for minimal MCP surface ([60e812e](https://github.com/loonghao/dcc-mcp-core/commit/60e812e4d1f61b1c6355d77790958ccac987956e))
* refresh agent skill metadata guidance ([7f297ac](https://github.com/loonghao/dcc-mcp-core/commit/7f297acb88b88aa888d1e63001c16cc2ea567366))


### Tests

* **skills:** align fixtures with nested metadata.dcc-mcp.* contract ([daa8bf1](https://github.com/loonghao/dcc-mcp-core/commit/daa8bf1f9936bd4e3a1c96dbef3272c2cce1dd20))

## [0.14.28](https://github.com/loonghao/dcc-mcp-core/compare/v0.14.27...v0.14.28) (2026-05-04)


### Features

* **gateway:** aggregate prompts/list + prompts/get across backends ([#731](https://github.com/loonghao/dcc-mcp-core/issues/731)) ([fd850d3](https://github.com/loonghao/dcc-mcp-core/commit/fd850d38cfb1d624892ab0fecef39b130decf07f))
* **gateway:** forward backend resources with namespaced URIs ([#732](https://github.com/loonghao/dcc-mcp-core/issues/732)) ([64872b2](https://github.com/loonghao/dcc-mcp-core/commit/64872b2c261c8f297d8c5b85a1cb42a60ebff4fa))
* **http:** expose ResourceRegistry mutating API to Python ([#730](https://github.com/loonghao/dcc-mcp-core/issues/730)) ([2d1bc6c](https://github.com/loonghao/dcc-mcp-core/commit/2d1bc6c73e049c37eba8d2f3c4319799a0254f49))
* **http:** expose ResourceRegistry mutating API to Python ([#730](https://github.com/loonghao/dcc-mcp-core/issues/730)) ([#751](https://github.com/loonghao/dcc-mcp-core/issues/751)) ([669b01b](https://github.com/loonghao/dcc-mcp-core/commit/669b01bd6097225e93fd980a4a2855b5333435e2))
* **python:** add defensive handle shutdown ([#754](https://github.com/loonghao/dcc-mcp-core/issues/754)) ([0502638](https://github.com/loonghao/dcc-mcp-core/commit/05026384c0c31891a7a9a0a58b49bbbffc06a415))
* **server:** add DCC quit hooks ([#753](https://github.com/loonghao/dcc-mcp-core/issues/753)) ([f23ad7b](https://github.com/loonghao/dcc-mcp-core/commit/f23ad7bd239620a7d1bcfab076cf13ccf87d277c))
* **server:** handle shutdown signals ([#756](https://github.com/loonghao/dcc-mcp-core/issues/756)) ([12eec51](https://github.com/loonghao/dcc-mcp-core/commit/12eec5142e374609e7b05a86f81f028160fe95e6))
* **skills:** declare static MCP resources from YAML ([#752](https://github.com/loonghao/dcc-mcp-core/issues/752)) ([b18d271](https://github.com/loonghao/dcc-mcp-core/commit/b18d2719a41b4d14cdfba48527f29b509cc2e1bb))
* **transport:** add registry sentinel locks ([#755](https://github.com/loonghao/dcc-mcp-core/issues/755)) ([4b6f563](https://github.com/loonghao/dcc-mcp-core/commit/4b6f5633619679e271dd2c668d817d982595fb43))


### Bug Fixes

* **gateway:** bind forwarded resources/subscribe to backend SSE session ([#732](https://github.com/loonghao/dcc-mcp-core/issues/732)) ([b5efef4](https://github.com/loonghao/dcc-mcp-core/commit/b5efef4b488f6180efa1ad1023b79a7c825ad773))
* **gateway:** reload registry before pruning ghost rows, test cross-process eviction ([66772b0](https://github.com/loonghao/dcc-mcp-core/commit/66772b08dd415def9d402ee287589bfea86d20e7))
* **tests:** gateway resources subscribe test must target backend B explicitly ([7d3efb3](https://github.com/loonghao/dcc-mcp-core/commit/7d3efb3fdbcf0348ab84c0113c1606352911e632))
* **tests:** keep writer registry handles alive to simulate real ownership ([9828aa1](https://github.com/loonghao/dcc-mcp-core/commit/9828aa1ede0d3adcd5f2762d37a3aedf01fa0d37))


### Code Refactoring

* **gateway:** split SOLID responsibilities, adopt Rust 1.95 cfg_select ([57e63df](https://github.com/loonghao/dcc-mcp-core/commit/57e63dfae7415e892b131bd9f46becbda9961248))


### Documentation

* refresh AI agent onboarding ([3200aa8](https://github.com/loonghao/dcc-mcp-core/commit/3200aa8c2943360b57b1ddecbfa08c995eedc281))

## [0.14.27](https://github.com/loonghao/dcc-mcp-core/compare/v0.14.26...v0.14.27) (2026-05-03)


### Features

* **gateway:** probe /v1/readyz three-state readiness instead of /health ([#713](https://github.com/loonghao/dcc-mcp-core/issues/713)) ([#727](https://github.com/loonghao/dcc-mcp-core/issues/727)) ([203d412](https://github.com/loonghao/dcc-mcp-core/commit/203d412e0a1d03e8b13b7009f9a78d0999f2bf50))
* **http+rest:** gate tools/call on shared ReadinessProbe ([#714](https://github.com/loonghao/dcc-mcp-core/issues/714)) ([#724](https://github.com/loonghao/dcc-mcp-core/issues/724)) ([af8816d](https://github.com/loonghao/dcc-mcp-core/commit/af8816d63824761e7dc9b175fb2d5b6c63525fec))
* **queue:** observability + configurable backpressure for DeferredExecutor / host_bridge / QueueDispatcher ([#715](https://github.com/loonghao/dcc-mcp-core/issues/715)) ([#726](https://github.com/loonghao/dcc-mcp-core/issues/726)) ([0ca9da2](https://github.com/loonghao/dcc-mcp-core/commit/0ca9da2996aabb76d12d9a0e06e26c7ce3607d52))


### Bug Fixes

* **gateway+transport:** graceful shutdown deregisters from FileRegistry ([#718](https://github.com/loonghao/dcc-mcp-core/issues/718)) ([#725](https://github.com/loonghao/dcc-mcp-core/issues/725)) ([eeba019](https://github.com/loonghao/dcc-mcp-core/commit/eeba019dcfa31354f96d6afa876f60bd6037f591))
* **gateway:** prune dead PIDs on list_dcc_instances read path ([#719](https://github.com/loonghao/dcc-mcp-core/issues/719)) ([3a34b86](https://github.com/loonghao/dcc-mcp-core/commit/3a34b86a58923f521a4669c4d721e964c85f04eb))
* **http:** expose thread_affinity kwarg on Python register_handler ([#716](https://github.com/loonghao/dcc-mcp-core/issues/716)) ([#728](https://github.com/loonghao/dcc-mcp-core/issues/728)) ([7b36766](https://github.com/loonghao/dcc-mcp-core/commit/7b36766738f4c9e8839e335df24534ff658f748f))
* **http:** honour ThreadAffinity on sync tools/call path ([#716](https://github.com/loonghao/dcc-mcp-core/issues/716)) ([1b672a5](https://github.com/loonghao/dcc-mcp-core/commit/1b672a5145f04437c2e17593178b256e95a4b4a8))
* **tests:** replace str.removesuffix with slice for py3.7/3.8 compatibility ([bf1a145](https://github.com/loonghao/dcc-mcp-core/commit/bf1a145c6aba3bba90df76cfd2a0e4e97bd77f6e))
* unloaded skill search, GatewayToolExposure cleanup, log retention ([#677](https://github.com/loonghao/dcc-mcp-core/issues/677), [#674](https://github.com/loonghao/dcc-mcp-core/issues/674)) ([#721](https://github.com/loonghao/dcc-mcp-core/issues/721)) ([3e33a90](https://github.com/loonghao/dcc-mcp-core/commit/3e33a9041e486eda89817dd92d711703bde976ff))

## [0.14.26](https://github.com/loonghao/dcc-mcp-core/compare/v0.14.25...v0.14.26) (2026-05-03)


### Bug Fixes

* **release-please:** add x-release-please-version marker to llms.txt ([e0dc096](https://github.com/loonghao/dcc-mcp-core/commit/e0dc0961d31fbd27a4bc5c8ee13fa846431835f9))


### Documentation

* collapse per-agent MD files into thin shims pointing at AGENTS.md ([05f2f74](https://github.com/loonghao/dcc-mcp-core/commit/05f2f742d09f8359a766f70b8aed89b0da00cddf))

## [0.14.25](https://github.com/loonghao/dcc-mcp-core/compare/v0.14.24...v0.14.25) (2026-05-03)


### Bug Fixes

* **skills:** reject invalid strict scan directories ([87cf1db](https://github.com/loonghao/dcc-mcp-core/commit/87cf1dbe110946ca6952ae1fcd1bcc6515e3e1fd))

## [0.14.24](https://github.com/loonghao/dcc-mcp-core/compare/v0.14.23...v0.14.24) (2026-05-03)


### Features

* **verifier:** ship SceneStats contract + verifier skill template ([#688](https://github.com/loonghao/dcc-mcp-core/issues/688)) ([a8f8787](https://github.com/loonghao/dcc-mcp-core/commit/a8f87873ee2b5dba7b1f3f583a639cc20a09275b))


### Bug Fixes

* address CI regressions ([c3dda55](https://github.com/loonghao/dcc-mcp-core/commit/c3dda55bdd3dbb34ecb874db5f9f13acdf8b9330))
* resolve gateway REST and docs issues ([a49a58e](https://github.com/loonghao/dcc-mcp-core/commit/a49a58ef83e410f0cc9baba195627398d52f242d))


### Documentation

* add HostAdapter/StandaloneHost to llms-full.txt ([5db08fd](https://github.com/loonghao/dcc-mcp-core/commit/5db08fdacc67a326ffee0746faf35f2a83acb51d))
* update version in llms.txt to 0.14.23 ([d86c3e0](https://github.com/loonghao/dcc-mcp-core/commit/d86c3e0b2b60953ff6868fab6eb7f46b709210ac))

## [0.14.23](https://github.com/loonghao/dcc-mcp-core/compare/v0.14.22...v0.14.23) (2026-05-02)


### Features

* **host:** bridge DccDispatcher into McpHttpServer.tools/call via attach_dispatcher (P2b) ([ec44e4d](https://github.com/loonghao/dcc-mcp-core/commit/ec44e4d7e7c4a42661a4135155978142c25388eb))
* **host:** expose DccDispatcher as Python primitives + StandaloneHost driver (P2a) ([109f7ab](https://github.com/loonghao/dcc-mcp-core/commit/109f7ab51cd4dc942d390ef16c16ea356b5ba4ee))
* **host:** introduce dcc-mcp-host crate for cross-DCC main-thread dispatch ([94f7e1a](https://github.com/loonghao/dcc-mcp-core/commit/94f7e1a083180a67f3091d7c1b07ca1e45aaf5f9))
* **host:** ship HostAdapter base class + authoring guide (P3 rescoped, closes [#687](https://github.com/loonghao/dcc-mcp-core/issues/687)) ([410cc3d](https://github.com/loonghao/dcc-mcp-core/commit/410cc3d07e0b3c425a8afdfe0291a9245b5430bc))


### Bug Fixes

* harden gateway dynamic capability routing ([f643610](https://github.com/loonghao/dcc-mcp-core/commit/f6436107d5acac48755dc6dbde58c9d3230d2330))
* **host:** use typing.Callable + typing.Optional for Py3.7/3.8 compat ([be66bd7](https://github.com/loonghao/dcc-mcp-core/commit/be66bd7ab1dab49ccd943925993c1964eb2ff835))
* **http:** filter stubs from search_tools and surface unloaded skills ([#677](https://github.com/loonghao/dcc-mcp-core/issues/677)) ([da322d8](https://github.com/loonghao/dcc-mcp-core/commit/da322d88bae878841f8d030915e3104429617c23))
* **http:** synthesise progressive-loading stubs in search_tools ([83c4463](https://github.com/loonghao/dcc-mcp-core/commit/83c446376fc5e0b6ff3a872cf1dabd648b48f584))
* **http:** trim search_tools description + include_stubs param under caps ([b33eb65](https://github.com/loonghao/dcc-mcp-core/commit/b33eb655d90d6e63241c5c05f9cb7ffc01036a3c))
* remove Maya-only DCC assumptions ([a057b6d](https://github.com/loonghao/dcc-mcp-core/commit/a057b6d433bf51403904e0191602141f7ca5080e))


### Documentation

* update version in llms.txt to 0.14.22 ([6b46af9](https://github.com/loonghao/dcc-mcp-core/commit/6b46af928fa37bb0186276ab153903c56e8edbde))

## [0.14.22](https://github.com/loonghao/dcc-mcp-core/compare/v0.14.21...v0.14.22) (2026-05-02)


### Features

* **_tool_registration:** add output_schema to ToolSpec ([#242](https://github.com/loonghao/dcc-mcp-core/issues/242)) ([5fb5904](https://github.com/loonghao/dcc-mcp-core/commit/5fb5904555953bed97655deab300e03b83170939))
* **examples:** typed-schema-demo skill using derived schema ([#242](https://github.com/loonghao/dcc-mcp-core/issues/242)) ([47b0ee9](https://github.com/loonghao/dcc-mcp-core/commit/47b0ee94798b6b033f6967249078b25bbeb989bd))
* **gateway:** add capability index + REST/MCP dynamic-capability wrappers ([#653](https://github.com/loonghao/dcc-mcp-core/issues/653), [#654](https://github.com/loonghao/dcc-mcp-core/issues/654), [#655](https://github.com/loonghao/dcc-mcp-core/issues/655)) ([#664](https://github.com/loonghao/dcc-mcp-core/issues/664)) ([64c3ebc](https://github.com/loonghao/dcc-mcp-core/commit/64c3ebc2dd48234d2296e40a4457b234c66bb252))
* **gateway:** add configurable slim/rest tool-exposure mode ([#652](https://github.com/loonghao/dcc-mcp-core/issues/652)) ([#661](https://github.com/loonghao/dcc-mcp-core/issues/661)) ([e111232](https://github.com/loonghao/dcc-mcp-core/commit/e111232246bd1a62542eb4f014087deb14bf6f10))
* **gateway:** emit Cursor-safe tool names and keep legacy dotted decode ([#656](https://github.com/loonghao/dcc-mcp-core/issues/656)) ([968199a](https://github.com/loonghao/dcc-mcp-core/commit/968199af7a388b88f28c19ed63d3a33246b222e6))
* **gateway:** high-performance fuzzy search over capability metadata ([#659](https://github.com/loonghao/dcc-mcp-core/issues/659)) ([992ac8f](https://github.com/loonghao/dcc-mcp-core/commit/992ac8f7e032c167f0ca5e70e99c436b55c8e931))
* **schema:** tool_spec_from_callable helper ([#242](https://github.com/loonghao/dcc-mcp-core/issues/242)) ([2d5ee9a](https://github.com/loonghao/dcc-mcp-core/commit/2d5ee9a1053070b0eb6af624e4e5ee46568f58e7))
* **schema:** zero-dep type to JSON Schema helper ([#242](https://github.com/loonghao/dcc-mcp-core/issues/242)) ([6639bbb](https://github.com/loonghao/dcc-mcp-core/commit/6639bbb14473382dda49413b62ce35f02a4a954a))
* **skill-rest:** per-DCC RESTful skill API surface ([#658](https://github.com/loonghao/dcc-mcp-core/issues/658), [#660](https://github.com/loonghao/dcc-mcp-core/issues/660)) ([136036c](https://github.com/loonghao/dcc-mcp-core/commit/136036cbe68af7fa48ab37699a65cf1394d52cc2))


### Bug Fixes

* **gateway:** update doctest imports after crate extraction ([9a1905a](https://github.com/loonghao/dcc-mcp-core/commit/9a1905a7e1494454d94bdf33ae05ce2f6822a76b))
* keep schema helpers py37 compatible ([50d2a6d](https://github.com/loonghao/dcc-mcp-core/commit/50d2a6dbe147bb5fe69734e45bb2327b652f6466))


### Code Refactoring

* **http:** split dcc-mcp-http into 4 SOLID-aligned crates ([94dca59](https://github.com/loonghao/dcc-mcp-core/commit/94dca59f20fddd5263ab20839fbc92eaefe7e30f))


### Documentation

* document structured schema derivation ([#242](https://github.com/loonghao/dcc-mcp-core/issues/242)) ([eb611d3](https://github.com/loonghao/dcc-mcp-core/commit/eb611d3a98cb1e330f0fa9880201dbda93a0eebe))
* optimize AI agent documentation and Skills-First emphasis ([36d182d](https://github.com/loonghao/dcc-mcp-core/commit/36d182d20accbe872ecf0e93869ccff643ee120c))
* optimize documentation for AI agent discoverability and Skills-First emphasis ([3a0b65d](https://github.com/loonghao/dcc-mcp-core/commit/3a0b65d441e8ee7d12ec7ff4ac8f59b17cf456ab))
* update version in llms.txt to 0.14.21 ([fa65bec](https://github.com/loonghao/dcc-mcp-core/commit/fa65bece482fccc2545848d6e93cc6ed7b40907b))

## [0.14.21](https://github.com/loonghao/dcc-mcp-core/compare/v0.14.20...v0.14.21) (2026-05-01)


### Features

* **project:** add active_tool_groups and created_at fields ([#576](https://github.com/loonghao/dcc-mcp-core/issues/576)) ([b3f793c](https://github.com/loonghao/dcc-mcp-core/commit/b3f793c5c01adb470ac71895990dd9a800ad2c34))
* **project:** add register_project_tools with 4 MCP tools ([#576](https://github.com/loonghao/dcc-mcp-core/issues/576)) ([76fe945](https://github.com/loonghao/dcc-mcp-core/commit/76fe945441058224c7e19a9c46c53d28c6c9e8ee))
* **project:** integrate CheckpointStore as DccProject.checkpoints ([#576](https://github.com/loonghao/dcc-mcp-core/issues/576)) ([b535aba](https://github.com/loonghao/dcc-mcp-core/commit/b535aba639e4bc9012aa06ebd07c13bfae23321f))


### Documentation

* **project:** add project-persistence guide (EN + ZH) ([#576](https://github.com/loonghao/dcc-mcp-core/issues/576)) ([f85967f](https://github.com/loonghao/dcc-mcp-core/commit/f85967f497ffa9ab492986a76e226612a651fb5f))
* update outdated crate references and version numbers ([103e6b5](https://github.com/loonghao/dcc-mcp-core/commit/103e6b53987b575cb715ffbb69023ffcdb02a063))

## [0.14.20](https://github.com/loonghao/dcc-mcp-core/compare/v0.14.19...v0.14.20) (2026-05-01)


### Features

* add adapter context policy helpers ([cb54c13](https://github.com/loonghao/dcc-mcp-core/commit/cb54c136cd6042b1f73c325e8af7f7d8133fd5b5))
* add adaptive pump policy ([226c87e](https://github.com/loonghao/dcc-mcp-core/commit/226c87eae8823f55ef91d80d3f547d4c85b871ad))
* add bridge resilience strategies ([11bc11c](https://github.com/loonghao/dcc-mcp-core/commit/11bc11cec5bee91b21de645a25c2fc172fe56206))
* add deferred tool result polling ([30272b6](https://github.com/loonghao/dcc-mcp-core/commit/30272b65896874d1a92642f6282822426919ef01))
* add embedded dispatcher bootstrap ([61e24a5](https://github.com/loonghao/dcc-mcp-core/commit/61e24a5209b4290564513257b107683903f56a7d))
* add gateway instance pooling leases ([69d34d7](https://github.com/loonghao/dcc-mcp-core/commit/69d34d7920ddef8e4732b190f1d6a67c0adf01e5))
* add host execution bridge ([db9d1f4](https://github.com/loonghao/dcc-mcp-core/commit/db9d1f435afa5286813bf3ed2c24e89310e363bb))
* add project state persistence ([51c88eb](https://github.com/loonghao/dcc-mcp-core/commit/51c88eb2a027e6d44fd83b45bf5fdeed0e84c1f9))
* add Rez context bundle skill examples ([b92c92c](https://github.com/loonghao/dcc-mcp-core/commit/b92c92cc76691889758de6936aeb0965f977559d))
* add script execution envelopes ([c9874f0](https://github.com/loonghao/dcc-mcp-core/commit/c9874f08b112bb424c623ec288040231572f0235))
* add structured recipe packs ([48fb309](https://github.com/loonghao/dcc-mcp-core/commit/48fb309c39426ce8a68764d95a5fb2a4fe5f9fe0))
* add weak DCC execution guardrails ([403a1f9](https://github.com/loonghao/dcc-mcp-core/commit/403a1f9ee91d0598fa965233b6bf7e4161f52aef))
* expose gateway instance diagnostics ([b79c047](https://github.com/loonghao/dcc-mcp-core/commit/b79c047bb83c143b34c5e46173d00d7d7a2a3cd0))
* mark tools with fallback input schemas in _meta ([3a75431](https://github.com/loonghao/dcc-mcp-core/commit/3a75431227b67d1332bf0883d54a90d2bea2cab3))
* pass in-process execution metadata ([675a913](https://github.com/loonghao/dcc-mcp-core/commit/675a913d5b9acecfeea4b5618827b85836adac6c))


### Bug Fixes

* allow bare gateway tools for single instance ([2bec3e1](https://github.com/loonghao/dcc-mcp-core/commit/2bec3e1bd1d6194a3209cce6772d3fb0acae914e)), closes [#583](https://github.com/loonghao/dcc-mcp-core/issues/583)
* expose health on MCP instance servers ([c52c635](https://github.com/loonghao/dcc-mcp-core/commit/c52c635fb48c74608a74833a40bda459b7953fa8))
* flatten gateway skill aggregation results ([131f93f](https://github.com/loonghao/dcc-mcp-core/commit/131f93f0f1652a00487dea0f08dd83fefc7f7480)), closes [#582](https://github.com/loonghao/dcc-mcp-core/issues/582)
* keep Python tests compatible with pagination ([#646](https://github.com/loonghao/dcc-mcp-core/issues/646)) ([560f98f](https://github.com/loonghao/dcc-mcp-core/commit/560f98fef0da75066527bc5f345be0d661c842d9))
* keep script execution capture compatible with py38 ([9ac118c](https://github.com/loonghao/dcc-mcp-core/commit/9ac118cd4f3e91f9673f86fc3847ca396e41ffc0))
* normalize script execution parameters ([0f293d2](https://github.com/loonghao/dcc-mcp-core/commit/0f293d29a432ec1ca395d631089a610215644b9b)), closes [#591](https://github.com/loonghao/dcc-mcp-core/issues/591)
* propagate tool result error flag ([b5da89e](https://github.com/loonghao/dcc-mcp-core/commit/b5da89e33a955f76d1e01e68242b18237ebb95c4))
* require executor for main-affined skills ([51a8e5d](https://github.com/loonghao/dcc-mcp-core/commit/51a8e5dc514f76be4914af88768810bca25fc8c2))
* require MCP health before gateway fanout ([a7f7a7a](https://github.com/loonghao/dcc-mcp-core/commit/a7f7a7a2696fc8a244b5b3fbe6db7a33afa2f5bc))
* surface in-process skill errors as structured envelopes ([f13c782](https://github.com/loonghao/dcc-mcp-core/commit/f13c7824f9e7c0f922301a75f4c6295ebe2b4246))
* tighten JSON-RPC request boundary handling ([cc5b81f](https://github.com/loonghao/dcc-mcp-core/commit/cc5b81f73f40675b3503bffb151a8f6e930859a1))


### Documentation

* add AI agent entry points (CLAUDE.md, GEMINI.md, COPILOT.md) ([ea49dab](https://github.com/loonghao/dcc-mcp-core/commit/ea49dab2a9bd4d01d3f01213430ec8062be0f08a))
* add CODEBUDDY.md for CodeBuddy AI agent support ([b08c980](https://github.com/loonghao/dcc-mcp-core/commit/b08c980f4a5b6b741ed09ca2d95df0a7b823cd83))
* migrate skills to v0.15+ sibling-file format, add constants re-exports ([6b071b2](https://github.com/loonghao/dcc-mcp-core/commit/6b071b29733d69a0f7546a8402ce48f060a53398))
* optimize AI agent onboarding, skill discoverability, and tool design guidance ([#647](https://github.com/loonghao/dcc-mcp-core/issues/647)) ([fc2cb88](https://github.com/loonghao/dcc-mcp-core/commit/fc2cb883f645e18fd36c75ce75ff5bbed25be806))
* update AGENTS.md to reference AI agent entry points ([8f3916f](https://github.com/loonghao/dcc-mcp-core/commit/8f3916fb7e2dd1686cdc2774466c320d55b2c0a0))
* update version in llms.txt to 0.14.19 ([3c4ad99](https://github.com/loonghao/dcc-mcp-core/commit/3c4ad9971f2fc80d98cbce710efba4c0c3e9ee1d))

## [0.14.19](https://github.com/loonghao/dcc-mcp-core/compare/v0.14.18...v0.14.19) (2026-04-29)


### Features

* **build:** optimize Windows build speed with sccache and LLD linker ([4c56606](https://github.com/loonghao/dcc-mcp-core/commit/4c5660664ec278fdd6360ceedaccb82d6688ecd9))
* **http:** JobRecoveryPolicy contract for McpHttpConfig ([#567](https://github.com/loonghao/dcc-mcp-core/issues/567)) ([3612aa6](https://github.com/loonghao/dcc-mcp-core/commit/3612aa60e29f67d5d765ddd04e77a7391410e434))
* Prometheus metrics endpoint for gateway observability ([#559](https://github.com/loonghao/dcc-mcp-core/issues/559)) ([730dd8b](https://github.com/loonghao/dcc-mcp-core/commit/730dd8b7d48476708441f3e3d782697624187473))
* **workflow:** persistent idempotency cache via SqliteIdempotencyStore ([#566](https://github.com/loonghao/dcc-mcp-core/issues/566)) ([c494182](https://github.com/loonghao/dcc-mcp-core/commit/c49418235d4a21c59f17a3411c8ff17f4767ca19))
* **workflow:** workflows.resume MCP tool + executor.resume() ([#565](https://github.com/loonghao/dcc-mcp-core/issues/565)) ([8c37f11](https://github.com/loonghao/dcc-mcp-core/commit/8c37f11d3311ad82c8e545f383313c14ae06af66))


### Bug Fixes

* **build:** make sccache opt-in via shell env (regression from 4c56606) ([05af2f2](https://github.com/loonghao/dcc-mcp-core/commit/05af2f217bf584dff23d7869e3147b9d0176b915))
* gateway reliability, security, and logging defaults ([#551](https://github.com/loonghao/dcc-mcp-core/issues/551), [#552](https://github.com/loonghao/dcc-mcp-core/issues/552), [#553](https://github.com/loonghao/dcc-mcp-core/issues/553), [#554](https://github.com/loonghao/dcc-mcp-core/issues/554), [#555](https://github.com/loonghao/dcc-mcp-core/issues/555), [#556](https://github.com/loonghao/dcc-mcp-core/issues/556), [#557](https://github.com/loonghao/dcc-mcp-core/issues/557), [#558](https://github.com/loonghao/dcc-mcp-core/issues/558)) ([#560](https://github.com/loonghao/dcc-mcp-core/issues/560)) ([7749079](https://github.com/loonghao/dcc-mcp-core/commit/7749079e9b092271fce2475193890024610d516d))
* **gateway,skills:** three-tier election + stale-aware list_dcc_instances + strict scan ([#568](https://github.com/loonghao/dcc-mcp-core/issues/568)) ([282eafe](https://github.com/loonghao/dcc-mcp-core/commit/282eafe8c4caac08796c26f590cfcf2e27c3d500))
* **skills:** pin Python child stdio to UTF-8 across platforms ([bc8f5cb](https://github.com/loonghao/dcc-mcp-core/commit/bc8f5cbb9dcc30385397f740a35c909c2ba7be4c))
* **skills:** use ptrace TracerPid detection to skip real-exec tests under tarpaulin ([#570](https://github.com/loonghao/dcc-mcp-core/issues/570)) ([9339462](https://github.com/loonghao/dcc-mcp-core/commit/93394621755f5504a9620898508043ec10e24fb3))
* **transport:** drop exclusive heartbeat lock that dropped concurrent writes ([459492c](https://github.com/loonghao/dcc-mcp-core/commit/459492cd95fe9747b522a2d53e540987c378d2f3))


### Documentation

* **agents:** document gateway reliability, security, logging defaults, and Prometheus metrics ([#551](https://github.com/loonghao/dcc-mcp-core/issues/551)-[#559](https://github.com/loonghao/dcc-mcp-core/issues/559)) ([b8a5e57](https://github.com/loonghao/dcc-mcp-core/commit/b8a5e57fc9e6ecf03e9eae79a30ae4b692da8ff3))
* fix VitePress mustache + markdownlint dash style in workflows.md ([3dd78e1](https://github.com/loonghao/dcc-mcp-core/commit/3dd78e16e69e02f150a579193049aaf65c67c474))
* **skills:** layered architecture guide for complex skills ([#575](https://github.com/loonghao/dcc-mcp-core/issues/575)) ([949e1e7](https://github.com/loonghao/dcc-mcp-core/commit/949e1e768c391b8f89e87122ca1eac771de20e18))

## [0.14.18](https://github.com/loonghao/dcc-mcp-core/compare/v0.14.17...v0.14.18) (2026-04-29)


### Features

* **tunnel:** WS frontend, /tunnels admin endpoint, agent reconnect ([#504](https://github.com/loonghao/dcc-mcp-core/issues/504)) ([2a142c8](https://github.com/loonghao/dcc-mcp-core/commit/2a142c8bcf4c19dd1a29af76f70e455cabdfb01e))

## [0.14.17](https://github.com/loonghao/dcc-mcp-core/compare/v0.14.16...v0.14.17) (2026-04-29)


### Features

* **cancellation:** add check_dcc_cancelled + JobHandle ([#522](https://github.com/loonghao/dcc-mcp-core/issues/522)) ([cdf33b4](https://github.com/loonghao/dcc-mcp-core/commit/cdf33b40808219058263cd2b2b8192bfc8b486a4))
* **http:** migrate PyMcpHttpConfig to #[derive(PyWrapper)] ([#528](https://github.com/loonghao/dcc-mcp-core/issues/528) M3.2) ([05b8fb5](https://github.com/loonghao/dcc-mcp-core/commit/05b8fb5f400e6af7507e5a6f4df73516622bb913))
* **pybridge-derive:** add get(to_string) field mode ([#528](https://github.com/loonghao/dcc-mcp-core/issues/528) M3.1) ([a171bbd](https://github.com/loonghao/dcc-mcp-core/commit/a171bbd0b110b214ab21f96a664f370b300ce1e3))
* **pybridge-derive:** full codegen for #[derive(PyWrapper)] ([#528](https://github.com/loonghao/dcc-mcp-core/issues/528) M2) ([3b94abe](https://github.com/loonghao/dcc-mcp-core/commit/3b94abea73a4ab0c1de2549fec1186691cf40f1d))
* **pybridge:** scaffold dcc-mcp-pybridge-derive proc-macro crate ([781804b](https://github.com/loonghao/dcc-mcp-core/commit/781804b65767f75df3139f3b2916b1f806854576)), closes [#528](https://github.com/loonghao/dcc-mcp-core/issues/528)
* **server-base:** callable-payload dispatch protocols + reference impl ([#520](https://github.com/loonghao/dcc-mcp-core/issues/520)) ([9774093](https://github.com/loonghao/dcc-mcp-core/commit/977409336a82fbb1bbde069646b037083cadf41a))
* **server-base:** MinimalModeConfig declarative progressive loading ([#525](https://github.com/loonghao/dcc-mcp-core/issues/525)) ([b3c5c39](https://github.com/loonghao/dcc-mcp-core/commit/b3c5c3992790e41d130cc969622b02059d13ec63))
* **server-base:** register_inprocess_executor + BaseDccCallableDispatcher ([#521](https://github.com/loonghao/dcc-mcp-core/issues/521)) ([0f93bac](https://github.com/loonghao/dcc-mcp-core/commit/0f93baceb398be0694aca01c36b07f402b826906))
* **skills:** public is_gui_executable + correct_python_executable ([#524](https://github.com/loonghao/dcc-mcp-core/issues/524)) ([ef313b0](https://github.com/loonghao/dcc-mcp-core/commit/ef313b09a3dca8df0a3e11079857adc02de942ca))
* **transport:** add FileRegistry::read_alive auto-eviction ([#523](https://github.com/loonghao/dcc-mcp-core/issues/523)) ([1f49122](https://github.com/loonghao/dcc-mcp-core/commit/1f49122d7863d32b94c236d9d0f81eb0bd91b2c1))
* **tunnel:** control + data plane + e2e MVP for relay ([#504](https://github.com/loonghao/dcc-mcp-core/issues/504)) ([ed096c6](https://github.com/loonghao/dcc-mcp-core/commit/ed096c694ebbf96f0d5f1bb9f145f3f91fbe4874))
* **tunnel:** scaffold dcc-mcp-tunnel-{protocol,relay,agent} crates ([#504](https://github.com/loonghao/dcc-mcp-core/issues/504) PR 1/5) ([2f6ec41](https://github.com/loonghao/dcc-mcp-core/commit/2f6ec413f6f2cbb25efe04ab448060e97679c2d8))


### Bug Fixes

* **callable-dispatcher:** py3.7 compatibility for Protocol/runtime_checkable/Literal ([7af122c](https://github.com/loonghao/dcc-mcp-core/commit/7af122c1e5e7b7857e1bae54edafc6fe96fb4f4e))
* **cancellation:** py3.7 compatibility for Protocol/runtime_checkable ([5fc65b8](https://github.com/loonghao/dcc-mcp-core/commit/5fc65b84e85a34de81a80733082818a4eea608c6)), closes [#522](https://github.com/loonghao/dcc-mcp-core/issues/522)
* **inprocess-executor:** py3.7 compatibility for Protocol/runtime_checkable ([ef6abdd](https://github.com/loonghao/dcc-mcp-core/commit/ef6abdd522d9efe08f4a6233ae8bf92fef47b19d))
* **release:** unblock 0.14.17 - jsonwebtoken security upgrade + flaky test ([4e825a8](https://github.com/loonghao/dcc-mcp-core/commit/4e825a81b44122e9b4cfd0b6de77bf3c04aade12))
* **skills:** preserve on-disk casing in locate_sibling for case-insensitive FS ([58dcb36](https://github.com/loonghao/dcc-mcp-core/commit/58dcb36dd7b20e015e136428cae5cfd7ae4be3d5))


### Code Refactoring

* **models:** migrate SkillMetadata to #[derive(PyWrapper)] ([#528](https://github.com/loonghao/dcc-mcp-core/issues/528) M3.3) ([adbf3c0](https://github.com/loonghao/dcc-mcp-core/commit/adbf3c06231160e5c4aeee9bcc3ec802e6edff00))
* **models:** migrate ToolDeclaration + SkillGroup to #[derive(PyWrapper)] ([#528](https://github.com/loonghao/dcc-mcp-core/issues/528) M3.4) ([167152c](https://github.com/loonghao/dcc-mcp-core/commit/167152cc7420e1fa8427943ce179c45cbe72d1e4))


### Documentation

* **agent:** API reference + guide pages for [#520](https://github.com/loonghao/dcc-mcp-core/issues/520)-[#525](https://github.com/loonghao/dcc-mcp-core/issues/525) host integration ([eb4b3b8](https://github.com/loonghao/dcc-mcp-core/commit/eb4b3b8c949b607b30f3a4b7d404da6bdb1044b5))
* AGENTS.md decision-table now points at the working APIs (RelayServer::start, run_once, auth::issue). llms.txt gains the same entries. New docs/guide/tunnel-relay.md (+ docs/zh/guide/tunnel-relay.md) covers architecture, minimal example, wire format, JWT scoping, eviction, and the MVP-vs-follow-up matrix. ([ed096c6](https://github.com/loonghao/dcc-mcp-core/commit/ed096c694ebbf96f0d5f1bb9f145f3f91fbe4874))
* refresh agent-facing docs after EPIC [#495](https://github.com/loonghao/dcc-mcp-core/issues/495) ([f15f494](https://github.com/loonghao/dcc-mcp-core/commit/f15f4941919f8383098c0fd1d6037296b17161e0))
* **tests:** note e2e test files are CI-active, not to be --ignored ([9cb2ba6](https://github.com/loonghao/dcc-mcp-core/commit/9cb2ba67a8efda32fefa5e94ac6bd6446881bb9d)), closes [#526](https://github.com/loonghao/dcc-mcp-core/issues/526)

## [0.14.16](https://github.com/loonghao/dcc-mcp-core/compare/v0.14.15...v0.14.16) (2026-04-28)


### Bug Fixes

* **http,process:** add missing module files for audit refactor ([06f4313](https://github.com/loonghao/dcc-mcp-core/commit/06f431321922345ee2bc4f12c146ee407a504449))


### Code Refactoring

* **actions:** extract VersionMatcher + ValidationStrategy traits ([#493](https://github.com/loonghao/dcc-mcp-core/issues/493)) ([cc2824c](https://github.com/loonghao/dcc-mcp-core/commit/cc2824c67406aed322af93a08dd04de61cad9f51))
* **core:** extract Registry&lt;V&gt; trait + share contract test ([#489](https://github.com/loonghao/dcc-mcp-core/issues/489)) ([406f43d](https://github.com/loonghao/dcc-mcp-core/commit/406f43dace61c42c3152fe806377f0a25dd8ce58))
* **dcc-mcp-http:** introduce NotificationBuilder for JSON-RPC envelopes ([d4b1948](https://github.com/loonghao/dcc-mcp-core/commit/d4b1948d4314d51b23cfbafda69a204953605347))
* **dcc-mcp-skills:** reorganize validator_*.rs and watcher_*.rs into directory modules ([140e389](https://github.com/loonghao/dcc-mcp-core/commit/140e389c22b25966ac7363298d7b6c13842b6b6b)), closes [#482](https://github.com/loonghao/dcc-mcp-core/issues/482) [#483](https://github.com/loonghao/dcc-mcp-core/issues/483)
* **http,process,transport:** apply audit findings ([36276f7](https://github.com/loonghao/dcc-mcp-core/commit/36276f707f833a3a579707c7fb959994bce764d0))
* **http:** introduce MethodHandler trait + extensible MethodRouter ([#492](https://github.com/loonghao/dcc-mcp-core/issues/492)) ([413d9a9](https://github.com/loonghao/dcc-mcp-core/commit/413d9a98c4b04b5bfb7090cdac28fd48c727b0f7))
* introduce DccName newtype + typed scanner entry point ([9182554](https://github.com/loonghao/dcc-mcp-core/commit/91825542ee51c6faa6b87bb5b49dd9a4da2526f0))
* introduce shared DccMcpError + From impls for HttpError, ProcessError ([417c026](https://github.com/loonghao/dcc-mcp-core/commit/417c026047d99a0f9163797a675b153c4f278964))
* **pyo3:** add wrapper helpers + drift-detection test ([#490](https://github.com/loonghao/dcc-mcp-core/issues/490)) ([cb5cc79](https://github.com/loonghao/dcc-mcp-core/commit/cb5cc79de10218b62180b089e026d56fb0b70c56))
* **python:** extract shared register_tools() helper ([59b41e5](https://github.com/loonghao/dcc-mcp-core/commit/59b41e5be267e7d5c28d3db590ba83cda5d6d275))
* **python:** introduce typed ToolResult envelope + constants module ([819e8c4](https://github.com/loonghao/dcc-mcp-core/commit/819e8c4c15d810e1c4184b3e63381ada5a1e0491))
* **server:** decompose DccServerBase into focused collaborators ([24ec80d](https://github.com/loonghao/dcc-mcp-core/commit/24ec80d405edbdfe2865c54f17e0a4af92a5c799))
* **workspace:** consolidate per-crate pyclass impls under src/python/ ([22e197e](https://github.com/loonghao/dcc-mcp-core/commit/22e197ea8f3f49e7aa3182d1a92203cf65f47e27)), closes [#501](https://github.com/loonghao/dcc-mcp-core/issues/501) [#495](https://github.com/loonghao/dcc-mcp-core/issues/495)
* **workspace:** extract dcc-mcp-logging crate from dcc-mcp-utils ([a3882a2](https://github.com/loonghao/dcc-mcp-core/commit/a3882a2e59299c589b9cb564675ba3f19aa9db14))
* **workspace:** extract dcc-mcp-paths and delete dcc-mcp-utils ([a6bc5fc](https://github.com/loonghao/dcc-mcp-core/commit/a6bc5fcf88f9c672eaf206f6fb473be477b909b3))
* **workspace:** extract dcc-mcp-pybridge crate from dcc-mcp-utils ([dc3b844](https://github.com/loonghao/dcc-mcp-core/commit/dc3b844a9d853f24f729113e976d384d6b7762e5))
* **workspace:** migrate skill-domain code from dcc-mcp-utils to dcc-mcp-skills ([f66c63a](https://github.com/loonghao/dcc-mcp-core/commit/f66c63a705b22e1f9cff38bc4351e181e8568fae))


### Documentation

* **agents:** forbid AI-attribution footers in PRs and commits ([222c479](https://github.com/loonghao/dcc-mcp-core/commit/222c479d4b046b26accf7b596bd1e6bf167a69cb))
* consolidate per-LLM agent rules into AGENTS.md + agents-reference.md ([fdedd52](https://github.com/loonghao/dcc-mcp-core/commit/fdedd5219907bd3b759a6fc5d92dbbcebdfb2e35))
* fix MD049 emphasis style in agents-reference.md ([b881d6d](https://github.com/loonghao/dcc-mcp-core/commit/b881d6dc48abaf550c122bb2c630388a6a84662b))

## [0.14.15](https://github.com/loonghao/dcc-mcp-core/compare/v0.14.14...v0.14.15) (2026-04-27)


### Bug Fixes

* **ci:** extend cargo-clippy conflict workaround to Linux runners ([101df5f](https://github.com/loonghao/dcc-mcp-core/commit/101df5f2449eefe373ccbb5b66111521cd32b1a8))
* **ci:** remove pre-installed cargo-clippy on macOS before toolchain setup ([3bec807](https://github.com/loonghao/dcc-mcp-core/commit/3bec807a9cb5dc7fb27f0e3b97d7f559f1891524))
* **deps:** update rust dependencies ([77eecb2](https://github.com/loonghao/dcc-mcp-core/commit/77eecb24ec9d52859165b63d2672c0f489714b09))
* **http:** replace into_py() with direct tuple arg for PyO3 0.28 compat ([6276862](https://github.com/loonghao/dcc-mcp-core/commit/62768623e4705c6cf90239d61116d710c9f8cc20))
* **models:** add missing recipes_file/introspection_file to SkillMetadata Python constructor ([4f100e9](https://github.com/loonghao/dcc-mcp-core/commit/4f100e9493002318e7f19b3ea1f6d67b3f1be279))
* resolve issues [#464](https://github.com/loonghao/dcc-mcp-core/issues/464) [#465](https://github.com/loonghao/dcc-mcp-core/issues/465) [#466](https://github.com/loonghao/dcc-mcp-core/issues/466) [#467](https://github.com/loonghao/dcc-mcp-core/issues/467) ([b7ad70d](https://github.com/loonghao/dcc-mcp-core/commit/b7ad70d0bdec33afae951091de885851c8f8e5d4))
* **skills:** update SkillCatalog.set_in_process_executor in python.rs to use RwLock API ([16a59bf](https://github.com/loonghao/dcc-mcp-core/commit/16a59bf1d9e7f7956df6206903b2a89639a1e198))
* **workspace-hack:** remove invalid rand/rand_core features removed in 0.10, regenerate with hakari ([a396a9b](https://github.com/loonghao/dcc-mcp-core/commit/a396a9baa4850250af8bb5da767086427a14e2d0))


### Documentation

* sync AI-facing docs with latest API surface ([e611c93](https://github.com/loonghao/dcc-mcp-core/commit/e611c9383425afb31600744ee907bd32d806a2dc))

## [0.14.14](https://github.com/loonghao/dcc-mcp-core/compare/v0.14.13...v0.14.14) (2026-04-26)


### Features

* implement dynamic tool registration ([#462](https://github.com/loonghao/dcc-mcp-core/issues/462)) and output:// resource ([#461](https://github.com/loonghao/dcc-mcp-core/issues/461)) ([835c156](https://github.com/loonghao/dcc-mcp-core/commit/835c156286a7c91012688ee6940e8439ef6bb9cd))
* **skills:** add accumulated evolved skills discovery and persistence ([f8a449e](https://github.com/loonghao/dcc-mcp-core/commit/f8a449e696fe8d27cd9a663b0a7f128482c16b81))


### Bug Fixes

* **ci:** drop --locked from cargo-tarpaulin install to allow rustc 1.90 compatible deps ([c46a98f](https://github.com/loonghao/dcc-mcp-core/commit/c46a98f4b2329a6eb2e44118b0c3df61c9576cd1))
* **ci:** pin cargo-tarpaulin to ~0.31 to avoid cargo-platform 0.3.3 rustc&gt;=1.91 constraint ([2e3049b](https://github.com/loonghao/dcc-mcp-core/commit/2e3049b7c98fb108374cfb80cc0941c252f356b1))
* **ci:** use nightly toolchain for rust-coverage job to satisfy cargo-tarpaulin rustc&gt;=1.91 requirement ([bd958cf](https://github.com/loonghao/dcc-mcp-core/commit/bd958cf3eace03e3ff017d1a6333b65534011e41))
* **ci:** use taiki-e/install-action for cargo-tarpaulin ([db78f20](https://github.com/loonghao/dcc-mcp-core/commit/db78f20d37f9c6a5431258e3f63a0d71a8d122ca))
* commit Cargo.lock and use exact versions in workspace-hack ([913f62c](https://github.com/loonghao/dcc-mcp-core/commit/913f62ce2f1f8d5117ebb5ab7672b69021301067))
* exclude pyo3 from workspace-hack to fix stubgen build ([df5e34e](https://github.com/loonghao/dcc-mcp-core/commit/df5e34e71338fe4ee1a4e3bd985be12c9c55ae3f))
* **gateway:** improve 'unknown tool' error message for internal action name format ([699dbb1](https://github.com/loonghao/dcc-mcp-core/commit/699dbb1c9c26ecf5e866ca17e8f3d64a6300a17d))
* **gateway:** SSE 30s disconnect, tool call cancellation, log noise, and layer metadata ([ee49c87](https://github.com/loonghao/dcc-mcp-core/commit/ee49c874692d04cfc29c3209c8e782bb79d874ac))
* **tests:** add register_tool/deregister_tool/list_dynamic_tools to Python test core-tool sets ([37001ac](https://github.com/loonghao/dcc-mcp-core/commit/37001acefef7f7ff3a9d0edca55778e205c47de8))
* **tests:** update backend_timeout_ms assertions from 10s to 120s default ([ccda28c](https://github.com/loonghao/dcc-mcp-core/commit/ccda28c2cd4407bcb1d3fabcb9ad394adc3f2311))
* **tests:** update tool counts and is_core list for 3 new dynamic-tool methods ([#462](https://github.com/loonghao/dcc-mcp-core/issues/462)) ([04f891a](https://github.com/loonghao/dcc-mcp-core/commit/04f891a52b0487ba7654c4509635965347b87986))


### Performance Improvements

* add workspace-hack via cargo-hakari and optimize build speed ([e307411](https://github.com/loonghao/dcc-mcp-core/commit/e307411767beedc59013850305e30e909459ae16))
* optimize build speed with workspace-hack and macOS fixes ([1e7a4e9](https://github.com/loonghao/dcc-mcp-core/commit/1e7a4e96d6238a6e3afda9a9aff3069eea540df3))
* reduce dev build time via debug=1, test consolidation, and axum http2 removal ([0102bb6](https://github.com/loonghao/dcc-mcp-core/commit/0102bb603a985de2fbc91915922a867ef7309848))

## [0.14.13](https://github.com/loonghao/dcc-mcp-core/compare/v0.14.12...v0.14.13) (2026-04-25)


### Features

* **http:** connection-scoped cache for multi-turn tool call optimization ([#438](https://github.com/loonghao/dcc-mcp-core/issues/438)) ([e5f35b7](https://github.com/loonghao/dcc-mcp-core/commit/e5f35b71829bd26b1cd053c306fe7e7a4817d4cc))


### Bug Fixes

* **ci:** skip stubgen on Python 3.7 builds, mirror release flow in PR CI ([24867a8](https://github.com/loonghao/dcc-mcp-core/commit/24867a8b02ac6861f9ee6cb46553e50d0f8fb015))

## [0.14.12](https://github.com/loonghao/dcc-mcp-core/compare/v0.14.11...v0.14.12) (2026-04-25)


### Features

* add metadata.dcc-mcp.recipes sibling-file + recipes__list/get tools ([#428](https://github.com/loonghao/dcc-mcp-core/issues/428)) ([#447](https://github.com/loonghao/dcc-mcp-core/issues/447)) ([8a06497](https://github.com/loonghao/dcc-mcp-core/commit/8a064974c48108ae50f10eb0776b47dd6ea30341))
* add Rust-powered json_dumps/json_loads and replace stdlib json in library code ([4c64e7e](https://github.com/loonghao/dcc-mcp-core/commit/4c64e7e257839886b7a61efda09d9486d3f003cf))
* add Rust-powered yaml_loads/yaml_dumps, eliminate PyYAML dependency ([230d5a3](https://github.com/loonghao/dcc-mcp-core/commit/230d5a3d2c5c5ca12498e20badeb8cf60c5c7e4a))
* **checkpoint:** add checkpoint/resume helpers for long-running tool executions ([#436](https://github.com/loonghao/dcc-mcp-core/issues/436)) ([10a30f7](https://github.com/loonghao/dcc-mcp-core/commit/10a30f758613a37df9adf8f6b3564bb03010e0c7))
* **http:** agent rationale capture and dcc_feedback__report tool ([#433](https://github.com/loonghao/dcc-mcp-core/issues/433), [#434](https://github.com/loonghao/dcc-mcp-core/issues/434)) ([28e2182](https://github.com/loonghao/dcc-mcp-core/commit/28e2182d8a46f09f8c434f6ab2279e06cac7abb4))
* **http:** docs:// MCP resources for agent-facing format specs ([#435](https://github.com/loonghao/dcc-mcp-core/issues/435)) ([#446](https://github.com/loonghao/dcc-mcp-core/issues/446)) ([f4a2b6e](https://github.com/loonghao/dcc-mcp-core/commit/f4a2b6e1556ff53ed199911a8adba985bd94a3ae))
* **introspect:** add dcc_introspect__* built-in tools for runtime namespace discovery ([#426](https://github.com/loonghao/dcc-mcp-core/issues/426)) ([d65d5e3](https://github.com/loonghao/dcc-mcp-core/commit/d65d5e311679d169dd396bf1801f416de3b2fffc))
* **skill:** add skill_error_with_trace helper for agent self-heal ([#427](https://github.com/loonghao/dcc-mcp-core/issues/427)) ([a4798ce](https://github.com/loonghao/dcc-mcp-core/commit/a4798ceac1d2e24e5de761fe3984a4a29bd75cac))
* **skills:** YAML declarative workflow definitions with task/step semantics ([#439](https://github.com/loonghao/dcc-mcp-core/issues/439)) ([#450](https://github.com/loonghao/dcc-mcp-core/issues/450)) ([a856e0c](https://github.com/loonghao/dcc-mcp-core/commit/a856e0cc5df84800c1201c246bd6091bec024640))


### Documentation

* add missing API docs, fix dead links, add docs-check to pre-push ([#452](https://github.com/loonghao/dcc-mcp-core/issues/452)) ([fb5d20e](https://github.com/loonghao/dcc-mcp-core/commit/fb5d20e8fd0b07c89fe70afc6cc076cc91b4cb8a))
* **agents:** audit AGENTS.md per Augment Code study findings ([cb702a8](https://github.com/loonghao/dcc-mcp-core/commit/cb702a8167194af3da6297d9e47b5e8cd48a5c4c)), closes [#437](https://github.com/loonghao/dcc-mcp-core/issues/437)
* **llms:** add set_in_process_executor to Quick Decision Guide ([1349601](https://github.com/loonghao/dcc-mcp-core/commit/134960171b89c7e3e52ae8d929afa0820ce48e9a)), closes [#421](https://github.com/loonghao/dcc-mcp-core/issues/421)
* **skills:** RFC thin-harness skill authoring pattern ([#425](https://github.com/loonghao/dcc-mcp-core/issues/425)) ([a70848b](https://github.com/loonghao/dcc-mcp-core/commit/a70848ba26523399178be7671982aa87fd0d2014))

## [0.14.11](https://github.com/loonghao/dcc-mcp-core/compare/v0.14.10...v0.14.11) (2026-04-25)


### Features

* 100% stub coverage, remove find_skills, fix CI tests ([e5d7a7d](https://github.com/loonghao/dcc-mcp-core/commit/e5d7a7dc37b8bc3ce61cf5d7704533965869fcf1))
* expand pyo3-stub-gen annotations to all crates ([33777fc](https://github.com/loonghao/dcc-mcp-core/commit/33777fc2c32b285e2d34a1b4b2c20ee5a79c2a9a))
* integrate stubgen into wheel builds, add EventBus method stubs ([5495a4b](https://github.com/loonghao/dcc-mcp-core/commit/5495a4b312f4b92556d1f9d7413804c1e5c669fa))


### Bug Fixes

* **gateway:** replace SSE total timeout with per-chunk idle timeout ([5b9bae7](https://github.com/loonghao/dcc-mcp-core/commit/5b9bae7f85e11cdbbade8c358b148baa715a3f83))
* update search_skills test signatures and gate test compilation in pre-commit ([7499932](https://github.com/loonghao/dcc-mcp-core/commit/7499932ab1a6fba34eb845fe07ac60cea6f48e8e))


### Code Refactoring

* inline rank_skills into search_skills ([c2f3e11](https://github.com/loonghao/dcc-mcp-core/commit/c2f3e11b8b3a23ae4ed8bd400b8c3b75fec105e8))


### Documentation

* remove .codex from default skill search path examples ([eb856be](https://github.com/loonghao/dcc-mcp-core/commit/eb856bee23272824e5d2ebcaf554d2f3dbd59c19))

## [0.14.10](https://github.com/loonghao/dcc-mcp-core/compare/v0.14.9...v0.14.10) (2026-04-24)


### Bug Fixes

* **gateway:** prevent self-loop SSE subscription + pre-subscribe registry sweep ([#419](https://github.com/loonghao/dcc-mcp-core/issues/419)) ([d376056](https://github.com/loonghao/dcc-mcp-core/commit/d37605632f142f3c33a904e2644af1422a942839))


### Code Refactoring

* **build:** centralise wheel feature list in justfile ([e1e26b5](https://github.com/loonghao/dcc-mcp-core/commit/e1e26b5f65b77958f6ae72e76156d343afd1228b))


### Documentation

* document remote-server extensions from issues [#404](https://github.com/loonghao/dcc-mcp-core/issues/404)-[#411](https://github.com/loonghao/dcc-mcp-core/issues/411) ([59c8622](https://github.com/loonghao/dcc-mcp-core/commit/59c86223ca53b5a026d6745c55655d7c18851642))
* mark vitepress sidebar version for release-please auto-bump ([13597e1](https://github.com/loonghao/dcc-mcp-core/commit/13597e1b2fa8cbbc828952aad6e8850d15b31dec))
* **readme:** rewrite README for v0.14+ APIs and fix formatting drift ([29cb0e8](https://github.com/loonghao/dcc-mcp-core/commit/29cb0e8003b274e2dc441796c1af9c30fcb30796))

## [0.14.9](https://github.com/loonghao/dcc-mcp-core/compare/v0.14.8...v0.14.9) (2026-04-24)


### Features

* implement issues [#404](https://github.com/loonghao/dcc-mcp-core/issues/404)-[#411](https://github.com/loonghao/dcc-mcp-core/issues/411) remote server, batch dispatch, elicitation, OAuth, MCP Apps, plugin manifest, code orchestration ([66288af](https://github.com/loonghao/dcc-mcp-core/commit/66288af926db945bf73974ae506a6637586cd3bf))


### Bug Fixes

* **gateway:** prune dead SSE backends, flush logs in real-time, isolate multi-instance log files ([#402](https://github.com/loonghao/dcc-mcp-core/issues/402)) ([e5dfdc5](https://github.com/loonghao/dcc-mcp-core/commit/e5dfdc52eaa722cdf2d2cb426b0bbbed5e9851af))
* **http:** make PyMcpHttpServer and PyServerHandle fields pub(crate) for cross-module access ([332e57f](https://github.com/loonghao/dcc-mcp-core/commit/332e57fb80016d69b79080101842f9d3e8b8e3c8))
* **refactor:** restore missing type definitions and module exports after modularization ([fb12c08](https://github.com/loonghao/dcc-mcp-core/commit/fb12c08757819ad81cd429109e4f495ae1add88a))
* **tests:** expose internal symbols for test compilation after modularization ([92c316b](https://github.com/loonghao/dcc-mcp-core/commit/92c316b2142d4fdf620f0be76aa311660dee2ed9))
* **tests:** expose internal symbols under cfg(test) for test compilation after modularization ([07d5867](https://github.com/loonghao/dcc-mcp-core/commit/07d58675f14b853457edd570f898b6deb935fc90))
* **test:** update file_name_prefix assertion to allow PID suffix (issue [#402](https://github.com/loonghao/dcc-mcp-core/issues/402)) ([be804f9](https://github.com/loonghao/dcc-mcp-core/commit/be804f97d09ea9fb73d985a853d1b2a510e9a059))
* **workflow:** make executor methods pub(crate) for cross-module visibility ([ef45408](https://github.com/loonghao/dcc-mcp-core/commit/ef45408f5e5aaaf8b6751bc891b25a75dd9cba45))


### Code Refactoring

* modularize oversized files into single-responsibility modules ([f989bcf](https://github.com/loonghao/dcc-mcp-core/commit/f989bcf5854074003eff97fa9c8a4767fc5d382a))
* **protocols,http:** split protocol models and gateway test fixtures ([#416](https://github.com/loonghao/dcc-mcp-core/issues/416)) ([b1c29da](https://github.com/loonghao/dcc-mcp-core/commit/b1c29dadb69b53303fec2734f72f1688cbf0afb1))


### Documentation

* fix VitePress dead links and complete Chinese sidebar ([94d03ea](https://github.com/loonghao/dcc-mcp-core/commit/94d03eadb16f698096c5c3d524a21e2c5c2f7225))

## [0.14.8](https://github.com/loonghao/dcc-mcp-core/compare/v0.14.7...v0.14.8) (2026-04-23)


### Documentation

* update outdated workflow docs and translate Chinese placeholders ([#400](https://github.com/loonghao/dcc-mcp-core/issues/400)) ([867824b](https://github.com/loonghao/dcc-mcp-core/commit/867824bf81c9f04a93e8a8048278e76b34633346))

## [0.14.7](https://github.com/loonghao/dcc-mcp-core/compare/v0.14.6...v0.14.7) (2026-04-23)


### Bug Fixes

* **server:** probe job-persist-sqlite feature before setting job_storage_path ([373acf7](https://github.com/loonghao/dcc-mcp-core/commit/373acf71bdad79a7cdcf5d85649a78eb5c69e279))
* **tests:** resolve DccServerBase mock and skill tag assertions ([#397](https://github.com/loonghao/dcc-mcp-core/issues/397)) ([f8ba089](https://github.com/loonghao/dcc-mcp-core/commit/f8ba089d51c941c5a8ee0e92edec3355087d5d53))

## [0.14.6](https://github.com/loonghao/dcc-mcp-core/compare/v0.14.5...v0.14.6) (2026-04-22)


### Features

* **skills:** add in-process DCC execution + observability defaults + error_report skill ([1d4f6b1](https://github.com/loonghao/dcc-mcp-core/commit/1d4f6b1d783fc11058bf146f8f406403cf97abcb))
* **skills:** introduce layered skill architecture with explicit routing ([cd656cd](https://github.com/loonghao/dcc-mcp-core/commit/cd656cd916ae9c3525c624754ba684e04032d3b7))


### Bug Fixes

* **deps:** update rust dependencies ([9aaa77e](https://github.com/loonghao/dcc-mcp-core/commit/9aaa77e0d0ebcefea3ca01413e243545c25e019d))
* **gateway:** support multi-document DCCs in live metadata updates ([6f6efd4](https://github.com/loonghao/dcc-mcp-core/commit/6f6efd469ab5527e6617b1ccea2a5631ef8d3441))
* **gateway:** sync live scene/version to FileRegistry on every heartbeat ([3a83988](https://github.com/loonghao/dcc-mcp-core/commit/3a83988ca4764e0ea95f0856780c08b08c3eaa1e))

## [0.14.5](https://github.com/loonghao/dcc-mcp-core/compare/v0.14.4...v0.14.5) (2026-04-22)


### Features

* **skills:** add SkillValidator for structured SKILL.md linting ([b658515](https://github.com/loonghao/dcc-mcp-core/commit/b658515723cfd3fcc8884ca24e62b13d9dadec56))

## [0.14.4](https://github.com/loonghao/dcc-mcp-core/compare/v0.14.3...v0.14.4) (2026-04-22)


### Bug Fixes

* **ci:** resolve merge conflicts, add missing pyo3 imports, fix markdown lint ([f27acf0](https://github.com/loonghao/dcc-mcp-core/commit/f27acf01401548d234843aa634bd90e254b9ece1))
* **docs:** escape bare {{ }} in scheduler.md (VitePress Vue parse error) ([815c9b8](https://github.com/loonghao/dcc-mcp-core/commit/815c9b8a7d766deac417264f743e8ec8aad1da26))
* **docs:** escape bare {{ }} in workflows.md to prevent VitePress Vue parse error ([96dc2a7](https://github.com/loonghao/dcc-mcp-core/commit/96dc2a71c657bbfa5638fbfcc7ddd214f702d571))
* **docs:** properly escape {{ }} in VitePress markdown ([89f7256](https://github.com/loonghao/dcc-mcp-core/commit/89f725628044507e4dfb1f3f6e52d5631162af06))
* **lint:** allow &lt;code&gt; inline HTML in markdown for VitePress v-pre escape ([94f88d3](https://github.com/loonghao/dcc-mcp-core/commit/94f88d3bd57d443279765ba20228a0a6bf10d2b9))
* **python:** add fallback for __version__ when _core module lacks it ([6c479a1](https://github.com/loonghao/dcc-mcp-core/commit/6c479a1f868e26ed334912658efaac4fc13c8ab6))


### Code Refactoring

* split oversized files into modular components ([485cab4](https://github.com/loonghao/dcc-mcp-core/commit/485cab4664db1c0280425004895eb85d992c1dfe))

## [0.14.3](https://github.com/loonghao/dcc-mcp-core/compare/v0.14.2...v0.14.3) (2026-04-22)


### Features

* **actions,skills:** add execution and timeout_hint_secs to Action and SKILL.md ([#317](https://github.com/loonghao/dcc-mcp-core/issues/317)) ([#337](https://github.com/loonghao/dcc-mcp-core/issues/337)) ([a29e914](https://github.com/loonghao/dcc-mcp-core/commit/a29e914613143b773f5d3fa7c7cd6027b038dbd7))
* **actions:** optional SQLite JobStorage backend ([#328](https://github.com/loonghao/dcc-mcp-core/issues/328)) ([#377](https://github.com/loonghao/dcc-mcp-core/issues/377)) ([55d85f6](https://github.com/loonghao/dcc-mcp-core/commit/55d85f68fa82293f9dc977bb98f7ed398de3c15c))
* **core:** add Workflow primitive skeleton (WorkflowSpec + WorkflowJob) ([#358](https://github.com/loonghao/dcc-mcp-core/issues/358)) ([08fdba3](https://github.com/loonghao/dcc-mcp-core/commit/08fdba3ca7757e612c3df738ef3dd86e6a6a8481))
* **core:** artefact handoff via FileRef resources ([#349](https://github.com/loonghao/dcc-mcp-core/issues/349)) ([#374](https://github.com/loonghao/dcc-mcp-core/issues/374)) ([fde6096](https://github.com/loonghao/dcc-mcp-core/commit/fde6096d28ce54efe452213c758eb8fe74920d49))
* **core:** scheduler for cron + webhook-triggered workflows ([#352](https://github.com/loonghao/dcc-mcp-core/issues/352)) ([#383](https://github.com/loonghao/dcc-mcp-core/issues/383)) ([54cc915](https://github.com/loonghao/dcc-mcp-core/commit/54cc91506455892985f9392c67c82cf12dd367f9))
* **gateway:** async dispatch timeout + opt-in wait-for-terminal response ([#321](https://github.com/loonghao/dcc-mcp-core/issues/321)) ([#381](https://github.com/loonghao/dcc-mcp-core/issues/381)) ([a12114c](https://github.com/loonghao/dcc-mcp-core/commit/a12114c10a77ee42ccede01e6bfb538bb842ad05))
* **gateway:** batch JSON-RPC, session correlation, and cancellation forwarding ([#313](https://github.com/loonghao/dcc-mcp-core/issues/313)) ([fcb1f45](https://github.com/loonghao/dcc-mcp-core/commit/fcb1f45a4789aab883a993d359a39fa9a58013a6))
* **gateway:** JobRoute cache with backend correlation, TTL, and cap ([#322](https://github.com/loonghao/dcc-mcp-core/issues/322)) ([#384](https://github.com/loonghao/dcc-mcp-core/issues/384)) ([39e9f40](https://github.com/loonghao/dcc-mcp-core/commit/39e9f4048a3aa70ba9c247fbeca209ff21b07347))
* **gateway:** multiplex backend SSE notifications to client sessions ([#320](https://github.com/loonghao/dcc-mcp-core/issues/320)) ([#375](https://github.com/loonghao/dcc-mcp-core/issues/375)) ([5cdacf8](https://github.com/loonghao/dcc-mcp-core/commit/5cdacf822b187e40fbf4fd94b8a30bc787240e6a))
* **http:** add JobManager for async job tracking ([#316](https://github.com/loonghao/dcc-mcp-core/issues/316)) ([86dc5dc](https://github.com/loonghao/dcc-mcp-core/commit/86dc5dcfe0703dc7954c448173d88aefec1c41c7))
* **http:** add jobs.get_status built-in tool for job polling ([#319](https://github.com/loonghao/dcc-mcp-core/issues/319)) ([#371](https://github.com/loonghao/dcc-mcp-core/issues/371)) ([f60b777](https://github.com/loonghao/dcc-mcp-core/commit/f60b7772a05ae9a3ff4d096368329ecdf4099062))
* **http:** add MCP prompts primitive with sibling-file + workflow-derived sources ([#351](https://github.com/loonghao/dcc-mcp-core/issues/351), [#355](https://github.com/loonghao/dcc-mcp-core/issues/355)) ([#373](https://github.com/loonghao/dcc-mcp-core/issues/373)) ([8a9fc6a](https://github.com/loonghao/dcc-mcp-core/commit/8a9fc6a90be234a8bf0024142d779fcbc58d4934))
* **http:** async job dispatch path in handle_tools_call ([#318](https://github.com/loonghao/dcc-mcp-core/issues/318)) ([#362](https://github.com/loonghao/dcc-mcp-core/issues/362)) ([e9bc876](https://github.com/loonghao/dcc-mcp-core/commit/e9bc8765992632c2f2e020879c51a2c135c141c5))
* **http:** job lifecycle notifications on progress + $/dcc.jobUpdated channels ([#326](https://github.com/loonghao/dcc-mcp-core/issues/326)) ([#366](https://github.com/loonghao/dcc-mcp-core/issues/366)) ([e100e3e](https://github.com/loonghao/dcc-mcp-core/commit/e100e3eea89223d9b4f691b9a5539a3b21f0bf86))
* **http:** make gateway backend timeout configurable ([#314](https://github.com/loonghao/dcc-mcp-core/issues/314)) ([#334](https://github.com/loonghao/dcc-mcp-core/issues/334)) ([1fb2880](https://github.com/loonghao/dcc-mcp-core/commit/1fb2880a931090706e256edd0129beded8156168))
* **http:** Resources primitive for live DCC state ([#350](https://github.com/loonghao/dcc-mcp-core/issues/350)) ([#360](https://github.com/loonghao/dcc-mcp-core/issues/360)) ([415a3b0](https://github.com/loonghao/dcc-mcp-core/commit/415a3b0264249c6bfe4a673d21961c83d356f198))
* **http:** rewrite built-in tool descriptions with 3-layer behavioral structure ([#341](https://github.com/loonghao/dcc-mcp-core/issues/341)) ([#368](https://github.com/loonghao/dcc-mcp-core/issues/368)) ([6e0200f](https://github.com/loonghao/dcc-mcp-core/commit/6e0200f1ab837c8ad270f9356235bae53f855889))
* **skill:** add check_cancelled() cooperative cancellation API ([#329](https://github.com/loonghao/dcc-mcp-core/issues/329)) ([#338](https://github.com/loonghao/dcc-mcp-core/issues/338)) ([ca8e79b](https://github.com/loonghao/dcc-mcp-core/commit/ca8e79bb0f8f4ce3edff7687e2840cd958cc2ba7))
* **skills:** accept agentskills.io-compliant metadata.dcc-mcp.* keys ([#357](https://github.com/loonghao/dcc-mcp-core/issues/357)) ([2233a7b](https://github.com/loonghao/dcc-mcp-core/commit/2233a7b65001de540297dfccff7fc95fd92c1b9b)), closes [#356](https://github.com/loonghao/dcc-mcp-core/issues/356)
* **skills:** BM25-lite scoring with field weights + sibling-file expansion ([#343](https://github.com/loonghao/dcc-mcp-core/issues/343)) ([#369](https://github.com/loonghao/dcc-mcp-core/issues/369)) ([67d6a45](https://github.com/loonghao/dcc-mcp-core/commit/67d6a459c0d19c1734d79d57ac02bce52405d229))
* **skills:** capability declaration + typed workspace path handshake ([#354](https://github.com/loonghao/dcc-mcp-core/issues/354)) ([#376](https://github.com/loonghao/dcc-mcp-core/issues/376)) ([ace5328](https://github.com/loonghao/dcc-mcp-core/commit/ace5328c532e626780588d5db4b6c74003259694))
* **skills:** surface ToolAnnotations from tools.yaml to MCP tools/list ([#344](https://github.com/loonghao/dcc-mcp-core/issues/344)) ([#363](https://github.com/loonghao/dcc-mcp-core/issues/363)) ([2b870a6](https://github.com/loonghao/dcc-mcp-core/commit/2b870a6e7fe1148e097b7da0c1384b7427230f2c))
* **skills:** unify find_skills and search_skills into one discovery tool ([#340](https://github.com/loonghao/dcc-mcp-core/issues/340)) ([#370](https://github.com/loonghao/dcc-mcp-core/issues/370)) ([f73c52b](https://github.com/loonghao/dcc-mcp-core/commit/f73c52bbdf2417ee257410373760aa93b6375ae7))
* **skills:** wire next-tools from tools.yaml to _meta on CallToolResult ([#342](https://github.com/loonghao/dcc-mcp-core/issues/342)) ([#365](https://github.com/loonghao/dcc-mcp-core/issues/365)) ([1006529](https://github.com/loonghao/dcc-mcp-core/commit/1006529b4f3644bce7b1eed5ee00311bdf939dcd))
* **telemetry,http:** Prometheus /metrics exporter ([#331](https://github.com/loonghao/dcc-mcp-core/issues/331)) ([#364](https://github.com/loonghao/dcc-mcp-core/issues/364)) ([595adec](https://github.com/loonghao/dcc-mcp-core/commit/595adec273f580bada2fdda2dd8cca9fc5b1e6f6))
* **telemetry:** Prometheus /metrics exporter for dcc-mcp-core ([#331](https://github.com/loonghao/dcc-mcp-core/issues/331)) ([#367](https://github.com/loonghao/dcc-mcp-core/issues/367)) ([171b529](https://github.com/loonghao/dcc-mcp-core/commit/171b529065299d7c0a0459f21d109bcd68caddfa))
* **workflow:** full WorkflowExecutor — Tool/Remote/Foreach/Parallel/Approve/Branch ([#348](https://github.com/loonghao/dcc-mcp-core/issues/348)) ([#382](https://github.com/loonghao/dcc-mcp-core/issues/382)) ([8142ade](https://github.com/loonghao/dcc-mcp-core/commit/8142adeca991d7eaf29ce1dcfa1152fbd84e53e5))
* **workflow:** step-level retry, timeout, and idempotency policies ([#353](https://github.com/loonghao/dcc-mcp-core/issues/353)) ([#372](https://github.com/loonghao/dcc-mcp-core/issues/372)) ([a4fd10b](https://github.com/loonghao/dcc-mcp-core/commit/a4fd10becbe593b2c1619a6f8ca7d4afce6b4342))


### Bug Fixes

* **deps:** update rust crate rusqlite to 0.39 ([e90e1de](https://github.com/loonghao/dcc-mcp-core/commit/e90e1deb8da28ccd7fb205a8fc047e524b80cc17))
* **http,process:** honour main-thread affinity in async dispatch ([#332](https://github.com/loonghao/dcc-mcp-core/issues/332)) ([#378](https://github.com/loonghao/dcc-mcp-core/issues/378)) ([b372a57](https://github.com/loonghao/dcc-mcp-core/commit/b372a57d7d508700bdcc485acfc9235835314baf))
* **skills:** accept nested metadata.dcc-mcp.* form in SKILL.md loader ([53f4f4f](https://github.com/loonghao/dcc-mcp-core/commit/53f4f4fd9b1d4cfa0aa0e9c42d6d79d51e72fdca))
* **workflow:** use derive(Default) for BackoffKind to satisfy clippy ([#380](https://github.com/loonghao/dcc-mcp-core/issues/380)) ([5bf37dc](https://github.com/loonghao/dcc-mcp-core/commit/5bf37dc961641d57cba81e04acfd4ceeea7ee8c4))


### Documentation

* docs/api/http.md, docs/api/skills.md, AGENTS.md, CLAUDE.md. ([f73c52b](https://github.com/loonghao/dcc-mcp-core/commit/f73c52bbdf2417ee257410373760aa93b6375ae7))
* docs/guide/capabilities.md ([ace5328](https://github.com/loonghao/dcc-mcp-core/commit/ace5328c532e626780588d5db4b6c74003259694))
* document DCC main-thread affinity and long-running job patterns ([#315](https://github.com/loonghao/dcc-mcp-core/issues/315)) ([e8cc3cb](https://github.com/loonghao/dcc-mcp-core/commit/e8cc3cbffa148df5cb26b2ed14511776945b744e))
* document file logging, bare tool names, and missing HTTP config properties ([25720ef](https://github.com/loonghao/dcc-mcp-core/commit/25720ef60ea3da4e4393f5c2df6755b6b44dcaa6))
* new `docs/guide/gateway.md` + AGENTS.md pointer. ([5cdacf8](https://github.com/loonghao/dcc-mcp-core/commit/5cdacf822b187e40fbf4fd94b8a30bc787240e6a))
* production deployment guide with Docker, systemd, k8s, HA ([#330](https://github.com/loonghao/dcc-mcp-core/issues/330), [#327](https://github.com/loonghao/dcc-mcp-core/issues/327)) ([#339](https://github.com/loonghao/dcc-mcp-core/issues/339)) ([cf64cd2](https://github.com/loonghao/dcc-mcp-core/commit/cf64cd21130a7977dfef7fd4b4e9a46997179052))
* **skills:** promote sibling-file pattern from [#356](https://github.com/loonghao/dcc-mcp-core/issues/356) to a repo-wide design rule ([#361](https://github.com/loonghao/dcc-mcp-core/issues/361)) ([208258f](https://github.com/loonghao/dcc-mcp-core/commit/208258fd3bea90b5147e070ab6b30bddfb1c99b6))

## [0.14.2](https://github.com/loonghao/dcc-mcp-core/compare/v0.14.1...v0.14.2) (2026-04-21)


### Documentation

* update all documentation for v0.14 DccLink transport API ([#311](https://github.com/loonghao/dcc-mcp-core/issues/311)) ([50a8050](https://github.com/loonghao/dcc-mcp-core/commit/50a80500c749753c17423369f6f72f35040ea098))

## [0.14.1](https://github.com/loonghao/dcc-mcp-core/compare/v0.14.0...v0.14.1) (2026-04-20)


### Features

* **http/gateway:** bare tool names per instance ([#307](https://github.com/loonghao/dcc-mcp-core/issues/307)) ([#309](https://github.com/loonghao/dcc-mcp-core/issues/309)) ([dd091bf](https://github.com/loonghao/dcc-mcp-core/commit/dd091bf1493822e415f5c761799534b791d93f31))
* **logging:** rolling file logger for Rust + Python ([#308](https://github.com/loonghao/dcc-mcp-core/issues/308)) ([6efe208](https://github.com/loonghao/dcc-mcp-core/commit/6efe2082c41b3c35f4199f03f7e1d3f9b20c8923))

## [0.14.0](https://github.com/loonghao/dcc-mcp-core/compare/v0.13.6...v0.14.0) (2026-04-20)


### ⚠ BREAKING CHANGES

* **http,transport:** removes TransportManager, FramedChannel, FramedIo, IpcListener (Python class), ListenerHandle, RoutingStrategy, ConnectionPool, InstanceRouter, CircuitBreaker, MessageEnvelope, Request/Response/Notification/Ping/Pong/ShutdownMessage, connect_ipc, and the encode_request / encode_response / encode_notify / decode_envelope functions. Use IpcChannelAdapter, GracefulIpcChannelAdapter, SocketServerAdapter, DccLinkFrame, and FileRegistry/ServiceEntry instead.

### Bug Fixes

* **http,transport:** gateway lifecycle + remove legacy transport stack ([4549237](https://github.com/loonghao/dcc-mcp-core/commit/454923787a4325e92c92431e0e2c813f4fa035ed)), closes [#303](https://github.com/loonghao/dcc-mcp-core/issues/303) [#251](https://github.com/loonghao/dcc-mcp-core/issues/251)
* **tests:** use tmp_path for sandbox allow_paths tests ([69ca84b](https://github.com/loonghao/dcc-mcp-core/commit/69ca84ba078e9c85fc312babc167d25f1d0e5afd))

## [0.13.6](https://github.com/loonghao/dcc-mcp-core/compare/v0.13.5...v0.13.6) (2026-04-20)


### Features

* **process,transport:** MainThreadPump dispatcher + EventStream MCP bridge ([#283](https://github.com/loonghao/dcc-mcp-core/issues/283)) ([23eb553](https://github.com/loonghao/dcc-mcp-core/commit/23eb553f8caf61008837eba533e3c00e5ee1872a))
* **transport:** add criterion benchmarks for IPC round-trip performance ([d186faf](https://github.com/loonghao/dcc-mcp-core/commit/d186faf5a3093f189d9957b3303f50c5ea224f25))
* **transport:** add fault-injection tests for IPC and TCP transport ([#296](https://github.com/loonghao/dcc-mcp-core/issues/296)) ([c4adb2e](https://github.com/loonghao/dcc-mcp-core/commit/c4adb2e62bbef338a6c57577458e94d70753ec61)), closes [#289](https://github.com/loonghao/dcc-mcp-core/issues/289)
* **transport:** add Python bindings for DccLink adapters ([de2eed7](https://github.com/loonghao/dcc-mcp-core/commit/de2eed7e0086f267e2d11d672265098b664b0731)), closes [#287](https://github.com/loonghao/dcc-mcp-core/issues/287)
* **transport:** add reentrancy-safe dispatch to GracefulIpcChannelAdapter ([f651b1a](https://github.com/loonghao/dcc-mcp-core/commit/f651b1a79ccc67b0ff6c13fbb4a81c493de473bd)), closes [#285](https://github.com/loonghao/dcc-mcp-core/issues/285)


### Bug Fixes

* **shm:** shorten segment names for macOS POSIX shm compatibility ([#298](https://github.com/loonghao/dcc-mcp-core/issues/298)) ([791f8f8](https://github.com/loonghao/dcc-mcp-core/commit/791f8f8385e0f5b920c9e92e197e15295adf1613))
* **shm:** use short_id() for all segment names to fix macOS CI ([d20283a](https://github.com/loonghao/dcc-mcp-core/commit/d20283a038ae692e2fc15153cab97f91ab7d0f5c)), closes [#294](https://github.com/loonghao/dcc-mcp-core/issues/294) [#295](https://github.com/loonghao/dcc-mcp-core/issues/295)
* **tests:** add missing uuid import to transport manager tests ([#300](https://github.com/loonghao/dcc-mcp-core/issues/300)) ([b2bcbe3](https://github.com/loonghao/dcc-mcp-core/commit/b2bcbe3d518543c17bdbca2c6d96cde97bbb1442))
* **tests:** update Python tests for short ID format ([f06467c](https://github.com/loonghao/dcc-mcp-core/commit/f06467c33e294865de375b8d9f68ff79afb009c9))


### Code Refactoring

* **shm:** migrate from memmap2 to ipckit SharedMemory with TTL support ([#297](https://github.com/loonghao/dcc-mcp-core/issues/297)) ([5e0d626](https://github.com/loonghao/dcc-mcp-core/commit/5e0d62667012470aa8cba7cdbce2065dbc3f8f79))


### Documentation

* enhance AI-agent documentation with progressive disclosure and tool priority guide ([#301](https://github.com/loonghao/dcc-mcp-core/issues/301)) ([7516f04](https://github.com/loonghao/dcc-mcp-core/commit/7516f045bbe1524dfe343864b54e99800f2f78cd))
* fix outdated references and add missing guide pages ([#302](https://github.com/loonghao/dcc-mcp-core/issues/302)) ([c642195](https://github.com/loonghao/dcc-mcp-core/commit/c6421957c0b174c9889415a99763fd3acb5219ba))

## [0.13.5](https://github.com/loonghao/dcc-mcp-core/compare/v0.13.4...v0.13.5) (2026-04-19)


### Features

* **transport:** add DCC-Link ipckit channel and server adapters ([8a29851](https://github.com/loonghao/dcc-mcp-core/commit/8a298514e6855a16049da66e68e28b1cb1d8e880))
* **transport:** route local ipc through ipckit async sockets ([7d7daae](https://github.com/loonghao/dcc-mcp-core/commit/7d7daae7eae9cf9c0bdb3fe6c7089b3b1e62b387))


### Bug Fixes

* **http,transport:** suppress unused variable warning and clean stale unix sockets ([aeb506e](https://github.com/loonghao/dcc-mcp-core/commit/aeb506eda728f69fce25b48a477327e323ae4856))


### Documentation

* refresh stale terminology for v0.13.4 codebase ([7325bac](https://github.com/loonghao/dcc-mcp-core/commit/7325bacb2d5ade458f8ed2e9f6e063fa6a9c7969))

## [0.13.4](https://github.com/loonghao/dcc-mcp-core/compare/v0.13.3...v0.13.4) (2026-04-19)


### Features

* **http:** add 2025-06-18 elicitation create flow ([fd0bd6e](https://github.com/loonghao/dcc-mcp-core/commit/fd0bd6e1cd807c6ab8dadd86a75fcb96132211a6))
* **http:** add roots cache and list_roots meta tool ([#272](https://github.com/loonghao/dcc-mcp-core/issues/272)) ([e952a1d](https://github.com/loonghao/dcc-mcp-core/commit/e952a1db72711ad0a47d18b67834c5e62969bc0e))
* **http:** implement logging/setLevel and notifications/message streaming ([#271](https://github.com/loonghao/dcc-mcp-core/issues/271)) ([a05f47d](https://github.com/loonghao/dcc-mcp-core/commit/a05f47d0505625f12d6f04e7fbf7aa4adda7bf64))
* **process:** add thread-affinity dispatcher primitives ([#273](https://github.com/loonghao/dcc-mcp-core/issues/273)) ([be6e47a](https://github.com/loonghao/dcc-mcp-core/commit/be6e47ab21804fd1f5d276e99ee237f68ef12b3c))


### Bug Fixes

* **process:** align PyStandaloneDispatcher with actual dispatcher API ([11cfd5b](https://github.com/loonghao/dcc-mcp-core/commit/11cfd5bb40b5381d7a3b733ca493b2519f8f740c))


### Documentation

* enhance AI agent documentation (run [#15](https://github.com/loonghao/dcc-mcp-core/issues/15)) ([#268](https://github.com/loonghao/dcc-mcp-core/issues/268)) ([867de50](https://github.com/loonghao/dcc-mcp-core/commit/867de501df1bccaf16c2d14164fa2406b1394e16))

## [0.13.3](https://github.com/loonghao/dcc-mcp-core/compare/v0.13.2...v0.13.3) (2026-04-18)


### Features

* **adapters:** add JavaScript and TypeScript to ScriptLanguage enum ([acc72a2](https://github.com/loonghao/dcc-mcp-core/commit/acc72a2d25d17e148e80dc222c24776a1d09b013))
* **http/gateway:** proactive skill.name tool namespacing ([#238](https://github.com/loonghao/dcc-mcp-core/issues/238)) ([9caba47](https://github.com/loonghao/dcc-mcp-core/commit/9caba47a9aee8696be28a7509bfe144fa23859f2))
* **http:** drop annotations on __skill__/__group__ stubs in tools/list ([fe629f9](https://github.com/loonghao/dcc-mcp-core/commit/fe629f91461bad7dbdc8ff6f3115dec931eab1f1)), closes [#235](https://github.com/loonghao/dcc-mcp-core/issues/235)
* **http:** negotiate MCP protocol version (2025-06-18 + 2025-03-26) ([94c9638](https://github.com/loonghao/dcc-mcp-core/commit/94c96382581c8e04cc6fcd40f77b9c0cab9414ac)), closes [#239](https://github.com/loonghao/dcc-mcp-core/issues/239)
* **http:** opt-in lazy-actions fast-path ([#254](https://github.com/loonghao/dcc-mcp-core/issues/254)) ([b1e7754](https://github.com/loonghao/dcc-mcp-core/commit/b1e77544b0cb239451f694342931282fc107d1c4))
* **http:** progress notifications and cooperative cancellation ([#240](https://github.com/loonghao/dcc-mcp-core/issues/240), [#241](https://github.com/loonghao/dcc-mcp-core/issues/241)) ([f260754](https://github.com/loonghao/dcc-mcp-core/commit/f2607540cb47a8e1f2f365043c07a86ecff514b2))
* **http:** ResourceLink content for DCC artifacts ([#243](https://github.com/loonghao/dcc-mcp-core/issues/243)) ([5168336](https://github.com/loonghao/dcc-mcp-core/commit/5168336ef5c53fc03cf69c37273d7a92415740ab))
* **http:** structuredContent + outputSchema on MCP 2025-06-18 ([#242](https://github.com/loonghao/dcc-mcp-core/issues/242)) ([e17629a](https://github.com/loonghao/dcc-mcp-core/commit/e17629aa47e27c8688c2631c3c8f3032926d23ea))
* **http:** surface search-hint in skill stubs and apply error envelope ([e4af853](https://github.com/loonghao/dcc-mcp-core/commit/e4af853f4718ede027641c8d3bf16d153df35646))
* **http:** tools/list pagination + delta notification ([#234](https://github.com/loonghao/dcc-mcp-core/issues/234)) ([78879fb](https://github.com/loonghao/dcc-mcp-core/commit/78879fb1bfedfff244f0ef4d009d00b444ea7929))
* **naming:** add SEP-986 tool-name and action-id validators ([3a60242](https://github.com/loonghao/dcc-mcp-core/commit/3a60242e30d5ecce40e9c7cf877c242e5fd518ef))
* **protocols:** add structured error envelope for tools/call failures ([314a37a](https://github.com/loonghao/dcc-mcp-core/commit/314a37abad28f30884396db5b4f2ca5acaed0025)), closes [#237](https://github.com/loonghao/dcc-mcp-core/issues/237)


### Bug Fixes

* **http/gateway:** exclude __gateway__ sentinel from DCC instance listings ([ecf8712](https://github.com/loonghao/dcc-mcp-core/commit/ecf8712d22449a98c25b69c1bdc2a4f6fade64c7))
* **http/gateway:** replace `/` tool-name separator with `.` (SEP-986) ([43ef97b](https://github.com/loonghao/dcc-mcp-core/commit/43ef97b1efaf90d10e44eb60b6cf611755254812)), closes [#261](https://github.com/loonghao/dcc-mcp-core/issues/261)
* **http/gateway:** scope version self-yield to sentinel and heartbeat it ([b120e9c](https://github.com/loonghao/dcc-mcp-core/commit/b120e9cc36b03fdcc3a20692c5693b0ec810ee7a))
* **skills:** fail loud when DCC host Python is unset ([#231](https://github.com/loonghao/dcc-mcp-core/issues/231)) ([09285ea](https://github.com/loonghao/dcc-mcp-core/commit/09285ead1367725c043a6f9423e68df4ecf7334b))
* **transport:** reap ghost registry rows and preserve gateway sentinel ([f10bf30](https://github.com/loonghao/dcc-mcp-core/commit/f10bf306eb2f52e6d981016339a87388da6fee30))


### Documentation

* add next-tools, agentskills.io fields, security & commit guidelines ([#233](https://github.com/loonghao/dcc-mcp-core/issues/233)) ([4102c86](https://github.com/loonghao/dcc-mcp-core/commit/4102c86403895e73ab82d9c2311e96920a94b3db))
* cross-reference integration guide from CLAUDE.md and AGENTS.md ([bd8b1e2](https://github.com/loonghao/dcc-mcp-core/commit/bd8b1e2c20d3094ffaa2370b35f19fe51e0fc425))
* enhance AI agent guidance and fix documentation inconsistencies ([#225](https://github.com/loonghao/dcc-mcp-core/issues/225)) ([b274dd3](https://github.com/loonghao/dcc-mcp-core/commit/b274dd34edb4aa7c216410b860ef23668fc8c4ec))
* **skills:** add DCC integration architecture guide ([d49c6a1](https://github.com/loonghao/dcc-mcp-core/commit/d49c6a199ac9b3a0346a49e3b23043300520dc0f))

## [0.13.2](https://github.com/loonghao/dcc-mcp-core/compare/v0.13.1...v0.13.2) (2026-04-17)


### Features

* window-target capture, instance-bound diagnostics, and tool groups ([#215](https://github.com/loonghao/dcc-mcp-core/issues/215)) ([89079fb](https://github.com/loonghao/dcc-mcp-core/commit/89079fb49a259c484187053cfceba81e7338b812))


### Documentation

* enhance AI agent guidance for v0.13.x with SkillScope, MCP best practices, DccServerBase ([#216](https://github.com/loonghao/dcc-mcp-core/issues/216)) ([13d3f34](https://github.com/loonghao/dcc-mcp-core/commit/13d3f3415433acd5131be408d79d49e54bce3ce9))
* fix action→tool terminology, add DccGatewayElection API, sync ZH capture docs ([#218](https://github.com/loonghao/dcc-mcp-core/issues/218)) ([2bd655d](https://github.com/loonghao/dcc-mcp-core/commit/2bd655d3d8b4fa4502e021e4ae75c5bad70a49ea))

## [0.13.1](https://github.com/loonghao/dcc-mcp-core/compare/v0.13.0...v0.13.1) (2026-04-17)


### Bug Fixes

* align http bindings and refresh adapter docs ([7ab2a43](https://github.com/loonghao/dcc-mcp-core/commit/7ab2a43482e44b24e756b1c0950eec1458a0e7ca))
* **gateway:** aggregate tools from all backends into unified MCP facade ([0ed10b7](https://github.com/loonghao/dcc-mcp-core/commit/0ed10b751f859622997cc0ea3d51510bc36abf11))
* restore _core compatibility aliases ([32b56a1](https://github.com/loonghao/dcc-mcp-core/commit/32b56a1ce3dc75c954b903c9bfb25027481d4799))
* satisfy rust clippy on latest stable ([d444ddf](https://github.com/loonghao/dcc-mcp-core/commit/d444ddfa2cde63f91eebb02b27873d3a672e57ff))
* **test:** update test_entry_to_dict_keys for new ServiceEntry fields ([858fb6b](https://github.com/loonghao/dcc-mcp-core/commit/858fb6b3e7c0a62a0acf91890399505cfb397249))


### Code Refactoring

* auto-derive server_version from package, promote deferred imports to top-level ([3c782cc](https://github.com/loonghao/dcc-mcp-core/commit/3c782cccfd1a59e779b4bd36f05d41201bd4f6c2))
* clean up skill tool terminology ([76ab53e](https://github.com/loonghao/dcc-mcp-core/commit/76ab53e4da87021d0454d949cb3a9b5251de138f))
* code quality, stale API fixes, AGENTS.md as navigation map ([6d1a46d](https://github.com/loonghao/dcc-mcp-core/commit/6d1a46d0deb302708778351e0ba41f96275de797))
* remove legacy action aliases ([ac2f2c6](https://github.com/loonghao/dcc-mcp-core/commit/ac2f2c61fb80db5d056c1f867b864cdecbb7871f))
* rename action APIs to tool APIs ([a71c0d9](https://github.com/loonghao/dcc-mcp-core/commit/a71c0d9d28aa861b2bbca4352e4c3cf425958a2c))

## [0.13.0](https://github.com/loonghao/dcc-mcp-core/compare/v0.12.29...v0.13.0) (2026-04-15)


### ⚠ BREAKING CHANGES

* Complete rewrite from Python+Pydantic to Rust+PyO3+maturin.

### Features

* add dcc-mcp-http crate — MCP Streamable HTTP server (2025-03-26 spec) ([#103](https://github.com/loonghao/dcc-mcp-core/issues/103)) ([6cd7887](https://github.com/loonghao/dcc-mcp-core/commit/6cd788785b535616256ae4b115e072ab4b9b74b6))
* add dcc-mcp-transport crate with async transport layer ([6c77e69](https://github.com/loonghao/dcc-mcp-core/commit/6c77e697f81d300367853f5f6f821e5b37d9aa85))
* Add foundational components and documentation for dcc-mcp-core ([86a1754](https://github.com/loonghao/dcc-mcp-core/commit/86a1754fc3685c7f1c735e58d7506b7a1611788c))
* Add function adapters for Action classes ([6b62c87](https://github.com/loonghao/dcc-mcp-core/commit/6b62c87dfed6174e79b0afe7caf9f927cf4ff19b))
* Add Pydantic extensions and update related modules ([4eb4f80](https://github.com/loonghao/dcc-mcp-core/commit/4eb4f80b646ddd9a0050590be64bfcd37d427591))
* add Python 3.7 support with separate non-abi3 wheel builds ([82208a1](https://github.com/loonghao/dcc-mcp-core/commit/82208a149cb579fab8ec835d7ee32e54c3c8c508))
* add Skills system for zero-code script registration as MCP tools ([cab3c28](https://github.com/loonghao/dcc-mcp-core/commit/cab3c28d111e6fa1d56bde827febc0ebd64769a2))
* add transport Python types, fix docs, drop py3.8 CI ([#69](https://github.com/loonghao/dcc-mcp-core/issues/69)) ([89c70a7](https://github.com/loonghao/dcc-mcp-core/commit/89c70a7c95981d61ea0c4017b6f1672a16efe05d))
* Add various test plugins and utilities for plugin management system ([b3ebe68](https://github.com/loonghao/dcc-mcp-core/commit/b3ebe6876b9cba33673aab51c0eaba6c7514d184))
* **bridge:** WebSocket JSON-RPC 2.0 protocol, DccBridge Python API, and standalone server ([#145](https://github.com/loonghao/dcc-mcp-core/issues/145) [#146](https://github.com/loonghao/dcc-mcp-core/issues/146) [#147](https://github.com/loonghao/dcc-mcp-core/issues/147)) ([b604c94](https://github.com/loonghao/dcc-mcp-core/commit/b604c945274c88cf78ebd8d560d7eca79bf8484c))
* Complete issues [#180](https://github.com/loonghao/dcc-mcp-core/issues/180) and [#179](https://github.com/loonghao/dcc-mcp-core/issues/179) - Gateway improvements ([#183](https://github.com/loonghao/dcc-mcp-core/issues/183)) ([eb739a1](https://github.com/loonghao/dcc-mcp-core/commit/eb739a117135f401c0adda3fc2d78ccc0173485f))
* **core:** add ActionChain for native multi-step operation orchestration ([#142](https://github.com/loonghao/dcc-mcp-core/issues/142)) ([bd01937](https://github.com/loonghao/dcc-mcp-core/commit/bd01937e0202d9446bff89e104bc7d67c18921fc))
* DCC_MCP_{APP}_SKILL_PATHS env var + create_skill_manager factory ([#119](https://github.com/loonghao/dcc-mcp-core/issues/119)) ([8a15a1e](https://github.com/loonghao/dcc-mcp-core/commit/8a15a1effcc4c4e1a5377c26ea5814e2c0189317))
* **dcc-mcp-maya:** register diagnostic IPC actions for dcc-diagnostics skill ([#141](https://github.com/loonghao/dcc-mcp-core/issues/141)) ([8f0d909](https://github.com/loonghao/dcc-mcp-core/commit/8f0d909f85bd72e1cf24ca49ee3af5be0b69dbc2))
* Enhance action management and DCC support ([f019c20](https://github.com/loonghao/dcc-mcp-core/commit/f019c20ebb4bb98ef4f0cd9351e6a11e5df9c99a))
* Enhance action registration and classification ([de765a8](https://github.com/loonghao/dcc-mcp-core/commit/de765a8f79c8662fb675bfa522a0feebaf01ab24))
* Enhance ActionRegistry with DCC-specific features ([5375337](https://github.com/loonghao/dcc-mcp-core/commit/53753376e4b028d76603a9b018a8258261d33f22))
* **examples:** add dcc-diagnostics and workflow skill examples ([67b5b89](https://github.com/loonghao/dcc-mcp-core/commit/67b5b894150a056c59b5c4331cbd2c0c2d07f0eb))
* expose BridgeRegistry Python API (BridgeContext, BridgeRegistry, register_bridge) ([a8c7ec1](https://github.com/loonghao/dcc-mcp-core/commit/a8c7ec11efdede98899b86ecc9da58ba04711c6b))
* **gateway:** add MCP Resources API and SSE push for dynamic instance discovery ([71b9928](https://github.com/loonghao/dcc-mcp-core/commit/71b99281fef82e1bd0d01df71110bffd1b348ffe))
* implement skills system with metadata dir, depends, examples and e2e tests ([5ee9970](https://github.com/loonghao/dcc-mcp-core/commit/5ee997033bd90740e13ee588a96b6303f47634a9))
* Improve imports and module interface in dcc_mcp_core ([d62792c](https://github.com/loonghao/dcc-mcp-core/commit/d62792ccdfbfea06e6c3ed49dd4254a8e2c7dfdb))
* Improve imports and module interface in dcc_mcp_core ([b2605a9](https://github.com/loonghao/dcc-mcp-core/commit/b2605a929506d1c7b9b70adf61b8151139a8a61d))
* **models:** add Rust-backed serialization for ActionResultModel ([63385f1](https://github.com/loonghao/dcc-mcp-core/commit/63385f1d22cb2e13dc8c7edc1159ebb250fbcd83))
* **models:** align SkillMetadata with Anthropic Skills + ClawHub standards ([#114](https://github.com/loonghao/dcc-mcp-core/issues/114)) ([02805d8](https://github.com/loonghao/dcc-mcp-core/commit/02805d8add9b4d626cda4c1310d36f09c0a08357))
* **packaging:** bundle general-purpose skills inside the wheel ([4f2e8f5](https://github.com/loonghao/dcc-mcp-core/commit/4f2e8f5e64ede8c32853497c7ba8514579709441))
* **protocols:** add 4 cross-DCC protocol traits + complete Python bindings ([d683efc](https://github.com/loonghao/dcc-mcp-core/commit/d683efc20828dee9007d6f17b697c662af541a09))
* **protocols:** add BridgeKind + bridge fields to DccCapabilities for non-Python DCCs ([b51ca78](https://github.com/loonghao/dcc-mcp-core/commit/b51ca784bffaa9d0db1f341b0d95b211f49a49a6))
* **python:** add DCC adapter base abstractions (DccServerBase, DccSkillHotReloader, DccGatewayElection, factory) ([#187](https://github.com/loonghao/dcc-mcp-core/issues/187)) ([3da5cf5](https://github.com/loonghao/dcc-mcp-core/commit/3da5cf58ba22eb36ac09f612770d8e6bf7712f92))
* replace pre-commit with vx prek and add justfile ([fd56ac9](https://github.com/loonghao/dcc-mcp-core/commit/fd56ac998d5d117bb204f1302465bc72bd27b63f))
* Restructure imports, remove unused code, and update templates ([64f3f3e](https://github.com/loonghao/dcc-mcp-core/commit/64f3f3e6db7c0bd76cf13e324568f097608b5c46))
* rewrite core in Rust with workspace crates architecture ([3308ee1](https://github.com/loonghao/dcc-mcp-core/commit/3308ee1d7a465cca82d966786ab9ed936dc5ba33))
* RTK-inspired token optimization (-80% consumption) ([#181](https://github.com/loonghao/dcc-mcp-core/issues/181)) ([87f1f1c](https://github.com/loonghao/dcc-mcp-core/commit/87f1f1c4e01f6ecb5ef2f64562c0b770506c1fab))
* **server_base:** add filter_existing param to collect_skill_search_paths ([e6b488b](https://github.com/loonghao/dcc-mcp-core/commit/e6b488b914824b8a2003772997c6eee5bc4f7822)), closes [#197](https://github.com/loonghao/dcc-mcp-core/issues/197)
* **server:** integrated auto-gateway — first-wins port competition, zero extra processes ([#164](https://github.com/loonghao/dcc-mcp-core/issues/164)) ([058e3dd](https://github.com/loonghao/dcc-mcp-core/commit/058e3dd65d2bfda897c7b4fdadf591799e9ebe61))
* **server:** sidecar process management — PID file, WS heartbeat, reconnect timeout, session TTL ([b019191](https://github.com/loonghao/dcc-mcp-core/commit/b0191916a8d06bb06592849b4873766a3b18413c))
* **skill:** add pure-Python skill script helpers + squash auto-improve adapters refactor ([4d342fc](https://github.com/loonghao/dcc-mcp-core/commit/4d342fce23d4bb83b5db84b82869b95506c26205))
* **skills,http:** add explicit deferred tool hints ([38ed73d](https://github.com/loonghao/dcc-mcp-core/commit/38ed73d1119c71c6787afc1c1a70c0fd0a2d6572))
* **skills,http:** on-demand skill discovery with search_skills and lightweight stubs ([#136](https://github.com/loonghao/dcc-mcp-core/issues/136)) ([01c6165](https://github.com/loonghao/dcc-mcp-core/commit/01c6165a8cd1569d9125aa19f8205aa6f7969097))
* **skills:** add SkillCatalog with progressive skill loading and core discovery tools ([#111](https://github.com/loonghao/dcc-mcp-core/issues/111)) ([a708379](https://github.com/loonghao/dcc-mcp-core/commit/a7083794da0054845beb4b87fc23cb37e5b048aa))
* **skills:** on-demand skill discovery meta-tools and progressive loading ([#143](https://github.com/loonghao/dcc-mcp-core/issues/143) [#148](https://github.com/loonghao/dcc-mcp-core/issues/148) [#149](https://github.com/loonghao/dcc-mcp-core/issues/149) [#150](https://github.com/loonghao/dcc-mcp-core/issues/150)) ([dc3c9b4](https://github.com/loonghao/dcc-mcp-core/commit/dc3c9b443852a00182a1fde2746efe605fd160e1))
* **skills:** Skills-First architecture — tools/call executes skill scripts via ActionDispatcher ([#113](https://github.com/loonghao/dcc-mcp-core/issues/113)) ([ae0b12d](https://github.com/loonghao/dcc-mcp-core/commit/ae0b12de9e378994eadf4d62018bab0cce2f4ba8))
* squash auto-improve branch + bump version to 0.12.6 ([9d7e37f](https://github.com/loonghao/dcc-mcp-core/commit/9d7e37fd15808186c855eb3d21d1f39d7a60fd1c))
* squash auto-improve features and fix CI PyPI Trusted Publishing ([#75](https://github.com/loonghao/dcc-mcp-core/issues/75)) ([06b8eee](https://github.com/loonghao/dcc-mcp-core/commit/06b8eee23d3c722364cc942a9e8afd6bb69342d3))
* **transport,gateway:** multi-document support and agent disambiguation ([67bc624](https://github.com/loonghao/dcc-mcp-core/commit/67bc62472333dca67bd2f8b1dda18f4293586aee))
* **transport:** add bind_and_register + find_best_service for zero-config service discovery ([720b6eb](https://github.com/loonghao/dcc-mcp-core/commit/720b6eb880e974ffa8e5b5d2e42db35542eb0f9e))
* **transport:** round-robin multi-instance load balancing + rank_services API ([55e4450](https://github.com/loonghao/dcc-mcp-core/commit/55e4450a28cba5c9d2465928665ee30a4101de6a))
* version-aware gateway election, SkillPolicy/Deps/Scope, MCP cancellation ([b136571](https://github.com/loonghao/dcc-mcp-core/commit/b13657180368b9ba05bdf635002756b01340dc19))


### Bug Fixes

* add __iter__ and to_json() to ActionResultModel for JSON ergonomics ([147c731](https://github.com/loonghao/dcc-mcp-core/commit/147c731e03a912e075ae37e7e91972164276f91c))
* add cross-platform shell support to justfile ([8cc8de1](https://github.com/loonghao/dcc-mcp-core/commit/8cc8de1760aea8a8a28349a913dd334beec35772))
* add Python 3.7 compatibility for importlib.metadata ([db342ff](https://github.com/loonghao/dcc-mcp-core/commit/db342ffa3a14a5fc87d79df798b02357ac099cc6))
* add special handling for Python 3.7 in GitHub Actions workflow ([3cd04f6](https://github.com/loonghao/dcc-mcp-core/commit/3cd04f6ba20a762b9b353cd78eebd5a700a557cf))
* add update_documents to ServiceDiscovery trait, ServiceRegistry and TransportManager ([519d762](https://github.com/loonghao/dcc-mcp-core/commit/519d762d4effe5b7557a6bf1c2d6d965cb12a722))
* **ci:** add python/dcc_mcp_core/__init__.py for maturin python-source ([859dbb7](https://github.com/loonghao/dcc-mcp-core/commit/859dbb798088b39c8ed31faf85551529777e46cc))
* **ci:** add vx install dir to PATH after setup ([9cec3b7](https://github.com/loonghao/dcc-mcp-core/commit/9cec3b7f2f33bc8d610a3855f6afcbc9cbdf1b38))
* **ci:** fix Python 3.7 runner and update actions versions + add tests ([#90](https://github.com/loonghao/dcc-mcp-core/issues/90)) ([8b6157a](https://github.com/loonghao/dcc-mcp-core/commit/8b6157a97685e1fc8dda4ca604bf7527334c283c))
* **ci:** remove duplicate Cache Cargo step in dcc-integration.yml ([5e7d4f8](https://github.com/loonghao/dcc-mcp-core/commit/5e7d4f8a87592e0944425d2c1a731b06460f3d64))
* **ci:** remove duplicate tag-triggered publish in release.yml ([eeb78b4](https://github.com/loonghao/dcc-mcp-core/commit/eeb78b466935f170d69ccb2770b765add87f4428))
* **ci:** remove stale gateway entry from Cargo.toml; fix remaining noqa RUF100 + E711/E712/SIM118 ([a5b3ef9](https://github.com/loonghao/dcc-mcp-core/commit/a5b3ef98ec4cd5a3aae0b2376398675f6e8fea16))
* **ci:** remove stale noqa directives; expose session_ttl_secs in Python binding ([313623e](https://github.com/loonghao/dcc-mcp-core/commit/313623e36f252ca37477d334af3e503839ade1f6))
* **ci:** update dcc-integration.yml to use split test files ([cbedaef](https://github.com/loonghao/dcc-mcp-core/commit/cbedaef9e4114c3f58680e651d5a2158aa5ac475))
* **ci:** use 'just install' (build+pip) instead of 'maturin develop' ([45ea35d](https://github.com/loonghao/dcc-mcp-core/commit/45ea35d8a28ce0274bb03943d73e8a1ec08fa6e7))
* **ci:** use 'vx just' instead of installing just to PATH ([ded7a24](https://github.com/loonghao/dcc-mcp-core/commit/ded7a24b0c23b5f1462f9008d8c1a8eec3e425db))
* **ci:** use ubuntu-22.04 for Python 3.7 and replace setup-just with vx ([c8eda5b](https://github.com/loonghao/dcc-mcp-core/commit/c8eda5b6076d623709a27ed8378c2ed899786422))
* dead link in zh getting-started and release workflow skip issue ([8d709f6](https://github.com/loonghao/dcc-mcp-core/commit/8d709f673b4e3518bfb97f5064cc072cce8fbd84))
* **deps:** update dependency platformdirs to v4 ([59f65da](https://github.com/loonghao/dcc-mcp-core/commit/59f65da4818deb09ea4d6f85488a7963fe1418ec))
* **deps:** update rust dependencies ([a260381](https://github.com/loonghao/dcc-mcp-core/commit/a26038120bb49502f21dbae8d3089990200f3deb))
* drop the write guard before calling flush_to_file(). ([6addfff](https://github.com/loonghao/dcc-mcp-core/commit/6addffffaff49fb8e1bfd1c74f3da0d066cf022a))
* **http,skills:** resolve 5 real performance and correctness issues ([f825b3b](https://github.com/loonghao/dcc-mcp-core/commit/f825b3b88c7aa18a4d5980afeae12f0897b5ac0a))
* improve GitHub Actions workflows for Windows compatibility ([7220901](https://github.com/loonghao/dcc-mcp-core/commit/722090165c89829c24d98d20bcb37ec9ae015a86))
* **process:** fix PyProcessWatcher.start() tokio runtime context bug and add 20 tests for lifecycle API [iteration-done] ([96cc8df](https://github.com/loonghao/dcc-mcp-core/commit/96cc8df98afbe9775c1c6c486100ef0db977ed1d))
* **process:** replace eprintln with tracing::warn in launcher tests ([a1161a2](https://github.com/loonghao/dcc-mcp-core/commit/a1161a2b2f3da6830b182d6f3cd2929c5948269a))
* **protocols,tests:** restore DccCapabilities repr + fix IpcListener platform test ([1596689](https://github.com/loonghao/dcc-mcp-core/commit/159668996551e6c952abfc91c1591ea95d3c65c7))
* **protocols:** add ..Default::default() to DccCapabilities struct literals ([913435f](https://github.com/loonghao/dcc-mcp-core/commit/913435f4eec1da5c6c4aa8e2b091daf5acd081e0))
* remove component from release-please config to use v0.x.x tag format ([3bb0696](https://github.com/loonghao/dcc-mcp-core/commit/3bb06964eb3d73ac8e17605e7fa2fc1d6c9d063d))
* resolve all PyO3 0.23 python-bindings compilation errors ([7180c4e](https://github.com/loonghao/dcc-mcp-core/commit/7180c4e41eb0d367a4d71ef1a394fe9e6a07fd9f))
* resolve CI clippy errors and unify dev toolchain ([0300b0b](https://github.com/loonghao/dcc-mcp-core/commit/0300b0ba68d18b98f11393450bd3e692bddacf6c))
* resolve isort issues and migrate CI to vx ([31ed2a9](https://github.com/loonghao/dcc-mcp-core/commit/31ed2a9669f40b1b490cc8875f38c32e3c09ba52))
* resolve lint errors in test files (isort, ruff format, D106/F841) ([d703c4a](https://github.com/loonghao/dcc-mcp-core/commit/d703c4af92587b90c8165ed56d6e57ee714b8502))
* resolve release-please 'package.version is not tagged' error ([b433c71](https://github.com/loonghao/dcc-mcp-core/commit/b433c71db40c162d5f0694981012bdb9bb95410b))
* **restore:** restore test_adapters_python.py lost after squash — 67 tests for DCC adapter Python bindings ([7b40582](https://github.com/loonghao/dcc-mcp-core/commit/7b40582968e290297e4189a898cc59feac560f00))
* **server_base:** pass port via McpHttpConfig constructor (read-only attribute) ([75ac61c](https://github.com/loonghao/dcc-mcp-core/commit/75ac61c14e74ea052fe79adf436f57f7b8a8a402))
* **server_base:** use discover() API, set dcc_type, read DCC_MCP_REGISTRY_DIR ([#191](https://github.com/loonghao/dcc-mcp-core/issues/191)) ([bd5f0c2](https://github.com/loonghao/dcc-mcp-core/commit/bd5f0c2709335a8ec389209ee33cd805395730ca))
* **skills,models:** fix 3 reported bugs in parse_skill_md, SkillScanner, ActionResultModel ([63ebe7d](https://github.com/loonghao/dcc-mcp-core/commit/63ebe7daebca7877e8728568103d329a0e509037))
* **skills:** fix skill discovery, execution param passing, and script compatibility ([#159](https://github.com/loonghao/dcc-mcp-core/issues/159)) ([7f644da](https://github.com/loonghao/dcc-mcp-core/commit/7f644da01d6a9068e3e542da6dd271e778e1e808))
* **skills:** resolve relative script paths against skill root + configurable Python interpreter ([10224bf](https://github.com/loonghao/dcc-mcp-core/commit/10224bfeaff24c7d2a044de11db89d0852301254))
* **test:** apply ruff auto-fix ([638d1c0](https://github.com/loonghao/dcc-mcp-core/commit/638d1c007bd3df32b5b48731987edc091d511add))
* **tests:** correct 7 failing tests across 3 test files ([af9dae1](https://github.com/loonghao/dcc-mcp-core/commit/af9dae1f77f3c951eae8615e7af394480572b341))
* **tests:** fix platform-specific assertions causing Linux/macOS CI failures ([db2aea2](https://github.com/loonghao/dcc-mcp-core/commit/db2aea2aaaf531ced7b14a68afa0eaf136153a0a))
* **tests:** fix platform-specific assertions on Linux/macOS ([31c9f24](https://github.com/loonghao/dcc-mcp-core/commit/31c9f245327e42453a78fe6036e9b22d396c0ffe))
* **tests:** update axum-test usage for v20 API — TestServer::new() no longer returns Result ([#166](https://github.com/loonghao/dcc-mcp-core/issues/166)) ([892bb57](https://github.com/loonghao/dcc-mcp-core/commit/892bb574216c5b5d2be3f2276f95377b4ca5db4a))
* **tests:** use parent tmpdir in sandbox path test (cross-platform) ([7c8df02](https://github.com/loonghao/dcc-mcp-core/commit/7c8df0240f8d46d9b708e6afb65a41306fa8ec55))
* **tests:** use Path.resolve() for sandbox path test (macOS /tmp symlink) ([277bcdb](https://github.com/loonghao/dcc-mcp-core/commit/277bcdb1912cb387a9edac9cd8845a8faf59301d))
* **tests:** use real tmpdir for is_path_allowed cross-platform test ([3aa28a8](https://github.com/loonghao/dcc-mcp-core/commit/3aa28a84efae19f2af84f3916050ef3b68f734bf))
* **transport:** resolve DashMap deadlock in FileRegistry heartbeat and update_status ([6addfff](https://github.com/loonghao/dcc-mcp-core/commit/6addffffaff49fb8e1bfd1c74f3da0d066cf022a))
* update GitHub Actions workflows for better Python version compatibility ([0e4b2bc](https://github.com/loonghao/dcc-mcp-core/commit/0e4b2bca67e4c9b18690ead283e05d13fb0d8ee7))
* update GitHub Actions workflows to regenerate poetry.lock before install ([752206b](https://github.com/loonghao/dcc-mcp-core/commit/752206b98daf86d455cdcc33374110e81dc301b6))
* update Mermaid diagrams for better GitHub compatibility and visibility ([fc43474](https://github.com/loonghao/dcc-mcp-core/commit/fc43474a2b3c8fea4e44841788a70b0f741d5c77))
* use derive(Default) for ServiceStatus enum ([3b265f6](https://github.com/loonghao/dcc-mcp-core/commit/3b265f6a6c8e24d813b7ded1962b2403bf33bce1))


### Code Refactoring

* consolidate cleanup, docs, tests, and CI improvements ([28d7391](https://github.com/loonghao/dcc-mcp-core/commit/28d73912b0dcd9233b2b0eb6f076702321c0fb5d))
* **dcc_mcp_core:** Replace plugin manager with action manager across the codebase ([18ea75b](https://github.com/loonghao/dcc-mcp-core/commit/18ea75bb1d7507f5ecbcb390a7ee5a949cc7a94f))
* Enhance ActionRegistry and add hooks ([e300109](https://github.com/loonghao/dcc-mcp-core/commit/e300109f3d2a1da1e3dbc45d1b025c469cab0417))
* Enhance error handling and parameter management ([f58bba1](https://github.com/loonghao/dcc-mcp-core/commit/f58bba15f9c9717afa2eccab962533d95d82d2f1))
* Improve action manager and registry implementation ([8e9bc65](https://github.com/loonghao/dcc-mcp-core/commit/8e9bc652cf6fb59ddc3059022769895a475a7d6e))
* Improve action path handling and code clarity ([8e42439](https://github.com/loonghao/dcc-mcp-core/commit/8e424397a4d45b4437dc5038f90fb6f58f7411bb))
* Improve code quality and functionality in multiple modules ([4f8212f](https://github.com/loonghao/dcc-mcp-core/commit/4f8212f90cb256e78f817b9ed7107d6160aded67))
* Improve dependency injector module ([5fc76d6](https://github.com/loonghao/dcc-mcp-core/commit/5fc76d61ee77deba3cdb97cc509f35bb5310340d))
* Improve imports and replace hardcoded constants ([d69ff22](https://github.com/loonghao/dcc-mcp-core/commit/d69ff22f467155cf0e6483b0b6b66a196fc54afa))
* Improve test methods and update comments ([8931253](https://github.com/loonghao/dcc-mcp-core/commit/89312534646bda1d4c64c1cf8b683d8480a94919))
* Optimize imports and update workflows ([4279cf7](https://github.com/loonghao/dcc-mcp-core/commit/4279cf74f9c2d29e6a445f8bd400ccec2a268244))
* Refactor action manager and adapters ([1367826](https://github.com/loonghao/dcc-mcp-core/commit/1367826267cdcc885ea9fa0bdcce1e4e720656af))
* Refactor build and repository setup ([bf8acdf](https://github.com/loonghao/dcc-mcp-core/commit/bf8acdf146c533fcf5b5081c87625b226b123030))
* remove legacy Python code and fix tag format to v0.x.0 ([88b54ee](https://github.com/loonghao/dcc-mcp-core/commit/88b54ee3f5b0ef8112a199cd62cd3d4eb75b24ae))
* Remove unused modules and add path conversion functions ([fcdabb8](https://github.com/loonghao/dcc-mcp-core/commit/fcdabb8708c8e388965a6802ecacf3f48668dcf4))
* Standardize string quotation usage across the codebase ([90728f7](https://github.com/loonghao/dcc-mcp-core/commit/90728f739b178a3a46dbeeb9359f6aac4bcfe0a6))
* Update platformdirs handling in config paths ([b7d7ba9](https://github.com/loonghao/dcc-mcp-core/commit/b7d7ba9e0cb082e9f4dfef00d5e13b4a50ecfe75))


### Documentation

* add AI-friendly docs (AGENTS.md, CLAUDE.md, SKILL.md) + modernize READMEs ([2b3c958](https://github.com/loonghao/dcc-mcp-core/commit/2b3c958ca24791aba0482c3be73a48d750769b4b))
* add complete implementation summary ([c364fb2](https://github.com/loonghao/dcc-mcp-core/commit/c364fb20446295864d7c4c9064b2ba849e605531))
* Add comprehensive Sphinx documentation for DCC-MCP-Core ([d49dbaf](https://github.com/loonghao/dcc-mcp-core/commit/d49dbaf463fe2dc56aa3c51284fddb299efdf029))
* add GEMINI.md, enhance AI agent guides with decision tables and integration patterns ([#87](https://github.com/loonghao/dcc-mcp-core/issues/87)) ([42ff2ba](https://github.com/loonghao/dcc-mcp-core/commit/42ff2ba604c118177edbffa665b9d8fdfb31062d))
* **agents:** update AGENTS.md for Skills-First API + add codecov setup ([b5b9eac](https://github.com/loonghao/dcc-mcp-core/commit/b5b9eac9c6595518da9f9ce930709edffb008cad))
* comprehensive feature documentation ([e270f1c](https://github.com/loonghao/dcc-mcp-core/commit/e270f1cd9805f7780bc9ec036caeb5524fb6fce5))
* comprehensive README rewrite + 3 new guides (MCP+Skills, Gateway Election, Scopes/Policies/Deps) ([e385969](https://github.com/loonghao/dcc-mcp-core/commit/e38596937cee001ebf3632ccac2bc2783f06088e))
* document bundled skills and get_bundled_skill_paths() API ([6545e8f](https://github.com/loonghao/dcc-mcp-core/commit/6545e8fb9bf4713f9d03ecf78efed69b77ebb759))
* enhance AI agent guidance for v0.12.29 ([453ca25](https://github.com/loonghao/dcc-mcp-core/commit/453ca25968cad0227de5bb222092112267062cf8))
* enhance AI agent guidance with Bridge, Scene Model, Serialization APIs and MCP 2026 roadmap ([2425cda](https://github.com/loonghao/dcc-mcp-core/commit/2425cda64ed52d19a2d6c434eaee2589089271a7))
* enhance AI agent guidance, fix legacy API refs, update llms.txt ([#85](https://github.com/loonghao/dcc-mcp-core/issues/85)) ([11ee040](https://github.com/loonghao/dcc-mcp-core/commit/11ee0404b2a2ab36d7c432c587600cf441cbdcba))
* fix API accuracy across capture/http/process/usd docs (EN+ZH) ([ded9f24](https://github.com/loonghao/dcc-mcp-core/commit/ded9f242c2d5c8f6b03b2ca6a17dce06156bf68e))
* fix API correctness and enhance AI agent guidance (Run [#4](https://github.com/loonghao/dcc-mcp-core/issues/4)) ([09a8971](https://github.com/loonghao/dcc-mcp-core/commit/09a8971386c2f0bf8d1c1679c43c43058cf136f0))
* fix dead links and update README ([14a358f](https://github.com/loonghao/dcc-mcp-core/commit/14a358fddc6781f60b136575ecd5a09bdd0dee72))
* **http,agents:** document gateway competition API and update agent guide ([583aa6b](https://github.com/loonghao/dcc-mcp-core/commit/583aa6b802224ef1f48c49a527380b484db96fb2))
* migrate from Sphinx to VitePress with i18n support ([1c4ef9c](https://github.com/loonghao/dcc-mcp-core/commit/1c4ef9cd96ef23d9c6d7c32605e4fd785324d5d7))
* refresh all documentation for v0.12.23 ([d53605b](https://github.com/loonghao/dcc-mcp-core/commit/d53605be678ba763bd4aa38d59d23dcef5dcf1b1))
* replace action terminology with skill across docs and type stubs ([0985e5b](https://github.com/loonghao/dcc-mcp-core/commit/0985e5bd58486c1456741d8756ebfd3e134dbb4b))
* update AGENTS.md with new MCP HTTP architecture design ([#107](https://github.com/loonghao/dcc-mcp-core/issues/107)) ([8cec983](https://github.com/loonghao/dcc-mcp-core/commit/8cec9833be8d5f22954f7a6c80b3059f0d708762))
* update AI agent guidance for v0.12.7 — McpHttpServer, FramedChannel.call(), 12 crates ([#106](https://github.com/loonghao/dcc-mcp-core/issues/106)) ([b6b1d37](https://github.com/loonghao/dcc-mcp-core/commit/b6b1d37e815f97eefbc15b5eb752530160e0be4e))
* update AI agent guidance for v0.12.9 — MCP 2025-11-05 draft, 12 crates, DeferredExecutor tips ([#109](https://github.com/loonghao/dcc-mcp-core/issues/109)) ([8ad45bb](https://github.com/loonghao/dcc-mcp-core/commit/8ad45bb682e7507f583b96ee8bf049495ead14b8))

## [0.12.29](https://github.com/loonghao/dcc-mcp-core/compare/v0.12.28...v0.12.29) (2026-04-15)


### Features

* **gateway:** add MCP Resources API and SSE push for dynamic instance discovery ([71b9928](https://github.com/loonghao/dcc-mcp-core/commit/71b99281fef82e1bd0d01df71110bffd1b348ffe))
* **transport,gateway:** multi-document support and agent disambiguation ([67bc624](https://github.com/loonghao/dcc-mcp-core/commit/67bc62472333dca67bd2f8b1dda18f4293586aee))
* version-aware gateway election, SkillPolicy/Deps/Scope, MCP cancellation ([b136571](https://github.com/loonghao/dcc-mcp-core/commit/b13657180368b9ba05bdf635002756b01340dc19))


### Bug Fixes

* add update_documents to ServiceDiscovery trait, ServiceRegistry and TransportManager ([519d762](https://github.com/loonghao/dcc-mcp-core/commit/519d762d4effe5b7557a6bf1c2d6d965cb12a722))
* **http,skills:** resolve 5 real performance and correctness issues ([f825b3b](https://github.com/loonghao/dcc-mcp-core/commit/f825b3b88c7aa18a4d5980afeae12f0897b5ac0a))


### Documentation

* add complete implementation summary ([c364fb2](https://github.com/loonghao/dcc-mcp-core/commit/c364fb20446295864d7c4c9064b2ba849e605531))
* comprehensive feature documentation ([e270f1c](https://github.com/loonghao/dcc-mcp-core/commit/e270f1cd9805f7780bc9ec036caeb5524fb6fce5))
* comprehensive README rewrite + 3 new guides (MCP+Skills, Gateway Election, Scopes/Policies/Deps) ([e385969](https://github.com/loonghao/dcc-mcp-core/commit/e38596937cee001ebf3632ccac2bc2783f06088e))

## [0.12.28](https://github.com/loonghao/dcc-mcp-core/compare/v0.12.27...v0.12.28) (2026-04-15)


### Bug Fixes

* **server_base:** use discover() API, set dcc_type, read DCC_MCP_REGISTRY_DIR ([#191](https://github.com/loonghao/dcc-mcp-core/issues/191)) ([bd5f0c2](https://github.com/loonghao/dcc-mcp-core/commit/bd5f0c2709335a8ec389209ee33cd805395730ca))

## [0.12.27](https://github.com/loonghao/dcc-mcp-core/compare/v0.12.26...v0.12.27) (2026-04-15)


### Bug Fixes

* **server_base:** pass port via McpHttpConfig constructor (read-only attribute) ([75ac61c](https://github.com/loonghao/dcc-mcp-core/commit/75ac61c14e74ea052fe79adf436f57f7b8a8a402))

## [0.12.26](https://github.com/loonghao/dcc-mcp-core/compare/v0.12.25...v0.12.26) (2026-04-15)


### Features

* **python:** add DCC adapter base abstractions (DccServerBase, DccSkillHotReloader, DccGatewayElection, factory) ([#187](https://github.com/loonghao/dcc-mcp-core/issues/187)) ([3da5cf5](https://github.com/loonghao/dcc-mcp-core/commit/3da5cf58ba22eb36ac09f612770d8e6bf7712f92))

## [0.12.25](https://github.com/loonghao/dcc-mcp-core/compare/v0.12.24...v0.12.25) (2026-04-15)


### Features

* expose BridgeRegistry Python API (BridgeContext, BridgeRegistry, register_bridge) ([a8c7ec1](https://github.com/loonghao/dcc-mcp-core/commit/a8c7ec11efdede98899b86ecc9da58ba04711c6b))

## [0.12.24](https://github.com/loonghao/dcc-mcp-core/compare/v0.12.23...v0.12.24) (2026-04-14)


### Features

* Complete issues [#180](https://github.com/loonghao/dcc-mcp-core/issues/180) and [#179](https://github.com/loonghao/dcc-mcp-core/issues/179) - Gateway improvements ([#183](https://github.com/loonghao/dcc-mcp-core/issues/183)) ([eb739a1](https://github.com/loonghao/dcc-mcp-core/commit/eb739a117135f401c0adda3fc2d78ccc0173485f))
* RTK-inspired token optimization (-80% consumption) ([#181](https://github.com/loonghao/dcc-mcp-core/issues/181)) ([87f1f1c](https://github.com/loonghao/dcc-mcp-core/commit/87f1f1c4e01f6ecb5ef2f64562c0b770506c1fab))


### Documentation

* refresh all documentation for v0.12.23 ([d53605b](https://github.com/loonghao/dcc-mcp-core/commit/d53605be678ba763bd4aa38d59d23dcef5dcf1b1))

## [0.12.23](https://github.com/loonghao/dcc-mcp-core/compare/v0.12.22...v0.12.23) (2026-04-14)


### Documentation

* **http,agents:** document gateway competition API and update agent guide ([583aa6b](https://github.com/loonghao/dcc-mcp-core/commit/583aa6b802224ef1f48c49a527380b484db96fb2))

## [0.12.22](https://github.com/loonghao/dcc-mcp-core/compare/v0.12.21...v0.12.22) (2026-04-14)


### Features

* **skills,http:** add explicit deferred tool hints ([38ed73d](https://github.com/loonghao/dcc-mcp-core/commit/38ed73d1119c71c6787afc1c1a70c0fd0a2d6572))

## [0.12.21](https://github.com/loonghao/dcc-mcp-core/compare/v0.12.20...v0.12.21) (2026-04-14)


### Bug Fixes

* **ci:** add vx install dir to PATH after setup ([9cec3b7](https://github.com/loonghao/dcc-mcp-core/commit/9cec3b7f2f33bc8d610a3855f6afcbc9cbdf1b38))
* **ci:** remove duplicate Cache Cargo step in dcc-integration.yml ([5e7d4f8](https://github.com/loonghao/dcc-mcp-core/commit/5e7d4f8a87592e0944425d2c1a731b06460f3d64))
* **ci:** use 'vx just' instead of installing just to PATH ([ded7a24](https://github.com/loonghao/dcc-mcp-core/commit/ded7a24b0c23b5f1462f9008d8c1a8eec3e425db))
* **ci:** use ubuntu-22.04 for Python 3.7 and replace setup-just with vx ([c8eda5b](https://github.com/loonghao/dcc-mcp-core/commit/c8eda5b6076d623709a27ed8378c2ed899786422))

## [0.12.20](https://github.com/loonghao/dcc-mcp-core/compare/v0.12.19...v0.12.20) (2026-04-13)


### Features

* **server:** integrated auto-gateway — first-wins port competition, zero extra processes ([#164](https://github.com/loonghao/dcc-mcp-core/issues/164)) ([058e3dd](https://github.com/loonghao/dcc-mcp-core/commit/058e3dd65d2bfda897c7b4fdadf591799e9ebe61))
* **server:** sidecar process management — PID file, WS heartbeat, reconnect timeout, session TTL ([b019191](https://github.com/loonghao/dcc-mcp-core/commit/b0191916a8d06bb06592849b4873766a3b18413c))


### Bug Fixes

* add __iter__ and to_json() to ActionResultModel for JSON ergonomics ([147c731](https://github.com/loonghao/dcc-mcp-core/commit/147c731e03a912e075ae37e7e91972164276f91c))
* **ci:** remove stale gateway entry from Cargo.toml; fix remaining noqa RUF100 + E711/E712/SIM118 ([a5b3ef9](https://github.com/loonghao/dcc-mcp-core/commit/a5b3ef98ec4cd5a3aae0b2376398675f6e8fea16))
* **ci:** remove stale noqa directives; expose session_ttl_secs in Python binding ([313623e](https://github.com/loonghao/dcc-mcp-core/commit/313623e36f252ca37477d334af3e503839ade1f6))
* **skills:** fix skill discovery, execution param passing, and script compatibility ([#159](https://github.com/loonghao/dcc-mcp-core/issues/159)) ([7f644da](https://github.com/loonghao/dcc-mcp-core/commit/7f644da01d6a9068e3e542da6dd271e778e1e808))
* **tests:** update axum-test usage for v20 API — TestServer::new() no longer returns Result ([#166](https://github.com/loonghao/dcc-mcp-core/issues/166)) ([892bb57](https://github.com/loonghao/dcc-mcp-core/commit/892bb574216c5b5d2be3f2276f95377b4ca5db4a))

## [0.12.19](https://github.com/loonghao/dcc-mcp-core/compare/v0.12.18...v0.12.19) (2026-04-13)


### Features

* **bridge:** WebSocket JSON-RPC 2.0 protocol, DccBridge Python API, and standalone server ([#145](https://github.com/loonghao/dcc-mcp-core/issues/145) [#146](https://github.com/loonghao/dcc-mcp-core/issues/146) [#147](https://github.com/loonghao/dcc-mcp-core/issues/147)) ([b604c94](https://github.com/loonghao/dcc-mcp-core/commit/b604c945274c88cf78ebd8d560d7eca79bf8484c))
* **core:** add ActionChain for native multi-step operation orchestration ([#142](https://github.com/loonghao/dcc-mcp-core/issues/142)) ([bd01937](https://github.com/loonghao/dcc-mcp-core/commit/bd01937e0202d9446bff89e104bc7d67c18921fc))
* **dcc-mcp-maya:** register diagnostic IPC actions for dcc-diagnostics skill ([#141](https://github.com/loonghao/dcc-mcp-core/issues/141)) ([8f0d909](https://github.com/loonghao/dcc-mcp-core/commit/8f0d909f85bd72e1cf24ca49ee3af5be0b69dbc2))
* **examples:** add dcc-diagnostics and workflow skill examples ([67b5b89](https://github.com/loonghao/dcc-mcp-core/commit/67b5b894150a056c59b5c4331cbd2c0c2d07f0eb))
* **packaging:** bundle general-purpose skills inside the wheel ([4f2e8f5](https://github.com/loonghao/dcc-mcp-core/commit/4f2e8f5e64ede8c32853497c7ba8514579709441))
* **skills:** on-demand skill discovery meta-tools and progressive loading ([#143](https://github.com/loonghao/dcc-mcp-core/issues/143) [#148](https://github.com/loonghao/dcc-mcp-core/issues/148) [#149](https://github.com/loonghao/dcc-mcp-core/issues/149) [#150](https://github.com/loonghao/dcc-mcp-core/issues/150)) ([dc3c9b4](https://github.com/loonghao/dcc-mcp-core/commit/dc3c9b443852a00182a1fde2746efe605fd160e1))


### Bug Fixes

* **test:** apply ruff auto-fix ([638d1c0](https://github.com/loonghao/dcc-mcp-core/commit/638d1c007bd3df32b5b48731987edc091d511add))


### Documentation

* document bundled skills and get_bundled_skill_paths() API ([6545e8f](https://github.com/loonghao/dcc-mcp-core/commit/6545e8fb9bf4713f9d03ecf78efed69b77ebb759))

## [0.12.18](https://github.com/loonghao/dcc-mcp-core/compare/v0.12.17...v0.12.18) (2026-04-12)


### Bug Fixes

* **skills,models:** fix 3 reported bugs in parse_skill_md, SkillScanner, ActionResultModel ([63ebe7d](https://github.com/loonghao/dcc-mcp-core/commit/63ebe7daebca7877e8728568103d329a0e509037))
* **skills:** resolve relative script paths against skill root + configurable Python interpreter ([10224bf](https://github.com/loonghao/dcc-mcp-core/commit/10224bfeaff24c7d2a044de11db89d0852301254))

## [0.12.17](https://github.com/loonghao/dcc-mcp-core/compare/v0.12.16...v0.12.17) (2026-04-11)


### Features

* **skills,http:** on-demand skill discovery with search_skills and lightweight stubs ([#136](https://github.com/loonghao/dcc-mcp-core/issues/136)) ([01c6165](https://github.com/loonghao/dcc-mcp-core/commit/01c6165a8cd1569d9125aa19f8205aa6f7969097))

## [0.12.16](https://github.com/loonghao/dcc-mcp-core/compare/v0.12.15...v0.12.16) (2026-04-11)


### Bug Fixes

* **tests:** use parent tmpdir in sandbox path test (cross-platform) ([7c8df02](https://github.com/loonghao/dcc-mcp-core/commit/7c8df0240f8d46d9b708e6afb65a41306fa8ec55))

## [0.12.15](https://github.com/loonghao/dcc-mcp-core/compare/v0.12.14...v0.12.15) (2026-04-11)


### Features

* **models:** add Rust-backed serialization for ActionResultModel ([63385f1](https://github.com/loonghao/dcc-mcp-core/commit/63385f1d22cb2e13dc8c7edc1159ebb250fbcd83))
* **protocols:** add BridgeKind + bridge fields to DccCapabilities for non-Python DCCs ([b51ca78](https://github.com/loonghao/dcc-mcp-core/commit/b51ca784bffaa9d0db1f341b0d95b211f49a49a6))
* **skill:** add pure-Python skill script helpers + squash auto-improve adapters refactor ([4d342fc](https://github.com/loonghao/dcc-mcp-core/commit/4d342fce23d4bb83b5db84b82869b95506c26205))


### Bug Fixes

* **protocols:** add ..Default::default() to DccCapabilities struct literals ([913435f](https://github.com/loonghao/dcc-mcp-core/commit/913435f4eec1da5c6c4aa8e2b091daf5acd081e0))
* **tests:** correct 7 failing tests across 3 test files ([af9dae1](https://github.com/loonghao/dcc-mcp-core/commit/af9dae1f77f3c951eae8615e7af394480572b341))
* **tests:** use Path.resolve() for sandbox path test (macOS /tmp symlink) ([277bcdb](https://github.com/loonghao/dcc-mcp-core/commit/277bcdb1912cb387a9edac9cd8845a8faf59301d))

## [0.12.14](https://github.com/loonghao/dcc-mcp-core/compare/v0.12.13...v0.12.14) (2026-04-11)


### Bug Fixes

* **tests:** fix platform-specific assertions on Linux/macOS ([31c9f24](https://github.com/loonghao/dcc-mcp-core/commit/31c9f245327e42453a78fe6036e9b22d396c0ffe))
* **tests:** use real tmpdir for is_path_allowed cross-platform test ([3aa28a8](https://github.com/loonghao/dcc-mcp-core/commit/3aa28a84efae19f2af84f3916050ef3b68f734bf))

## [0.12.13](https://github.com/loonghao/dcc-mcp-core/compare/v0.12.12...v0.12.13) (2026-04-10)


### Features

* **protocols:** add 4 cross-DCC protocol traits + complete Python bindings ([d683efc](https://github.com/loonghao/dcc-mcp-core/commit/d683efc20828dee9007d6f17b697c662af541a09))


### Bug Fixes

* **protocols,tests:** restore DccCapabilities repr + fix IpcListener platform test ([1596689](https://github.com/loonghao/dcc-mcp-core/commit/159668996551e6c952abfc91c1591ea95d3c65c7))
* **tests:** fix platform-specific assertions causing Linux/macOS CI failures ([db2aea2](https://github.com/loonghao/dcc-mcp-core/commit/db2aea2aaaf531ced7b14a68afa0eaf136153a0a))


### Documentation

* fix API accuracy across capture/http/process/usd docs (EN+ZH) ([ded9f24](https://github.com/loonghao/dcc-mcp-core/commit/ded9f242c2d5c8f6b03b2ca6a17dce06156bf68e))
* replace action terminology with skill across docs and type stubs ([0985e5b](https://github.com/loonghao/dcc-mcp-core/commit/0985e5bd58486c1456741d8756ebfd3e134dbb4b))

## [0.12.12](https://github.com/loonghao/dcc-mcp-core/compare/v0.12.11...v0.12.12) (2026-04-09)


### Features

* DCC_MCP_{APP}_SKILL_PATHS env var + create_skill_manager factory ([#119](https://github.com/loonghao/dcc-mcp-core/issues/119)) ([8a15a1e](https://github.com/loonghao/dcc-mcp-core/commit/8a15a1effcc4c4e1a5377c26ea5814e2c0189317))


### Documentation

* **agents:** update AGENTS.md for Skills-First API + add codecov setup ([b5b9eac](https://github.com/loonghao/dcc-mcp-core/commit/b5b9eac9c6595518da9f9ce930709edffb008cad))

## [0.12.11](https://github.com/loonghao/dcc-mcp-core/compare/v0.12.10...v0.12.11) (2026-04-09)


### Features

* **models:** align SkillMetadata with Anthropic Skills + ClawHub standards ([#114](https://github.com/loonghao/dcc-mcp-core/issues/114)) ([02805d8](https://github.com/loonghao/dcc-mcp-core/commit/02805d8add9b4d626cda4c1310d36f09c0a08357))
* **skills:** Skills-First architecture — tools/call executes skill scripts via ActionDispatcher ([#113](https://github.com/loonghao/dcc-mcp-core/issues/113)) ([ae0b12d](https://github.com/loonghao/dcc-mcp-core/commit/ae0b12de9e378994eadf4d62018bab0cce2f4ba8))

## [0.12.10](https://github.com/loonghao/dcc-mcp-core/compare/v0.12.9...v0.12.10) (2026-04-09)


### Features

* **skills:** add SkillCatalog with progressive skill loading and core discovery tools ([#111](https://github.com/loonghao/dcc-mcp-core/issues/111)) ([a708379](https://github.com/loonghao/dcc-mcp-core/commit/a7083794da0054845beb4b87fc23cb37e5b048aa))


### Documentation

* update AI agent guidance for v0.12.9 — MCP 2025-11-05 draft, 12 crates, DeferredExecutor tips ([#109](https://github.com/loonghao/dcc-mcp-core/issues/109)) ([8ad45bb](https://github.com/loonghao/dcc-mcp-core/commit/8ad45bb682e7507f583b96ee8bf049495ead14b8))

## [0.12.9](https://github.com/loonghao/dcc-mcp-core/compare/v0.12.8...v0.12.9) (2026-04-08)


### Documentation

* update AGENTS.md with new MCP HTTP architecture design ([#107](https://github.com/loonghao/dcc-mcp-core/issues/107)) ([8cec983](https://github.com/loonghao/dcc-mcp-core/commit/8cec9833be8d5f22954f7a6c80b3059f0d708762))

## [0.12.8](https://github.com/loonghao/dcc-mcp-core/compare/v0.12.7...v0.12.8) (2026-04-07)


### Features

* add dcc-mcp-http crate — MCP Streamable HTTP server (2025-03-26 spec) ([#103](https://github.com/loonghao/dcc-mcp-core/issues/103)) ([6cd7887](https://github.com/loonghao/dcc-mcp-core/commit/6cd788785b535616256ae4b115e072ab4b9b74b6))


### Documentation

* update AI agent guidance for v0.12.7 — McpHttpServer, FramedChannel.call(), 12 crates ([#106](https://github.com/loonghao/dcc-mcp-core/issues/106)) ([b6b1d37](https://github.com/loonghao/dcc-mcp-core/commit/b6b1d37e815f97eefbc15b5eb752530160e0be4e))

## [0.12.7](https://github.com/loonghao/dcc-mcp-core/compare/v0.12.6...v0.12.7) (2026-04-06)


### Bug Fixes

* **ci:** fix Python 3.7 runner and update actions versions + add tests ([#90](https://github.com/loonghao/dcc-mcp-core/issues/90)) ([8b6157a](https://github.com/loonghao/dcc-mcp-core/commit/8b6157a97685e1fc8dda4ca604bf7527334c283c))


### Documentation

* fix API correctness and enhance AI agent guidance (Run [#4](https://github.com/loonghao/dcc-mcp-core/issues/4)) ([09a8971](https://github.com/loonghao/dcc-mcp-core/commit/09a8971386c2f0bf8d1c1679c43c43058cf136f0))

## [0.12.6](https://github.com/loonghao/dcc-mcp-core/compare/v0.12.5...v0.12.6) (2026-04-06)


### Features

* squash auto-improve branch + bump version to 0.12.6 ([9d7e37f](https://github.com/loonghao/dcc-mcp-core/commit/9d7e37fd15808186c855eb3d21d1f39d7a60fd1c))
* **transport:** add bind_and_register + find_best_service for zero-config service discovery ([720b6eb](https://github.com/loonghao/dcc-mcp-core/commit/720b6eb880e974ffa8e5b5d2e42db35542eb0f9e))
* **transport:** round-robin multi-instance load balancing + rank_services API ([55e4450](https://github.com/loonghao/dcc-mcp-core/commit/55e4450a28cba5c9d2465928665ee30a4101de6a))


### Bug Fixes

* **ci:** fix Python 3.7 runner and update actions versions + add tests ([#90](https://github.com/loonghao/dcc-mcp-core/issues/90)) ([8b6157a](https://github.com/loonghao/dcc-mcp-core/commit/8b6157a97685e1fc8dda4ca604bf7527334c283c))
* **ci:** remove duplicate tag-triggered publish in release.yml ([eeb78b4](https://github.com/loonghao/dcc-mcp-core/commit/eeb78b466935f170d69ccb2770b765add87f4428))
* **ci:** update dcc-integration.yml to use split test files ([cbedaef](https://github.com/loonghao/dcc-mcp-core/commit/cbedaef9e4114c3f58680e651d5a2158aa5ac475))
* **process:** fix PyProcessWatcher.start() tokio runtime context bug and add 20 tests for lifecycle API [iteration-done] ([96cc8df](https://github.com/loonghao/dcc-mcp-core/commit/96cc8df98afbe9775c1c6c486100ef0db977ed1d))
* **process:** replace eprintln with tracing::warn in launcher tests ([a1161a2](https://github.com/loonghao/dcc-mcp-core/commit/a1161a2b2f3da6830b182d6f3cd2929c5948269a))
* **restore:** restore test_adapters_python.py lost after squash — 67 tests for DCC adapter Python bindings ([7b40582](https://github.com/loonghao/dcc-mcp-core/commit/7b40582968e290297e4189a898cc59feac560f00))


### Documentation

* add GEMINI.md, enhance AI agent guides with decision tables and integration patterns ([#87](https://github.com/loonghao/dcc-mcp-core/issues/87)) ([42ff2ba](https://github.com/loonghao/dcc-mcp-core/commit/42ff2ba604c118177edbffa665b9d8fdfb31062d))

## [0.12.5](https://github.com/loonghao/dcc-mcp-core/compare/v0.12.4...v0.12.5) (2026-04-05)


### Documentation

* enhance AI agent guidance, fix legacy API refs, update llms.txt ([#85](https://github.com/loonghao/dcc-mcp-core/issues/85)) ([11ee040](https://github.com/loonghao/dcc-mcp-core/commit/11ee0404b2a2ab36d7c432c587600cf441cbdcba))

## [0.12.4](https://github.com/loonghao/dcc-mcp-core/compare/v0.12.3...v0.12.4) (2026-04-05)


### Features

* add Python 3.7 support with separate non-abi3 wheel builds ([82208a1](https://github.com/loonghao/dcc-mcp-core/commit/82208a149cb579fab8ec835d7ee32e54c3c8c508))


### Documentation

* add AI-friendly docs (AGENTS.md, CLAUDE.md, SKILL.md) + modernize READMEs ([2b3c958](https://github.com/loonghao/dcc-mcp-core/commit/2b3c958ca24791aba0482c3be73a48d750769b4b))

## [0.12.3](https://github.com/loonghao/dcc-mcp-core/compare/v0.12.2...v0.12.3) (2026-04-05)


### Features

* squash auto-improve features and fix CI PyPI Trusted Publishing ([#75](https://github.com/loonghao/dcc-mcp-core/issues/75)) ([06b8eee](https://github.com/loonghao/dcc-mcp-core/commit/06b8eee23d3c722364cc942a9e8afd6bb69342d3))


### Bug Fixes

* **deps:** update rust dependencies ([a260381](https://github.com/loonghao/dcc-mcp-core/commit/a26038120bb49502f21dbae8d3089990200f3deb))

## [0.12.2](https://github.com/loonghao/dcc-mcp-core/compare/v0.12.1...v0.12.2) (2026-04-03)


### Bug Fixes

* dead link in zh getting-started and release workflow skip issue ([8d709f6](https://github.com/loonghao/dcc-mcp-core/commit/8d709f673b4e3518bfb97f5064cc072cce8fbd84))

## [0.12.1](https://github.com/loonghao/dcc-mcp-core/compare/v0.12.0...v0.12.1) (2026-04-02)


### Features

* add transport Python types, fix docs, drop py3.8 CI ([#69](https://github.com/loonghao/dcc-mcp-core/issues/69)) ([89c70a7](https://github.com/loonghao/dcc-mcp-core/commit/89c70a7c95981d61ea0c4017b6f1672a16efe05d))


### Code Refactoring

* consolidate cleanup, docs, tests, and CI improvements ([28d7391](https://github.com/loonghao/dcc-mcp-core/commit/28d73912b0dcd9233b2b0eb6f076702321c0fb5d))

## [0.12.0](https://github.com/loonghao/dcc-mcp-core/compare/v0.11.0...v0.12.0) (2026-03-30)


### ⚠ BREAKING CHANGES

* Complete rewrite from Python+Pydantic to Rust+PyO3+maturin.

### Features

* Add foundational components and documentation for dcc-mcp-core ([86a1754](https://github.com/loonghao/dcc-mcp-core/commit/86a1754fc3685c7f1c735e58d7506b7a1611788c))
* Add function adapters for Action classes ([6b62c87](https://github.com/loonghao/dcc-mcp-core/commit/6b62c87dfed6174e79b0afe7caf9f927cf4ff19b))
* Add Pydantic extensions and update related modules ([4eb4f80](https://github.com/loonghao/dcc-mcp-core/commit/4eb4f80b646ddd9a0050590be64bfcd37d427591))
* add Skills system for zero-code script registration as MCP tools ([cab3c28](https://github.com/loonghao/dcc-mcp-core/commit/cab3c28d111e6fa1d56bde827febc0ebd64769a2))
* Add various test plugins and utilities for plugin management system ([b3ebe68](https://github.com/loonghao/dcc-mcp-core/commit/b3ebe6876b9cba33673aab51c0eaba6c7514d184))
* Enhance action management and DCC support ([f019c20](https://github.com/loonghao/dcc-mcp-core/commit/f019c20ebb4bb98ef4f0cd9351e6a11e5df9c99a))
* Enhance action registration and classification ([de765a8](https://github.com/loonghao/dcc-mcp-core/commit/de765a8f79c8662fb675bfa522a0feebaf01ab24))
* Enhance ActionRegistry with DCC-specific features ([5375337](https://github.com/loonghao/dcc-mcp-core/commit/53753376e4b028d76603a9b018a8258261d33f22))
* implement skills system with metadata dir, depends, examples and e2e tests ([5ee9970](https://github.com/loonghao/dcc-mcp-core/commit/5ee997033bd90740e13ee588a96b6303f47634a9))
* Improve imports and module interface in dcc_mcp_core ([d62792c](https://github.com/loonghao/dcc-mcp-core/commit/d62792ccdfbfea06e6c3ed49dd4254a8e2c7dfdb))
* Improve imports and module interface in dcc_mcp_core ([b2605a9](https://github.com/loonghao/dcc-mcp-core/commit/b2605a929506d1c7b9b70adf61b8151139a8a61d))
* replace pre-commit with vx prek and add justfile ([fd56ac9](https://github.com/loonghao/dcc-mcp-core/commit/fd56ac998d5d117bb204f1302465bc72bd27b63f))
* Restructure imports, remove unused code, and update templates ([64f3f3e](https://github.com/loonghao/dcc-mcp-core/commit/64f3f3e6db7c0bd76cf13e324568f097608b5c46))
* rewrite core in Rust with workspace crates architecture ([3308ee1](https://github.com/loonghao/dcc-mcp-core/commit/3308ee1d7a465cca82d966786ab9ed936dc5ba33))


### Bug Fixes

* add cross-platform shell support to justfile ([8cc8de1](https://github.com/loonghao/dcc-mcp-core/commit/8cc8de1760aea8a8a28349a913dd334beec35772))
* add Python 3.7 compatibility for importlib.metadata ([db342ff](https://github.com/loonghao/dcc-mcp-core/commit/db342ffa3a14a5fc87d79df798b02357ac099cc6))
* add special handling for Python 3.7 in GitHub Actions workflow ([3cd04f6](https://github.com/loonghao/dcc-mcp-core/commit/3cd04f6ba20a762b9b353cd78eebd5a700a557cf))
* **ci:** add python/dcc_mcp_core/__init__.py for maturin python-source ([859dbb7](https://github.com/loonghao/dcc-mcp-core/commit/859dbb798088b39c8ed31faf85551529777e46cc))
* **ci:** use 'just install' (build+pip) instead of 'maturin develop' ([45ea35d](https://github.com/loonghao/dcc-mcp-core/commit/45ea35d8a28ce0274bb03943d73e8a1ec08fa6e7))
* **deps:** update dependency platformdirs to v4 ([59f65da](https://github.com/loonghao/dcc-mcp-core/commit/59f65da4818deb09ea4d6f85488a7963fe1418ec))
* improve GitHub Actions workflows for Windows compatibility ([7220901](https://github.com/loonghao/dcc-mcp-core/commit/722090165c89829c24d98d20bcb37ec9ae015a86))
* remove component from release-please config to use v0.x.x tag format ([3bb0696](https://github.com/loonghao/dcc-mcp-core/commit/3bb06964eb3d73ac8e17605e7fa2fc1d6c9d063d))
* resolve all PyO3 0.23 python-bindings compilation errors ([7180c4e](https://github.com/loonghao/dcc-mcp-core/commit/7180c4e41eb0d367a4d71ef1a394fe9e6a07fd9f))
* resolve CI clippy errors and unify dev toolchain ([0300b0b](https://github.com/loonghao/dcc-mcp-core/commit/0300b0ba68d18b98f11393450bd3e692bddacf6c))
* resolve isort issues and migrate CI to vx ([31ed2a9](https://github.com/loonghao/dcc-mcp-core/commit/31ed2a9669f40b1b490cc8875f38c32e3c09ba52))
* resolve lint errors in test files (isort, ruff format, D106/F841) ([d703c4a](https://github.com/loonghao/dcc-mcp-core/commit/d703c4af92587b90c8165ed56d6e57ee714b8502))
* resolve release-please 'package.version is not tagged' error ([b433c71](https://github.com/loonghao/dcc-mcp-core/commit/b433c71db40c162d5f0694981012bdb9bb95410b))
* update GitHub Actions workflows for better Python version compatibility ([0e4b2bc](https://github.com/loonghao/dcc-mcp-core/commit/0e4b2bca67e4c9b18690ead283e05d13fb0d8ee7))
* update GitHub Actions workflows to regenerate poetry.lock before install ([752206b](https://github.com/loonghao/dcc-mcp-core/commit/752206b98daf86d455cdcc33374110e81dc301b6))
* update Mermaid diagrams for better GitHub compatibility and visibility ([fc43474](https://github.com/loonghao/dcc-mcp-core/commit/fc43474a2b3c8fea4e44841788a70b0f741d5c77))


### Code Refactoring

* **dcc_mcp_core:** Replace plugin manager with action manager across the codebase ([18ea75b](https://github.com/loonghao/dcc-mcp-core/commit/18ea75bb1d7507f5ecbcb390a7ee5a949cc7a94f))
* Enhance ActionRegistry and add hooks ([e300109](https://github.com/loonghao/dcc-mcp-core/commit/e300109f3d2a1da1e3dbc45d1b025c469cab0417))
* Enhance error handling and parameter management ([f58bba1](https://github.com/loonghao/dcc-mcp-core/commit/f58bba15f9c9717afa2eccab962533d95d82d2f1))
* Improve action manager and registry implementation ([8e9bc65](https://github.com/loonghao/dcc-mcp-core/commit/8e9bc652cf6fb59ddc3059022769895a475a7d6e))
* Improve action path handling and code clarity ([8e42439](https://github.com/loonghao/dcc-mcp-core/commit/8e424397a4d45b4437dc5038f90fb6f58f7411bb))
* Improve code quality and functionality in multiple modules ([4f8212f](https://github.com/loonghao/dcc-mcp-core/commit/4f8212f90cb256e78f817b9ed7107d6160aded67))
* Improve dependency injector module ([5fc76d6](https://github.com/loonghao/dcc-mcp-core/commit/5fc76d61ee77deba3cdb97cc509f35bb5310340d))
* Improve imports and replace hardcoded constants ([d69ff22](https://github.com/loonghao/dcc-mcp-core/commit/d69ff22f467155cf0e6483b0b6b66a196fc54afa))
* Improve test methods and update comments ([8931253](https://github.com/loonghao/dcc-mcp-core/commit/89312534646bda1d4c64c1cf8b683d8480a94919))
* Optimize imports and update workflows ([4279cf7](https://github.com/loonghao/dcc-mcp-core/commit/4279cf74f9c2d29e6a445f8bd400ccec2a268244))
* Refactor action manager and adapters ([1367826](https://github.com/loonghao/dcc-mcp-core/commit/1367826267cdcc885ea9fa0bdcce1e4e720656af))
* Refactor build and repository setup ([bf8acdf](https://github.com/loonghao/dcc-mcp-core/commit/bf8acdf146c533fcf5b5081c87625b226b123030))
* remove legacy Python code and fix tag format to v0.x.0 ([88b54ee](https://github.com/loonghao/dcc-mcp-core/commit/88b54ee3f5b0ef8112a199cd62cd3d4eb75b24ae))
* Remove unused modules and add path conversion functions ([fcdabb8](https://github.com/loonghao/dcc-mcp-core/commit/fcdabb8708c8e388965a6802ecacf3f48668dcf4))
* Standardize string quotation usage across the codebase ([90728f7](https://github.com/loonghao/dcc-mcp-core/commit/90728f739b178a3a46dbeeb9359f6aac4bcfe0a6))
* Update platformdirs handling in config paths ([b7d7ba9](https://github.com/loonghao/dcc-mcp-core/commit/b7d7ba9e0cb082e9f4dfef00d5e13b4a50ecfe75))


### Documentation

* Add comprehensive Sphinx documentation for DCC-MCP-Core ([d49dbaf](https://github.com/loonghao/dcc-mcp-core/commit/d49dbaf463fe2dc56aa3c51284fddb299efdf029))
* migrate from Sphinx to VitePress with i18n support ([1c4ef9c](https://github.com/loonghao/dcc-mcp-core/commit/1c4ef9cd96ef23d9c6d7c32605e4fd785324d5d7))

## [0.11.0](https://github.com/loonghao/dcc-mcp-core/compare/dcc-mcp-core-v0.10.0...dcc-mcp-core-v0.11.0) (2026-03-29)


### ⚠ BREAKING CHANGES

* Complete rewrite from Python+Pydantic to Rust+PyO3+maturin.

### Features

* Add foundational components and documentation for dcc-mcp-core ([86a1754](https://github.com/loonghao/dcc-mcp-core/commit/86a1754fc3685c7f1c735e58d7506b7a1611788c))
* Add function adapters for Action classes ([6b62c87](https://github.com/loonghao/dcc-mcp-core/commit/6b62c87dfed6174e79b0afe7caf9f927cf4ff19b))
* Add Pydantic extensions and update related modules ([4eb4f80](https://github.com/loonghao/dcc-mcp-core/commit/4eb4f80b646ddd9a0050590be64bfcd37d427591))
* add Skills system for zero-code script registration as MCP tools ([cab3c28](https://github.com/loonghao/dcc-mcp-core/commit/cab3c28d111e6fa1d56bde827febc0ebd64769a2))
* Add various test plugins and utilities for plugin management system ([b3ebe68](https://github.com/loonghao/dcc-mcp-core/commit/b3ebe6876b9cba33673aab51c0eaba6c7514d184))
* Enhance action management and DCC support ([f019c20](https://github.com/loonghao/dcc-mcp-core/commit/f019c20ebb4bb98ef4f0cd9351e6a11e5df9c99a))
* Enhance action registration and classification ([de765a8](https://github.com/loonghao/dcc-mcp-core/commit/de765a8f79c8662fb675bfa522a0feebaf01ab24))
* Enhance ActionRegistry with DCC-specific features ([5375337](https://github.com/loonghao/dcc-mcp-core/commit/53753376e4b028d76603a9b018a8258261d33f22))
* implement skills system with metadata dir, depends, examples and e2e tests ([5ee9970](https://github.com/loonghao/dcc-mcp-core/commit/5ee997033bd90740e13ee588a96b6303f47634a9))
* Improve imports and module interface in dcc_mcp_core ([d62792c](https://github.com/loonghao/dcc-mcp-core/commit/d62792ccdfbfea06e6c3ed49dd4254a8e2c7dfdb))
* Improve imports and module interface in dcc_mcp_core ([b2605a9](https://github.com/loonghao/dcc-mcp-core/commit/b2605a929506d1c7b9b70adf61b8151139a8a61d))
* replace pre-commit with vx prek and add justfile ([fd56ac9](https://github.com/loonghao/dcc-mcp-core/commit/fd56ac998d5d117bb204f1302465bc72bd27b63f))
* Restructure imports, remove unused code, and update templates ([64f3f3e](https://github.com/loonghao/dcc-mcp-core/commit/64f3f3e6db7c0bd76cf13e324568f097608b5c46))
* rewrite core in Rust with workspace crates architecture ([3308ee1](https://github.com/loonghao/dcc-mcp-core/commit/3308ee1d7a465cca82d966786ab9ed936dc5ba33))


### Bug Fixes

* add cross-platform shell support to justfile ([8cc8de1](https://github.com/loonghao/dcc-mcp-core/commit/8cc8de1760aea8a8a28349a913dd334beec35772))
* add Python 3.7 compatibility for importlib.metadata ([db342ff](https://github.com/loonghao/dcc-mcp-core/commit/db342ffa3a14a5fc87d79df798b02357ac099cc6))
* add special handling for Python 3.7 in GitHub Actions workflow ([3cd04f6](https://github.com/loonghao/dcc-mcp-core/commit/3cd04f6ba20a762b9b353cd78eebd5a700a557cf))
* **ci:** add python/dcc_mcp_core/__init__.py for maturin python-source ([859dbb7](https://github.com/loonghao/dcc-mcp-core/commit/859dbb798088b39c8ed31faf85551529777e46cc))
* **ci:** use 'just install' (build+pip) instead of 'maturin develop' ([45ea35d](https://github.com/loonghao/dcc-mcp-core/commit/45ea35d8a28ce0274bb03943d73e8a1ec08fa6e7))
* **deps:** update dependency platformdirs to v4 ([59f65da](https://github.com/loonghao/dcc-mcp-core/commit/59f65da4818deb09ea4d6f85488a7963fe1418ec))
* improve GitHub Actions workflows for Windows compatibility ([7220901](https://github.com/loonghao/dcc-mcp-core/commit/722090165c89829c24d98d20bcb37ec9ae015a86))
* resolve all PyO3 0.23 python-bindings compilation errors ([7180c4e](https://github.com/loonghao/dcc-mcp-core/commit/7180c4e41eb0d367a4d71ef1a394fe9e6a07fd9f))
* resolve CI clippy errors and unify dev toolchain ([0300b0b](https://github.com/loonghao/dcc-mcp-core/commit/0300b0ba68d18b98f11393450bd3e692bddacf6c))
* resolve isort issues and migrate CI to vx ([31ed2a9](https://github.com/loonghao/dcc-mcp-core/commit/31ed2a9669f40b1b490cc8875f38c32e3c09ba52))
* resolve lint errors in test files (isort, ruff format, D106/F841) ([d703c4a](https://github.com/loonghao/dcc-mcp-core/commit/d703c4af92587b90c8165ed56d6e57ee714b8502))
* resolve release-please 'package.version is not tagged' error ([b433c71](https://github.com/loonghao/dcc-mcp-core/commit/b433c71db40c162d5f0694981012bdb9bb95410b))
* update GitHub Actions workflows for better Python version compatibility ([0e4b2bc](https://github.com/loonghao/dcc-mcp-core/commit/0e4b2bca67e4c9b18690ead283e05d13fb0d8ee7))
* update GitHub Actions workflows to regenerate poetry.lock before install ([752206b](https://github.com/loonghao/dcc-mcp-core/commit/752206b98daf86d455cdcc33374110e81dc301b6))
* update Mermaid diagrams for better GitHub compatibility and visibility ([fc43474](https://github.com/loonghao/dcc-mcp-core/commit/fc43474a2b3c8fea4e44841788a70b0f741d5c77))


### Code Refactoring

* **dcc_mcp_core:** Replace plugin manager with action manager across the codebase ([18ea75b](https://github.com/loonghao/dcc-mcp-core/commit/18ea75bb1d7507f5ecbcb390a7ee5a949cc7a94f))
* Enhance ActionRegistry and add hooks ([e300109](https://github.com/loonghao/dcc-mcp-core/commit/e300109f3d2a1da1e3dbc45d1b025c469cab0417))
* Enhance error handling and parameter management ([f58bba1](https://github.com/loonghao/dcc-mcp-core/commit/f58bba15f9c9717afa2eccab962533d95d82d2f1))
* Improve action manager and registry implementation ([8e9bc65](https://github.com/loonghao/dcc-mcp-core/commit/8e9bc652cf6fb59ddc3059022769895a475a7d6e))
* Improve action path handling and code clarity ([8e42439](https://github.com/loonghao/dcc-mcp-core/commit/8e424397a4d45b4437dc5038f90fb6f58f7411bb))
* Improve code quality and functionality in multiple modules ([4f8212f](https://github.com/loonghao/dcc-mcp-core/commit/4f8212f90cb256e78f817b9ed7107d6160aded67))
* Improve dependency injector module ([5fc76d6](https://github.com/loonghao/dcc-mcp-core/commit/5fc76d61ee77deba3cdb97cc509f35bb5310340d))
* Improve imports and replace hardcoded constants ([d69ff22](https://github.com/loonghao/dcc-mcp-core/commit/d69ff22f467155cf0e6483b0b6b66a196fc54afa))
* Improve test methods and update comments ([8931253](https://github.com/loonghao/dcc-mcp-core/commit/89312534646bda1d4c64c1cf8b683d8480a94919))
* Optimize imports and update workflows ([4279cf7](https://github.com/loonghao/dcc-mcp-core/commit/4279cf74f9c2d29e6a445f8bd400ccec2a268244))
* Refactor action manager and adapters ([1367826](https://github.com/loonghao/dcc-mcp-core/commit/1367826267cdcc885ea9fa0bdcce1e4e720656af))
* Refactor build and repository setup ([bf8acdf](https://github.com/loonghao/dcc-mcp-core/commit/bf8acdf146c533fcf5b5081c87625b226b123030))
* remove legacy Python code and fix tag format to v0.x.0 ([88b54ee](https://github.com/loonghao/dcc-mcp-core/commit/88b54ee3f5b0ef8112a199cd62cd3d4eb75b24ae))
* Remove unused modules and add path conversion functions ([fcdabb8](https://github.com/loonghao/dcc-mcp-core/commit/fcdabb8708c8e388965a6802ecacf3f48668dcf4))
* Standardize string quotation usage across the codebase ([90728f7](https://github.com/loonghao/dcc-mcp-core/commit/90728f739b178a3a46dbeeb9359f6aac4bcfe0a6))
* Update platformdirs handling in config paths ([b7d7ba9](https://github.com/loonghao/dcc-mcp-core/commit/b7d7ba9e0cb082e9f4dfef00d5e13b4a50ecfe75))


### Documentation

* Add comprehensive Sphinx documentation for DCC-MCP-Core ([d49dbaf](https://github.com/loonghao/dcc-mcp-core/commit/d49dbaf463fe2dc56aa3c51284fddb299efdf029))
* migrate from Sphinx to VitePress with i18n support ([1c4ef9c](https://github.com/loonghao/dcc-mcp-core/commit/1c4ef9cd96ef23d9c6d7c32605e4fd785324d5d7))

## v0.10.0 (2026-03-28)

### Feat

- replace pre-commit with vx prek and add justfile
- add Skills system for zero-code script registration as MCP tools

### Fix

- resolve lint errors in test files (isort, ruff format, D106/F841)
- add cross-platform shell support to justfile
- resolve isort issues and migrate CI to vx

## v0.9.0 (2026-03-24)

### Feat

- Add function adapters for Action classes

### Refactor

- Improve action manager and registry implementation
- Improve dependency injector module
- Refactor action manager and adapters

## v0.8.0 (2025-04-07)

### Feat

- Enhance action registration and classification

### Refactor

- Enhance ActionRegistry and add hooks

## v0.7.0 (2025-04-05)

### Feat

- Add Pydantic extensions and update related modules

### Refactor

- Improve test methods and update comments
- Enhance error handling and parameter management

## v0.6.0 (2025-04-03)

### Feat

- Enhance action management and DCC support

## v0.5.0 (2025-04-01)

### Feat

- Enhance ActionRegistry with DCC-specific features

## v0.4.0 (2025-03-27)

### Feat

- Restructure imports, remove unused code, and update templates

### Refactor

- Remove unused modules and add path conversion functions

## v0.3.1 (2025-03-24)

### Refactor

- Standardize string quotation usage across the codebase
- Improve action path handling and code clarity

## v0.3.0 (2025-03-23)

### Feat

- Improve imports and module interface in dcc_mcp_core
- Improve imports and module interface in dcc_mcp_core

### Refactor

- **dcc_mcp_core**: Replace plugin manager with action manager across the codebase Update references from plugin manager to action manager in imports, documentation, and tests.

## v0.2.0 (2025-03-19)

### Feat

- Add various test plugins and utilities for plugin management system

### Refactor

- Improve imports and replace hardcoded constants
- Improve code quality and functionality in multiple modules
- Update platformdirs handling in config paths

## v0.1.0 (2025-03-19)

### Feat

- Add foundational components and documentation for dcc-mcp-core

### Fix

- add Python 3.7 compatibility for importlib.metadata
- add special handling for Python 3.7 in GitHub Actions workflow
- improve GitHub Actions workflows for Windows compatibility
- update GitHub Actions workflows for better Python version compatibility
- update GitHub Actions workflows to regenerate poetry.lock before install
- update Mermaid diagrams for better GitHub compatibility and visibility

### Refactor

- Optimize imports and update workflows
- Refactor build and repository setup
