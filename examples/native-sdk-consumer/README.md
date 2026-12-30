# Native SDK Out-of-Tree Consumers (`dcc-mcp-ffi`)

Minimal standalone **C** and **C++17** consumers that link against a packaged,
relocated `dcc-mcp-ffi` native SDK via `find_package(dcc_mcp_ffi CONFIG REQUIRED)`.
Neither project references the `dcc-mcp-core` source tree or invokes Cargo.

## Layout

- `c/` — C11 consumer linking `dcc_mcp_ffi::dcc_mcp_ffi`
- `cpp/` — C++17 consumer linking `dcc_mcp_ffi::dcc_mcp_ffi`

On Windows, both `CMakeLists.txt` files stage runtime DLLs next to the built
executable with `$<TARGET_RUNTIME_DLLS:...>`, so running the executable does not
require the SDK `bin/` directory on `PATH`.

## Offline Configure, Build, and Run

Point `CMAKE_PREFIX_PATH` at an extracted SDK prefix (including paths with
spaces):

```bash
cmake -S examples/native-sdk-consumer/c -B "build/c consumer" \
  -DCMAKE_PREFIX_PATH="/path/to/relocated sdk/dcc-mcp-ffi-<version>-default-linux-x86_64"
cmake --build "build/c consumer" --config Release
"./build/c consumer/dcc_mcp_ffi_c_consumer"
```

Repeat with `examples/native-sdk-consumer/cpp` for the C++17 consumer.

## Automated Relocation Smoke

To verify a packaged archive from a clean temporary prefix containing spaces
(including a stripped Windows `PATH` with no inherited SDK DLL directory):

```bash
python scripts/ci/smoke_native_sdk.py --archive dist/dcc-mcp-ffi-<version>-<profile>-<platform>.zip
```
