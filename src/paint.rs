//! Drawing the windows with GDI+, which is in every Windows and does antialiasing.

use crate::accounts::Account;
use crate::geometry::{Button, Buttons, scale};
use crate::settings_window::{Layout, Status, Target};
use crate::update::{self, Outcome};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::HDC;
use windows::Win32::Graphics::GdiPlus::*;
use windows::core::{HSTRING, PCWSTR, w};

const BACKGROUND: u32 = 0xff20_2124;
const HOVER: u32 = 0xff5f_6368;
const ACTIVE: u32 = 0xff8a_b4f8;
const TEXT: u32 = 0xffff_ffff;
const QUIET: u32 = 0xff9a_a0a6;
const RAISED: u32 = 0xff2d_2e31;
const LINE: u32 = 0xff3c_4043;

type Font = (PCWSTR, FontStyle);
const PLAIN: Font = (w!("Segoe UI"), FontStyleRegular);
const BOLD: Font = (w!("Segoe UI"), FontStyleBold);
/// In every Windows since 10.
const ICONS: Font = (w!("Segoe MDL2 Assets"), FontStyleRegular);
const ICON_ADD: &str = "\u{e710}";
const ICON_SETTINGS: &str = "\u{e713}";
const ICON_UP: &str = "\u{e70e}";
const ICON_DOWN: &str = "\u{e70d}";
const PIXEL_FORMAT_32BPP_PARGB: i32 = 0x000e_200b;

pub struct Painter {
    token: usize,
    /// Pictures already scaled to the button, by file and size.
    pictures: HashMap<(PathBuf, i32), *mut GpBitmap>,
}

pub struct View<'a> {
    pub accounts: &'a [Account],
    pub active: Option<usize>,
    pub hover: Option<Button>,
    pub width: i32,
    pub buttons: Buttons,
}

pub struct SettingsView<'a> {
    pub layout: Layout,
    pub accounts: &'a [Account],
    pub hover: Option<Target>,
    pub dragged: Option<usize>,
    pub status: &'a Status,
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
        let Buttons { height, dpi, .. } = view.buttons;
        self.compose(hdc, (view.width, height), |painter, g| unsafe {
            for button in view.buttons.shown() {
                let r = view.buttons.rect(button);
                let hover = view.hover == Some(button);
                let icon = match button {
                    Button::Account(i) => {
                        painter.avatar(g, &view.accounts[i], r);
                        if view.active == Some(i) {
                            draw_ring(g, r, ACTIVE, dpi);
                        } else if hover {
                            draw_ring(g, r, HOVER, dpi);
                        }
                        continue;
                    }
                    Button::Add => ICON_ADD,
                    Button::Settings => ICON_SETTINGS,
                };
                if hover {
                    fill_circle(g, LINE, r);
                }
                let color = if hover { TEXT } else { QUIET };
                let size = scale(18, dpi) as f32;
                write(g, icon, ICONS, size, color, r, StringAlignmentCenter);
            }
        });
    }

    pub fn draw_settings(&mut self, hdc: HDC, view: &SettingsView) {
        let l = view.layout;
        let px = |v: i32| scale(v, l.dpi) as f32;
        let (left, centre) = (StringAlignmentNear, StringAlignmentCenter);
        self.compose(hdc, l.size(), |painter, g| unsafe {
            let title = l.area(20, 14, 360, 24);
            write(g, "アカウントの表示順", BOLD, px(15), TEXT, title, left);
            let hint = l.area(20, 40, 360, 20);
            let how = "ドラッグするか、矢印を押して並べ替えます。";
            write(g, how, PLAIN, px(12), QUIET, hint, left);

            for (i, account) in view.accounts.iter().enumerate() {
                let row = l.rect(Target::Row(i));
                let held = view.dragged == Some(i);
                fill_rounded(g, if held { LINE } else { RAISED }, row, px(8));
                let size = scale(32, l.dpi);
                let inset = (row.bottom - row.top - size) / 2;
                let face = RECT {
                    left: row.left + inset,
                    top: row.top + inset,
                    right: row.left + inset + size,
                    bottom: row.top + inset + size,
                };
                painter.avatar(g, account, face);
                let name = RECT {
                    left: face.right + scale(10, l.dpi),
                    right: l.rect(Target::Up(i)).left,
                    ..row
                };
                write(g, &account.name, PLAIN, px(14), TEXT, name, left);
                let last = view.accounts.len() - 1;
                for (target, icon, idle) in [
                    (Target::Up(i), ICON_UP, i == 0),
                    (Target::Down(i), ICON_DOWN, i == last),
                ] {
                    let r = l.rect(target);
                    let hover = view.hover == Some(target) && !idle;
                    if hover {
                        fill_circle(g, HOVER, r);
                    }
                    let color = match (idle, hover) {
                        (true, _) => LINE,
                        (_, true) => TEXT,
                        _ => QUIET,
                    };
                    write(g, icon, ICONS, px(12), color, r, centre);
                }
            }

            let manage = l.rect(Target::Manage);
            let hover = view.hover == Some(Target::Manage);
            fill_rounded(g, if hover { HOVER } else { LINE }, manage, px(8));
            let label = "Chrome でアカウントを管理";
            write(g, label, PLAIN, px(13), TEXT, manage, centre);
            let y = l.below_rows();
            let how = "削除は、開いた画面で各アカウントの ⋮ から行えます。";
            write(
                g,
                how,
                PLAIN,
                px(11),
                QUIET,
                l.area(20, y + 46, 360, 20),
                left,
            );

            let y = l.version_top();
            fill_rounded(g, LINE, l.area(20, y + 16, 360, 2), px(1));
            let title = l.area(20, y + 40, 200, 24);
            write(g, "バージョン", BOLD, px(15), TEXT, title, left);
            let version = l.area(20, y + 66, 200, 20);
            write(g, update::CURRENT, PLAIN, px(12), QUIET, version, left);

            let (label, note) = match view.status {
                Status::Unasked => ("最新版を確認", String::new()),
                Status::Asking => ("確認しています…", String::new()),
                Status::Answered(Outcome::Newer(v)) => (
                    "ダウンロードページ",
                    format!("新しいバージョン {v} があります。"),
                ),
                Status::Answered(Outcome::Ready(v)) => (
                    "今すぐ更新",
                    format!("バージョン {v} の準備ができました。次の起動時に入ります。"),
                ),
                Status::Answered(other) => {
                    let note = match other {
                        Outcome::Latest => "お使いのものが最新版です。",
                        Outcome::Unreleased => "公開されているバージョンはまだありません。",
                        _ => "確認できませんでした。時間をおいて試してください。",
                    };
                    ("もう一度確認", note.to_string())
                }
            };
            let button = l.rect(Target::Update);
            let asking = *view.status == Status::Asking;
            let hover = view.hover == Some(Target::Update) && !asking;
            fill_rounded(g, if hover { HOVER } else { LINE }, button, px(8));
            let color = if asking { QUIET } else { TEXT };
            write(g, label, PLAIN, px(13), color, button, centre);
            let area = l.area(20, y + 94, 360, 22);
            write(g, &note, PLAIN, px(12), ACTIVE, area, left);
        });
    }

    /// Draw off screen and then all at once, so that nothing flickers.
    fn compose(
        &mut self,
        hdc: HDC,
        (w, h): (i32, i32),
        contents: impl FnOnce(&mut Self, *mut GpGraphics),
    ) {
        if w <= 0 || h <= 0 {
            return;
        }
        unsafe {
            let mut page: *mut GpBitmap = null_mut();
            GdipCreateBitmapFromScan0(w, h, 0, PIXEL_FORMAT_32BPP_PARGB, None, &mut page);
            let mut g: *mut GpGraphics = null_mut();
            GdipGetImageGraphicsContext(page.cast(), &mut g);
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            GdipSetTextRenderingHint(g, TextRenderingHintAntiAlias);
            GdipGraphicsClear(g, BACKGROUND);
            contents(self, g);
            GdipDeleteGraphics(g);

            let mut screen: *mut GpGraphics = null_mut();
            GdipCreateFromHDC(hdc, &mut screen);
            GdipDrawImageRectI(screen, page.cast(), 0, 0, w, h);
            GdipDeleteGraphics(screen);
            GdipDisposeImage(page.cast());
        }
    }

    unsafe fn avatar(&mut self, g: *mut GpGraphics, account: &Account, r: RECT) {
        let picture = account
            .picture
            .as_deref()
            .and_then(|p| self.picture(p, r.right - r.left));
        unsafe {
            match picture {
                Some(bitmap) => fill_with_picture(g, bitmap, r),
                None => fill_with_initial(g, account, r),
            }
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
    let initial: String = account
        .name
        .chars()
        .take(1)
        .flat_map(char::to_uppercase)
        .collect();
    let size = (r.right - r.left) as f32 * 0.42;
    unsafe {
        fill_circle(g, 0xff00_0000 | account.color, r);
        write(g, &initial, BOLD, size, TEXT, r, StringAlignmentCenter);
    }
}

unsafe fn fill_circle(g: *mut GpGraphics, color: u32, r: RECT) {
    let size = r.right - r.left;
    unsafe {
        let mut brush: *mut GpSolidFill = null_mut();
        GdipCreateSolidFill(color, &mut brush);
        GdipFillEllipseI(g, brush.cast(), r.left, r.top, size, size);
        GdipDeleteBrush(brush.cast());
    }
}

unsafe fn fill_rounded(g: *mut GpGraphics, color: u32, r: RECT, radius: f32) {
    let d = radius * 2.0;
    let (left, top) = (r.left as f32, r.top as f32);
    let (right, bottom) = (r.right as f32 - d, r.bottom as f32 - d);
    unsafe {
        let mut path: *mut GpPath = null_mut();
        GdipCreatePath(FillModeAlternate, &mut path);
        GdipAddPathArc(path, left, top, d, d, 180.0, 90.0);
        GdipAddPathArc(path, right, top, d, d, 270.0, 90.0);
        GdipAddPathArc(path, right, bottom, d, d, 0.0, 90.0);
        GdipAddPathArc(path, left, bottom, d, d, 90.0, 90.0);
        GdipClosePathFigure(path);
        let mut brush: *mut GpSolidFill = null_mut();
        GdipCreateSolidFill(color, &mut brush);
        GdipFillPath(g, brush.cast(), path);
        GdipDeleteBrush(brush.cast());
        GdipDeletePath(path);
    }
}

/// One line of text, centred vertically and cut short if it does not fit.
unsafe fn write(
    g: *mut GpGraphics,
    text: &str,
    (family_name, style): Font,
    size: f32,
    color: u32,
    r: RECT,
    align: StringAlignment,
) {
    let area = RectF {
        X: r.left as f32,
        Y: r.top as f32,
        Width: (r.right - r.left) as f32,
        Height: (r.bottom - r.top) as f32,
    };
    let text = HSTRING::from(text);
    unsafe {
        let mut family: *mut GpFontFamily = null_mut();
        GdipCreateFontFamilyFromName(family_name, null_mut(), &mut family);
        let mut font: *mut GpFont = null_mut();
        GdipCreateFont(family, size, style.0, UnitPixel, &mut font);
        let mut format: *mut GpStringFormat = null_mut();
        GdipCreateStringFormat(StringFormatFlagsNoWrap.0, 0, &mut format);
        GdipSetStringFormatAlign(format, align);
        GdipSetStringFormatLineAlign(format, StringAlignmentCenter);
        GdipSetStringFormatTrimming(format, StringTrimmingEllipsisCharacter);
        let mut brush: *mut GpSolidFill = null_mut();
        GdipCreateSolidFill(color, &mut brush);
        GdipDrawString(g, &text, -1, font, &area, format, brush.cast());
        GdipDeleteBrush(brush.cast());
        GdipDeleteStringFormat(format);
        GdipDeleteFont(font);
        GdipDeleteFontFamily(family);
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
