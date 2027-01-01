//! 게임 아이콘으로 올린 그림. Windows의 그림 코덱(WIC)으로 읽고, 고른 파일은 작은 정사각형 JPEG로 바꾼다.

use dobongque_core::icon;
use std::path::Path;
use std::ptr::null;
use windows::Win32::Foundation::{GENERIC_READ, HWND};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, SHCreateMemStream, SIGDN_FILESYSPATH};
use windows_core::{HSTRING, Result, w};

/// 화면에 쓰는 가장 큰 크기로 충분한 한 변 (화소)
pub const SIDE: usize = 128;
/// 투명한 곳을 채우는 색. 웹의 app.js도 같은 색을 쓴다.
const BACK: [u8; 3] = [0x3A, 0x2C, 0x2A];
/// 아이콘 파일에는 크기가 다른 그림이 여럿 들어 있다. 움직이는 그림은 장면이 많으므로 앞부분만 본다.
const MAX_FRAMES: u32 = 32;

fn factory() -> Result<IWICImagingFactory> {
    unsafe {
        // 이미 준비되어 있어도 된다.
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
    }
}

/// 가운데를 정사각형으로 잘라 `SIDE`에 맞추고 투명한 곳을 채운다. 화소마다 파랑, 초록, 빨강.
fn square(factory: &IWICImagingFactory, decoder: &IWICBitmapDecoder) -> Result<Vec<[u8; 3]>> {
    unsafe {
        let size = |frame: &IWICBitmapFrameDecode| -> Result<(u32, u32)> {
            let (mut w, mut h) = (0, 0);
            frame.GetSize(&mut w, &mut h)?;
            Ok((w, h))
        };
        let mut frame = decoder.GetFrame(0)?;
        let (mut w, mut h) = size(&frame)?;
        for i in 1..decoder.GetFrameCount()?.min(MAX_FRAMES) {
            let Ok(other) = decoder.GetFrame(i) else { continue };
            let (wider, higher) = size(&other)?;
            if wider.min(higher) > w.min(h) {
                (frame, w, h) = (other, wider, higher);
            }
        }
        let converter = factory.CreateFormatConverter()?;
        let (format, dither, palette) =
            (&GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom);
        converter.Initialize(&frame, format, dither, None, 0.0, palette)?;
        let side = w.min(h) as i32;
        let (x, y) = ((w as i32 - side) / 2, (h as i32 - side) / 2);
        let clipper = factory.CreateBitmapClipper()?;
        clipper.Initialize(&converter, &WICRect { X: x, Y: y, Width: side, Height: side })?;
        let scaler = factory.CreateBitmapScaler()?;
        scaler.Initialize(&clipper, SIDE as u32, SIDE as u32, WICBitmapInterpolationModeFant)?;
        let mut pixels = vec![0; SIDE * SIDE * 4];
        scaler.CopyPixels(null(), SIDE as u32 * 4, &mut pixels)?;
        let fill = |&[b, g, r, a]: &[u8; 4]| {
            let mix = |color: u8, back: u8| color.saturating_add((u32::from(back) * u32::from(255 - a) / 255) as u8);
            [mix(b, BACK[0]), mix(g, BACK[1]), mix(r, BACK[2])]
        };
        Ok(pixels.as_chunks().0.iter().map(fill).collect())
    }
}

/// 게임에 저장된 아이콘의 화소. 읽을 수 없으면 None.
pub fn read(text: &str) -> Option<Vec<u32>> {
    let icon = icon::read(text)?;
    let read = || unsafe {
        let factory = factory()?;
        let stream = SHCreateMemStream(Some(&icon.bytes)).ok_or_else(windows_core::Error::from_thread)?;
        let decoder = factory.CreateDecoderFromStream(&stream, null(), WICDecodeMetadataCacheOnDemand)?;
        square(&factory, &decoder)
    };
    let pixels: Result<_> = read();
    Some(pixels.ok()?.into_iter().map(|[b, g, r]| u32::from_le_bytes([b, g, r, 0xFF])).collect())
}

fn encode(factory: &IWICImagingFactory, pixels: &[[u8; 3]]) -> Result<Vec<u8>> {
    unsafe {
        let stream = SHCreateMemStream(None).ok_or_else(windows_core::Error::from_thread)?;
        let encoder = factory.CreateEncoder(&GUID_ContainerFormatJpeg, null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.ok_or_else(windows_core::Error::from_thread)?;
        frame.Initialize(None)?;
        frame.SetSize(SIDE as u32, SIDE as u32)?;
        frame.SetPixelFormat(&mut GUID_WICPixelFormat24bppBGR.clone())?;
        frame.WritePixels(SIDE as u32, SIDE as u32 * 3, pixels.as_flattened())?;
        frame.Commit()?;
        encoder.Commit()?;
        let mut size = 0;
        stream.Seek(0, STREAM_SEEK_END, Some(&mut size))?;
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        let (mut bytes, mut read) = (vec![0u8; size as usize], 0);
        stream.Read(bytes.as_mut_ptr().cast(), size as u32, Some(&mut read)).ok()?;
        bytes.truncate(read as usize);
        Ok(bytes)
    }
}

/// 그림 파일을 게임에 저장할 모양으로 바꾼다. 오류는 창에 그대로 보인다.
pub fn load(path: &Path) -> std::result::Result<String, String> {
    let load = || unsafe {
        let factory = factory()?;
        let path = HSTRING::from(path);
        let decoder = factory.CreateDecoderFromFilename(&path, None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        encode(&factory, &square(&factory, &decoder)?)
    };
    let bytes: Result<_> = load();
    let bytes = bytes.map_err(|_| {
        tr!("그림을 읽지 못했어요. PNG나 JPG 파일을 골라 주세요.", "Couldn't read the image. Choose a PNG or JPG file.")
    })?;
    icon::write(bytes).map_err(|error| error.0)
}

/// 그림 파일을 고르는 창. 고르지 않고 닫으면 None.
pub fn pick(owner: windows_sys::Win32::Foundation::HWND) -> Option<std::path::PathBuf> {
    let pick = || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetTitle(&HSTRING::from(tr!("아이콘으로 쓸 그림", "Choose an icon image")))?;
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
            pszName: tr!(w!("그림"), w!("Images")),
            pszSpec: w!("*.png;*.jpg;*.jpeg;*.webp;*.bmp;*.gif;*.ico"),
        }])?;
        dialog.Show(Some(HWND(owner.cast())))?;
        let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = name.to_hstring();
        CoTaskMemFree(Some(name.0.cast()));
        Result::Ok(path.to_os_string().into())
    };
    pick().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dobongque_core::ids::new_id;
    use png::{BitDepth, ColorType, Encoder};

    /// 왼쪽 절반은 빨강, 오른쪽 절반은 투명한 그림.
    fn half(w: u32, h: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut encoder = Encoder::new(&mut bytes, w, h);
        encoder.set_color(ColorType::Rgba);
        encoder.set_depth(BitDepth::Eight);
        let pixel = |i: u32| if i % w < w / 2 { [255, 0, 0, 255] } else { [255, 255, 255, 0] };
        let pixels: Vec<u8> = (0..w * h).flat_map(pixel).collect();
        encoder.write_header().unwrap().write_image_data(&pixels).unwrap();
        bytes
    }

    #[test]
    fn 고른_그림을_잘라_줄이고_다시_읽는다() {
        let path = std::env::temp_dir().join(format!("dobongque-아이콘-{}.png", new_id()));
        let near = |pixel: u32, [b, g, r]: [u8; 3]| {
            let [pb, pg, pr, a] = pixel.to_le_bytes();
            a == 255 && pb.abs_diff(b) < 12 && pg.abs_diff(g) < 12 && pr.abs_diff(r) < 12
        };
        // 큰 것은 줄이고 작은 것은 키운다. 긴 쪽은 가운데만 남으므로 어디서나 절반씩이다.
        for (w, h) in [(1000, 600), (64, 200), (16, 16)] {
            std::fs::write(&path, half(w, h)).unwrap();
            let text = load(&path).unwrap();
            assert!(icon::read(&text).unwrap().bytes.len() < 8 * 1024);
            let pixels = read(&text).unwrap();
            assert_eq!(pixels.len(), SIDE * SIDE);
            let row = &pixels[SIDE * SIDE / 2..][..SIDE];
            assert!(near(row[SIDE / 8], [0, 0, 255]) && near(row[SIDE * 7 / 8], BACK), "{w}x{h}");
        }
        std::fs::write(&path, "그림이 아니다").unwrap();
        assert!(load(&path).unwrap_err().contains("PNG나 JPG"));
        std::fs::remove_file(&path).unwrap();
        assert!(load(&path).is_err());
        // 머리말만 멀쩡하고 속이 망가진 그림은 없는 것으로 본다.
        let cut = icon::write(half(16, 16)[..40].to_vec()).unwrap();
        assert!(read(&cut).is_none() && read("그림").is_none());
    }
}
