//! `--metadata-file` is the capability adapters probe for: they pass it only
//! when `dcc-mcp-server sidecar --help` lists it, so the flag, its value, and
//! its environment fallback are part of the public CLI contract.

use std::path::PathBuf;

use clap::{CommandFactory as _, Parser as _};
use dcc_mcp_sidecar::SidecarArgs;

#[derive(clap::Parser)]
#[command(name = "dcc-mcp-server")]
enum Cli {
    Sidecar(SidecarArgs),
}

const ENV: &str = "DCC_MCP_SIDECAR_METADATA_FILE";

fn parse(extra: &[&str]) -> SidecarArgs {
    let mut argv = vec![
        "dcc-mcp-server",
        "sidecar",
        "--dcc",
        "maya",
        "--host-rpc",
        "qtserver://127.0.0.1:7001",
        "--watch-pid",
        "4242",
    ];
    argv.extend_from_slice(extra);
    match Cli::try_parse_from(argv).unwrap() {
        Cli::Sidecar(args) => args,
    }
}

#[test]
fn metadata_file_is_advertised_and_parsed_from_flag_or_environment() {
    let mut command = Cli::command();
    let help = command
        .find_subcommand_mut("sidecar")
        .unwrap()
        .render_long_help()
        .to_string();
    assert!(help.contains("--metadata-file <PATH>"), "{help}");
    assert!(help.contains(ENV), "{help}");

    // SAFETY: this is the only test in this binary, so nothing reads the
    // environment concurrently.
    unsafe { std::env::remove_var(ENV) };
    assert_eq!(parse(&[]).metadata_file, None);
    assert_eq!(
        parse(&["--metadata-file", "native-mcp.json"]).metadata_file,
        Some(PathBuf::from("native-mcp.json"))
    );

    unsafe { std::env::set_var(ENV, "from-env.json") };
    assert_eq!(
        parse(&[]).metadata_file,
        Some(PathBuf::from("from-env.json"))
    );
    assert_eq!(
        parse(&["--metadata-file", "flag-wins.json"]).metadata_file,
        Some(PathBuf::from("flag-wins.json"))
    );
    unsafe { std::env::remove_var(ENV) };
}
