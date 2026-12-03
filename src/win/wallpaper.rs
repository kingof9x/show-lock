//! The desktop wallpaper as a picture, for the "wallpaper only" lock screen.
//!
//! Decoded with Windows Imaging Component, which reads every format Windows
//! accepts as a wallpaper (JPEG, PNG, BMP, HEIC with the extension, ...).

use std::path::PathBuf;

use windows::core::HSTRING;
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppRGBA, IWICBitmapSource, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};

use crate::blur::Image;

/// Longest side we keep. Bigger wallpapers are scaled down to this.
const MAX_SIDE: u32 = 3840;

/// The current wallpaper, or `None` if there isn't one (a solid colour, for
/// example) or it can't be read.
pub fn load() -> Option<Image> {
    // On its own thread so COM is set up the way we want, whatever the
    // calling thread (eframe's UI thread uses OLE) does later.
    std::thread::spawn(|| {
        let paths = candidates();
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let image = paths.iter().find_map(|p| decode(p).ok());
            CoUninitialize();
            image
        }
    })
    .join()
    .ok()
    .flatten()
}

/// The wallpaper file Windows reports, then the copy Windows keeps for
/// itself (still there when the original has been moved or deleted).
fn candidates() -> Vec<PathBuf> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETDESKWALLPAPER,
    };
    let mut paths = Vec::new();
    let mut buf = [0u16; 1024];
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buf.len() as u32,
            buf.as_mut_ptr().cast(),
            0,
        )
    };
    if ok != 0 {
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        if len > 0 {
            paths.push(PathBuf::from(String::from_utf16_lossy(&buf[..len])));
        }
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        paths.push(
            PathBuf::from(appdata)
                .join("Microsoft")
                .join("Windows")
                .join("Themes")
                .join("TranscodedWallpaper"),
        );
    }
    paths.retain(|p| p.is_file());
    paths
}

unsafe fn decode(path: &std::path::Path) -> windows::core::Result<Image> {
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let decoder = factory.CreateDecoderFromFilename(
            &HSTRING::from(path.as_os_str()),
            None,
            GENERIC_READ,
            WICDecodeMetadataCacheOnDemand,
        )?;
        let mut source: IWICBitmapSource = decoder.GetFrame(0)?.into();

        let (mut w, mut h) = (0u32, 0u32);
        source.GetSize(&mut w, &mut h)?;
        if w == 0 || h == 0 {
            return Err(windows::core::Error::empty());
        }
        let longest = w.max(h);
        if longest > MAX_SIDE {
            let (sw, sh) = (
                (u64::from(w) * u64::from(MAX_SIDE) / u64::from(longest)).max(1) as u32,
                (u64::from(h) * u64::from(MAX_SIDE) / u64::from(longest)).max(1) as u32,
            );
            let scaler = factory.CreateBitmapScaler()?;
            scaler.Initialize(&source, sw, sh, WICBitmapInterpolationModeFant)?;
            source = scaler.into();
            (w, h) = (sw, sh);
        }

        let converter = factory.CreateFormatConverter()?;
        converter.Initialize(
            &source,
            &GUID_WICPixelFormat32bppRGBA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let stride = w * 4;
        let mut rgba = vec![0u8; stride as usize * h as usize];
        converter.CopyPixels(std::ptr::null(), stride, &mut rgba)?;
        // Wallpapers are opaque; don't let a stray alpha channel show through.
        for px in rgba.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        Ok(Image {
            width: w as usize,
            height: h as usize,
            rgba,
        })
    }
}
