//! Windows DXGI Desktop Duplication backend.
//!
//! Uses the `windows` crate to call the Desktop Duplication API
//! (`IDXGIOutputDuplication`), which provides direct access to the GPU
//! framebuffer with minimal overhead.
//!
//! # References
//! - <https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/desktop-dup-api>

use std::io::Cursor;

use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageBuffer, ImageFormat, Rgba};

use crate::capture::DccCapture;
use crate::error::{CaptureError, CaptureResult};
use crate::types::{CaptureBackendKind, CaptureConfig, CaptureFormat, CaptureFrame};

#[cfg(any(target_os = "windows", test))]
const E_ACCESSDENIED_HRESULT: i32 = 0x8007_0005_u32 as i32;
#[cfg(any(target_os = "windows", test))]
const DXGI_ERROR_ACCESS_LOST_HRESULT: i32 = 0x887A_0026_u32 as i32;
#[cfg(any(target_os = "windows", test))]
const DXGI_ERROR_WAIT_TIMEOUT_HRESULT: i32 = 0x887A_0027_u32 as i32;
/// `DXGI_ERROR_DEVICE_REMOVED` / `DXGI_ERROR_DEVICE_RESET` — the cached D3D11
/// device and every resource created from it are no longer usable.
#[cfg(any(target_os = "windows", test))]
const DXGI_ERROR_DEVICE_REMOVED_HRESULT: i32 = 0x887A_0005_u32 as i32;
#[cfg(any(target_os = "windows", test))]
const DXGI_ERROR_DEVICE_RESET_HRESULT: i32 = 0x887A_0007_u32 as i32;
#[cfg(any(target_os = "windows", test))]
const D3DERR_DEVICELOST_HRESULT: i32 = 0x8876_0002_u32 as i32;
#[cfg(any(target_os = "windows", test))]
const D3DERR_DEVICENOTRESET_HRESULT: i32 = 0x8876_0003_u32 as i32;

#[cfg(any(target_os = "windows", test))]
#[derive(Debug)]
enum AcquireOutcomeError {
    WaitTimeout,
    AccessLost,
    /// The cached D3D11 device is gone; the caller must invalidate the session.
    DeviceLost(CaptureError),
    Fatal(CaptureError),
}

/// Whether an HRESULT means the cached D3D11 device (and therefore the whole
/// cached session, including staging) must be discarded before the next capture.
#[cfg(any(target_os = "windows", test))]
fn device_invalidating_error(code: i32) -> bool {
    matches!(
        code,
        DXGI_ERROR_DEVICE_REMOVED_HRESULT
            | DXGI_ERROR_DEVICE_RESET_HRESULT
            // D3DERR_DEVICELOST / D3DERR_DEVICENOTRESET use the same facility.
            | D3DERR_DEVICELOST_HRESULT
            | D3DERR_DEVICENOTRESET_HRESULT
    )
}

/// Internal capture outcome: whether a failure invalidates the cached session.
#[cfg(any(target_os = "windows", test))]
struct AttemptError {
    error: CaptureError,
    invalidate_session: bool,
}

#[cfg(any(target_os = "windows", test))]
impl From<CaptureError> for AttemptError {
    fn from(error: CaptureError) -> Self {
        Self {
            error,
            invalidate_session: false,
        }
    }
}

#[cfg(any(target_os = "windows", test))]
fn invalidate_session(error: CaptureError) -> AttemptError {
    AttemptError {
        error,
        invalidate_session: true,
    }
}

#[cfg(any(target_os = "windows", test))]
fn map_duplicate_output_error(code: i32, native_error: String) -> CaptureError {
    if code == E_ACCESSDENIED_HRESULT {
        CaptureError::DesktopUnavailable {
            backend: CaptureBackendKind::DxgiDesktopDuplication.to_string(),
            native_error,
        }
    } else {
        CaptureError::Platform(format!("DuplicateOutput: {native_error}"))
    }
}

#[cfg(any(target_os = "windows", test))]
fn map_acquire_frame_error(code: i32, native_error: String) -> AcquireOutcomeError {
    if code == DXGI_ERROR_WAIT_TIMEOUT_HRESULT {
        AcquireOutcomeError::WaitTimeout
    } else if code == DXGI_ERROR_ACCESS_LOST_HRESULT {
        AcquireOutcomeError::AccessLost
    } else if device_invalidating_error(code) {
        // Mark the error so the caller can drop the cached device/context and
        // rebuild the whole session on the next capture.
        AcquireOutcomeError::DeviceLost(CaptureError::Platform(format!(
            "AcquireNextFrame (device lost): {native_error}"
        )))
    } else {
        AcquireOutcomeError::Fatal(CaptureError::Platform(format!(
            "AcquireNextFrame: {native_error}"
        )))
    }
}

#[cfg(test)]
fn should_invalidate_session(
    cached_monitor: usize,
    target_monitor: usize,
    cached_dims: (u32, u32),
    current_dims: (u32, u32),
) -> bool {
    cached_monitor != target_monitor
        || cached_dims != current_dims
        || current_dims.0 == 0
        || current_dims.1 == 0
}

/// Whether the staging texture must be (re)created before `CopyResource`.
/// `CopyResource` requires identical source/destination dimensions, so a
/// surface resize (mode change, rotation, DPI change) must rebuild staging.
// Only called by the Windows `capture_dxgi` path (or by tests); the module is
// compiled on every platform, so suppress dead_code on non-Windows non-test
// builds to keep `-D warnings` (Linux clippy) green.
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
fn staging_needs_rebuild(
    staging_initialized: bool,
    cached_dims: (u32, u32),
    surface_dims: (u32, u32),
) -> bool {
    !staging_initialized
        || cached_dims != surface_dims
        || surface_dims.0 == 0
        || surface_dims.1 == 0
}

// Only called by the Windows `capture_dxgi` path (or by tests); the module is
// compiled on every platform, so suppress dead_code on other targets without
// gating the function out and orphaning its shared image imports.
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
fn encode_dxgi_pixels(
    mut raw_bgra: Vec<u8>,
    width: u32,
    height: u32,
    config: &CaptureConfig,
) -> CaptureResult<(Vec<u8>, u32, u32, CaptureFormat)> {
    let expected_len = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| CaptureError::Internal("image dimensions overflow".to_string()))?;
    if width == 0 || height == 0 || raw_bgra.len() != expected_len {
        return Err(CaptureError::Internal(format!(
            "buffer size mismatch: got {} bytes for {}x{} BGRA",
            raw_bgra.len(),
            width,
            height
        )));
    }
    if config.format == CaptureFormat::RawBgra && (config.scale - 1.0).abs() <= 1e-4 {
        return Ok((raw_bgra, width, height, CaptureFormat::RawBgra));
    }

    for chunk in raw_bgra.chunks_exact_mut(4) {
        chunk.swap(0, 2);
        chunk[3] = u8::MAX;
    }
    let img: ImageBuffer<Rgba<u8>, Vec<u8>> = ImageBuffer::from_raw(width, height, raw_bgra)
        .ok_or_else(|| CaptureError::Internal("from_raw failed".to_string()))?;

    let out_w = ((width as f32) * config.scale).round().max(1.0) as u32;
    let out_h = ((height as f32) * config.scale).round().max(1.0) as u32;
    let img = if (out_w, out_h) == (width, height) {
        img
    } else {
        image::imageops::resize(&img, out_w, out_h, image::imageops::FilterType::Triangle)
    };

    match config.format {
        CaptureFormat::Png => {
            let mut buf = Cursor::new(Vec::new());
            img.write_to(&mut buf, ImageFormat::Png)
                .map_err(|e| CaptureError::Image(e.to_string()))?;
            Ok((buf.into_inner(), out_w, out_h, CaptureFormat::Png))
        }
        CaptureFormat::Jpeg => {
            let mut buf = Cursor::new(Vec::new());
            let rgb = DynamicImage::ImageRgba8(img).into_rgb8();
            JpegEncoder::new_with_quality(&mut buf, config.jpeg_quality)
                .encode_image(&rgb)
                .map_err(|e| CaptureError::Image(e.to_string()))?;
            Ok((buf.into_inner(), out_w, out_h, CaptureFormat::Jpeg))
        }
        CaptureFormat::RawBgra => {
            let mut raw = img.into_raw();
            for chunk in raw.chunks_exact_mut(4) {
                chunk.swap(0, 2);
            }
            Ok((raw, out_w, out_h, CaptureFormat::RawBgra))
        }
    }
}

// ── DxgiSession (Windows) ──────────────────────────────────────────────────

#[cfg(target_os = "windows")]
struct DxgiSession {
    #[allow(dead_code)]
    device: windows::Win32::Graphics::Direct3D11::ID3D11Device,
    context: windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext,
    // `IDXGIOutputDuplication` is deliberately NOT cached: Windows allows only
    // one active duplication per output per process, so holding it for the
    // backend's whole lifetime makes a second live `Capturer` fail with
    // E_INVALIDARG. Device/context stay cached for reuse; the staging texture
    // is rebuilt when the duplication surface dimensions change (DPI/rotation).
    staging_tex: Option<windows::Win32::Graphics::Direct3D11::ID3D11Texture2D>,
    monitor_idx: usize,
    width: u32,
    height: u32,
    has_frame: bool,
}

// SAFETY: `D3D11CreateDevice` is called without `D3D11_CREATE_DEVICE_SINGLETHREADED`,
// and every access to `device`, `context`, and `staging_tex` is serialized
// behind `DxgiBackend::session: std::sync::Mutex<Option<DxgiSession>>`.
#[cfg(target_os = "windows")]
unsafe impl Send for DxgiSession {}

// ── DxgiBackend ────────────────────────────────────────────────────────────

/// Windows DXGI Desktop Duplication capture backend.
///
/// Caches the D3D11 device, context, `IDXGIOutputDuplication`, and staging
/// texture behind a `Mutex` so consecutive captures avoid re-initializing GPU
/// resources.
///
/// On non-Windows platforms this struct exists but [`DccCapture::is_available`]
/// returns `false` and [`DccCapture::capture`] returns
/// [`CaptureError::BackendNotSupported`].
pub struct DxgiBackend {
    #[cfg(target_os = "windows")]
    session: std::sync::Mutex<Option<DxgiSession>>,
}

impl std::fmt::Debug for DxgiBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        #[cfg(target_os = "windows")]
        {
            let cached = self
                .session
                .lock()
                .map(|guard| guard.is_some())
                .unwrap_or(false);
            f.debug_struct("DxgiBackend")
                .field("has_cached_session", &cached)
                .finish()
        }
        #[cfg(not(target_os = "windows"))]
        {
            f.debug_struct("DxgiBackend").finish()
        }
    }
}

impl DxgiBackend {
    /// Create a new DXGI backend instance.
    pub fn new() -> Self {
        Self {
            #[cfg(target_os = "windows")]
            session: std::sync::Mutex::new(None),
        }
    }
}

impl Default for DxgiBackend {
    fn default() -> Self {
        DxgiBackend::new()
    }
}

// ── DccCapture impl — Windows ──────────────────────────────────────────────

#[cfg(target_os = "windows")]
impl DccCapture for DxgiBackend {
    fn backend_kind(&self) -> CaptureBackendKind {
        CaptureBackendKind::DxgiDesktopDuplication
    }

    fn is_available(&self) -> bool {
        use windows::Win32::Foundation::HMODULE;
        use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
        use windows::Win32::Graphics::Direct3D11::{D3D11_SDK_VERSION, D3D11CreateDevice};
        use windows::Win32::Graphics::Dxgi::CreateDXGIFactory1;
        use windows::Win32::Graphics::Dxgi::IDXGIFactory1;

        unsafe {
            let d3d_ok = D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                Default::default(),
                None,
                D3D11_SDK_VERSION,
                None,
                None,
                None,
            )
            .is_ok();

            if !d3d_ok {
                return false;
            }

            let factory_res: Result<IDXGIFactory1, _> = CreateDXGIFactory1();
            let Ok(factory) = factory_res else {
                return false;
            };
            let Ok(adapter) = factory.EnumAdapters1(0) else {
                return false;
            };
            adapter.EnumOutputs(0).is_ok()
        }
    }

    fn capture(&self, config: &CaptureConfig) -> CaptureResult<CaptureFrame> {
        capture_dxgi(self, config)
    }
}

/// Releases an `IDXGIOutputDuplication` when it leaves scope. Windows permits
/// only one active duplication of a given output per process, so each capture
/// acquires its own interface and drops it before the next `Capturer` runs.
#[cfg(target_os = "windows")]
struct DuplicationGuard(windows::Win32::Graphics::Dxgi::IDXGIOutputDuplication);

#[cfg(target_os = "windows")]
struct FrameGuard<'a>(&'a windows::Win32::Graphics::Dxgi::IDXGIOutputDuplication);

#[cfg(target_os = "windows")]
impl Drop for FrameGuard<'_> {
    fn drop(&mut self) {
        unsafe {
            let _ = self.0.ReleaseFrame();
        }
    }
}

#[cfg(target_os = "windows")]
struct MapGuard<'a> {
    ctx: &'a windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext,
    tex: &'a windows::Win32::Graphics::Direct3D11::ID3D11Texture2D,
}

#[cfg(target_os = "windows")]
impl Drop for MapGuard<'_> {
    fn drop(&mut self) {
        unsafe {
            self.ctx.Unmap(self.tex, 0);
        }
    }
}

#[cfg(target_os = "windows")]
fn create_staging_texture(
    device: &windows::Win32::Graphics::Direct3D11::ID3D11Device,
    width: u32,
    height: u32,
) -> CaptureResult<windows::Win32::Graphics::Direct3D11::ID3D11Texture2D> {
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CPU_ACCESS_READ, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, ID3D11Texture2D,
    };
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

    let staging_desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: Default::default(),
    };

    let mut staging_tex: Option<ID3D11Texture2D> = None;
    unsafe {
        device
            .CreateTexture2D(&staging_desc, None, Some(&mut staging_tex))
            .map_err(|e| CaptureError::Platform(format!("CreateTexture2D (staging): {e}")))?;
    }
    staging_tex.ok_or_else(|| CaptureError::Platform("CreateTexture2D returned null".to_string()))
}

#[cfg(target_os = "windows")]
fn init_dxgi_session(monitor_idx: usize) -> CaptureResult<DxgiSession> {
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext,
    };

    let mut device: Option<ID3D11Device> = None;
    let mut context: Option<ID3D11DeviceContext> = None;

    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            Default::default(),
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
        .map_err(|e| CaptureError::Platform(format!("D3D11CreateDevice: {e}")))?;
    }

    let device = device.ok_or_else(|| {
        CaptureError::Platform("D3D11CreateDevice returned null device".to_string())
    })?;
    let context =
        context.ok_or_else(|| CaptureError::Platform("D3D11 context is null".to_string()))?;

    // Only the device/context are cached. Staging texture dimensions come from
    // the duplication surface's ModeDesc per capture (not DesktopCoordinates,
    // which is DPI/rotation dependent); the interface is acquired per capture.
    Ok(DxgiSession {
        device,
        context,
        staging_tex: None,
        monitor_idx,
        width: 0,
        height: 0,
        has_frame: false,
    })
}

/// Acquire a fresh duplication interface for `monitor_idx` using an existing
/// session's D3D11 device. Called per capture because the interface must not be
/// held while another `Capturer` in the same process duplicates the same output.
#[cfg(target_os = "windows")]
fn acquire_duplication(
    device: &windows::Win32::Graphics::Direct3D11::ID3D11Device,
    monitor_idx: usize,
) -> CaptureResult<windows::Win32::Graphics::Dxgi::IDXGIOutputDuplication> {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, IDXGIOutput1};
    use windows::core::Interface;

    let factory: IDXGIFactory1 = unsafe {
        CreateDXGIFactory1()
            .map_err(|e| CaptureError::Platform(format!("CreateDXGIFactory1: {e}")))?
    };
    let adapter = unsafe {
        factory
            .EnumAdapters1(0)
            .map_err(|e| CaptureError::Platform(format!("EnumAdapters1: {e}")))?
    };
    let output = unsafe {
        adapter
            .EnumOutputs(monitor_idx as u32)
            .map_err(|e| CaptureError::Platform(format!("EnumOutputs({monitor_idx}): {e}")))?
    };
    let output1: IDXGIOutput1 = output
        .cast()
        .map_err(|e| CaptureError::Platform(format!("cast IDXGIOutput → IDXGIOutput1: {e}")))?;
    unsafe {
        output1
            .DuplicateOutput(device)
            .map_err(|error| map_duplicate_output_error(error.code().0, error.to_string()))
    }
}

#[cfg(target_os = "windows")]
fn read_staging_pixels(session: &DxgiSession) -> CaptureResult<Vec<u8>> {
    use windows::Win32::Graphics::Direct3D11::{D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE};

    let tex = session
        .staging_tex
        .as_ref()
        .ok_or_else(|| CaptureError::Platform("staging texture not initialized".to_string()))?;
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        session
            .context
            .Map(tex, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .map_err(|e| CaptureError::Platform(format!("Map: {e}")))?;
    }
    let _map_guard = MapGuard {
        ctx: &session.context,
        tex,
    };

    let row_pitch = mapped.RowPitch as usize;
    let row_bytes = (session.width * 4) as usize;
    let mut raw_bgra: Vec<u8> = Vec::with_capacity((session.height as usize) * row_bytes);
    let data_ptr = mapped.pData as *const u8;
    for row in 0..session.height {
        let offset = (row as usize) * row_pitch;
        let slice = unsafe { std::slice::from_raw_parts(data_ptr.add(offset), row_bytes) };
        raw_bgra.extend_from_slice(slice);
    }
    Ok(raw_bgra)
}

/// Perform the actual DXGI Desktop Duplication capture, reusing cached resources.
#[cfg(target_os = "windows")]
fn capture_dxgi(backend: &DxgiBackend, config: &CaptureConfig) -> CaptureResult<CaptureFrame> {
    use std::time::{SystemTime, UNIX_EPOCH};

    use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
    use windows::Win32::Graphics::Dxgi::DXGI_OUTDUPL_FRAME_INFO;
    use windows::core::Interface;

    let monitor_idx = match &config.target {
        crate::types::CaptureTarget::MonitorIndex(i) => *i,
        crate::types::CaptureTarget::PrimaryDisplay => 0,
        crate::types::CaptureTarget::ProcessId(_)
        | crate::types::CaptureTarget::WindowTitle(_)
        | crate::types::CaptureTarget::WindowHandle(_) => 0,
    };

    let (raw_bgra, src_w, src_h) = {
        let mut guard = backend
            .session
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        // Reuse cached D3D11 resources only for the same monitor. Staging
        // dimensions are derived from the duplication surface per attempt.
        if guard.as_ref().is_some_and(|s| s.monitor_idx != monitor_idx) {
            *guard = None;
        }
        if guard.is_none() {
            *guard = Some(init_dxgi_session(monitor_idx)?);
        }

        let mut attempt_capture = || -> Result<(Vec<u8>, u32, u32), AttemptError> {
            let session = guard.as_mut().expect("session initialized");
            let mut captured = None;

            for attempt in 0..2 {
                // Acquire a fresh duplication per attempt: Windows allows only one
                // active duplication per output per process, and after
                // DXGI_ERROR_ACCESS_LOST the old interface must be released and a
                // new one created. `dup_guard` drops it on every path below.
                let duplication = acquire_duplication(&session.device, monitor_idx)
                    .map_err(invalidate_session)?;
                let dup_guard = DuplicationGuard(duplication);

                // `ModeDesc` is the actual duplication surface size (unrotated,
                // independent of desktop DPI coordinates). Rebuild staging when it
                // differs from the cached dimensions.
                let surface_desc = unsafe { dup_guard.0.GetDesc() };
                let (surface_w, surface_h) =
                    (surface_desc.ModeDesc.Width, surface_desc.ModeDesc.Height);
                if staging_needs_rebuild(
                    session.staging_tex.is_some(),
                    (session.width, session.height),
                    (surface_w, surface_h),
                ) {
                    session.staging_tex = Some(
                        create_staging_texture(&session.device, surface_w, surface_h)
                            .map_err(invalidate_session)?,
                    );
                    session.width = surface_w;
                    session.height = surface_h;
                    session.has_frame = false;
                }

                let timeout_ms = if session.has_frame {
                    0
                } else {
                    config.timeout_ms as u32
                };
                let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
                let mut desktop_resource = None;

                let acquire_res = unsafe {
                    dup_guard
                        .0
                        .AcquireNextFrame(timeout_ms, &mut frame_info, &mut desktop_resource)
                };

                match acquire_res {
                    Ok(()) => {
                        let frame_guard = FrameGuard(&dup_guard.0);
                        let desktop_resource = desktop_resource.ok_or_else(|| {
                            invalidate_session(CaptureError::Platform(
                                "AcquireNextFrame returned null resource".to_string(),
                            ))
                        })?;
                        let desktop_tex: ID3D11Texture2D =
                            desktop_resource.cast().map_err(|e| {
                                invalidate_session(CaptureError::Platform(format!(
                                    "cast desktop resource: {e}"
                                )))
                            })?;
                        let staging_tex =
                            session.staging_tex.as_ref().expect("staging initialized");
                        unsafe {
                            session.context.CopyResource(staging_tex, &desktop_tex);
                        }
                        drop(frame_guard);
                        session.has_frame = true;
                        let pixels = read_staging_pixels(session).map_err(invalidate_session)?;
                        captured = Some((pixels, session.width, session.height));
                        break;
                    }
                    Err(e) => match map_acquire_frame_error(e.code().0, e.to_string()) {
                        AcquireOutcomeError::WaitTimeout => {
                            if session.has_frame {
                                let pixels =
                                    read_staging_pixels(session).map_err(invalidate_session)?;
                                captured = Some((pixels, session.width, session.height));
                                break;
                            }
                            return Err(CaptureError::Timeout(config.timeout_ms).into());
                        }
                        AcquireOutcomeError::AccessLost => {
                            // Interface is dropped at loop iteration end; the next
                            // iteration acquires a fresh one for the new desktop.
                            session.has_frame = false;
                            if attempt == 0 {
                                continue;
                            }
                            return Err(invalidate_session(CaptureError::Platform(format!(
                                "AcquireNextFrame (access lost after retry): {e}"
                            ))));
                        }
                        AcquireOutcomeError::DeviceLost(err) => {
                            return Err(invalidate_session(err));
                        }
                        AcquireOutcomeError::Fatal(err) => return Err(err.into()),
                    },
                }
            }

            captured.ok_or_else(|| {
                CaptureError::Platform("DXGI capture did not yield a frame".to_string()).into()
            })
        };

        // A device/duplication failure invalidates every cached GPU resource;
        // keep the session only when a frame was actually captured. Failures
        // while creating the session itself leave `guard` empty already.
        match attempt_capture() {
            Ok(frame) => frame,
            Err(AttemptError {
                error,
                invalidate_session: true,
            }) => {
                *guard = None;
                return Err(error);
            }
            Err(AttemptError { error, .. }) => return Err(error),
        }
    };

    let timestamp_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);

    let (data, width, height, fmt) = encode_dxgi_pixels(raw_bgra, src_w, src_h, config)?;

    Ok(CaptureFrame {
        data,
        width,
        height,
        format: fmt,
        timestamp_ms,
        dpi_scale: 1.0,
        window_rect: None,
        window_title: None,
    })
}

// ── DccCapture impl — non-Windows stub ────────────────────────────────────

#[cfg(not(target_os = "windows"))]
impl DccCapture for DxgiBackend {
    fn backend_kind(&self) -> CaptureBackendKind {
        CaptureBackendKind::DxgiDesktopDuplication
    }

    fn is_available(&self) -> bool {
        false
    }

    fn capture(&self, _config: &CaptureConfig) -> CaptureResult<CaptureFrame> {
        Err(CaptureError::BackendNotSupported(
            "DXGI Desktop Duplication is only available on Windows".to_string(),
        ))
    }
}

// ── Tests ──────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn test_dxgi_not_available_on_non_windows() {
        let b = DxgiBackend::new();
        assert!(!b.is_available());
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn test_dxgi_capture_returns_not_supported_on_non_windows() {
        let b = DxgiBackend::new();
        let result = b.capture(&CaptureConfig::default());
        assert!(matches!(
            result.unwrap_err(),
            CaptureError::BackendNotSupported(_)
        ));
    }

    #[test]
    fn test_dxgi_backend_kind() {
        let b = DxgiBackend::new();
        assert_eq!(b.backend_kind(), CaptureBackendKind::DxgiDesktopDuplication);
    }

    #[test]
    fn duplicate_output_access_denied_maps_to_desktop_unavailable() {
        let error = map_duplicate_output_error(
            E_ACCESSDENIED_HRESULT,
            "Access is denied (0x80070005)".to_owned(),
        );

        assert!(matches!(
            error,
            CaptureError::DesktopUnavailable {
                ref backend,
                ref native_error,
            } if backend == "DXGI Desktop Duplication" && native_error.contains("0x80070005")
        ));
    }

    #[test]
    fn duplicate_output_other_errors_remain_platform_errors() {
        let error = map_duplicate_output_error(0x887A_0001_u32 as i32, "invalid call".to_owned());
        assert!(matches!(
            error,
            CaptureError::Platform(message) if message == "DuplicateOutput: invalid call"
        ));
    }

    #[test]
    fn dxgi_backend_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<DxgiBackend>();
        let backend = DxgiBackend::new();
        let dbg = format!("{backend:?}");
        assert!(dbg.contains("DxgiBackend"));
    }

    #[test]
    fn two_dxgi_backends_hold_independent_sessions() {
        // Regression (per-process DXGI duplication limit): two independently
        // created backends must not share session state. The cached session
        // keeps only D3D11 device resources; IDXGIOutputDuplication is acquired
        // per capture and released before the next backend duplicates output.
        let first = DxgiBackend::new();
        let second = DxgiBackend::new();
        assert!(format!("{first:?}").contains("DxgiBackend"));
        assert!(format!("{second:?}").contains("DxgiBackend"));
        #[cfg(target_os = "windows")]
        {
            // Fresh backends must not have initialized a cached session yet.
            assert!(first.session.lock().unwrap().is_none());
            assert!(second.session.lock().unwrap().is_none());
        }
    }

    #[test]
    fn staging_rebuild_tracks_duplication_surface_dimensions() {
        // Regression: staging must be rebuilt when the duplication surface
        // changes size (mode change / rotation / DPI). `DesktopCoordinates` is
        // not a safe proxy for surface dimensions; the surface's ModeDesc is.
        assert!(staging_needs_rebuild(false, (0, 0), (1920, 1080)));
        assert!(!staging_needs_rebuild(true, (1920, 1080), (1920, 1080)));
        // Portrait rotation returns an unrotated surface: 1024x768.
        assert!(staging_needs_rebuild(true, (768, 1024), (1024, 768)));
        // A DPI/mode change resizes the surface.
        assert!(staging_needs_rebuild(true, (1920, 1080), (2560, 1440)));
        // Degenerate surface must never be used for a staging texture.
        assert!(staging_needs_rebuild(true, (1920, 1080), (0, 1080)));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn two_capturers_capture_primary_display_sequentially() {
        // Live Windows regression: two DxgiBackend instances in one process must
        // each be able to call DuplicateOutput on the primary display. Skip
        // gracefully when no interactive desktop is available (e.g. locked CI
        // sessions return E_ACCESSDENIED), which is an environment limitation.
        let cfg = CaptureConfig::default();
        let first = DxgiBackend::new();
        let second = DxgiBackend::new();
        if !first.is_available() {
            return;
        }
        if first.capture(&cfg).is_ok() {
            // The first backend must release its duplication before the second
            // backend can call DuplicateOutput on the same output. A per-process
            // duplication-limit failure surfaces from `DuplicateOutput` as a
            // Platform error; frame timeouts are environment-dependent and OK.
            let result = second.capture(&cfg);
            assert!(
                !matches!(result, Err(CaptureError::Platform(ref msg)) if msg.contains("DuplicateOutput:")),
                "second Capturer must not fail to acquire its own duplication: {result:?}"
            );
        }
    }

    #[test]
    fn encode_dxgi_pixels_raw_bgra_fast_path_preserves_bytes() {
        // B=10, G=20, R=30, A=40 (non-255 alpha must stay untouched on RawBgra scale=1.0)
        let raw = vec![
            10u8, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120, 130, 140, 150, 160,
        ];
        let cfg = CaptureConfig {
            format: CaptureFormat::RawBgra,
            scale: 1.0,
            ..CaptureConfig::default()
        };
        let (out, w, h, fmt) = encode_dxgi_pixels(raw.clone(), 2, 2, &cfg).unwrap();
        assert_eq!((w, h, fmt), (2, 2, CaptureFormat::RawBgra));
        assert_eq!(out, raw);
    }

    #[test]
    fn encode_dxgi_pixels_png_jpeg_and_scale() {
        // 4x4 BGRA input (R=200, G=100, B=50, A=0)
        let raw = [50u8, 100, 200, 0].repeat(16);

        let png_cfg = CaptureConfig {
            format: CaptureFormat::Png,
            scale: 1.0,
            ..CaptureConfig::default()
        };
        let (png, w, h, fmt) = encode_dxgi_pixels(raw.clone(), 4, 4, &png_cfg).unwrap();
        assert_eq!((w, h, fmt), (4, 4, CaptureFormat::Png));
        assert_eq!(&png[..4], b"\x89PNG");
        let decoded = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(decoded.get_pixel(0, 0).0, [200, 100, 50, 255]);

        let jpeg_cfg = CaptureConfig {
            format: CaptureFormat::Jpeg,
            jpeg_quality: 90,
            scale: 0.5,
            ..CaptureConfig::default()
        };
        let (jpeg, jw, jh, jfmt) = encode_dxgi_pixels(raw.clone(), 4, 4, &jpeg_cfg).unwrap();
        assert_eq!((jw, jh, jfmt), (2, 2, CaptureFormat::Jpeg));
        assert_eq!(&jpeg[..2], &[0xFF, 0xD8]);

        let scaled_raw_cfg = CaptureConfig {
            format: CaptureFormat::RawBgra,
            scale: 0.5,
            ..CaptureConfig::default()
        };
        let (scaled_bgra, sw, sh, sfmt) = encode_dxgi_pixels(raw, 4, 4, &scaled_raw_cfg).unwrap();
        assert_eq!((sw, sh, sfmt), (2, 2, CaptureFormat::RawBgra));
        assert_eq!(scaled_bgra.len(), 2 * 2 * 4);
        assert_eq!(&scaled_bgra[..4], &[50, 100, 200, 255]);
    }

    #[test]
    fn should_invalidate_session_checks_monitor_and_dimensions() {
        assert!(!should_invalidate_session(0, 0, (1920, 1080), (1920, 1080)));
        assert!(should_invalidate_session(0, 1, (1920, 1080), (1920, 1080)));
        assert!(should_invalidate_session(0, 0, (1920, 1080), (2560, 1440)));
        assert!(should_invalidate_session(0, 0, (1920, 1080), (0, 1080)));
    }

    #[test]
    fn acquire_frame_error_mapping_handles_timeout_and_access_lost() {
        assert!(matches!(
            map_acquire_frame_error(DXGI_ERROR_WAIT_TIMEOUT_HRESULT, "timeout".into()),
            AcquireOutcomeError::WaitTimeout
        ));
        assert!(matches!(
            map_acquire_frame_error(DXGI_ERROR_ACCESS_LOST_HRESULT, "access lost".into()),
            AcquireOutcomeError::AccessLost
        ));
        assert!(matches!(
            map_acquire_frame_error(0x8000_4005_u32 as i32, "e_fail".into()),
            AcquireOutcomeError::Fatal(CaptureError::Platform(_))
        ));
        assert!(matches!(
            map_acquire_frame_error(DXGI_ERROR_DEVICE_REMOVED_HRESULT, "removed".into()),
            AcquireOutcomeError::DeviceLost(CaptureError::Platform(_))
        ));
        assert!(matches!(
            map_acquire_frame_error(DXGI_ERROR_DEVICE_RESET_HRESULT, "reset".into()),
            AcquireOutcomeError::DeviceLost(CaptureError::Platform(_))
        ));
        assert!(device_invalidating_error(D3DERR_DEVICELOST_HRESULT));
        assert!(device_invalidating_error(D3DERR_DEVICENOTRESET_HRESULT));
        assert!(!device_invalidating_error(DXGI_ERROR_ACCESS_LOST_HRESULT));
    }

    #[test]
    fn device_loss_marks_session_for_invalidation() {
        // The error wrapper records the invalidation decision explicitly so
        // the caller can drop every cached GPU resource on device loss while
        // keeping the session after a recoverable timeout.
        let fatal = AttemptError::from(CaptureError::Timeout(10));
        assert!(!fatal.invalidate_session);
        let lost = invalidate_session(CaptureError::Platform("device lost".into()));
        assert!(lost.invalidate_session);
        assert!(matches!(lost.error, CaptureError::Platform(_)));
    }

    #[test]
    fn encode_dxgi_pixels_1x1_and_odd_dimensions() {
        // 1x1 across RawBgra, Png, Jpeg
        let px_1x1 = vec![10u8, 20, 30, 128];
        let (out, w, h, fmt) = encode_dxgi_pixels(
            px_1x1.clone(),
            1,
            1,
            &CaptureConfig {
                format: CaptureFormat::RawBgra,
                scale: 1.0,
                ..CaptureConfig::default()
            },
        )
        .unwrap();
        assert_eq!((w, h, fmt), (1, 1, CaptureFormat::RawBgra));
        assert_eq!(out, px_1x1);

        let (png_1x1, pw, ph, pfmt) = encode_dxgi_pixels(
            px_1x1.clone(),
            1,
            1,
            &CaptureConfig {
                format: CaptureFormat::Png,
                scale: 1.0,
                ..CaptureConfig::default()
            },
        )
        .unwrap();
        assert_eq!((pw, ph, pfmt), (1, 1, CaptureFormat::Png));
        assert_eq!(&png_1x1[..4], b"\x89PNG");

        let (jpg_1x1, jw, jh, jfmt) = encode_dxgi_pixels(
            px_1x1,
            1,
            1,
            &CaptureConfig {
                format: CaptureFormat::Jpeg,
                scale: 1.0,
                ..CaptureConfig::default()
            },
        )
        .unwrap();
        assert_eq!((jw, jh, jfmt), (1, 1, CaptureFormat::Jpeg));
        assert_eq!(&jpg_1x1[..2], &[0xFF, 0xD8]);

        // Odd width/height: 3x5
        let raw_3x5 = [40u8, 80, 160, 0].repeat(3 * 5);
        let (odd_png, ow, oh, ofmt) = encode_dxgi_pixels(
            raw_3x5.clone(),
            3,
            5,
            &CaptureConfig {
                format: CaptureFormat::Png,
                scale: 1.0,
                ..CaptureConfig::default()
            },
        )
        .unwrap();
        assert_eq!((ow, oh, ofmt), (3, 5, CaptureFormat::Png));
        assert_eq!(&odd_png[..4], b"\x89PNG");

        let (odd_scaled, sw, sh, sfmt) = encode_dxgi_pixels(
            raw_3x5,
            3,
            5,
            &CaptureConfig {
                format: CaptureFormat::RawBgra,
                scale: 0.5,
                ..CaptureConfig::default()
            },
        )
        .unwrap();
        assert_eq!((sw, sh, sfmt), (2, 3, CaptureFormat::RawBgra));
        assert_eq!(odd_scaled.len(), 2 * 3 * 4);
    }

    #[test]
    fn encode_dxgi_pixels_invalid_scale_clamps_and_buffer_mismatch_errors() {
        let raw_2x2 = [25u8, 50, 75, 255].repeat(4);

        // Non-positive and NaN scale clamp safely to 1x1 without panicking.
        for bad_scale in [0.0_f32, -1.0_f32, f32::NAN] {
            let (out, w, h, fmt) = encode_dxgi_pixels(
                raw_2x2.clone(),
                2,
                2,
                &CaptureConfig {
                    format: CaptureFormat::Png,
                    scale: bad_scale,
                    ..CaptureConfig::default()
                },
            )
            .unwrap();
            assert_eq!((w, h, fmt), (1, 1, CaptureFormat::Png));
            assert_eq!(&out[..4], b"\x89PNG");
        }

        // Buffer-size mismatch errors cleanly across both RawBgra fast path and PNG encoding.
        let err_raw = encode_dxgi_pixels(
            vec![0u8; 12],
            2,
            2,
            &CaptureConfig {
                format: CaptureFormat::RawBgra,
                scale: 1.0,
                ..CaptureConfig::default()
            },
        )
        .unwrap_err();
        assert!(matches!(err_raw, CaptureError::Internal(_)));

        let err_png = encode_dxgi_pixels(
            vec![0u8; 20],
            2,
            2,
            &CaptureConfig {
                format: CaptureFormat::Png,
                scale: 1.0,
                ..CaptureConfig::default()
            },
        )
        .unwrap_err();
        assert!(matches!(err_png, CaptureError::Internal(_)));

        let err_zero = encode_dxgi_pixels(vec![], 0, 2, &CaptureConfig::default()).unwrap_err();
        assert!(matches!(err_zero, CaptureError::Internal(_)));
    }
}
