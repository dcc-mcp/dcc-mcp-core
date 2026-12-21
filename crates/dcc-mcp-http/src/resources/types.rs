//! Runtime resource producer trait and compatibility re-exports.
//!
//! Pure resource value types live in `dcc-mcp-http-types` so clients can share
//! the resource content/error contract without depending on the HTTP runtime
//! crate. The runtime `ResourceProducer` trait stays here because producers are
//! invoked by the tokio-backed MCP server.

use std::borrow::Cow;

use dcc_mcp_jsonrpc::{McpResource, McpResourceTemplate};

pub use dcc_mcp_http_types::resources::{ProducerContent, ResourceError, ResourceResult};

/// A URI-scheme-keyed producer of MCP resources.
///
/// Implementations must be `Send + Sync` because the MCP server calls
/// them from any tokio worker thread.
pub trait ResourceProducer: Send + Sync {
    /// Human-readable URI scheme (e.g. `"scene"`, `"capture"`). Used to
    /// dispatch `resources/read` by scheme.
    fn scheme(&self) -> &str;

    /// Resources this producer surfaces in `resources/list`. May return an
    /// empty vector to hide the producer while keeping the scheme
    /// registered (useful for feature-flagged producers).
    fn list(&self) -> Vec<McpResource>;

    /// Parameterized RFC 6570 URI templates this producer surfaces in
    /// `resources/templates/list`. Defaults to empty so existing custom
    /// producers remain source-compatible.
    fn list_templates(&self) -> Vec<McpResourceTemplate> {
        Vec::new()
    }

    /// Read a resource by full URI.
    fn read(&self, uri: &str) -> ResourceResult<ProducerContent>;

    /// Optionally return completion candidates for a template variable in `uri`.
    ///
    /// Returning `None` indicates this producer has no completions for the
    /// requested URI/argument pair.
    fn complete_argument(
        &self,
        _uri: &str,
        _argument_name: &str,
        _argument_value: &str,
    ) -> Option<Vec<String>> {
        None
    }

    /// Fallible variant of [`ResourceProducer::complete_argument`] that lets a
    /// producer distinguish a backend/store failure from "no completion".
    ///
    /// The default delegates to `complete_argument`, so existing producers are
    /// source-compatible. Producers that touch fallible storage override this
    /// to return `Err(ResourceError::Read(..))` for I/O failures; the registry
    /// maps that to an internal error instead of `NotFound`.
    fn complete_argument_checked(
        &self,
        uri: &str,
        argument_name: &str,
        argument_value: &str,
    ) -> ResourceResult<Option<Vec<String>>> {
        Ok(self.complete_argument(uri, argument_name, argument_value))
    }
}

/// Extract the scheme portion (everything before the first `:`) of a URI.
pub(crate) fn uri_scheme(uri: &str) -> Option<&str> {
    let idx = uri.find(':')?;
    Some(&uri[..idx])
}

/// Decode RFC 3986 percent-encoded bytes (e.g. `%2F` -> `/`) without treating
/// `+` as space. Returns the original slice untouched when no `%` is present
/// or when decoded bytes are not valid UTF-8.
pub(crate) fn percent_decode(input: &str) -> Cow<'_, str> {
    if !input.as_bytes().contains(&b'%') {
        return Cow::Borrowed(input);
    }
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_value(bytes[i + 1]), hex_value(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    match String::from_utf8(out) {
        Ok(decoded) => Cow::Owned(decoded),
        Err(_) => Cow::Borrowed(input),
    }
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}
