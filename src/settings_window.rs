//! The settings window: the order of the accounts, and whether this is the
//! latest version.

use crate::accounts::Account;
use crate::bar;
use crate::geometry::scale;
use crate::paint::{Painter, SettingsView};
use crate::update::{self, Outcome};
use std::cell::RefCell;
use std::sync::Mutex;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PCWSTR, w};

const CLASS: PCWSTR = w!("MistilteinnSettings");
const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_CAPTION.0 | WS_SYSMENU.0);
const WM_CHECKED: u32 = WM_APP + 1;
const ICON: &[u8] = include_bytes!("../assets/icon.ico");

/// Left by the thread that asked, for the window to pick up.
static ANSWER: Mutex<Option<Outcome>> = Mutex::new(None);

thread_local! {
    static DIALOG: RefCell<Option<Dialog>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    Row(usize),
    Up(usize),
    Down(usize),
    Update,
}

/// Where things are in the window, for drawing and clicking alike.
#[derive(Clone, Copy)]
pub struct Layout {
    pub count: usize,
    pub dpi: u32,
}

impl Layout {
    const WIDTH: i32 = 400;
    const MARGIN: i32 = 20;
    const FIRST_ROW: i32 = 70;
    const ROW: i32 = 48;

    /// A rectangle given in 96-dpi pixels.
    pub fn area(&self, x: i32, y: i32, w: i32, h: i32) -> RECT {
        RECT {
            left: scale(x, self.dpi),
            top: scale(y, self.dpi),
            right: scale(x + w, self.dpi),
            bottom: scale(y + h, self.dpi),
        }
    }

    /// Where the rows end and the version begins.
    pub fn below_rows(&self) -> i32 {
        Self::FIRST_ROW + Self::ROW * self.count as i32
    }

    pub fn size(&self) -> (i32, i32) {
        let r = self.area(0, 0, Self::WIDTH, self.below_rows() + 132);
        (r.right, r.bottom)
    }

    pub fn rect(&self, target: Target) -> RECT {
        let row = |i: usize| Self::FIRST_ROW + Self::ROW * i as i32;
        let (left, right) = (Self::MARGIN, Self::WIDTH - Self::MARGIN);
        match target {
            Target::Row(i) => self.area(left, row(i) + 2, right - left, Self::ROW - 4),
            Target::Up(i) => self.area(right - 74, row(i) + 8, 32, 32),
            Target::Down(i) => self.area(right - 40, row(i) + 8, 32, 32),
            Target::Update => self.area(right - 150, self.below_rows() + 48, 150, 34),
        }
    }

    pub fn at(&self, x: i32, y: i32) -> Option<Target> {
        // The arrows lie on top of their row.
        (0..self.count)
            .flat_map(|i| [Target::Up(i), Target::Down(i), Target::Row(i)])
            .chain([Target::Update])
            .find(|t| {
                let r = self.rect(*t);
                x >= r.left && x < r.right && y >= r.top && y < r.bottom
            })
    }

    /// The row a dragged one belongs in, however far out the mouse is.
    pub fn nearest_row(&self, y: i32) -> usize {
        let from_top = y - scale(Self::FIRST_ROW, self.dpi);
        let row = from_top.div_euclid(scale(Self::ROW, self.dpi));
        row.clamp(0, self.count.saturating_sub(1) as i32) as usize
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Unasked,
    Asking,
    Answered(Outcome),
}

struct Dialog {
    hwnd: HWND,
    accounts: Vec<Account>,
    painter: Painter,
    hover: Option<Target>,
    pressed: Option<Target>,
    dragged: Option<usize>,
    status: Status,
}

fn with_dialog<R>(f: impl FnOnce(&mut Dialog) -> R) -> Option<R> {
    DIALOG.with(|d| d.try_borrow_mut().ok().and_then(|mut d| d.as_mut().map(f)))
}

/// Show the window in the middle of `over`, or bring it forward.
pub fn open(accounts: Vec<Account>, over: RECT) {
    if let Some(hwnd) = with_dialog(|d| d.hwnd) {
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
        return;
    }
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else {
            return;
        };
        let instance: HINSTANCE = module.into();
        // Fails harmlessly the second time.
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: icon(GetSystemMetrics(SM_CXICON)),
            hIconSm: icon(GetSystemMetrics(SM_CXSMICON)),
            ..Default::default()
        });
        // Made where it will be, so that it has that screen's scale.
        let (x, y) = ((over.left + over.right) / 2, (over.top + over.bottom) / 2);
        let created = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            CLASS,
            w!("Mistilteinn の設定"),
            STYLE,
            x,
            y,
            100,
            100,
            None,
            None,
            Some(instance),
            None,
        );
        let Ok(hwnd) = created else { return };
        let dark = BOOL::from(true);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const _ as *const _,
            size_of::<BOOL>() as u32,
        );
        let dialog = Dialog {
            hwnd,
            accounts,
            painter: Painter::new(),
            hover: None,
            pressed: None,
            dragged: None,
            status: Status::Unasked,
        };
        let (w, h) = dialog.outer_size();
        DIALOG.with(|d| *d.borrow_mut() = Some(dialog));
        let flags = SWP_NOZORDER | SWP_NOACTIVATE;
        let _ = SetWindowPos(hwnd, None, x - w / 2, y - h / 2, w, h, flags);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
}

/// Keep up with accounts that come, go or change while the window is open.
pub fn refresh(accounts: &[Account]) {
    with_dialog(|d| {
        if d.accounts == accounts {
            return;
        }
        d.accounts = accounts.to_vec();
        d.painter.forget_pictures();
        (d.hover, d.pressed, d.dragged) = (None, None, None);
        let (w, h) = d.outer_size();
        let flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOMOVE;
        let _ = unsafe { SetWindowPos(d.hwnd, None, 0, 0, w, h, flags) };
        d.redraw();
    });
}

pub fn close() {
    if let Some(hwnd) = with_dialog(|d| d.hwnd) {
        let _ = unsafe { DestroyWindow(hwnd) };
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (x, y) = (lp.0 as i16 as i32, (lp.0 >> 16) as i16 as i32);
    unsafe {
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                with_dialog(|d| d.paint(hdc));
                let _ = EndPaint(hwnd, &ps);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_MOUSEMOVE => {
                with_dialog(|d| d.mouse_move(x, y));
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut track);
            }
            WM_MOUSELEAVE => {
                with_dialog(|d| d.set_hover(None));
            }
            WM_LBUTTONDOWN => {
                with_dialog(|d| d.press(x, y));
                SetCapture(hwnd);
            }
            WM_LBUTTONUP => {
                let clicked = with_dialog(|d| d.release(x, y)).flatten();
                // Ends a drag, by way of WM_CAPTURECHANGED.
                let _ = ReleaseCapture();
                match clicked {
                    Some(Target::Up(i)) if i > 0 => move_account(i, i - 1),
                    Some(Target::Down(i)) => move_account(i, i + 1),
                    Some(Target::Update) => ask_or_open(hwnd),
                    _ => {}
                }
            }
            WM_CAPTURECHANGED => {
                let dropped = with_dialog(|d| {
                    d.pressed = None;
                    d.redraw();
                    d.dragged.take().is_some()
                });
                if dropped == Some(true) {
                    keep_order();
                }
            }
            WM_KEYDOWN if wp.0 == VK_ESCAPE.0 as usize => {
                let _ = DestroyWindow(hwnd);
            }
            WM_CHECKED => {
                let answer = ANSWER.lock().ok().and_then(|mut a| a.take());
                if let Some(outcome) = answer {
                    with_dialog(|d| d.set_status(Status::Answered(outcome)));
                }
            }
            WM_DPICHANGED => {
                let to = *(lp.0 as *const RECT);
                with_dialog(|d| {
                    let (w, h) = d.outer_size();
                    let flags = SWP_NOZORDER | SWP_NOACTIVATE;
                    let _ = SetWindowPos(hwnd, None, to.left, to.top, w, h, flags);
                    d.redraw();
                });
            }
            WM_DESTROY => {
                let closed = DIALOG.with(|d| d.try_borrow_mut().ok().and_then(|mut d| d.take()));
                drop(closed);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
    LRESULT(0)
}

fn move_account(from: usize, to: usize) {
    if with_dialog(|d| d.shift(from, to)) == Some(true) {
        keep_order();
    }
}

fn keep_order() {
    let order = with_dialog(|d| d.accounts.iter().map(|a| a.dir.clone()).collect());
    if let Some(order) = order
        && !bar::reorder(order)
    {
        bar::complain("表示順を保存できませんでした。");
    }
}

fn ask_or_open(hwnd: HWND) {
    match with_dialog(|d| d.status.clone()) {
        None | Some(Status::Asking) => {}
        Some(Status::Answered(Outcome::Newer(_))) => unsafe {
            let none = PCWSTR::null();
            ShellExecuteW(
                None,
                w!("open"),
                update::DOWNLOADS,
                none,
                none,
                SW_SHOWNORMAL,
            );
        },
        Some(_) => {
            with_dialog(|d| d.set_status(Status::Asking));
            let window = hwnd.0 as isize;
            std::thread::spawn(move || {
                let outcome = update::check();
                if let Ok(mut answer) = ANSWER.lock() {
                    *answer = Some(outcome);
                }
                let hwnd = HWND(window as *mut _);
                let _ = unsafe { PostMessageW(Some(hwnd), WM_CHECKED, WPARAM(0), LPARAM(0)) };
            });
        }
    }
}

impl Dialog {
    fn layout(&self) -> Layout {
        Layout {
            count: self.accounts.len(),
            dpi: unsafe { GetDpiForWindow(self.hwnd) }.max(96),
        }
    }

    /// The size of the window around its contents.
    fn outer_size(&self) -> (i32, i32) {
        let layout = self.layout();
        let (right, bottom) = layout.size();
        let mut r = RECT {
            right,
            bottom,
            ..Default::default()
        };
        let ex = WINDOW_EX_STYLE::default();
        let _ = unsafe { AdjustWindowRectExForDpi(&mut r, STYLE, false, ex, layout.dpi) };
        (r.right - r.left, r.bottom - r.top)
    }

    fn redraw(&self) {
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    fn set_hover(&mut self, hover: Option<Target>) {
        if self.hover != hover {
            self.hover = hover;
            self.redraw();
        }
    }

    fn set_status(&mut self, status: Status) {
        self.status = status;
        self.redraw();
    }

    fn mouse_move(&mut self, x: i32, y: i32) {
        match self.dragged {
            Some(from) => {
                let to = self.layout().nearest_row(y);
                if self.shift(from, to) {
                    self.dragged = Some(to);
                }
            }
            None => self.set_hover(self.layout().at(x, y)),
        }
    }

    fn press(&mut self, x: i32, y: i32) {
        self.pressed = self.layout().at(x, y);
        if let Some(Target::Row(i)) = self.pressed {
            self.dragged = Some(i);
        }
        self.redraw();
    }

    /// What was clicked, if the button came up where it went down.
    fn release(&mut self, x: i32, y: i32) -> Option<Target> {
        let here = self.layout().at(x, y);
        self.pressed.take().filter(|t| here == Some(*t))
    }

    fn shift(&mut self, from: usize, to: usize) -> bool {
        if from == to || from.max(to) >= self.accounts.len() {
            return false;
        }
        let account = self.accounts.remove(from);
        self.accounts.insert(to, account);
        self.redraw();
        true
    }

    fn paint(&mut self, hdc: HDC) {
        let view = SettingsView {
            layout: self.layout(),
            accounts: &self.accounts,
            hover: self.hover,
            dragged: self.dragged,
            status: &self.status,
        };
        self.painter.draw_settings(hdc, &view);
    }
}

/// The picture in the icon file that is nearest to `size` without being
/// smaller, or failing that the largest.
fn icon(size: i32) -> HICON {
    let number = |at: usize, n: usize| {
        let bytes = ICON.get(at..at + n).unwrap_or_default();
        bytes.iter().rev().fold(0, |v, &b| (v << 8) | b as usize)
    };
    let width = |entry: usize| match number(entry, 1) {
        0 => 256,
        w => w as i32,
    };
    (0..number(4, 2))
        .map(|i| 6 + 16 * i)
        .min_by_key(|&e| (width(e) < size, (width(e) - size).abs()))
        .and_then(|e| {
            let (length, start) = (number(e + 8, 4), number(e + 12, 4));
            let bits = ICON.get(start..start + length)?;
            unsafe { CreateIconFromResourceEx(bits, true, 0x30000, size, size, LR_DEFAULTCOLOR) }
                .ok()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_can_be_clicked_at_its_middle() {
        for dpi in [96, 120, 192] {
            let layout = Layout { count: 3, dpi };
            for t in [
                Target::Up(0),
                Target::Down(2),
                Target::Row(1),
                Target::Update,
            ] {
                let r = layout.rect(t);
                let found = layout.at((r.left + r.right) / 2, (r.top + r.bottom) / 2);
                assert_eq!(found, Some(t));
            }
            assert!(layout.rect(Target::Update).bottom < layout.size().1);
        }
    }

    #[test]
    fn a_row_dragged_out_of_the_list_stops_at_its_end() {
        let layout = Layout { count: 3, dpi: 96 };
        assert_eq!(layout.nearest_row(-500), 0);
        assert_eq!(layout.nearest_row(5000), 2);
        let middle = layout.rect(Target::Row(1));
        assert_eq!(layout.nearest_row(middle.top + 10), 1);
    }

    #[test]
    fn the_icon_file_has_an_icon() {
        assert!(!icon(16).is_invalid());
        assert!(!icon(40).is_invalid());
    }
}
