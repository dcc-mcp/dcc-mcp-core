//! Core C ABI value types, status codes, buffer ownership, and unwind guards.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::slice;

pub const DCC_MCP_ABI_MAJOR: u16 = 1;
pub const DCC_MCP_ABI_MINOR: u16 = 0;
pub const DCC_MCP_ABI_PATCH: u16 = 0;

#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DccMcpStatus {
    Ok = 0,
    InvalidArgument = 1,
    NullPointer = 2,
    Utf8Error = 3,
    JsonError = 4,
    IoError = 5,
    RuntimeError = 6,
    Shutdown = 7,
    Overloaded = 8,
    Panic = 9,
}

#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DccMcpThreadAffinity {
    Any = 0,
    Main = 1,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DccMcpAbiVersion {
    pub struct_size: u32,
    pub major: u16,
    pub minor: u16,
    pub patch: u16,
    pub reserved: u16,
}

#[repr(C)]
#[derive(Debug)]
pub struct DccMcpBuffer {
    pub data: *mut u8,
    pub len: usize,
    pub capacity: usize,
}

impl Default for DccMcpBuffer {
    fn default() -> Self {
        Self::empty()
    }
}

impl DccMcpBuffer {
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            data: ptr::null_mut(),
            len: 0,
            capacity: 0,
        }
    }

    #[must_use]
    pub fn from_vec(mut vec: Vec<u8>) -> Self {
        if vec.is_empty() {
            return Self::empty();
        }
        let data = vec.as_mut_ptr();
        let len = vec.len();
        let capacity = vec.capacity();
        std::mem::forget(vec);
        Self {
            data,
            len,
            capacity,
        }
    }

    #[must_use]
    pub fn from_string(text: String) -> Self {
        Self::from_vec(text.into_bytes())
    }

    /// Copy the buffer contents as a UTF-8 string without taking ownership.
    ///
    /// # Safety
    ///
    /// `self.data` must be either null (with `len == 0`) or point to `self.len`
    /// initialized bytes allocated by `DccMcpBuffer`.
    pub unsafe fn as_utf8_lossy_str(&self) -> Result<&str, std::str::Utf8Error> {
        if self.data.is_null() || self.len == 0 {
            return Ok("");
        }
        let bytes = unsafe { slice::from_raw_parts(self.data, self.len) };
        std::str::from_utf8(bytes)
    }

    /// Take ownership of the underlying `Vec<u8>` and reset `self` to empty.
    ///
    /// # Safety
    ///
    /// `self` must have been created by `DccMcpBuffer::from_vec` /
    /// `dcc_mcp_buffer_from_bytes_v1` or already be empty.
    pub unsafe fn take_vec(&mut self) -> Vec<u8> {
        if self.data.is_null() || self.capacity == 0 {
            self.data = ptr::null_mut();
            self.len = 0;
            self.capacity = 0;
            return Vec::new();
        }
        let vec = unsafe { Vec::from_raw_parts(self.data, self.len, self.capacity) };
        self.data = ptr::null_mut();
        self.len = 0;
        self.capacity = 0;
        vec
    }
}

pub(crate) unsafe fn reset_out_buffer(out: *mut DccMcpBuffer) {
    if !out.is_null() {
        unsafe {
            *out = DccMcpBuffer::empty();
        }
    }
}

pub(crate) unsafe fn write_error(
    out_error: *mut DccMcpBuffer,
    status: DccMcpStatus,
    message: impl Into<String>,
) -> DccMcpStatus {
    if !out_error.is_null() {
        unsafe {
            *out_error = DccMcpBuffer::from_string(message.into());
        }
    }
    status
}

pub(crate) unsafe fn read_utf8_slice<'a>(
    ptr: *const u8,
    len: usize,
    field: &str,
    out_error: *mut DccMcpBuffer,
) -> Result<&'a str, DccMcpStatus> {
    if len == 0 {
        return Ok("");
    }
    if ptr.is_null() {
        return Err(unsafe {
            write_error(
                out_error,
                DccMcpStatus::NullPointer,
                format!("{field} pointer is null with non-zero length {len}"),
            )
        });
    }
    let bytes = unsafe { slice::from_raw_parts(ptr, len) };
    std::str::from_utf8(bytes).map_err(|err| unsafe {
        write_error(
            out_error,
            DccMcpStatus::Utf8Error,
            format!("{field} is not valid UTF-8: {err}"),
        )
    })
}

pub(crate) fn guard_ffi<F>(out_error: *mut DccMcpBuffer, f: F) -> DccMcpStatus
where
    F: FnOnce() -> DccMcpStatus,
{
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(status) => status,
        Err(payload) => {
            let msg = if let Some(s) = payload.downcast_ref::<&str>() {
                (*s).to_string()
            } else if let Some(s) = payload.downcast_ref::<String>() {
                s.clone()
            } else {
                "unexpected panic across FFI boundary".to_string()
            };
            unsafe { write_error(out_error, DccMcpStatus::Panic, msg) }
        }
    }
}

/// Populate `out_version` with the runtime ABI version.
///
/// # Safety
///
/// `out_version` must be either null or point to a valid writable [`DccMcpAbiVersion`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_mcp_abi_version_v1(
    out_version: *mut DccMcpAbiVersion,
) -> DccMcpStatus {
    if out_version.is_null() {
        return DccMcpStatus::NullPointer;
    }
    unsafe {
        *out_version = DccMcpAbiVersion {
            struct_size: std::mem::size_of::<DccMcpAbiVersion>() as u32,
            major: DCC_MCP_ABI_MAJOR,
            minor: DCC_MCP_ABI_MINOR,
            patch: DCC_MCP_ABI_PATCH,
            reserved: 0,
        };
    }
    DccMcpStatus::Ok
}

#[unsafe(no_mangle)]
#[allow(clippy::absurd_extreme_comparisons)]
pub extern "C" fn dcc_mcp_abi_is_compatible_v1(major: u16, minor: u16) -> bool {
    major == DCC_MCP_ABI_MAJOR && minor <= DCC_MCP_ABI_MINOR
}

/// Allocate a Rust-owned [`DccMcpBuffer`] copying `len` bytes from `bytes`.
///
/// # Safety
///
/// `out_buffer` must point to a valid writable [`DccMcpBuffer`]. When `len > 0`,
/// `bytes` must point to at least `len` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_mcp_buffer_from_bytes_v1(
    bytes: *const u8,
    len: usize,
    out_buffer: *mut DccMcpBuffer,
) -> DccMcpStatus {
    if out_buffer.is_null() {
        return DccMcpStatus::NullPointer;
    }
    if len == 0 {
        unsafe {
            *out_buffer = DccMcpBuffer::empty();
        }
        return DccMcpStatus::Ok;
    }
    if bytes.is_null() {
        unsafe {
            *out_buffer = DccMcpBuffer::empty();
        }
        return DccMcpStatus::NullPointer;
    }
    let slice = unsafe { slice::from_raw_parts(bytes, len) };
    unsafe {
        *out_buffer = DccMcpBuffer::from_vec(slice.to_vec());
    }
    DccMcpStatus::Ok
}

/// Free a [`DccMcpBuffer`] previously returned by `dcc-mcp-ffi`.
///
/// # Safety
///
/// `buffer` must be null, zeroed, or point to a [`DccMcpBuffer`] allocated by this library.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_mcp_buffer_free_v1(buffer: *mut DccMcpBuffer) {
    if buffer.is_null() {
        return;
    }
    unsafe {
        let _ = (*buffer).take_vec();
    }
}
