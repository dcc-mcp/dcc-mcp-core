# 适配器安装生命周期

适配器安装程序通常在其正在更新的 DCC 进程内运行。在 Windows 上，导入 `dcc_mcp_core._core` 会加载 `_core.pyd`；该原生模块会保持锁定状态直到进程退出，因此在删除适配器捆绑的包树时，卸载或升级可能会失败。

对于必须保持导入轻量级的安装程序和卸载程序代码，请使用 `dcc_mcp_core.deployment`。该命名空间仅使用 Python 标准库，不会导入 `_core`；`dcc_mcp_core.install_lifecycle` 保留为兼容别名。

## 面板绑定前确认本宿主的 sidecar

宿主每次启动 sidecar 时，通过 `build_sidecar_command(instance_id=...)` 提供新的完整 UUID，保留启动契约和实际子进程的 `Popen` 句柄。请求的 UUID 不等于已注册。后台线程调用 `dcc_mcp_core.deployment.confirm_sidecar_registration(contract, process)`，只接受启动时指定注册目录中的唯一匹配行：UUID、DCC 类型、角色、宿主和子进程 PID、宿主 RPC、调度就绪状态、进程存活和 30 秒内的心跳（含 Rust 的独立心跳文件）都必须匹配。证据不足时返回 `None`，不搜索旧目录或按焦点、PID 猜测。

这是一次性路由提示，不是授权。仅使用宿主监督器持有的启动信息，不接受网页提交的路径或句柄；回到 UI 时再次核对启动代次，丢弃已卸载或替换的回调。工具执行前仍由 Gateway 重新验证实例与授权。

## Rez 部署布局

启动 DCC 前，先在当前 Rez 环境中解析 `dcc_mcp_core`、`dcc_mcp_server` 和适配器包。Rez 会通过 `REZ_<PACKAGE>_ROOT` 发布每个包的根目录；引导辅助函数会将这些根目录转换为 sidecar 或网关所需的 `PYTHONPATH` 与 `PATH`：

```python
from dcc_mcp_core.deployment import resolve_deployment_layout

layout = resolve_deployment_layout(adapter_package="dcc_mcp_maya")

python_paths = layout["environment"]["prepend"]["PYTHONPATH"]
path_entries = layout["environment"]["prepend"]["PATH"]
```

辅助工具读取 `REZ_DCC_MCP_CORE_ROOT`、`REZ_DCC_MCP_SERVER_ROOT` 和 `REZ_DCC_MCP_MAYA_ROOT` 等变量。应将解析后的 Rez 环境视为部署契约，不要在适配器启动脚本中写入工作站专用的包缓存路径。

### 封闭解析

`PYTHONPATH` 只是前置追加，并非独占：如果宿主的 `sys.path` 上仍保留用户级
site 目录，那么任何不在解析结果里的 `dcc_mcp_*` 模块都会从该未纳管目录被
导入。因此布局同时会设置 `PYTHONNOUSERSITE=1`，让解析保持封闭。启动宿主时
请应用完整的 `environment` 区块（`prepend` **与** `set`）：

```python
import os

layout = resolve_deployment_layout(adapter_package="dcc_mcp_maya")
os.environ["PYTHONPATH"] = os.pathsep.join(
    [*layout["environment"]["prepend"]["PYTHONPATH"], os.environ.get("PYTHONPATH", "")]
)
os.environ["PATH"] = os.pathsep.join(
    [*layout["environment"]["prepend"]["PATH"], os.environ.get("PATH", "")]
)
os.environ.update(layout["environment"]["set"])
```

若宿主确实需要用户级 site 目录里的包，可在传入环境中设置
`DCC_MCP_ALLOW_USER_SITE=1` 退出该行为。

宿主报告版本异常时，有两点值得先检查：

- `dcc-mcp-server` 必须与 `dcc-mcp-core` 来自同一发布批次。网关引导会先按
  `PATH`（即解析后的环境）查找二进制，只有在找不到时才回退到
  `dcc_mcp_server` Python 包；回退版本的 `major.minor` 与 core 不一致时，每
  个进程记录一次 warning。该检查只针对回退路径：来自 `PATH` 的二进制没有可
  导入的版本信息，拿包版本去比对只会指向一个不会被执行的副本。可用
  `DCC_MCP_SERVER_BIN` 显式覆盖查找结果。
- `dccmcp` / `dcc-mcp-cli` · [Standalone CLI](https://github.com/dcc-mcp/dcc-mcp-cli)
  · [Python package](https://pypi.org/project/dcc-mcp-cli/) · `dcc_mcp_cli.binary_path()`.

## 轻量 sidecar 启动

DCC 插件可以在应用启动钩子里构造或启动每个 DCC 对应的 sidecar，
不导入 `_core`，也不阻塞主进程：

```python
from dcc_mcp_core.deployment import launch_sidecar

result = launch_sidecar(
    dcc_type="maya",
    host_rpc="commandport://127.0.0.1:6000",
    display_name="Maya-Anim",
    adapter_version="1.2.3",
)
```

对于 DCC 插件内的启动钩子，可以省略 `watch_pid`；helper 会把 sidecar
绑定到当前进程 id。只有外部 supervisor 代替 DCC host 启动 sidecar 时，
才需要显式传 `watch_pid`。module CLI 的 `sidecar-command` 与
`launch-sidecar` 仍要求显式 `--watch-pid`，因为 CLI 进程本身不是 DCC host。

`launch_sidecar()` 默认使用 `subprocess.Popen`，分离 stdin，并把
stdout/stderr 写入 `<registry_dir>/logs` 下的日志文件。返回值里的
`stdio` 对象包含 `stdout_path` 与 `stderr_path`；如果 supervisor
需要接管日志目录，传 `stdio_log_dir=...`，只有在另一个进程管理器已经
接管这些流时才使用 `capture_stdio=False` 或 CLI `--no-stdio-log`。
需要后续终止子进程的 adapter supervisor 可以传 `return_process=True`，
让返回 dict 带上 `subprocess.Popen` handle；CLI/JSON 调用方必须保持默认值，
因为这个 handle 不能序列化。返回值里的 `server_binary` 对象会记录 sidecar
二进制命令、配置来源、可解析路径，以及有界 `--version` 输出或探测错误，
因此启动日志能直接说明本次使用了哪个 `dcc-mcp-server`。
子进程运行 `dcc-mcp-server sidecar`，在共享 `FileRegistry` 写入
`per-dcc-sidecar` 行，除非传入 `no_ensure_gateway=True`，否则会确保
机器级 gateway daemon 已启动；当绑定的 `watch_pid` 对应的 DCC 进程退出时，
sidecar 也会退出。若适配器希望把 argv 交给工作室自己的进程 supervisor，
使用 `build_sidecar_command()`。两个 helper 都会返回 `readiness_selector`、
`readiness_argv` 和 `readiness_command`，安装器无需重新推导 registry
路径或 host RPC 筛选条件，就能运行对应的轻量 readiness 检查。
`readiness_command` 会优先使用 `DCC_MCP_PYTHON_EXECUTABLE`；如果当前
DCC 的 `sys.executable` 是 GUI host binary 而不是命令行 Python，
请优先把 `readiness_argv` 交给适配器自己的 Python runner：

两个 helper 还会返回 `dispatch_contract`，说明 host RPC scheme、URI 形状
是否有效、是否为 test-only，以及是否可能达到 dispatch-ready。installer
或 startup code 需要在启动前 fail-fast 时，传
`require_dispatch_capable=True`（CLI 为 `--require-dispatch-capable`），
这样 malformed 或不可调用的 sidecar 不会被当作 ready 路径。默认仍保持
宽松，未知 scheme 仍可注册 diagnostic row 供 operator 排查。

这个子进程的 Rust 实现位于 `dcc-mcp-sidecar` crate。适配器启动 helper
仍然故意输出稳定的 `dcc-mcp-server sidecar` 命令，因此已有 installer 和
release asset 不需要改成新的二进制名称。

注册成功并不等于工具已经可以派发。Generic sidecar 只有在
`--host-rpc` URI 命中已支持的 `HostRpcClient`、该 client 成功连接到 DCC、
并且 registry 行发布 `metadata.dispatch_status=ready` 与可用
`metadata.mcp_url` 后才可调用。启动失败时，row 仍会保留供运维排障，
但会标记 `metadata.dispatch_status=unavailable`，并写入 `failure_stage` /
`failure_reason`，也可能继续发布 `metadata.mcp_url` 作为结构化诊断端点。
在 `dispatch_status=ready` 之前，不要把这个 URL 当作可路由端点：它的
`/v1/readyz` 会返回 dispatcher false，`tools/call` 会返回启动失败的
transport-error envelope。Gateway `GET /v1/readyz` 也会在每个 instance row
中镜像 `dispatch`，并提供 dispatch-ready 计数，因此 launcher 可以区分
“DCC 进程已列出”和“sidecar dispatcher 真的可调用”。

对于 `commandport://`、`qtserver://` 和 `ws://` 这类受支持的真实 host RPC
scheme，只要父 DCC 进程仍然存活，sidecar 会持续重试；当 DCC 侧 bridge
后续接受连接时，同一个 listener 会替换为已连接 dispatcher，并把 registry
row 提升为 `dispatch_status=ready`。适配器插件仍然必须暴露真正连接到 DCC
dispatcher 或 skills 的 host RPC bridge；`launch_sidecar()` 只负责启动与
守护 sidecar 进程。`stub://` 只用于测试和占位实验：即使 stub transport
可以“连接”，sidecar 默认仍会保持 `dispatch_status=unavailable`，适配器不应
用它证明启动 ready。

```python
from dcc_mcp_core.deployment import build_sidecar_command

contract = build_sidecar_command(
    dcc_type="houdini",
    host_rpc="qtserver://127.0.0.1:7001",
    registry_dir=r"C:\dcc-mcp\registry",
    require_dispatch_capable=True,
)
command = contract["command"]
env_updates = contract["environment"]["set"]
```

如果启动钩子运行在后台线程，或当前调用来自安装器/supervisor，
`launch_sidecar()` 也可以在同一次调用中执行有界 readiness 检查：

```python
result = launch_sidecar(
    dcc_type="maya",
    host_rpc="commandport://127.0.0.1:6000",
    liveness_check_secs=1.0,
    wait_ready_timeout_secs=5,
    probe_tool="maya_diagnostics__ping",
)
ready = result.get("readiness", {})
```

不传 `wait_ready_timeout_secs` 时仍保持非阻塞启动语义。
不运行在 DCC 进程内部的外部 supervisor 必须显式传
`watch_pid=current_dcc_pid`；DCC 插件内的启动钩子应保留默认值。
Python API 为 DCC UI 启动钩子保留 `liveness_check_secs=0.0` 默认值；但
module CLI 的 `launch-sidecar` 默认做 1 秒进程早退检查，因为它通常由
installer 或 supervisor 调用。只有当其他 supervisor 已经负责该检查时，
才传 `--liveness-check-secs 0` 关闭。若 sidecar 在这个窗口内退出，helper
会返回 `success=false`、`status="exited"`、
`reason="sidecar_exited_during_startup"`、退出码以及 stdio 日志路径。
这样 “gateway health OK，但 sidecar 随后立刻退出” 会被提升为明确启动失败。
只有在 helper 尚未建模某个 sidecar flag 时才使用
`extra_args=[...]`；CLI 中如果 raw 参数本身以 `--` 开头，请写成
`--extra-sidecar-arg=--flag-name`。

## 导入轻量级预检

```python
from dcc_mcp_core.deployment import inspect_install_root

diagnostic = inspect_install_root(r"C:\Users\me\Documents\3dsMax\scripts\dcc_mcp_3dsmax")
if diagnostic["requires_restart"]:
    schedule_deferred_cleanup(diagnostic)
```

`inspect_install_root()` 检查当前进程中已加载的模块。如果安装根目录下的原生工件已加载，它会返回：

```json
{
  "status": "requires_restart",
  "requires_restart": true,
  "locked_path": "C:\\...\\dcc_mcp_core\\_core.pyd",
  "recommended_next_action": "Defer cleanup until the DCC host restarts, then remove or replace the install root."
}
```

## 注册表查询和伴生进程停止

安装程序可以检查共享的 FileRegistry，而无需创建任何 Rust 支持的对象：

```python
from dcc_mcp_core.deployment import query_runtime_state
from dcc_mcp_core.deployment import stop_runtime_entries

state = query_runtime_state(dcc_type="3dsmax", role="per-dcc-sidecar")
stop = stop_runtime_entries(dcc_type="3dsmax")
```

对于 sidecar，标准化后的每个 entry 会在顶层暴露 `dispatch_status`、
`dispatch_ready`、`host_rpc_uri`、`host_rpc_scheme`、`failure_stage` 和
`failure_reason`，以兼容既有调用方。新的安装器和启动钩子也可以读取
嵌套的 `dispatch` 对象（`reported`、`status`、`ready`、
`ready_at_unix`、`host_rpc_uri`、`host_rpc_scheme`、`failure_stage` 和
`failure_reason`）。启动钩子可以在 `launch_sidecar()` 后轮询
`dispatch.ready=True`，且无需导入 `_core`。Daemon-backed sidecar 和
Python `DccServerBase` adapter 还会发布 `gateway_runtime_mode` 和
`gateway_guardian_enabled`，方便运维确认该行是否真的参与独立 gateway
的自恢复。Gateway Admin 也会在
`GET /admin/api/workers` 中暴露同一组 sidecar readiness 字段：
`dispatch_status`、`dispatch_ready`、`host_rpc_uri`、`host_rpc_scheme`、
`failure_stage` 和 `failure_reason`，方便运维区分“已注册但不可调用”
与 gateway 路由故障；同时也会镜像 `gateway_runtime_mode` 和
`gateway_guardian_enabled`，用于观察 guardian/self-recovery 模式。
Gateway 实例表面（`gateway://instances`、`GET /v1/instances` 和
`/admin/api/instances`）也会暴露嵌套的 `dispatch` 对象，包含
`reported`、`status`、`ready`、host RPC 元数据与失败元数据，用于同样的区分。

默认情况下，`stop_runtime_entries()` 仅定位发布 `metadata.sidecar_pid` 的行。除非显式传递 `include_host_processes=True`，否则不会终止父 DCC 进程。

## 混合运行时版本计划

网关可以同时看到多个 DCC 运行时。例如，Maya 可能仍在运行旧的伴生进程，而 3ds Max 已经启动了更新的版本。独立处理每个注册的实例，并从注册表元数据规划重启：

```python
from dcc_mcp_core.deployment import plan_runtime_updates
from dcc_mcp_core.deployment import query_runtime_state

state = query_runtime_state()
plan = plan_runtime_updates(
    state,
    target_versions={
        "core": "0.17.21",
        "server": "0.17.21",
        "adapter": "1.2.0",
    },
)
```

`ServiceEntry.version` 是 DCC 应用程序的版本，如 `Maya 2026` 或 `Photoshop 25.9`；它不是 `dcc-mcp-core` 包版本。运行时行必须通过元数据键发布包版本，如 `dcc_mcp_core_version`、`dcc_mcp_server_version` 和 `adapter_version`。当缺少包元数据时，`plan_runtime_updates()` 报告 `action=verify_runtime_metadata` 而不是将 DCC 应用版本视为包版本。

每个计划行报告组件漂移和重启操作：

```json
{
  "dcc_type": "maya",
  "action": "restart_sidecar",
  "restart_scope": "sidecar",
  "stale_components": ["core", "server", "adapter"],
  "recommended_next_action": "Stop the registered sidecar, restart it from the target deployment, then re-run MCP readiness."
}
```

当 `sidecar_pid` 存在时，管理界面应将 `action=restart_sidecar` 渲染为安全的伴生进程重启按钮。如果行报告 `manual_restart_required`，则运行时由宿主拥有，必须重启 DCC 进程后才能重置或期望 MCP 调用使用更新的代码。如果行报告 `verify_runtime_metadata`，则注册表行缺少足够的包版本元数据来安全决策；在假定其使用目标部署之前，请验证或重启该运行时。

在任何停止或重启之后，使用实例 MCP 端点验证就绪性，并在发送重置调用之前刷新网关注册表状态。

网关管理 JSON 已在每个实例上公开这些操作员提示：

```json
{
  "lifecycle": {
    "role": "per-dcc-sidecar",
    "owner": "release-smoke-test",
    "session": "test",
    "sidecar_pid": 31337,
    "supports_safe_stop": true,
    "safe_stop_url": "http://127.0.0.1:19000/safe-stop",
    "safe_stop_method": "POST",
    "restartable": true,
    "restart_command": "rez-env dcc_mcp_maya -- maya-sidecar"
  }
}
```

启动自己的 DCC 进程的发布冒烟测试应发布稳定的公共生命周期元数据（`owner`、`session`），并在支持时发布 `safe_stop_url` 回调。网关和 `dccmcp stop-instance` 仅将安全停止请求转发到该显式回调，从不直接终止进程。

## 安全删除或替换

```python
from dcc_mcp_core.deployment import safe_remove_tree
from dcc_mcp_core.deployment import safe_replace_tree

removed = safe_remove_tree(install_root)
replaced = safe_replace_tree(staged_payload, install_root)
```

当预检通过时，两个辅助工具都会尝试立即清理。如果 Windows 报告原生文件锁定，结果会为延迟启动钩子进行结构化：

```json
{
  "status": "requires_restart",
  "requires_restart": true,
  "locked_path": "C:\\...\\_core.pyd",
  "reason": "windows_file_lock",
  "deferred_operation": {
    "operation": "remove_tree",
    "path": "C:\\...\\dcc_mcp_3dsmax"
  }
}
```

当 DCC 特定的安装程序需要仅 JSON 的控制路径时，使用专用控制台入口。
`python -m dcc_mcp_core.install_lifecycle` 继续作为兼容别名：

```bash
dcc-mcp-install-lifecycle inspect C:\path\to\adapter
dcc-mcp-install-lifecycle stop --dcc-type 3dsmax
dcc-mcp-install-lifecycle layout --adapter-package dcc_mcp_maya
dcc-mcp-install-lifecycle sidecar-command --dcc maya --host-rpc commandport://127.0.0.1:6000 --watch-pid 12345
dcc-mcp-install-lifecycle launch-sidecar --dcc maya --host-rpc commandport://127.0.0.1:6000 --watch-pid 12345
dcc-mcp-install-lifecycle plan-update --target-version core=0.17.21 --target-version server=0.17.21
dcc-mcp-install-lifecycle prepare-update --dcc-type maya --target-version core=0.17.21 --target-version server=0.17.21
dcc-mcp-install-lifecycle remove C:\path\to\adapter
```
