use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::core::Interface;

use super::{ReadError, StagingReadback};
use crate::capture::{DisplayRotation, FramePool};
use crate::crop::CropRect;

pub(super) enum WgcReadResult {
    Frame(u32, u32, Vec<u32>),
    NoFrame,
    DimensionsChanged,
}

pub(super) struct WgcCapturer {
    winrt_dev: IDirect3DDevice,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    pool_size: SizeInt32,
    monitor: HMONITOR,
}

impl WgcCapturer {
    pub(super) fn monitor(&self) -> HMONITOR {
        self.monitor
    }

    pub(super) fn try_create(
        device: &ID3D11Device,
        target: HMONITOR,
    ) -> Result<Self, &'static str> {
        let interop: IGraphicsCaptureItemInterop =
            windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
                .map_err(|_| "WGC interop unavailable")?;
        let item: GraphicsCaptureItem =
            unsafe { interop.CreateForMonitor(target) }.map_err(|_| "CreateForMonitor failed")?;
        let size = item.Size().map_err(|_| "item.Size failed")?;
        let dxgi_dev: IDXGIDevice = device.cast().map_err(|_| "IDXGIDevice cast failed")?;
        let insp = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi_dev) }
            .map_err(|_| "WinRT D3D device failed")?;
        let winrt_dev = insp
            .cast::<IDirect3DDevice>()
            .map_err(|_| "IDirect3DDevice cast failed")?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &winrt_dev,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            size,
        )
        .map_err(|_| "CreateFreeThreaded failed")?;
        let session = pool
            .CreateCaptureSession(&item)
            .map_err(|_| "CreateCaptureSession failed")?;
        let _ = session.SetIsCursorCaptureEnabled(true);
        let _ = session.SetIsBorderRequired(false);
        session.StartCapture().map_err(|_| "StartCapture failed")?;
        Ok(Self {
            winrt_dev,
            pool,
            session,
            pool_size: size,
            monitor: target,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn try_read(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        staging: &mut StagingReadback,
        mon_w: u32,
        mon_h: u32,
        crop: CropRect,
        preview_size: [u32; 2],
        pool: &FramePool,
    ) -> WgcReadResult {
        // Drain any older queued frames so we always read the freshest surface.
        let mut latest = None;
        while let Ok(next) = self.pool.TryGetNextFrame() {
            if let Some(prev) = latest.replace(next) {
                let _ = prev.Close();
            }
        }
        let Some(frame) = latest else {
            return WgcReadResult::NoFrame;
        };

        if let Ok(content_size) = frame.ContentSize()
            && content_size.Width > 0
            && content_size.Height > 0
            && (content_size.Width != self.pool_size.Width
                || content_size.Height != self.pool_size.Height)
        {
            let _ = self.pool.Recreate(
                &self.winrt_dev,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                2,
                content_size,
            );
            self.pool_size = content_size;
            let _ = frame.Close();
            return WgcReadResult::DimensionsChanged;
        }

        let res = (|| -> Result<(u32, u32, Vec<u32>), ReadError> {
            let surf = frame.Surface().map_err(|_| ReadError::Failed)?;
            let access: IDirect3DDxgiInterfaceAccess =
                surf.cast().map_err(|_| ReadError::Failed)?;
            let tex: ID3D11Texture2D =
                unsafe { access.GetInterface() }.map_err(|_| ReadError::Failed)?;
            staging.read_cropped(
                device,
                context,
                &tex,
                mon_w,
                mon_h,
                DisplayRotation::Identity,
                crop,
                preview_size,
                pool,
            )
        })();
        let _ = frame.Close();
        match res {
            Ok((w, h, pixels)) => WgcReadResult::Frame(w, h, pixels),
            Err(ReadError::DimensionsChanged) => WgcReadResult::DimensionsChanged,
            Err(_) => WgcReadResult::NoFrame,
        }
    }
}

impl Drop for WgcCapturer {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}
