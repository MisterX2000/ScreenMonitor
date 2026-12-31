use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_MODE_ROTATION, DXGI_MODE_ROTATION_ROTATE90, DXGI_MODE_ROTATION_ROTATE180,
    DXGI_MODE_ROTATION_ROTATE270, DXGI_MODE_ROTATION_UNSPECIFIED,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT, IDXGIAdapter,
    IDXGIFactory1, IDXGIOutput1, IDXGIOutputDuplication,
};
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::core::Interface;

use super::{ReadError, StagingReadback, create_d3d11_device_for_adapter};
use crate::capture::{DisplayRotation, FramePool};
use crate::crop::CropRect;

fn map_dxgi_rotation(rot: DXGI_MODE_ROTATION) -> DisplayRotation {
    match rot {
        DXGI_MODE_ROTATION_ROTATE90 => DisplayRotation::Rotate90,
        DXGI_MODE_ROTATION_ROTATE180 => DisplayRotation::Rotate180,
        DXGI_MODE_ROTATION_ROTATE270 => DisplayRotation::Rotate270,
        _ => DisplayRotation::Identity,
    }
}

pub(super) enum DxgiError {
    AccessLost,
    DimensionsChanged,
    Unsupported,
}

pub(super) struct DxgiDuplicator {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    staging: StagingReadback,
    duplication: IDXGIOutputDuplication,
    rotation: DisplayRotation,
    monitor: HMONITOR,
    has_first_frame: bool,
}

impl DxgiDuplicator {
    pub(super) fn monitor(&self) -> HMONITOR {
        self.monitor
    }

    pub(super) fn try_create(target: HMONITOR) -> Result<Self, &'static str> {
        let factory: IDXGIFactory1 =
            unsafe { CreateDXGIFactory1() }.map_err(|_| "CreateDXGIFactory1 failed")?;
        let mut ai = 0;
        while let Ok(adapter) = unsafe { factory.EnumAdapters1(ai) } {
            ai += 1;
            let mut oi = 0;
            while let Ok(output) = unsafe { adapter.EnumOutputs(oi) } {
                oi += 1;
                let Ok(desc) = (unsafe { output.GetDesc() }) else {
                    continue;
                };
                if desc.Monitor == target {
                    let base_adapter: IDXGIAdapter =
                        adapter.cast().map_err(|_| "IDXGIAdapter cast failed")?;
                    let (device, context) = create_d3d11_device_for_adapter(Some(&base_adapter))
                        .ok_or("D3D11CreateDevice for adapter failed")?;
                    let out1: IDXGIOutput1 =
                        output.cast().map_err(|_| "IDXGIOutput1 cast failed")?;
                    let dup = unsafe { out1.DuplicateOutput(&device) }
                        .map_err(|_| "DuplicateOutput unsupported")?;
                    let dupl_desc = unsafe { dup.GetDesc() };
                    let raw_rot = if dupl_desc.Rotation != DXGI_MODE_ROTATION_UNSPECIFIED {
                        dupl_desc.Rotation
                    } else {
                        desc.Rotation
                    };
                    return Ok(Self {
                        device,
                        context,
                        staging: StagingReadback::new(),
                        duplication: dup,
                        rotation: map_dxgi_rotation(raw_rot),
                        monitor: target,
                        has_first_frame: false,
                    });
                }
            }
        }
        Err("Monitor output not found")
    }

    pub(super) fn acquire_and_read(
        &mut self,
        mon_w: u32,
        mon_h: u32,
        crop: CropRect,
        preview_size: [u32; 2],
        pool: &FramePool,
    ) -> Result<Option<(u32, u32, Vec<u32>)>, DxgiError> {
        let mut info = Default::default();
        let mut res = None;
        // Non-blocking poll so the capture thread sleeps in kernel Condvar rather
        // than spinning inside the GPU driver's timeout wait.
        let r = unsafe { self.duplication.AcquireNextFrame(0, &mut info, &mut res) };
        if let Err(err) = r {
            let code = err.code();
            if code == DXGI_ERROR_WAIT_TIMEOUT {
                return Ok(None);
            }
            if code == DXGI_ERROR_ACCESS_LOST {
                return Err(DxgiError::AccessLost);
            }
            return Err(DxgiError::Unsupported);
        }
        // Skip metadata/cursor-only notifications once we have an initial frame.
        if self.has_first_frame && info.LastPresentTime == 0 && info.AccumulatedFrames == 0 {
            unsafe {
                let _ = self.duplication.ReleaseFrame();
            }
            return Ok(None);
        }
        let read_res = match res.and_then(|r| r.cast::<ID3D11Texture2D>().ok()) {
            Some(tex) => self.staging.read_cropped(
                &self.device,
                &self.context,
                &tex,
                mon_w,
                mon_h,
                self.rotation,
                crop,
                preview_size,
                pool,
            ),
            None => Err(ReadError::Failed),
        };
        unsafe {
            let _ = self.duplication.ReleaseFrame();
        }
        match read_res {
            Ok(frame) => {
                self.has_first_frame = true;
                Ok(Some(frame))
            }
            Err(ReadError::UnsupportedFormat) => Err(DxgiError::Unsupported),
            Err(ReadError::DimensionsChanged) => Err(DxgiError::DimensionsChanged),
            Err(ReadError::Failed) => Ok(None),
        }
    }
}
