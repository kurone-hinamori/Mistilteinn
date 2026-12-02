//! Drawing the bar with GDI+, which is in every Windows and does antialiasing.

use crate::accounts::Account;
use crate::geometry::{button_rect, scale};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::HDC;
use windows::Win32::Graphics::GdiPlus::*;
use windows::core::{HSTRING, w};

const BACKGROUND: u32 = 0xff20_2124;
const HOVER: u32 = 0xff5f_6368;
const ACTIVE: u32 = 0xff8a_b4f8;
const TEXT: u32 = 0xffff_ffff;
const PIXEL_FORMAT_32BPP_PARGB: i32 = 0x000e_200b;

pub struct Painter {
    token: usize,
    /// Pictures already scaled to the button, by file and size.
    pictures: HashMap<(PathBuf, i32), *mut GpBitmap>,
}

pub struct View<'a> {
    pub accounts: &'a [Account],
    pub active: Option<usize>,
    pub hover: Option<usize>,
    pub size: (i32, i32),
    pub dpi: u32,
}

impl Painter {
    pub fn new() -> Self {
        let input = GdiplusStartupInput {
            GdiplusVersion: 1,
            ..Default::default()
        };
        let mut token = 0;
        unsafe { GdiplusStartup(&mut token, &input, null_mut()) };
        Self {
            token,
            pictures: HashMap::new(),
        }
    }

    pub fn draw(&mut self, hdc: HDC, view: &View) {
        let (w, h) = view.size;
        if w <= 0 || h <= 0 {
            return;
        }
        unsafe {
            // Compose off screen so that nothing flickers.
            let mut page: *mut GpBitmap = null_mut();
            GdipCreateBitmapFromScan0(w, h, 0, PIXEL_FORMAT_32BPP_PARGB, None, &mut page);
            let mut g: *mut GpGraphics = null_mut();
            GdipGetImageGraphicsContext(page.cast(), &mut g);
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            GdipSetTextRenderingHint(g, TextRenderingHintAntiAlias);
            GdipGraphicsClear(g, BACKGROUND);
            for (i, account) in view.accounts.iter().enumerate() {
                let r = button_rect(i, view.dpi);
                let picture = account
                    .picture
                    .as_deref()
                    .and_then(|p| self.picture(p, r.right - r.left));
                match picture {
                    Some(bitmap) => fill_with_picture(g, bitmap, r),
                    None => fill_with_initial(g, account, r),
                }
                if view.active == Some(i) {
                    draw_ring(g, r, ACTIVE, view.dpi);
                } else if view.hover == Some(i) {
                    draw_ring(g, r, HOVER, view.dpi);
                }
            }
            GdipDeleteGraphics(g);

            let mut screen: *mut GpGraphics = null_mut();
            GdipCreateFromHDC(hdc, &mut screen);
            GdipDrawImageRectI(screen, page.cast(), 0, 0, w, h);
            GdipDeleteGraphics(screen);
            GdipDisposeImage(page.cast());
        }
    }

    /// Forget the pictures, so that a changed one is read again.
    pub fn forget_pictures(&mut self) {
        for (_, bitmap) in self.pictures.drain() {
            unsafe { GdipDisposeImage(bitmap.cast()) };
        }
    }

    fn picture(&mut self, path: &Path, size: i32) -> Option<*mut GpBitmap> {
        let key = (path.to_path_buf(), size);
        if let Some(&bitmap) = self.pictures.get(&key) {
            return Some(bitmap);
        }
        unsafe {
            let mut file: *mut GpBitmap = null_mut();
            let status = GdipCreateBitmapFromFile(&HSTRING::from(path), &mut file);
            if status.0 != 0 {
                return None;
            }
            let mut scaled: *mut GpBitmap = null_mut();
            GdipCreateBitmapFromScan0(size, size, 0, PIXEL_FORMAT_32BPP_PARGB, None, &mut scaled);
            let mut g: *mut GpGraphics = null_mut();
            GdipGetImageGraphicsContext(scaled.cast(), &mut g);
            GdipSetInterpolationMode(g, InterpolationModeHighQualityBicubic);
            GdipDrawImageRectI(g, file.cast(), 0, 0, size, size);
            GdipDeleteGraphics(g);
            // GDI+ holds the file open for as long as its bitmap lives, which
            // would stop Chrome from replacing the picture.
            GdipDisposeImage(file.cast());
            self.pictures.insert(key, scaled);
            Some(scaled)
        }
    }
}

impl Default for Painter {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Painter {
    fn drop(&mut self) {
        self.forget_pictures();
        unsafe { GdiplusShutdown(self.token) };
    }
}

unsafe fn fill_with_picture(g: *mut GpGraphics, bitmap: *mut GpBitmap, r: RECT) {
    let size = r.right - r.left;
    unsafe {
        let mut brush: *mut GpTexture = null_mut();
        GdipCreateTexture(bitmap.cast(), WrapModeClamp, &mut brush);
        GdipTranslateTextureTransform(brush, r.left as f32, r.top as f32, MatrixOrderPrepend);
        GdipFillEllipseI(g, brush.cast(), r.left, r.top, size, size);
        GdipDeleteBrush(brush.cast());
    }
}

unsafe fn fill_with_initial(g: *mut GpGraphics, account: &Account, r: RECT) {
    let size = (r.right - r.left) as f32;
    let initial: String = account
        .name
        .chars()
        .take(1)
        .flat_map(char::to_uppercase)
        .collect();
    unsafe {
        let mut brush: *mut GpSolidFill = null_mut();
        GdipCreateSolidFill(0xff00_0000 | account.color, &mut brush);
        GdipFillEllipse(g, brush.cast(), r.left as f32, r.top as f32, size, size);
        GdipSetSolidFillColor(brush, TEXT);

        let mut family: *mut GpFontFamily = null_mut();
        GdipCreateFontFamilyFromName(w!("Segoe UI"), null_mut(), &mut family);
        let mut font: *mut GpFont = null_mut();
        GdipCreateFont(family, size * 0.42, FontStyleBold.0, UnitPixel, &mut font);
        let mut format: *mut GpStringFormat = null_mut();
        GdipCreateStringFormat(0, 0, &mut format);
        GdipSetStringFormatAlign(format, StringAlignmentCenter);
        GdipSetStringFormatLineAlign(format, StringAlignmentCenter);
        let area = RectF {
            X: r.left as f32,
            Y: r.top as f32,
            Width: size,
            Height: size,
        };
        let text = HSTRING::from(initial);
        GdipDrawString(g, &text, -1, font, &area, format, brush.cast());
        GdipDeleteStringFormat(format);
        GdipDeleteFont(font);
        GdipDeleteFontFamily(family);
        GdipDeleteBrush(brush.cast());
    }
}

unsafe fn draw_ring(g: *mut GpGraphics, r: RECT, color: u32, dpi: u32) {
    let gap = scale(3, dpi) as f32;
    let size = (r.right - r.left) as f32 + gap * 2.0;
    unsafe {
        let mut pen: *mut GpPen = null_mut();
        GdipCreatePen1(color, scale(2, dpi) as f32, UnitPixel, &mut pen);
        GdipDrawEllipse(g, pen, r.left as f32 - gap, r.top as f32 - gap, size, size);
        GdipDeletePen(pen);
    }
}
