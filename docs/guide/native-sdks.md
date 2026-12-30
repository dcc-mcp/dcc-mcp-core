# Native SDKs: Rust, C/C++ ABI, and Node.js (N-API)

Beyond Python (`PyO3`) and the standalone `dccmcp` / `dcc-mcp-server` binaries, `dcc-mcp-core` provides **in-process native SDKs** so desktop shells, game engines, C++ DCC plugins, and Node.js / Electron hosts can run MCP Streamable HTTP + REST servers, main-thread dispatchers, `FileRegistry` discovery, and multi-DCC gateways **without spawning sidecar or CLI subprocesses**.

## Choose the Right Integration Surface

| Host / Runtime | Recommended Package | Process Model | Typical Consumers |
| --- | --- | --- | --- |
| **Tauri v2 / Rust desktop & engine** | `crates/dcc-mcp-sdk` | **In-process** (native Rust async + `serde`) | `dcc-mcp-desktop` (`src-tauri`), Rust tools, Bevy/custom Rust hosts |
| **C / C++ / C# DCC plugin** | `crates/dcc-mcp-ffi` (`dcc_mcp_ffi` + `dcc_mcp_abi.h`) | **In-process** (`cdylib` C ABI v1 + host main-thread pump) | Unreal Engine C++ (`FTSTicker`), Maya C++ (`OpenMaya` / `MTimerMessage`), 3ds Max C++ SDK, Houdini HDK, ZBrush DLL |
| **Node.js / Electron host** | `crates/dcc-mcp-node` (`@dcc-mcp/node`, N-API v8) | **In-process** (`.node` addon + `ThreadsafeFunction`) | Electron desktop apps, VS Code extensions, Node-hosted studio pipelines |
| **Python-embedded DCC** | `dcc-mcp-core` (PyPI wheel) | **In-process** (`PyO3` `_core`) | Maya Python, Blender `bpy`, Houdini `hou`, Nuke, 3ds Max `pymxs` |
| **Shell / CI / external agent** | `dccmcp` + Gateway REST `/v1/*` | Out-of-process CLI / HTTP | OpenClaw, Codex CLI, Claude Code, CI pipelines |

> [!TIP]
> **Desktop Shell Rule of Thumb**
> - If your desktop control plane is built on **Tauri v2** (such as `dcc-mcp-desktop`), depend on **`dcc-mcp-sdk` directly in `src-tauri/Cargo.toml`**. Tauri's backend is already native Rust and ships no Node.js runtime in production—going through C FFI or `.node` adds unnecessary marshalling.
> - Reserve **`dcc-mcp-ffi`** for C/C++/C# hosts (Unreal, Maya C++, 3ds Max C++, ZBrush) and **`dcc-mcp-node`** for Electron / Node.js hosts that need zero-subprocess `FileRegistry`, embedded runtimes, or in-process gateway hosting.

---

## Architecture Overview

```text
                       ┌── dcc-mcp-desktop (Tauri v2: in-process control plane + gateway)
                       ├── dccmcp          (CLI control plane over Gateway REST / MCP)
  dcc-mcp-sdk ─────────┼── dcc-mcp-core    (PyO3 wheel for Python DCCs)
  (Pure-Rust Core SDK) ├── dcc-mcp-ffi     (C ABI cdylib + dcc_mcp_abi.h for Unreal / C++ DCCs)
                       └── dcc-mcp-node    (N-API v8 .node addon for Electron / Node.js)
```

All surfaces share the exact same underlying contracts:

- **Shared `FileRegistry` & OS sentinel locks**: an Unreal C++ plugin using `dcc-mcp-ffi`, a Maya Python plugin using `dcc-mcp-core`, and a Node.js tool host using `@dcc-mcp/node` all register into the same `FileRegistry` directory and are immediately routable by `DccControlPlane`, `dccmcp`, and the elected Gateway.
- **Audited Main-Thread Affinity**: tools marked `ThreadAffinity::Main` (`DCC_MCP_AFFINITY_MAIN`) are enforced by `enforce_thread_affinity = true` and routed onto `dcc-mcp-host::QueueDispatcher` across MCP `tools/call`, async jobs, and REST `POST /v1/call`.

---

## 1. Pure-Rust SDK (`crates/dcc-mcp-sdk`)

`dcc-mcp-sdk` has **zero `pyo3` and zero `clap` dependencies**, making it lightweight to embed into any Cargo project.

### Cargo Features

| Feature | Default | Description |
| --- | --- | --- |
| `control-plane` | Yes | `DccControlPlane`, `DccMcpClient`, `GatewayProfileStore`, and local `FileRegistry` discovery |
| `runtime` | Yes | `EmbeddedDccRuntime`, `ToolRegistrationSpec`, MCP Streamable HTTP + REST server, and main-thread `QueueDispatcher` |
| `marketplace` | Yes | Re-exports `dcc-mcp-marketplace` (`MarketplaceService`) and `dcc-mcp-catalog` |
| `gateway-inproc` | No | `ensure_inproc_gateway_or_attach` + `InProcessGatewayConfig` for hosting the multi-DCC gateway in-process |
| `gateway-admin` | No | Enables the embedded `/admin` UI and SQLite persistence on `gateway-inproc` |
| `auto-gateway` | No | Enables per-DCC first-wins gateway election inside `EmbeddedDccRuntime` |

### Example: Tauri Desktop Control Plane + In-Process Gateway

Enable `gateway-inproc` (or `gateway-admin` to embed `/admin`) in `src-tauri/Cargo.toml`:

```toml
[dependencies]
dcc-mcp-sdk = { path = "../../dcc-mcp-core/crates/dcc-mcp-sdk", features = ["gateway-inproc"] }
```

Keep the returned `GatewaySession` in Tauri app state (`tauri::Builder::manage`) for the lifetime of the desktop process and call `session.shutdown().await` on exit:

```rust
use dcc_mcp_sdk::control_plane::{DccControlPlane, SearchRequest};
use dcc_mcp_sdk::gateway_host::{
    GatewaySession, InProcessGatewayConfig, ensure_inproc_gateway_or_attach,
};

pub async fn bootstrap_desktop() -> anyhow::Result<GatewaySession> {
    // Hosts the gateway on 127.0.0.1:9765 in-process, or attaches if a daemon already owns :9765.
    let session = ensure_inproc_gateway_or_attach(InProcessGatewayConfig::default()).await?;
    println!(
        "Gateway ready at {} (in_process={})",
        session.base_url(),
        session.is_hosted_in_process()
    );

    // Query live DCC instances and search tools in-process (no dccmcp child process).
    let cp = DccControlPlane::local_default()?;
    let inventory = cp.list_instances().await?;
    println!("Live instances: {}", inventory["total"]);

    let hits = cp
        .search(SearchRequest {
            query: Some("spawn".into()),
            dcc_type: Some("unreal".into()),
            limit: Some(10),
            ..Default::default()
        })
        .await?;
    println!("Search hits: {}", hits["total"]);

    // Store `session` in desktop app state and call `session.shutdown().await` when exiting.
    Ok(session)
}
```

### Example: Embedded Rust Host Runtime with Main-Thread Pump

```rust
use dcc_mcp_sdk::runtime::{EmbeddedDccConfig, EmbeddedDccRuntime, ToolRegistrationSpec};
use serde_json::json;

pub async fn run_host() -> anyhow::Result<()> {
    let runtime = EmbeddedDccRuntime::new(
        EmbeddedDccConfig::new("unreal")
            .with_dcc_version("5.5.1")
            .with_scene("/Game/Maps/Main.umap"),
    )?;

    runtime.register_tool(
        ToolRegistrationSpec::new("unreal_actor__spawn", "Spawn an actor on GameThread")
            .main_thread()
            .with_input_schema(json!({
                "type": "object",
                "required": ["actor_class"],
                "properties": { "actor_class": { "type": "string" } }
            })),
        |params| Ok(json!({ "spawned": params["actor_class"] })),
    )?;

    let started = runtime.start().await?;
    // Inside your host's main/UI/game loop tick:
    let _outcome = started.pump_main_thread(16);

    started.shutdown().await;
    Ok(())
}
```

---

## 2. C / C++ Stable ABI (`crates/dcc-mcp-ffi`)

`dcc-mcp-ffi` compiles to `dcc_mcp_ffi.dll` (Windows), `libdcc_mcp_ffi.so` (Linux), and `libdcc_mcp_ffi.dylib` (macOS), paired with the C99/C++17 header [`crates/dcc-mcp-ffi/include/dcc_mcp_abi.h`](https://github.com/dcc-mcp/dcc-mcp-core/blob/main/crates/dcc-mcp-ffi/include/dcc_mcp_abi.h).

### Build the Shared Library

```bash
cargo build --release -p dcc-mcp-ffi
```

### Package & Verify the Relocatable Native SDK

After building once for the target triple, package the shared library (plus the
Windows import library `dcc_mcp_ffi.dll.lib`), `include/dcc_mcp_abi.h`,
relocatable CMake config (`templates/native-sdk-cmake/`), license notices, and a
SHA-256 `manifest.json`:

```bash
# Windows (x86_64-pc-windows-msvc)
python scripts/release/package_native_sdk.py package \
  --platform windows-x86_64 \
  --runtime-lib target/x86_64-pc-windows-msvc/release/dcc_mcp_ffi.dll \
  --implib target/x86_64-pc-windows-msvc/release/dcc_mcp_ffi.dll.lib \
  --out-dir dist/native-sdk \
  --checksums-manifest dist/native-sdk/SHA256SUMS.txt

# Verify the exact archive from a clean relocated prefix containing spaces
python scripts/ci/smoke_native_sdk.py \
  --archive dist/native-sdk/dcc-mcp-ffi-<version>-default-windows-x86_64.zip \
  --arch x64
```

Optional Cargo features (`gateway-inproc`, `marketplace`) can be passed via
`--features gateway-inproc` so `manifest.json` records the exact capability set
and profile name. The artifact gate fails closed if the Windows import `.lib`
is present without the runtime `.dll`, if any SHA-256 digest drifts, or if the
CMake package metadata is missing.

Downstream C/C++ projects consume the unpacked SDK out-of-tree via
`find_package(dcc_mcp_ffi CONFIG REQUIRED)` and link
`dcc_mcp_ffi::dcc_mcp_ffi` (see `examples/native-sdk-consumer/`). On Windows,
the imported shared target sets both `IMPORTED_IMPLIB` and `IMPORTED_LOCATION`
so consumers stage the runtime DLL with `$<TARGET_RUNTIME_DLLS:...>`.

### Key Safety & Memory Rules

1. **Cross-CRT Heap Safety (`DccMcpBuffer`)**: Unreal Engine (`FMalloc`), Maya, and 3ds Max often link different C/C++ heaps than a plugin DLL on Windows. Inside `DccMcpToolCallbackV1`, always allocate `out_result_json` / `out_error` via `dcc_mcp_buffer_from_bytes_v1(...)`, and always release buffers returned by FFI calls via `dcc_mcp_buffer_free_v1(&buf)`.
2. **Panic Containment**: Every `extern "C"` entry point catches Rust panics and converts them into `DCC_MCP_STATUS_PANIC` with a diagnostic message in `out_error`—Rust panics never unwind across the C/C++ boundary.
3. **Main-Thread Execution (`DCC_MCP_AFFINITY_MAIN`)**: Callbacks registered with `DCC_MCP_AFFINITY_MAIN` never execute on HTTP worker threads; they run exclusively on the thread invoking `dcc_mcp_runtime_pump_main_thread_v1`.

### Example: Unreal Engine C++ Module (`FTSTicker` on `GameThread`)

```cpp
#include "dcc_mcp_abi.h"
#include "Containers/Ticker.h"
#include "Modules/ModuleManager.h"
#include <cstring>
#include <string>

static DccMcpStatus SpawnActorCallback(
    void* /*UserData*/,
    const uint8_t* ParamsJson,
    size_t ParamsLen,
    DccMcpBuffer* OutResultJson,
    DccMcpBuffer* /*OutError*/)
{
    // Guaranteed to execute on Unreal's GameThread during Tick!
    check(IsInGameThread());
    const std::string Reply = R"({"spawned":true,"thread":"GameThread"})";
    return dcc_mcp_buffer_from_bytes_v1(
        reinterpret_cast<const uint8_t*>(Reply.data()),
        Reply.size(),
        OutResultJson);
}

class FDccMcpUnrealModule : public IModuleInterface {
    DccMcpRuntimeHandle* Runtime = nullptr;
    FTSTicker::FDelegateHandle TickHandle;

public:
    void StartupModule() override {
        DccMcpBuffer Err{};
        const char* Opts = R"({"dcc_type":"unreal","dcc_version":"5.5","display_name":"UE5-Editor"})";
        if (dcc_mcp_runtime_create_v1(
                reinterpret_cast<const uint8_t*>(Opts), std::strlen(Opts), &Runtime, &Err) != DCC_MCP_STATUS_OK) {
            dcc_mcp_buffer_free_v1(&Err);
            return;
        }

        const char* Spec = R"({"name":"unreal_level__spawn_actor","description":"Spawn actor on GameThread"})";
        dcc_mcp_runtime_register_tool_v1(
            Runtime,
            reinterpret_cast<const uint8_t*>(Spec),
            std::strlen(Spec),
            DCC_MCP_AFFINITY_MAIN,
            &SpawnActorCallback,
            nullptr,
            nullptr,
            &Err);
        dcc_mcp_buffer_free_v1(&Err);

        DccMcpBuffer Endpoint{};
        dcc_mcp_runtime_start_v1(Runtime, &Endpoint, &Err);
        dcc_mcp_buffer_free_v1(&Endpoint);
        dcc_mcp_buffer_free_v1(&Err);

        TickHandle = FTSTicker::GetCoreTicker().AddTicker(
            FTickerDelegate::CreateLambda([this] (float /*DeltaTime*/) {
                size_t Executed = 0;
                DccMcpBuffer PumpErr{};
                dcc_mcp_runtime_pump_main_thread_v1(Runtime, 16, &Executed, &PumpErr);
                dcc_mcp_buffer_free_v1(&PumpErr);
                return true;
            }));
    }

    void ShutdownModule() override {
        FTSTicker::GetCoreTicker().RemoveTicker(TickHandle);
        DccMcpBuffer Err{};
        dcc_mcp_runtime_shutdown_v1(Runtime, &Err);
        dcc_mcp_buffer_free_v1(&Err);
        dcc_mcp_runtime_destroy_v1(&Runtime);
    }
};
```

The exact same C ABI pattern maps cleanly onto **Maya C++ (`OpenMaya`)** via `MTimerMessage::addTimerCallback` inside `initializePlugin` / `uninitializePlugin`, **3ds Max C++ SDK** via main-thread Win32/Qt timers, and **Houdini HDK** event-loop hooks.

---

## 3. Node.js & Electron Addon (`crates/dcc-mcp-node` / `@dcc-mcp/node`)

For Node.js 18+ and Electron applications that need in-process `FileRegistry` inspection, embedded JS tool servers, or in-process Gateway hosting without spawning `dccmcp`, build `@dcc-mcp/node` (`N-API v8`, ABI-stable across Node and Electron releases):

```bash
npm --prefix packages/dcc-mcp-node run build
npm --prefix packages/dcc-mcp-node test
```

### Example: In-Process Runtime, Control Plane, and Gateway in Node.js / Electron

```js
const { DccRuntime, DccControlPlane, ensureGatewaySession } = require("@dcc-mcp/node");

async function main() {
  // 1. Ensure an in-process Gateway on :9765 (or attach if one is already running)
  const gateway = await ensureGatewaySession({ port: 9765 });
  console.log("Gateway:", gateway.info());

  // 2. Expose a JS-scripted DCC / creative host runtime in-process
  const runtime = new DccRuntime({
    dcc_type: "unreal",
    scene: "/Game/Maps/LookDev.umap",
    dcc_version: "5.5.1",
  });

  runtime.registerTool(
    {
      name: "unreal_camera__focus",
      description: "Focus active viewport camera on target actor",
      input_schema: {
        type: "object",
        required: ["target"],
        properties: { target: { type: "string" } },
      },
    },
    async ({ target }) => ({ focused: true, target })
  );

  const info = await runtime.start();
  console.log("Embedded MCP URL:", info.mcp_url);

  // 3. Discover and invoke via in-process DccControlPlane (no child_process.spawn)
  const cp = new DccControlPlane({ mode: "local" });
  const hits = await cp.search({ dcc_type: "unreal", query: "focus" });
  const result = await cp.call({
    tool_slug: hits.hits[0].slug,
    arguments: { target: "HeroCharacter" },
  });
  console.log("Call result:", result);

  await runtime.shutdown();
  await gateway.shutdown();
}

main();
```
