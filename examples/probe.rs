//! Print what can be learnt about Chrome's windows from the outside.
//! Window titles are left out on purpose.
use mistilteinn::chrome::*;
use windows::Win32::Foundation::RECT;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::*;

fn main() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let chrome = Chrome::locate(std::env::args_os().nth(1).map(Into::into)).expect("Chrome");
    println!("pid {:?}", chrome.process_id());
    for h in chrome.frames() {
        let mut r = RECT::default();
        unsafe {
            let _ = GetWindowRect(h, &mut r);
            println!(
                "{:?} visible={} zoomed={} iconic={} owner={:?} style={:08x} ex={:08x} ({},{})-({},{})\n   id={:?}\n   relaunch={:?}",
                h.0,
                IsWindowVisible(h).as_bool(),
                IsZoomed(h).as_bool(),
                IsIconic(h).as_bool(),
                GetWindow(h, GW_OWNER).ok().map(|o| o.0),
                GetWindowLongPtrW(h, GWL_STYLE) as u32,
                GetWindowLongPtrW(h, GWL_EXSTYLE) as u32,
                r.left,
                r.top,
                r.right,
                r.bottom,
                app_id(h),
                relaunch_command(h),
            );
        }
    }
}
