fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    // Ensure macOS cdylib carries a relocatable @rpath install_name instead of
    // baking the build-tree absolute path into LC_ID_DYLIB.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-cdylib-link-arg=-Wl,-install_name,@rpath/libdcc_mcp_ffi.dylib");
    }
}
