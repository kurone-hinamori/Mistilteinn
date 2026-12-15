//! The bar itself: a narrow window that stays against the left edge of Chrome.
//!
//! Chrome is never embedded or injected into. The bar watches where Chrome's
//! window goes and goes along; switching accounts puts the other account's
//! window in the same place and hides the one that was there.

use crate::accounts::{self, Account};
use crate::chrome::{self, Chrome};
use crate::geometry::{self, BAR_WIDTH, Button, Buttons, scale};
use crate::paint::{Painter, View};
use crate::recovery::Ledger;
use crate::settings::Settings;
use crate::settings_window;
use crate::update;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, PWSTR, Result, w};

const CLASS: PCWSTR = w!("MistilteinnBar");
/// Chrome's window moved: go along.
const WM_FOLLOW: u32 = WM_APP + 1;
/// Windows came, went or changed places: look at all of them again.
const WM_RESCAN: u32 = WM_APP + 2;
const TIMER: usize = 1;
const MENU_RELOAD: usize = 1;
const MENU_QUIT: usize = 2;
/// How long the new window gets to paint before the old one is taken away
/// from behind it.
const RETIRE_AFTER: Duration = Duration::from_millis(250);
/// How long a click on an account waits for its Chrome to turn up.
const LAUNCH_PATIENCE: Duration = Duration::from_secs(20);
/// How long after "add" a window of an account not seen before is taken to be
/// the one added. Chrome lists a new account a few seconds after its window.
const ADDING_PATIENCE: Duration = Duration::from_secs(10 * 60);
/// How often the list of accounts is read again while waiting for one.
const RELOAD_EVERY: Duration = Duration::from_secs(1);

// Read by the event hook, which cannot borrow the state.
static BAR: AtomicIsize = AtomicIsize::new(0);
static DOCKED: AtomicIsize = AtomicIsize::new(0);

thread_local! {
    static STATE: RefCell<Option<Bar>> = const { RefCell::new(None) };
}

struct Bar {
    hwnd: HWND,
    tooltip: HWND,
    chrome: Chrome,
    accounts: Vec<Account>,
    painter: Painter,
    ledger: Ledger,
    settings: Settings,
    /// Since when an account is being added, and the accounts there were.
    adding: Option<(Instant, Vec<String>)>,
    /// A browser window of no known account has turned up while adding.
    stranger_since: Option<Instant>,
    /// How many tooltips there are, and the height and scale they are for.
    tips: (usize, i32, u32),
    pid: Option<u32>,
    hook: Option<HWINEVENTHOOK>,
    /// Account folder by window; `None` for windows that are not a browser.
    owners: HashMap<isize, Option<String>>,
    docked: Option<HWND>,
    /// Windows put away by a switch, most recent last.
    hidden: Vec<HWND>,
    /// The window to hide once its replacement has had time to paint.
    retiring: Option<(HWND, Instant)>,
    /// An account that was launched and whose window is still to come.
    awaited: Option<(String, Instant)>,
    /// Where Chrome was last, and whether maximized, for the next window to
    /// take over when that one has been closed.
    last_place: Option<(RECT, bool)>,
    /// The last room asked of Chrome and how often, so as not to fight it.
    asked: (RECT, u32),
    hover: Option<Button>,
    ticks: u32,
}

pub fn complain(text: &str) {
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            w!("Mistilteinn"),
            MB_OK | MB_ICONWARNING,
        );
    }
}

/// One bar per data folder: two would fight over the same windows.
pub fn is_running(chrome: &Chrome) -> bool {
    let title = HSTRING::from(chrome.user_data.as_os_str());
    unsafe { FindWindowW(CLASS, &title) }.is_ok()
}

/// `resume` is for taking over from a bar that left to be updated: what it had
/// hidden stays hidden.
pub fn run(chrome: Chrome, resume: bool) -> Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let title = HSTRING::from(chrome.user_data.as_os_str());
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        });
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            CLASS,
            &title,
            WS_POPUP,
            100,
            100,
            BAR_WIDTH,
            600,
            None,
            None,
            Some(instance),
            None,
        )?;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &DWMWCP_ROUND as *const _ as *const _,
            size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        );
        let tooltip = CreateWindowExW(
            WS_EX_TOPMOST,
            TOOLTIPS_CLASSW,
            None,
            WS_POPUP | WINDOW_STYLE(TTS_ALWAYSTIP | TTS_NOPREFIX),
            0,
            0,
            0,
            0,
            Some(hwnd),
            None,
            Some(instance),
            None,
        )?;
        BAR.store(hwnd.0 as isize, Ordering::Relaxed);

        let mut bar = Bar {
            hwnd,
            tooltip,
            ledger: Ledger::for_user_data(&chrome.user_data),
            settings: Settings::for_user_data(&chrome.user_data),
            adding: None,
            stranger_since: None,
            tips: (0, 0, 0),
            accounts: Vec::new(),
            chrome,
            painter: Painter::new(),
            pid: None,
            hook: None,
            owners: HashMap::new(),
            docked: None,
            hidden: Vec::new(),
            retiring: None,
            awaited: None,
            last_place: None,
            asked: (RECT::default(), 0),
            hover: None,
            ticks: 0,
        };
        bar.reload_accounts();
        bar.rescan();
        bar.recover_windows(resume);
        if bar.docked.is_none() {
            bar.stand_alone();
            if let Some(first) = bar.accounts.first().map(|a| a.dir.clone()) {
                bar.launch(first);
            }
        }
        STATE.with(|s| *s.borrow_mut() = Some(bar));

        let foreground = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(on_event),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
        SetTimer(Some(hwnd), TIMER, 250, None);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = UnhookWinEvent(foreground);
        STATE.with(|s| s.borrow_mut().take());
    }
    Ok(())
}

unsafe extern "system" fn on_event(
    _: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    if object != OBJID_WINDOW.0 || child != 0 || hwnd.is_invalid() {
        return;
    }
    let message = match event {
        EVENT_OBJECT_LOCATIONCHANGE if hwnd.0 as isize == DOCKED.load(Ordering::Relaxed) => {
            WM_FOLLOW
        }
        EVENT_SYSTEM_FOREGROUND
        | EVENT_OBJECT_SHOW
        | EVENT_OBJECT_HIDE
        | EVENT_OBJECT_DESTROY
        | EVENT_OBJECT_REORDER => WM_RESCAN,
        _ => return,
    };
    let bar = HWND(BAR.load(Ordering::Relaxed) as *mut _);
    let _ = unsafe { PostMessageW(Some(bar), message, WPARAM(0), LPARAM(0)) };
}

/// Run `f` on the state, unless something further up the stack is doing so:
/// Windows calls back in from the middle of its own functions.
fn with_bar<R>(f: impl FnOnce(&mut Bar) -> R) -> Option<R> {
    STATE.with(|s| s.try_borrow_mut().ok().and_then(|mut s| s.as_mut().map(f)))
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (x, y) = (lp.0 as i16 as i32, (lp.0 >> 16) as i16 as i32);
    unsafe {
        match msg {
            WM_FOLLOW | WM_RESCAN => {
                // A drag sends these faster than they matter; answer once.
                let mut more = MSG::default();
                while PeekMessageW(&mut more, Some(hwnd), msg, msg, PM_REMOVE).as_bool() {}
                with_bar(|b| {
                    if msg == WM_FOLLOW {
                        b.follow()
                    } else {
                        b.rescan()
                    }
                });
            }
            WM_TIMER => {
                with_bar(Bar::tick);
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                with_bar(|b| b.paint(hdc));
                let _ = EndPaint(hwnd, &ps);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_MOUSEMOVE => {
                with_bar(|b| b.set_hover(b.button_at(x, y)));
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut track);
            }
            WM_MOUSELEAVE => {
                with_bar(|b| b.set_hover(None));
            }
            WM_LBUTTONUP => {
                let settings = with_bar(|b| b.click(x, y)).flatten();
                if let Some((accounts, over)) = settings {
                    settings_window::open(accounts, over);
                }
            }
            WM_RBUTTONUP => show_menu(hwnd),
            WM_CLOSE => {
                settings_window::close();
                with_bar(Bar::bring_everything_back);
                let _ = DestroyWindow(hwnd);
            }
            // Signing out or shutting down: do not leave windows hidden.
            WM_ENDSESSION if wp.0 != 0 => {
                with_bar(Bar::bring_everything_back);
            }
            WM_DESTROY => PostQuitMessage(0),
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
    LRESULT(0)
}

/// Open Chrome's own window for the accounts, where they are deleted.
pub fn manage_accounts() {
    with_bar(|b| {
        if let Err(e) = b.chrome.open_profile_picker() {
            eprintln!("could not start Chrome: {e}");
        }
    });
}

/// Show the accounts in this order from now on. False if it was not saved.
pub fn reorder(order: Vec<String>) -> bool {
    with_bar(|b| b.reorder(order)).unwrap_or(false)
}

/// Leave for the waiting version to be installed. The hidden windows stay so,
/// noted down for the next bar.
pub fn update_now() {
    let leaving = with_bar(|b| {
        let resume = b.note_hidden();
        let started = update::install(b.chrome.own_folder(), resume);
        if started && !resume {
            b.bring_everything_back();
        }
        started.then_some(b.hwnd)
    });
    match leaving.flatten() {
        Some(hwnd) => {
            settings_window::close();
            let _ = unsafe { DestroyWindow(hwnd) };
        }
        None => complain("更新を始められませんでした。"),
    }
}

unsafe fn show_menu(hwnd: HWND) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let _ = AppendMenuW(menu, MF_STRING, MENU_RELOAD, w!("アカウントを読み直す"));
        let _ = AppendMenuW(menu, MF_STRING, MENU_QUIT, w!("Mistilteinn を終了"));
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        // Without this the menu stays open when clicking elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let flags = TPM_RETURNCMD | TPM_NONOTIFY;
        let picked = TrackPopupMenu(menu, flags, at.x, at.y, None, hwnd, None).0 as usize;
        let _ = DestroyMenu(menu);
        match picked {
            MENU_RELOAD => {
                with_bar(Bar::reload_accounts);
            }
            MENU_QUIT => {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            _ => {}
        }
    }
}

impl Bar {
    fn dpi(&self) -> u32 {
        unsafe { GetDpiForWindow(self.hwnd) }.max(96)
    }

    fn buttons(&self) -> Buttons {
        let mut r = RECT::default();
        let _ = unsafe { GetClientRect(self.hwnd, &mut r) };
        Buttons {
            count: self.accounts.len(),
            height: r.bottom,
            dpi: self.dpi(),
        }
    }

    fn button_at(&self, x: i32, y: i32) -> Option<Button> {
        self.buttons().at(x, y)
    }

    /// Returns what the settings window needs, if that is to be opened: not
    /// here, as it calls back in.
    fn click(&mut self, x: i32, y: i32) -> Option<(Vec<Account>, RECT)> {
        match self.button_at(x, y) {
            Some(Button::Account(i)) => self.choose(i),
            Some(Button::Add) => self.add_account(),
            Some(Button::Settings) => {
                let over = self.docked.and_then(Place::of).map(|p| p.frame);
                let over = over.unwrap_or_else(primary_work_area);
                return Some((self.accounts.clone(), over));
            }
            None => self.raise(),
        }
        None
    }

    fn redraw(&self) {
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    fn set_hover(&mut self, hover: Option<Button>) {
        if self.hover != hover {
            self.hover = hover;
            self.redraw();
        }
    }

    fn paint(&mut self, hdc: HDC) {
        let mut r = RECT::default();
        let _ = unsafe { GetClientRect(self.hwnd, &mut r) };
        let active = self.docked.and_then(|h| self.owner(h));
        let view = View {
            active: self
                .accounts
                .iter()
                .position(|a| Some(&a.dir) == active.as_ref()),
            accounts: &self.accounts,
            hover: self.hover,
            width: r.right,
            buttons: self.buttons(),
        };
        self.painter.draw(hdc, &view);
    }

    /// Chrome's accounts in the chosen order.
    /// `None` when the list could not be read: Chrome rewrites it while
    /// running, and a bad read is not news.
    fn known_accounts(&mut self) -> Option<Vec<Account>> {
        let mut found = accounts::load(&self.chrome.user_data, self.chrome.custom_data);
        if found.is_empty() {
            return None;
        }
        accounts::arrange(&mut found, &self.settings.order);
        Some(found)
    }

    fn reload_accounts(&mut self) {
        if let Some(found) = self.known_accounts() {
            self.painter.forget_pictures();
            self.set_accounts(found);
        }
    }

    fn set_accounts(&mut self, accounts: Vec<Account>) {
        if accounts != self.accounts {
            self.accounts = accounts;
            self.owners.clear();
            self.set_tooltips();
            settings_window::refresh(&self.accounts);
        }
        self.redraw();
    }

    fn reorder(&mut self, order: Vec<String>) -> bool {
        self.settings.order = order;
        let mut accounts = self.accounts.clone();
        accounts::arrange(&mut accounts, &self.settings.order);
        self.set_accounts(accounts);
        self.settings.save().is_ok()
    }

    /// Adding is done in Chrome's own window, where the account is signed in
    /// to and named. Its first browser window then takes the docked one's place.
    fn add_account(&mut self) {
        match self.chrome.open_profile_picker() {
            Ok(()) => {
                let before = self.accounts.iter().map(|a| a.dir.clone()).collect();
                self.adding = Some((Instant::now(), before));
            }
            Err(e) => eprintln!("could not start Chrome: {e}"),
        }
    }

    fn set_tooltips(&mut self) {
        let buttons = self.buttons();
        let now = (buttons.shown().count(), buttons.height, buttons.dpi);
        let before = std::mem::replace(&mut self.tips, now).0;
        let tool = |id: usize, rect: RECT, text: PWSTR| TTTOOLINFOW {
            cbSize: size_of::<TTTOOLINFOW>() as u32,
            uFlags: TTF_SUBCLASS,
            hwnd: self.hwnd,
            uId: id,
            rect,
            lpszText: text,
            ..Default::default()
        };
        let send = |msg: u32, info: &TTTOOLINFOW| unsafe {
            SendMessageW(
                self.tooltip,
                msg,
                Some(WPARAM(0)),
                Some(LPARAM(info as *const _ as isize)),
            );
        };
        for i in 0..before {
            send(TTM_DELTOOLW, &tool(i, RECT::default(), PWSTR::null()));
        }
        for (i, button) in buttons.shown().enumerate() {
            let name = HSTRING::from(match button {
                Button::Account(n) => self.accounts[n].name.as_str(),
                Button::Add => "アカウントを追加",
                Button::Settings => "設定",
            });
            let text = PWSTR(name.as_ptr() as *mut _);
            send(TTM_ADDTOOLW, &tool(i, buttons.rect(button), text));
        }
    }

    /// The account folder a window belongs to, if it is a browser window.
    fn owner(&mut self, hwnd: HWND) -> Option<String> {
        if let Some(known) = self.owners.get(&(hwnd.0 as isize)) {
            return known.clone();
        }
        // No identity yet means a window still being made; ask again later.
        let id = chrome::app_id(hwnd)?;
        let dir = self
            .accounts
            .iter()
            .find(|a| a.app_id == id)
            .map(|a| a.dir.clone());
        // While adding, a stranger may be the new account, not yet listed.
        // (Chrome's own account window is one too, and stays one.)
        if dir.is_none() && self.adding.is_some() {
            self.stranger_since.get_or_insert_with(Instant::now);
            return None;
        }
        self.owners.insert(hwnd.0 as isize, dir.clone());
        dir
    }

    /// Browser windows that can be seen or were put away, front to back.
    fn browsers(&mut self) -> Vec<(HWND, String)> {
        let frames = self.chrome.frames();
        self.owners
            .retain(|h, _| frames.iter().any(|f| f.0 as isize == *h));
        frames
            .into_iter()
            .filter(|h| unsafe { IsWindowVisible(*h) }.as_bool() || self.hidden.contains(h))
            .collect::<Vec<_>>()
            .into_iter()
            .filter_map(|h| self.owner(h).map(|dir| (h, dir)))
            .collect()
    }

    fn tick(&mut self) {
        self.ticks += 1;
        if self.ticks.is_multiple_of(20)
            && let Some(found) = self.known_accounts()
            && found != self.accounts
        {
            self.painter.forget_pictures();
            self.set_accounts(found);
        }
        self.rescan();
    }

    /// Listen to the Chrome that is running now. Only that process is watched:
    /// location events for the whole system include every mouse movement.
    fn watch_process(&mut self) {
        let pid = self.chrome.process_id();
        if pid == self.pid {
            return;
        }
        if let Some(hook) = self.hook.take() {
            let _ = unsafe { UnhookWinEvent(hook) };
        }
        self.pid = pid;
        self.hidden.clear();
        self.owners.clear();
        self.retiring = None;
        self.hook = pid.map(|pid| unsafe {
            SetWinEventHook(
                EVENT_OBJECT_DESTROY,
                EVENT_OBJECT_LOCATIONCHANGE,
                None,
                Some(on_event),
                pid,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        });
    }

    fn rescan(&mut self) {
        self.watch_process();
        let browsers = self.browsers();
        self.hidden.retain(|h| browsers.iter().any(|(b, _)| b == h));

        if let Some((since, before)) = &self.adding {
            let new = browsers.iter().find(|(_, d)| !before.contains(d));
            if let Some(&(hwnd, _)) = new {
                self.adding = None;
                self.switch_to(hwnd);
            } else if since.elapsed() > ADDING_PATIENCE {
                self.adding = None;
            } else if self
                .stranger_since
                .is_some_and(|s| s.elapsed() > RELOAD_EVERY)
            {
                self.stranger_since = None;
                self.reload_accounts();
            }
        }

        if let Some((dir, since)) = self.awaited.clone() {
            let arrived = browsers.iter().find(|(_, d)| *d == dir);
            if let Some(&(hwnd, _)) = arrived {
                self.awaited = None;
                self.switch_to(hwnd);
            } else if since.elapsed() > LAUNCH_PATIENCE {
                self.awaited = None;
            }
        }

        let front = unsafe { GetForegroundWindow() };
        if self.docked != Some(front) && browsers.iter().any(|(h, _)| *h == front) {
            let outgoing = self.retiring.is_some_and(|(h, _)| h == front);
            if self.hidden.contains(&front) {
                // Chrome put a window we hid to use, as for a link from
                // another program. It has to be seen.
                self.switch_to(front);
            } else if !outgoing && !self.is_popup(front) {
                self.dock(Some(front));
            }
        }

        if let Some((old, since)) = self.retiring
            && since.elapsed() > RETIRE_AFTER
        {
            self.retiring = None;
            let replaced = self
                .docked
                .is_some_and(|d| d != old && unsafe { IsWindowVisible(d) }.as_bool());
            if replaced && browsers.iter().any(|(h, _)| *h == old) {
                self.hide(old);
            }
        }

        let there = |h: HWND| browsers.iter().any(|(b, _)| *b == h) && !self.hidden.contains(&h);
        if !self.docked.is_some_and(there) {
            let next = browsers
                .iter()
                .map(|(h, _)| *h)
                .find(|h| !self.hidden.contains(h));
            if next != self.docked {
                self.dock(next);
            }
        }
        self.follow();
    }

    /// Sign-in popups carry the same identity as the window they came from;
    /// the bar stays with that window. Only the size tells them apart.
    fn is_popup(&mut self, hwnd: HWND) -> bool {
        self.docked.is_some_and(|main| {
            unsafe { IsWindowVisible(main) }.as_bool()
                && !unsafe { IsIconic(main) }.as_bool()
                && self.owner(main) == self.owner(hwnd)
                && geometry::looks_like_popup(window_rect(hwnd), window_rect(main))
        })
    }

    fn dock(&mut self, hwnd: Option<HWND>) {
        self.docked = hwnd;
        self.asked = (RECT::default(), 0);
        DOCKED.store(hwnd.map_or(0, |h| h.0 as isize), Ordering::Relaxed);
        self.redraw();
    }

    /// Put the bar where Chrome is, and nudge Chrome if there is no room.
    fn follow(&mut self) {
        let Some(chrome) = self.docked else { return };
        let Some(place) = Place::of(chrome) else {
            let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
            return;
        };
        self.last_place = Some((place.window, place.zoomed));
        if !being_dragged(chrome)
            && let Some(room) = geometry::make_room(
                place.window,
                place.border,
                place.work,
                place.zoomed,
                place.dpi,
            )
        {
            // If Chrome will not have it, let it be.
            if self.asked.0 != room {
                self.asked = (room, 0);
            }
            if self.asked.1 < 5 {
                self.asked.1 += 1;
                move_window(chrome, room, place.zoomed);
            }
        }
        let r = geometry::bar_rect(place.frame, place.work, place.zoomed, place.dpi);
        let mut now = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut now);
            // Directly under Chrome, so whatever covers Chrome covers the bar,
            // and Chrome's shadow and rounded corners fall on it. A maximized
            // Chrome has a blank border there instead, which the bar covers.
            let side = if place.zoomed {
                GW_HWNDPREV
            } else {
                GW_HWNDNEXT
            };
            let neighbour = visible_neighbour(chrome, side);
            if now == r && neighbour == Some(self.hwnd) && IsWindowVisible(self.hwnd).as_bool() {
                return;
            }
            let after = match neighbour {
                _ if !place.zoomed => chrome,
                // Following a topmost window would make the bar topmost too.
                Some(h) if h != self.hwnd && !is_topmost(h) => h,
                _ => {
                    // Windows will not let a background program put its window
                    // over the one in use, except by way of topmost and back.
                    let flags = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER;
                    let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
                    HWND_NOTOPMOST
                }
            };
            // The bar alone: taking its topmost tooltip along, Windows reports
            // success and leaves the bar behind whatever is under Chrome.
            let _ = SetWindowPos(
                self.hwnd,
                Some(after),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOCOPYBITS | SWP_NOOWNERZORDER,
            );
        }
        if (now.right - now.left, now.bottom - now.top) != (r.right - r.left, r.bottom - r.top) {
            self.redraw();
        }
        let buttons = self.buttons();
        if (self.tips.1, self.tips.2) != (buttons.height, buttons.dpi) {
            self.set_tooltips();
        }
    }

    /// With no Chrome to lean on, stand at the left of the screen.
    fn stand_alone(&mut self) {
        let work = primary_work_area();
        unsafe {
            let width = scale(BAR_WIDTH, self.dpi());
            let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
            let height = work.bottom - work.top;
            let _ = SetWindowPos(self.hwnd, None, work.left, work.top, width, height, flags);
        }
        self.set_tooltips();
    }

    fn raise(&mut self) {
        if let Some(h) = self.docked {
            let _ = unsafe { SetForegroundWindow(h) };
        }
    }

    fn choose(&mut self, index: usize) {
        let Some(dir) = self.accounts.get(index).map(|a| a.dir.clone()) else {
            return;
        };
        if self.docked.and_then(|h| self.owner(h)).as_ref() == Some(&dir) {
            return self.raise();
        }
        let theirs: Vec<HWND> = self
            .browsers()
            .into_iter()
            .filter(|(_, d)| *d == dir)
            .map(|(h, _)| h)
            .collect();
        // The one put away last is the one that was in use last.
        let last_used = self
            .hidden
            .iter()
            .rev()
            .find(|h| theirs.contains(h))
            .copied();
        // Otherwise the largest, the others being likely popups.
        let largest = theirs.iter().copied().max_by_key(|&h| {
            let r = window_rect(h);
            i64::from(r.right - r.left) * i64::from(r.bottom - r.top)
        });
        match last_used.or(largest) {
            Some(hwnd) => self.switch_to(hwnd),
            None => {
                self.launch(dir);
            }
        }
    }

    fn launch(&mut self, dir: String) -> bool {
        // Already on its way: asking again would open a second window.
        if self.awaited.as_ref().is_some_and(|(d, _)| *d == dir) {
            return true;
        }
        match self.chrome.launch(&dir) {
            Ok(()) => {
                self.awaited = Some((dir, Instant::now()));
                true
            }
            Err(e) => {
                eprintln!("could not start Chrome: {e}");
                false
            }
        }
    }

    /// Show `new` in the place of the docked window, then hide that one.
    fn switch_to(&mut self, new: HWND) {
        let old = self.docked.filter(|&h| h != new);
        // A switch made before the last one finished.
        if let Some((late, _)) = self.retiring.take()
            && late != new
        {
            self.hide(late);
        }
        self.hidden.retain(|h| *h != new);
        unsafe {
            let place = old.and_then(Place::of).map(|p| (p.window, p.zoomed));
            if let Some((window, zoomed)) = place.or(self.last_place) {
                let how = if zoomed {
                    SW_SHOWMAXIMIZED
                } else {
                    SW_SHOWNOACTIVATE
                };
                let _ = ShowWindowAsync(new, how);
                move_window(new, window, zoomed);
            } else if IsIconic(new).as_bool() {
                let _ = ShowWindowAsync(new, SW_RESTORE);
            } else {
                let _ = ShowWindowAsync(new, SW_SHOW);
            }
            let _ = SetForegroundWindow(new);
        }
        self.retiring = old.map(|h| (h, Instant::now()));
        self.dock(Some(new));
        self.note_hidden();
    }

    fn hide(&mut self, hwnd: HWND) {
        // Written down first: better a note too many than a window lost.
        self.hidden.retain(|h| *h != hwnd);
        self.hidden.push(hwnd);
        if self.note_hidden() {
            let _ = unsafe { ShowWindowAsync(hwnd, SW_HIDE) };
        } else {
            self.hidden.pop();
        }
    }

    fn note_hidden(&self) -> bool {
        let windows: Vec<isize> = self.hidden.iter().map(|h| h.0 as isize).collect();
        self.ledger.write(self.pid.unwrap_or(0), &windows).is_ok()
    }

    /// Show what an earlier bar hid and did not live to bring back, or keep it
    /// hidden if that bar only made way for this one.
    fn recover_windows(&mut self, resume: bool) {
        let Some(pid) = self.pid else { return };
        let frames = self.chrome.frames();
        for lost in self.ledger.read(pid) {
            if let Some(&hwnd) = frames.iter().find(|f| f.0 as isize == lost) {
                // Not unless another window is there to switch from.
                if resume && self.docked.is_some() {
                    self.hidden.push(hwnd);
                } else {
                    let _ = unsafe { ShowWindowAsync(hwnd, SW_SHOWNOACTIVATE) };
                }
            }
        }
        self.note_hidden();
    }

    fn bring_everything_back(&mut self) {
        for hwnd in std::mem::take(&mut self.hidden) {
            let _ = unsafe { ShowWindowAsync(hwnd, SW_SHOWNOACTIVATE) };
        }
        self.retiring = None;
        self.note_hidden();
    }
}

/// Where a Chrome window is, when it is somewhere the bar can be too.
struct Place {
    window: RECT,
    frame: RECT,
    work: RECT,
    border: i32,
    zoomed: bool,
    dpi: u32,
}

impl Place {
    fn of(hwnd: HWND) -> Option<Self> {
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                return None;
            }
            // On another virtual desktop.
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                &mut cloaked as *mut _ as *mut _,
                size_of::<u32>() as u32,
            );
            // Full screen: Chrome drops its caption, and the bar its claim.
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
            if cloaked != 0 || style & WS_CAPTION.0 != WS_CAPTION.0 {
                return None;
            }
            let mut window = RECT::default();
            GetWindowRect(hwnd, &mut window).ok()?;
            let mut frame = window;
            let _ = DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                &mut frame as *mut _ as *mut _,
                size_of::<RECT>() as u32,
            );
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            GetMonitorInfoW(monitor, &mut info).ok().ok()?;
            let dpi = GetDpiForWindow(hwnd).max(96);
            let zoomed = IsZoomed(hwnd).as_bool();
            let border = if zoomed {
                GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi)
                    + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
            } else {
                frame.left - window.left
            };
            Some(Self {
                window,
                frame,
                work: info.rcWork,
                border,
                zoomed,
                dpi,
            })
        }
    }
}

fn primary_work_area() -> RECT {
    let mut work = RECT::default();
    let _ = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut work as *mut _ as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    work
}

/// Whether the user has hold of the window right now.
fn being_dragged(hwnd: HWND) -> bool {
    unsafe {
        let thread = GetWindowThreadProcessId(hwnd, None);
        let mut info = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        GetGUIThreadInfo(thread, &mut info).is_ok() && info.flags.contains(GUI_INMOVESIZE)
    }
}

/// The next window in front or behind, passing over the invisible helpers
/// that input methods leave everywhere.
fn visible_neighbour(hwnd: HWND, side: GET_WINDOW_CMD) -> Option<HWND> {
    let next = |h: HWND| unsafe { GetWindow(h, side) }.ok();
    std::iter::successors(next(hwnd), |&h| next(h))
        .take(100)
        .find(|&h| unsafe { IsWindowVisible(h) }.as_bool())
}

fn is_topmost(hwnd: HWND) -> bool {
    unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 }
}

fn window_rect(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    let _ = unsafe { GetWindowRect(hwnd, &mut r) };
    r
}

/// Move another program's window without waiting on that program.
fn move_window(hwnd: HWND, r: RECT, zoomed: bool) {
    let mut flags = SWP_NOACTIVATE | SWP_NOZORDER | SWP_ASYNCWINDOWPOS;
    if zoomed {
        // Asked beforehand, a maximized Chrome insists on the whole screen.
        // Told afterwards, it lays itself out to whatever it was given.
        flags |= SWP_NOSENDCHANGING;
    }
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let _ = unsafe { SetWindowPos(hwnd, None, r.left, r.top, w, h, flags) };
}
