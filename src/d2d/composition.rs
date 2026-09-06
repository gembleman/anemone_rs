use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::*,
            Direct3D::*,
            Direct3D11::*,
            DirectComposition::*,
            Dxgi::{Common::*, *},
        },
        System::Threading::WaitForSingleObjectEx,
        UI::WindowsAndMessaging::GetClientRect,
    },
    core::*,
};

#[must_use]
pub enum WaitOutcome {
    Ready,
    Timeout,
    Failed(Error),
}

pub struct CompositionRenderer {
    _d3d_device: ID3D11Device,
    d2d_context: ID2D1DeviceContext,
    swap_chain: IDXGISwapChain2,
    bitmap: Option<ID2D1Bitmap1>,
    frame_latency_handle: HANDLE,

    _dcomp_device: IDCompositionDevice,
    _dcomp_target: IDCompositionTarget,
    _dcomp_visual: IDCompositionVisual,
}

struct HandleGuard(HANDLE);

impl HandleGuard {
    fn into_inner(mut self) -> HANDLE {
        let handle = self.0;
        self.0 = HANDLE::default();
        handle
    }
}

impl Drop for HandleGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

impl CompositionRenderer {
    pub fn new(hwnd: HWND, d2d_factory: &ID2D1Factory1) -> Result<Self> {
        unsafe {
            let d3d_device = create_d3d_device_with_fallback()?;

            let dxgi_device: IDXGIDevice = d3d_device.cast()?;

            let (swap_chain, frame_latency_handle) =
                create_composition_swap_chain(hwnd, &dxgi_device)?;

            let d2d_device = d2d_factory.CreateDevice(&dxgi_device)?;
            let d2d_context = d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;

            let bitmap = create_bitmap_from_swapchain(&d2d_context, &swap_chain)?;
            d2d_context.SetTarget(&bitmap);

            let (dcomp_device, dcomp_target, dcomp_visual) =
                bind_composition_tree(hwnd, &dxgi_device, &swap_chain)?;

            Ok(Self {
                _d3d_device: d3d_device,
                d2d_context,
                swap_chain,
                bitmap: Some(bitmap),
                frame_latency_handle: frame_latency_handle.into_inner(),
                _dcomp_device: dcomp_device,
                _dcomp_target: dcomp_target,
                _dcomp_visual: dcomp_visual,
            })
        }
    }

    pub fn wait_for_back_buffer(&self, timeout_ms: u32) -> WaitOutcome {
        let result = unsafe { WaitForSingleObjectEx(self.frame_latency_handle, timeout_ms, false) };
        match result {
            WAIT_OBJECT_0 => WaitOutcome::Ready,
            WAIT_TIMEOUT => WaitOutcome::Timeout,
            WAIT_FAILED => WaitOutcome::Failed(Error::from_thread()),
            _ => WaitOutcome::Failed(Error::new(
                E_UNEXPECTED,
                format!("unexpected frame wait result: 0x{:08X}", result.0),
            )),
        }
    }

    pub fn begin_draw(&self) -> &ID2D1DeviceContext {
        unsafe {
            self.d2d_context.BeginDraw();
        }
        &self.d2d_context
    }

    pub fn set_dpi(&self, dpi: f32) -> bool {
        let mut current_x = 0.0;
        let mut current_y = 0.0;
        unsafe {
            self.d2d_context.GetDpi(&mut current_x, &mut current_y);
        }
        if (current_x - dpi).abs() < f32::EPSILON && (current_y - dpi).abs() < f32::EPSILON {
            return false;
        }
        unsafe {
            self.d2d_context.SetDpi(dpi, dpi);
        }
        true
    }

    #[allow(dead_code)]
    pub fn end_draw_and_present(&self, sync_interval: u32) -> Result<()> {
        self.end_draw()?;
        self.present(sync_interval)
    }

    pub fn end_draw(&self) -> Result<()> {
        unsafe { self.d2d_context.EndDraw(None, None) }
    }

    pub fn present(&self, sync_interval: u32) -> Result<()> {
        unsafe {
            self.swap_chain
                .Present(sync_interval, DXGI_PRESENT::default())
                .ok()
        }
    }

    pub fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        if width == 0 || height == 0 {
            return Ok(());
        }

        unsafe {
            self.d2d_context.SetTarget(None);
            self.bitmap = None;
            self.swap_chain.ResizeBuffers(
                0,
                width,
                height,
                DXGI_FORMAT_UNKNOWN,
                DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT,
            )?;
            let new_bitmap = create_bitmap_from_swapchain(&self.d2d_context, &self.swap_chain)?;
            self.d2d_context.SetTarget(&new_bitmap);
            self.bitmap = Some(new_bitmap);
        }
        Ok(())
    }
}

unsafe fn create_d3d_device(driver_type: D3D_DRIVER_TYPE) -> Result<ID3D11Device> {
    let mut device = None;
    unsafe {
        D3D11CreateDevice(
            None,
            driver_type,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
    }
    device.ok_or_else(|| Error::from_hresult(E_FAIL))
}

unsafe fn create_d3d_device_with_fallback() -> Result<ID3D11Device> {
    unsafe {
        match create_d3d_device(D3D_DRIVER_TYPE_HARDWARE) {
            Ok(device) => Ok(device),
            Err(hardware_error) => {
                tracing::warn!(
                    "D3D11 hardware device creation failed ({hardware_error}); trying WARP"
                );
                match create_d3d_device(D3D_DRIVER_TYPE_WARP) {
                    Ok(device) => {
                        tracing::warn!("D3D11 WARP renderer is active");
                        Ok(device)
                    }
                    Err(warp_error) => Err(Error::new(
                        warp_error.code(),
                        format!(
                            "D3D11 device creation failed: hardware={hardware_error}; \
                             WARP={warp_error}"
                        ),
                    )),
                }
            }
        }
    }
}

unsafe fn create_composition_swap_chain(
    hwnd: HWND,
    dxgi_device: &IDXGIDevice,
) -> Result<(IDXGISwapChain2, HandleGuard)> {
    unsafe {
        let dxgi_adapter: IDXGIAdapter = dxgi_device.GetAdapter()?;
        let dxgi_factory: IDXGIFactory2 = dxgi_adapter.GetParent()?;

        let mut rect = RECT::default();
        GetClientRect(hwnd, &mut rect)?;
        let width = (rect.right - rect.left).max(1) as u32;
        let height = (rect.bottom - rect.top).max(1) as u32;

        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: width,
            Height: height,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            Flags: DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32,
        };

        let swap_chain_v1 = dxgi_factory.CreateSwapChainForComposition(dxgi_device, &desc, None)?;
        let swap_chain: IDXGISwapChain2 = swap_chain_v1.cast()?;
        swap_chain.SetMaximumFrameLatency(1)?;
        let frame_latency_handle = swap_chain.GetFrameLatencyWaitableObject();
        if frame_latency_handle.is_invalid() {
            return Err(Error::from_hresult(E_FAIL));
        }
        Ok((swap_chain, HandleGuard(frame_latency_handle)))
    }
}

unsafe fn bind_composition_tree(
    hwnd: HWND,
    dxgi_device: &IDXGIDevice,
    swap_chain: &IDXGISwapChain2,
) -> Result<(
    IDCompositionDevice,
    IDCompositionTarget,
    IDCompositionVisual,
)> {
    unsafe {
        let dcomp_device_v2: IDCompositionDesktopDevice = DCompositionCreateDevice2(dxgi_device)?;
        let dcomp_device: IDCompositionDevice = dcomp_device_v2.cast()?;

        let dcomp_target = dcomp_device.CreateTargetForHwnd(hwnd, true)?;

        let dcomp_visual = dcomp_device.CreateVisual()?;
        dcomp_visual.SetContent(swap_chain)?;
        dcomp_target.SetRoot(&dcomp_visual)?;
        dcomp_device.Commit()?;

        Ok((dcomp_device, dcomp_target, dcomp_visual))
    }
}

impl Drop for CompositionRenderer {
    fn drop(&mut self) {
        if !self.frame_latency_handle.is_invalid() {
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(self.frame_latency_handle);
            }
        }
    }
}

unsafe fn create_bitmap_from_swapchain(
    dc: &ID2D1DeviceContext,
    swap_chain: &IDXGISwapChain1,
) -> Result<ID2D1Bitmap1> {
    unsafe {
        let surface: IDXGISurface = swap_chain.GetBuffer(0)?;
        dc.CreateBitmapFromDxgiSurface(&surface, None)
    }
}
