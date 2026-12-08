fn main() {
    // Build scripts execute on the host; only the output target decides whether to embed PE resources.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    const ICON: &str = "assets/server.ico";
    println!("cargo:rerun-if-changed={ICON}");

    // winresource inherits the string and numeric file/product versions from Cargo.
    winresource::WindowsResource::new()
        .set_icon(ICON)
        .set_language(0x0409) // English (United States)
        .set("CompanyName", "DCC-MCP")
        .set("ProductName", "DCC-MCP")
        .set("FileDescription", "DCC-MCP Server")
        .set("InternalName", "dcc-mcp-server")
        .set("OriginalFilename", "dcc-mcp-server.exe")
        .compile_for("dcc-mcp-server")
        .expect("failed to embed the Windows icon and version information in dcc-mcp-server.exe");
}
