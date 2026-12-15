//! File covers (video frames, photos, icons) from the Windows shell, the same ones Explorer shows.
use eframe::egui;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};

pub struct Thumbs {
    tx: Sender<PathBuf>,
    rx: Receiver<(PathBuf, Option<egui::ColorImage>)>,
    // missing = not asked yet, None = loading or no cover
    map: HashMap<PathBuf, Option<egui::TextureHandle>>,
}

impl Thumbs {
    pub fn new(ctx: &egui::Context) -> Self {
        let (tx, req_rx) = channel::<PathBuf>();
        let (res_tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            #[cfg(windows)]
            unsafe {
                let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
            }
            while let Ok(p) = req_rx.recv() {
                let img = load(&p, 160);
                if res_tx.send((p, img)).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        Self { tx, rx, map: HashMap::new() }
    }

    pub fn get(&mut self, ctx: &egui::Context, path: &Path) -> Option<egui::TextureHandle> {
        while let Ok((p, img)) = self.rx.try_recv() {
            let tex = img.map(|i| ctx.load_texture(p.to_string_lossy(), i, egui::TextureOptions::LINEAR));
            self.map.insert(p, tex);
        }
        if let Some(t) = self.map.get(path) {
            return t.clone();
        }
        self.map.insert(path.to_path_buf(), None);
        let _ = self.tx.send(path.to_path_buf());
        None
    }
}

#[cfg(not(windows))]
fn load(_path: &Path, _size: i32) -> Option<egui::ColorImage> {
    None // shortcut: covers only on Windows, add a platform thumbnailer if this ships elsewhere
}

#[cfg(windows)]
fn load(path: &Path, size: i32) -> Option<egui::ColorImage> {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::UI::Shell::*;
    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None).ok()?;
        let hbm = factory.GetImage(SIZE { cx: size, cy: size }, SIIGBF_BIGGERSIZEOK).ok()?;
        let mut bm = BITMAP::default();
        GetObjectW(hbm.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut _));
        let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut buf = vec![0u8; (w.max(0) * h * 4) as usize];
        let dc = GetDC(None);
        let n = GetDIBits(dc, hbm, 0, h as u32, Some(buf.as_mut_ptr() as *mut _), &mut bi, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        let _ = DeleteObject(hbm.into());
        if n == 0 || w <= 0 {
            return None;
        }
        // Photo/video covers come without alpha (all zero); icons carry real alpha.
        let no_alpha = buf.chunks(4).all(|p| p[3] == 0);
        for p in buf.chunks_mut(4) {
            p.swap(0, 2);
            if no_alpha {
                p[3] = 255;
            }
        }
        Some(egui::ColorImage::from_rgba_premultiplied([w as usize, h as usize], &buf))
    }
}
