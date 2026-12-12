use mirror_core::{CaptureAdmission, CaptureOutcome, CaptureResult, MirrorCore, Rgb8};
use std::num::{NonZeroU32, NonZeroUsize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::time::{Duration, Instant};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0, Fxc::D3DCompile, ID3DInclude,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_UNORDERED_ACCESS, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_FLAG_DO_NOT_WAIT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11ComputeShader, ID3D11Device, ID3D11DeviceContext,
    ID3D11Multithread, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::{
    Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC},
    DXGI_ERROR_WAS_STILL_DRAWING, IDXGIAdapter, IDXGIDevice,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, InvalidateRect, PAINTSTRUCT,
    UpdateWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
    GetWindowThreadProcessId, IsWindowVisible, MSG, PM_REMOVE, PeekMessageW, RegisterClassW,
    SW_SHOWNOACTIVATE, SetTimer, ShowWindow, TranslateMessage, WM_PAINT, WM_TIMER, WNDCLASSW,
    WS_EX_NOACTIVATE, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{Error, IInspectable, Interface, PCSTR, PCWSTR, factory, s, w};

type SmokeResult<T> = Result<T, Box<dyn std::error::Error>>;
const WINDOW_WIDTH: i32 = 256;
const WINDOW_HEIGHT: i32 = 128;
const GRID_WIDTH: u32 = 4;
const GRID_HEIGHT: u32 = 2;
pub const CELL_COUNT: usize = (GRID_WIDTH * GRID_HEIGHT) as usize;
const FRAME_POOL_SIZE: i32 = 2;
const PAINT_TIMER: usize = 1;
static BRIGHT_PATTERN: AtomicBool = AtomicBool::new(false);

pub struct Receipt {
    pub source_width: u32,
    pub source_height: u32,
    pub readback_bytes: usize,
    pub cells_verified: usize,
    pub palette: [Rgb8; CELL_COUNT],
}

pub fn run() -> SmokeResult<Receipt> {
    crate::stage("WINRT_INIT_BEGIN")?;
    let _apartment = Apartment::initialize()?;
    if !GraphicsCaptureSession::IsSupported()? {
        return Err("Windows Graphics Capture unsupported in this session".into());
    }

    crate::stage("OWN_WINDOW_CREATE_BEGIN")?;
    let window = TestWindow::show()?;
    crate::stage("D3D11_INIT_BEGIN")?;
    let gpu = Gpu::create()?;
    crate::stage("WGC_OWN_WINDOW_START_BEGIN")?;
    let stream = CaptureStream::start(&window, &gpu.winrt_device)?;
    crate::stage("WGC_OWN_WINDOW_STARTED")?;
    let clock = Instant::now();
    let mut core = MirrorCore::new(
        NonZeroUsize::new(CELL_COUNT).unwrap(),
        (0..CELL_COUNT).collect(),
        NonZeroU32::new(12).unwrap(),
        3,
    )
    .map_err(|error| format!("palette settings: {error:?}"))?;

    let deadline = Instant::now() + Duration::from_secs(5);
    let (source_width, source_height, colors) = loop {
        let admission = core
            .begin_capture(clock.elapsed())
            .map_err(|error| format!("capture admission: {error:?}"))?;
        match admission {
            CaptureAdmission::Started(ticket) => {
                match stream
                    .latest_frame(deadline)
                    .and_then(|frame| gpu.reduce(frame, deadline))
                {
                    Ok((width, height, colors)) => {
                        let outcome = core.complete_capture(
                            clock.elapsed(),
                            ticket,
                            CaptureResult::Frame(&colors),
                        );
                        if outcome != Ok(CaptureOutcome::FrameQueued) {
                            return Err(format!("palette admission: {outcome:?}").into());
                        }
                        break (width, height, colors);
                    }
                    Err(error) => {
                        let outcome =
                            core.complete_capture(clock.elapsed(), ticket, CaptureResult::Failed);
                        if !matches!(outcome, Ok(CaptureOutcome::RetryAt(_)))
                            || Instant::now() >= deadline
                        {
                            return Err(error);
                        }
                    }
                }
            }
            CaptureAdmission::RetryAt(time) => {
                std::thread::sleep(time.saturating_sub(clock.elapsed()));
            }
            CaptureAdmission::Paused | CaptureAdmission::InFlight => {
                return Err("capture unavailable".into());
            }
        }
    };
    let palette = core
        .poll(clock.elapsed())
        .map_err(|error| format!("palette clock: {error:?}"))?
        .ok_or("palette missing after successful capture")?;
    if palette != colors || !matches_test_pattern(palette) {
        return Err("GPU palette did not match the generated window pattern".into());
    }
    crate::stage("GPU_PALETTE_VERIFIED")?;
    Ok(Receipt {
        source_width,
        source_height,
        readback_bytes: CELL_COUNT * 4,
        cells_verified: palette.len(),
        palette: colors,
    })
}

struct Apartment;

impl Apartment {
    fn initialize() -> SmokeResult<Self> {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() };
    }
}

struct TestWindow(HWND);

impl TestWindow {
    fn show() -> SmokeResult<Self> {
        let class_name = w!("MirrorGpuSyntheticTestWindow");
        let window = unsafe {
            let instance = HINSTANCE(GetModuleHandleW(PCWSTR::null())?.0);
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                lpszClassName: class_name,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err(Error::from_thread().into());
            }
            Self(CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                class_name,
                w!("Mirror GPU test pattern"),
                WS_POPUP,
                24,
                60,
                WINDOW_WIDTH,
                WINDOW_HEIGHT,
                None,
                None,
                Some(instance),
                None,
            )?)
        };
        unsafe {
            let _ = ShowWindow(window.0, SW_SHOWNOACTIVATE);
            if !IsWindowVisible(window.0).as_bool() {
                return Err("generated test window did not become visible".into());
            }
            if SetTimer(Some(window.0), PAINT_TIMER, 62, None) == 0 {
                return Err("could not start the generated window repaint timer".into());
            }
            let _ = UpdateWindow(window.0);
        }
        Ok(window)
    }

    fn item(&self) -> SmokeResult<GraphicsCaptureItem> {
        let mut owner = 0;
        let thread = unsafe { GetWindowThreadProcessId(self.0, Some(&mut owner)) };
        if thread == 0 || owner != std::process::id() {
            return Err("capture target must be the test window owned by this process".into());
        }
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        Ok(unsafe { interop.CreateForWindow(self.0)? })
    }
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_TIMER && wparam.0 == PAINT_TIMER {
        BRIGHT_PATTERN.fetch_xor(true, Ordering::Relaxed);
        let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
        return LRESULT(0);
    }
    if message != WM_PAINT {
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    }
    let mut paint = PAINTSTRUCT::default();
    let mut area = RECT::default();
    unsafe {
        let dc = BeginPaint(hwnd, &mut paint);
        if GetClientRect(hwnd, &mut area).is_ok() && !dc.0.is_null() {
            let mid = area.right / 2;
            let brightness = if BRIGHT_PATTERN.load(Ordering::Relaxed) {
                216
            } else {
                176
            };
            for (left, right, color) in [(0, mid, brightness), (mid, area.right, brightness << 8)] {
                let brush = CreateSolidBrush(COLORREF(color));
                if !brush.0.is_null() {
                    let rect = RECT {
                        left,
                        top: 0,
                        right,
                        bottom: area.bottom,
                    };
                    FillRect(dc, &rect, brush);
                    let _ = DeleteObject(brush.into());
                }
            }
        }
        let _ = EndPaint(hwnd, &paint);
    }
    LRESULT(0)
}

fn dispatch_window_messages() {
    let mut message = MSG::default();
    unsafe {
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

struct CaptureStream {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    notification: Receiver<()>,
    token: i64,
}

impl CaptureStream {
    fn start(window: &TestWindow, device: &IDirect3DDevice) -> SmokeResult<Self> {
        let item = window.item()?;
        let size = item.Size()?;
        if size.Width != WINDOW_WIDTH || size.Height != WINDOW_HEIGHT {
            return Err("unexpected test window capture size".into());
        }
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            FRAME_POOL_SIZE,
            size,
        )?;
        let session = pool.CreateCaptureSession(&item)?;
        let (notify, notification) = sync_channel(1);
        let handler =
            TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(move |_, _| {
                let _ = notify.try_send(());
                Ok(())
            });
        let token = pool.FrameArrived(&handler)?;
        let stream = Self {
            pool,
            session,
            notification,
            token,
        };
        stream.session.SetIsCursorCaptureEnabled(false)?;
        stream.session.StartCapture()?;
        unsafe {
            let _ = InvalidateRect(Some(window.0), None, false);
            let _ = UpdateWindow(window.0);
        }
        Ok(stream)
    }

    fn latest_frame(&self, deadline: Instant) -> SmokeResult<Direct3D11CaptureFrame> {
        let mut arrivals = 0;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(format!(
                    "generated window delivered no frame within the time limit ({arrivals} notifications)"
                )
                .into());
            }
            dispatch_window_messages();
            match self
                .notification
                .recv_timeout(remaining.min(Duration::from_millis(20)))
            {
                Ok(()) => {
                    arrivals += 1;
                    let mut latest: Option<Direct3D11CaptureFrame> = None;
                    for _ in 0..FRAME_POOL_SIZE {
                        match self.pool.TryGetNextFrame() {
                            Ok(frame) => {
                                if let Some(previous) = latest.replace(frame) {
                                    previous.Close()?;
                                }
                            }
                            // windows-rs represents the null frame of an empty pool as Error::empty().
                            Err(error) if error.code().is_ok() => break,
                            Err(error) => return Err(error.into()),
                        }
                    }
                    if let Some(frame) = latest {
                        return Ok(frame);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    return Err("frame arrival channel disconnected".into());
                }
            }
        }
    }
}

impl Drop for CaptureStream {
    fn drop(&mut self) {
        let _ = self.pool.RemoveFrameArrived(self.token);
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

struct Gpu {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    winrt_device: IDirect3DDevice,
    shader: ID3D11ComputeShader,
}

impl Gpu {
    fn create() -> SmokeResult<Self> {
        let (mut device, mut context) = (None, None);
        unsafe {
            D3D11CreateDevice(
                None::<&IDXGIAdapter>,
                D3D_DRIVER_TYPE_HARDWARE,
                Default::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        let device = device.ok_or("missing hardware D3D11 device")?;
        let context = context.ok_or("missing hardware D3D11 context")?;
        let multithread: ID3D11Multithread = context.cast()?;
        unsafe {
            let _ = multithread.SetMultithreadProtected(true);
            if !multithread.GetMultithreadProtected().as_bool() {
                return Err("D3D11 device did not enable cross-thread protection".into());
            }
        }
        let dxgi = device.cast::<IDXGIDevice>()?;
        let winrt_device = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)? }.cast()?;
        let shader = compile_shader(&device)?;
        Ok(Self {
            device,
            context,
            winrt_device,
            shader,
        })
    }

    fn reduce(
        &self,
        frame: Direct3D11CaptureFrame,
        deadline: Instant,
    ) -> SmokeResult<(u32, u32, [Rgb8; CELL_COUNT])> {
        let surface: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
        let captured: ID3D11Texture2D = unsafe { surface.GetInterface()? };
        let mut captured_desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { captured.GetDesc(&mut captured_desc) };
        if captured_desc.Width != WINDOW_WIDTH as u32
            || captured_desc.Height != WINDOW_HEIGHT as u32
            || captured_desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM
        {
            return Err("unexpected hardware capture texture".into());
        }
        let shader_input = self.texture(&D3D11_TEXTURE2D_DESC {
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
            Usage: D3D11_USAGE_DEFAULT,
            ..captured_desc
        })?;
        let palette_desc = D3D11_TEXTURE2D_DESC {
            Width: GRID_WIDTH,
            Height: GRID_HEIGHT,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_UNORDERED_ACCESS.0 as u32,
            ..Default::default()
        };
        let small_gpu = self.texture(&palette_desc)?;
        let small_cpu = self.texture(&D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..palette_desc
        })?;
        let (mut input, mut output) = (None, None);
        unsafe {
            self.device
                .CreateShaderResourceView(&shader_input, None, Some(&mut input))?;
            self.device
                .CreateUnorderedAccessView(&small_gpu, None, Some(&mut output))?;
        }
        let input = input.ok_or("missing source shader view")?;
        let output = output.ok_or("missing palette shader view")?;
        unsafe {
            self.context.CopyResource(&shader_input, &captured);
            self.context.CSSetShaderResources(0, Some(&[Some(input)]));
            self.context
                .CSSetUnorderedAccessViews(0, 1, Some(&Some(output)), None);
            self.context.CSSetShader(&self.shader, None);
            self.context
                .Dispatch(GRID_WIDTH.div_ceil(8), GRID_HEIGHT.div_ceil(8), 1);
            self.context.CSSetShaderResources(0, Some(&[None]));
            self.context
                .CSSetUnorderedAccessViews(0, 1, Some(&None), None);
            self.context.CopyResource(&small_cpu, &small_gpu);
            self.context.Flush();
        }
        frame.Close()?;
        let colors = self.read_palette(&small_cpu, deadline)?;
        Ok((captured_desc.Width, captured_desc.Height, colors))
    }

    fn texture(&self, description: &D3D11_TEXTURE2D_DESC) -> SmokeResult<ID3D11Texture2D> {
        let mut result = None;
        unsafe {
            self.device
                .CreateTexture2D(description, None, Some(&mut result))?
        };
        result.ok_or_else(|| "D3D11 texture missing".into())
    }

    fn read_palette(
        &self,
        readback: &ID3D11Texture2D,
        deadline: Instant,
    ) -> SmokeResult<[Rgb8; CELL_COUNT]> {
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        loop {
            let result = unsafe {
                self.context.Map(
                    readback,
                    0,
                    D3D11_MAP_READ,
                    D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
                    Some(&mut mapped),
                )
            };
            match result {
                Ok(()) => break,
                Err(error)
                    if error.code() == DXGI_ERROR_WAS_STILL_DRAWING
                        && Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(8));
                }
                Err(error) => return Err(error.into()),
            }
        }
        let palette = if !mapped.pData.is_null() && mapped.RowPitch >= GRID_WIDTH * 4 {
            Some(std::array::from_fn(|index| {
                let row = index / GRID_WIDTH as usize;
                let col = index % GRID_WIDTH as usize;
                let offset = row * mapped.RowPitch as usize + col * 4;
                let pixel = unsafe { mapped.pData.cast::<u8>().add(offset) };
                unsafe { Rgb8(*pixel, *pixel.add(1), *pixel.add(2)) }
            }))
        } else {
            None
        };
        unsafe { self.context.Unmap(readback, 0) };
        palette.ok_or_else(|| "invalid GPU palette readback layout".into())
    }
}

fn compile_shader(device: &ID3D11Device) -> SmokeResult<ID3D11ComputeShader> {
    let source = include_bytes!("reduce.hlsl");
    let mut compiled = None;
    unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            PCSTR::null(),
            None,
            None::<&ID3DInclude>,
            s!("main"),
            s!("cs_5_0"),
            0,
            0,
            &mut compiled,
            None,
        )?;
    }
    let code = compiled.ok_or("compute shader compiler returned no bytecode")?;
    let mut shader = None;
    unsafe {
        let bytecode =
            std::slice::from_raw_parts(code.GetBufferPointer().cast(), code.GetBufferSize());
        device.CreateComputeShader(bytecode, None, Some(&mut shader))?;
    }
    shader.ok_or_else(|| "hardware compute shader missing".into())
}

fn matches_test_pattern(palette: &[Rgb8]) -> bool {
    palette.len() == CELL_COUNT
        && palette
            .iter()
            .enumerate()
            .all(|(index, &Rgb8(red, green, blue))| {
                let (dominant, other) = if index % (GRID_WIDTH as usize) < GRID_WIDTH as usize / 2 {
                    (red, green)
                } else {
                    (green, red)
                };
                dominant.saturating_sub(other) >= 40 && dominant.saturating_sub(blue) >= 40
            })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_pattern_without_retaining_pixel_data() {
        let red = Rgb8(216, 0, 0);
        let green = Rgb8(0, 216, 0);
        assert!(matches_test_pattern(&[
            red, red, green, green, red, red, green, green
        ]));
        assert!(!matches_test_pattern(&[red; CELL_COUNT]));
        assert!(!matches_test_pattern(&[green; CELL_COUNT - 1]));
    }
}
