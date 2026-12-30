# 原生多语言 SDK：Rust、C/C++ ABI 与 Node.js (N-API)

除了 Python（`PyO3`）和独立的 `dccmcp` / `dcc-mcp-server` 可执行文件外，`dcc-mcp-core` 还提供**进程内原生 SDK（In-Process Native SDKs）**，方便桌面控制端、游戏引擎、C++ DCC 插件以及 Node.js / Electron 宿主在**不拉起任何 sidecar 或 CLI 子进程**的前提下，直接在宿主进程内运行 MCP Streamable HTTP + REST 服务、主线程任务泵、`FileRegistry` 实例发现与多 DCC 网关。

## 如何选择接入层？

| 宿主 / 运行时环境 | 推荐包 / Crate | 进程模型 | 典型使用方 |
| --- | --- | --- | --- |
| **Tauri v2 / Rust 桌面与引擎** | `crates/dcc-mcp-sdk` | **同进程直连**（原生 Rust `async` + `serde`） | `dcc-mcp-desktop` (`src-tauri`)、Rust 工具链、自研 Rust 引擎 |
| **C / C++ / C# 原生 DCC 插件** | `crates/dcc-mcp-ffi`（`dcc_mcp_ffi` + `dcc_mcp_abi.h`） | **同进程内嵌**（稳定 C ABI v1 + 主线程回调泵） | Unreal Engine C++ (`FTSTicker`)、Maya C++ (`OpenMaya` / `MTimerMessage`)、3ds Max C++ SDK、Houdini HDK、ZBrush DLL |
| **Node.js / Electron 宿主** | `crates/dcc-mcp-node`（`@dcc-mcp/node`，N-API v8） | **同进程内嵌**（`.node` 原生插件 + `ThreadsafeFunction`） | Electron 桌面客户端、VS Code 扩展、Node 管线服务 |
| **内嵌 Python 的 DCC** | `dcc-mcp-core`（PyPI wheel） | **同进程内嵌**（`PyO3` `_core`） | Maya Python、Blender `bpy`、Houdini `hou`、Nuke、3ds Max `pymxs` |
| **Shell / CI / 外部通用 Agent** | `dccmcp` + Gateway REST `/v1/*` | 独立 CLI / HTTP 调用 | OpenClaw、Codex CLI、Claude Code、CI 流水线 |

> [!TIP]
> **桌面客户端选型建议**
> - 如果桌面控制面基于 **Tauri v2**（例如 `dcc-mcp-desktop`），请在 `src-tauri/Cargo.toml` 中**直接依赖 `dcc-mcp-sdk`**。Tauri 打包后运行时本身就是原生 Rust 进程且不包含 Node.js 运行时，直接调用 Rust SDK 可获得零序列化损耗与完整类型安全。
> - **`dcc-mcp-ffi`** 面向 Unreal / Maya C++ / 3ds Max C++ / ZBrush 等非 Rust 原生插件宿主；**`dcc-mcp-node`** 面向需要在 Electron / Node.js 主进程内免子进程托管网关、读取本地 `FileRegistry` 文件锁或注册 JS 工具的宿主。

---

## 整体分层架构

```text
                       ┌── dcc-mcp-desktop (Tauri v2：进程内控制面 + 进程内 Gateway)
                       ├── dccmcp          (CLI 控制面，对接 Gateway REST / MCP)
  dcc-mcp-sdk ─────────┼── dcc-mcp-core    (PyO3 wheel，面向 Python DCC 插件)
  (纯 Rust 统一 SDK)    ├── dcc-mcp-ffi     (C ABI 动态库 + dcc_mcp_abi.h，面向 Unreal / C++ DCC)
                       └── dcc-mcp-node    (N-API v8 .node 插件，面向 Electron / Node.js)
```

所有语言绑定共享完全一致的底层契约：

- **共享 `FileRegistry` 与系统级文件哨兵锁**：无论实例是由 Unreal C++ (`dcc-mcp-ffi`)、Maya Python (`dcc-mcp-core`) 还是 Node.js (`@dcc-mcp/node`) 启动，都会写入同一个 `FileRegistry` 目录，并立即被 `DccControlPlane`、`dccmcp` 和 Gateway 发现与路由。
- **主线程亲和度强制校验**：声明为 `ThreadAffinity::Main`（`DCC_MCP_AFFINITY_MAIN`）的工具默认启用 `enforce_thread_affinity = true`，在 MCP `tools/call`、异步任务和 REST `POST /v1/call` 全链路中统一经由 `dcc-mcp-host::QueueDispatcher` 派发至宿主主线程执行。

---

## 1. 纯 Rust SDK (`crates/dcc-mcp-sdk`)

`dcc-mcp-sdk` **不依赖 `pyo3` 与 `clap`**，可按 Cargo features 裁剪所需模块：

| Feature | 默认开启 | 说明 |
| --- | --- | --- |
| `control-plane` | 是 | `DccControlPlane`、`DccMcpClient`、`GatewayProfileStore` 及本地 `FileRegistry` 发现 |
| `runtime` | 是 | `EmbeddedDccRuntime`、`ToolRegistrationSpec`、内嵌 MCP HTTP + REST 服务与主线程队列 |
| `marketplace` | 是 | 导出 `dcc-mcp-marketplace`（`MarketplaceService`）与 `dcc-mcp-catalog` |
| `gateway-inproc` | 否 | 提供 `ensure_inproc_gateway_or_attach`，支持在宿主 Tokio 运行时内直接托管 Gateway |
| `gateway-admin` | 否 | 为进程内 Gateway 开启 `/admin` 面板与 SQLite 持久化 |
| `auto-gateway` | 否 | 为 `EmbeddedDccRuntime` 开启多实例端口竞选 |

### 示例：Tauri 桌面端进程内网关与控制面

在 `src-tauri/Cargo.toml` 中启用 `gateway-inproc`（如需内置 `/admin` 面板可使用 `gateway-admin`）：

```toml
[dependencies]
dcc-mcp-sdk = { path = "../../dcc-mcp-core/crates/dcc-mcp-sdk", features = ["gateway-inproc"] }
```

将返回的 `GatewaySession` 保存在桌面应用全局状态（如 `tauri::Builder::manage`）中，并在应用退出时调用 `session.shutdown().await`：

```rust
use dcc_mcp_sdk::control_plane::{DccControlPlane, SearchRequest};
use dcc_mcp_sdk::gateway_host::{
    GatewaySession, InProcessGatewayConfig, ensure_inproc_gateway_or_attach,
};

pub async fn bootstrap_desktop() -> anyhow::Result<GatewaySession> {
    // 若本机 9765 尚无健康网关则在当前进程内直接启动；若已有外部守护进程则自动复用附着
    let session = ensure_inproc_gateway_or_attach(InProcessGatewayConfig::default()).await?;
    println!(
        "Gateway URL: {} (in_process={})",
        session.base_url(),
        session.is_hosted_in_process()
    );

    // 零子进程查询本机在线 DCC 实例与工具
    let cp = DccControlPlane::local_default()?;
    let inventory = cp.list_instances().await?;
    println!("在线实例数: {}", inventory["total"]);

    let hits = cp
        .search(SearchRequest {
            query: Some("spawn".into()),
            dcc_type: Some("unreal".into()),
            limit: Some(10),
            ..Default::default()
        })
        .await?;
    println!("命中工具数: {}", hits["total"]);

    // 将 `session` 存入桌面端生命周期状态，退出时再执行 `session.shutdown().await`
    Ok(session)
}
```

---

## 2. C / C++ 稳定 ABI (`crates/dcc-mcp-ffi`)

`dcc-mcp-ffi` 编译产物为 `dcc_mcp_ffi.dll`（Windows）、`libdcc_mcp_ffi.so`（Linux）、`libdcc_mcp_ffi.dylib`（macOS），配套 C99/C++17 头文件位于 [`crates/dcc-mcp-ffi/include/dcc_mcp_abi.h`](https://github.com/dcc-mcp/dcc-mcp-core/blob/main/crates/dcc-mcp-ffi/include/dcc_mcp_abi.h)。

### 编译动态库

```bash
cargo build --release -p dcc-mcp-ffi
```

### 打包与校验可重定位原生 SDK

针对目标架构编译一次后，使用 `scripts/release/package_native_sdk.py` 将动态库（Windows 下同时包含 `dcc_mcp_ffi.dll.lib` 导入库）、`include/dcc_mcp_abi.h`、可重定位 CMake 配置（`templates/native-sdk-cmake/`）、许可证声明以及带 SHA-256 的 `manifest.json` 打包：

```bash
# Windows (x86_64-pc-windows-msvc)
python scripts/release/package_native_sdk.py package \
  --platform windows-x86_64 \
  --runtime-lib target/x86_64-pc-windows-msvc/release/dcc_mcp_ffi.dll \
  --implib target/x86_64-pc-windows-msvc/release/dcc_mcp_ffi.dll.lib \
  --out-dir dist/native-sdk \
  --checksums-manifest dist/native-sdk/SHA256SUMS.txt

# 在含空格的干净临时前缀中对打包产物执行离线 C/C++ 冒烟验证
python scripts/ci/smoke_native_sdk.py \
  --archive dist/native-sdk/dcc-mcp-ffi-<version>-default-windows-x86_64.zip \
  --arch x64
```

可选 Cargo feature（`gateway-inproc`、`marketplace`）通过 `--features` 传入并记录在 `manifest.json` 的能力清单与 profile 字段中。产物门禁采用 fail-closed 策略：若 Windows 包仅含导入库 `.lib` 而缺少运行时 `.dll`、任意文件 SHA-256 不一致或缺少 CMake 配置，校验将直接失败。

下游 C/C++ 项目通过 `find_package(dcc_mcp_ffi CONFIG REQUIRED)` 链接 `dcc_mcp_ffi::dcc_mcp_ffi` 即可离线接入（参见 `examples/native-sdk-consumer/`）。Windows 下导入目标同时设置 `IMPORTED_IMPLIB` 与 `IMPORTED_LOCATION`，支持使用 `$<TARGET_RUNTIME_DLLS:...>` 自动拷贝运行时 DLL。

### 核心内存与线程安全规范

1. **跨 CRT / 分配器安全（`DccMcpBuffer`）**：Windows 下 Unreal（`FMalloc`）、Maya、3ds Max 往往与插件 DLL 使用不同的运行时堆。在 C/C++ 工具回调内请始终通过 `dcc_mcp_buffer_from_bytes_v1(...)` 构造返回缓冲区，并通过 `dcc_mcp_buffer_free_v1(&buf)` 释放所有 FFI 返回的缓冲区。
2. **Panic 边界隔离**：所有 `extern "C"` 函数内部均包含 `catch_unwind` 保护，绝不会跨 FFI 边界展开栈，异常统一转换为 `DCC_MCP_STATUS_PANIC` 与错误消息缓冲区。
3. **主线程泵机制（`DCC_MCP_AFFINITY_MAIN`）**：以 `DCC_MCP_AFFINITY_MAIN` 注册的回调绝不会在后台 HTTP 线程执行，只会在宿主主线程调用 `dcc_mcp_runtime_pump_main_thread_v1` 时同步排空执行。

### 示例：Unreal Engine C++ 插件（`GameThread` + `FTSTicker`）

```cpp
#include "dcc_mcp_abi.h"
#include "Containers/Ticker.h"
#include "Modules/ModuleManager.h"
#include <cstring>
#include <string>

static DccMcpStatus SpawnActorCallback(
    void* /*UserData*/,
    const uint8_t* /*ParamsJson*/,
    size_t /*ParamsLen*/,
    DccMcpBuffer* OutResultJson,
    DccMcpBuffer* /*OutError*/)
{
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

同样的模式可直接用于 **Maya C++ (`OpenMaya`)**（在 `initializePlugin` 中绑定 `MTimerMessage::addTimerCallback`）、**3ds Max C++ SDK** 与 **Houdini HDK**。

---

## 3. Node.js 与 Electron 原生绑定 (`crates/dcc-mcp-node` / `@dcc-mcp/node`)

针对希望在 Node.js 18+ 或 Electron 主进程内免子进程运行 `FileRegistry`、内嵌工具服务或托管本地网关的场景，可构建 `@dcc-mcp/node`（基于 ABI 稳定的 `N-API v8`）：

```bash
npm --prefix packages/dcc-mcp-node run build
npm --prefix packages/dcc-mcp-node test
```

### 示例：在 Electron / Node.js 中同进程运行网关、DCC 运行时与控制面

```js
const { DccRuntime, DccControlPlane, ensureGatewaySession } = require("@dcc-mcp/node");

async function main() {
  const gateway = await ensureGatewaySession({ port: 9765 });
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

  await runtime.start();

  const cp = new DccControlPlane({ mode: "local" });
  const hits = await cp.search({ dcc_type: "unreal", query: "focus" });
  const result = await cp.call({
    tool_slug: hits.hits[0].slug,
    arguments: { target: "HeroCharacter" },
  });
  console.log("调用结果:", result);

  await runtime.shutdown();
  await gateway.shutdown();
}

main();
```
