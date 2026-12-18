//! Windows notification area. A missing icon must never leave Panel hidden.
use crate::profiles::wide;
use std::{
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
};

pub const MESSAGE: u32 = WM_APP + 2;
const ID: u32 = 1;
const KEY_SELECT: u32 = NIN_SELECT | 1;

#[derive(Default)]
pub struct Tray {
    hwnd: HWND,
    pub taskbar_created: u32,
    tip: Option<&'static str>,
}

fn copy(dest: &mut [u16], text: &str) {
    let limit = dest.len() - 1;
    for (out, ch) in dest[..limit].iter_mut().zip(text.encode_utf16()) {
        *out = ch;
    }
}

impl Tray {
    pub fn init(&mut self, hwnd: HWND) {
        self.hwnd = hwnd;
        unsafe {
            self.taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));
            // Explorer may run at lower integrity than Panel in TUN mode.
            if self.taskbar_created != 0 {
                ChangeWindowMessageFilterEx(hwnd, self.taskbar_created, MSGFLT_ALLOW, null_mut());
            }
        }
    }
    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: ID,
            ..unsafe { zeroed() }
        }
    }
    pub fn show(&mut self, tip: &'static str, verify: bool) -> bool {
        if self.hwnd.is_null() {
            return false;
        }
        if !verify && self.tip == Some(tip) {
            return true;
        }
        unsafe {
            let mut d = self.data();
            d.uFlags = NIF_TIP | NIF_SHOWTIP;
            copy(&mut d.szTip, tip);
            if self.tip.is_none() || Shell_NotifyIconW(NIM_MODIFY, &d) == 0 {
                self.tip = None;
                d.uFlags |= NIF_MESSAGE | NIF_ICON;
                d.uCallbackMessage = MESSAGE;
                d.hIcon = LoadIconW(GetModuleHandleW(null()), 101usize as *const u16);
                if d.hIcon.is_null() || Shell_NotifyIconW(NIM_ADD, &d) == 0 {
                    return false;
                }
                d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                if Shell_NotifyIconW(NIM_SETVERSION, &d) == 0 {
                    Shell_NotifyIconW(NIM_DELETE, &d);
                    return false;
                }
            }
        }
        self.tip = Some(tip);
        true
    }
    pub fn remove(&mut self) {
        if self.tip.take().is_some() {
            unsafe {
                Shell_NotifyIconW(NIM_DELETE, &self.data());
            }
        }
    }
    pub fn notify(&self, title: &str, body: &str) {
        if self.tip.is_none() {
            return;
        }
        let mut d = self.data();
        d.uFlags = NIF_INFO | NIF_SHOWTIP;
        d.dwInfoFlags = NIIF_INFO | NIIF_RESPECT_QUIET_TIME | NIIF_NOSOUND;
        copy(&mut d.szInfoTitle, title);
        copy(&mut d.szInfo, body);
        unsafe {
            Shell_NotifyIconW(NIM_MODIFY, &d);
        }
    }
}
impl Drop for Tray {
    fn drop(&mut self) {
        self.remove();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Open,
    Connect,
    Disconnect,
    Settings,
    Restart,
    Exit,
}
pub struct Menu {
    pub busy: bool,
    pub active: bool,
    pub configured: bool,
}

// Run the nested menu loop outside the app's RefCell borrow so VPN events still arrive.
pub fn command(hwnd: HWND, wp: WPARAM, lp: LPARAM, state: Menu) -> Option<Command> {
    use Command::*;
    if (lp as u32) >> 16 != ID {
        return None;
    }
    match (lp as u32) & 0xffff {
        WM_LBUTTONUP | NIN_SELECT | KEY_SELECT => return Some(Open),
        NIN_BALLOONUSERCLICK => return Some(Settings),
        WM_CONTEXTMENU => {}
        _ => return None,
    }
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return Some(Open);
        }
        let add = |id: Command, label: &str, enabled: bool| {
            AppendMenuW(
                menu,
                if enabled { MF_STRING } else { MF_GRAYED },
                id as usize + 1,
                wide(label).as_ptr(),
            )
        };
        add(Open, "Открыть Panel", true);
        SetMenuDefaultItem(menu, Open as u32 + 1, 0);
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        add(
            Connect,
            if state.active {
                "Переподключить"
            } else {
                "Подключить"
            },
            state.configured && !state.busy,
        );
        if state.active {
            add(Disconnect, "Отключить", !state.busy);
        }
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        add(Settings, "Настройки и обновления", !state.busy);
        add(Restart, "Перезапустить Panel", !state.busy);
        add(Exit, "Выйти из Panel", !state.busy);
        SetForegroundWindow(hwnd);
        let x = wp as i16 as i32;
        let y = (wp >> 16) as i16 as i32;
        let item = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
            x,
            y,
            0,
            hwnd,
            null(),
        );
        DestroyMenu(menu);
        PostMessageW(hwnd, WM_NULL, 0, 0);
        [Open, Connect, Disconnect, Settings, Restart, Exit]
            .into_iter()
            .find(|c| *c as i32 + 1 == item)
    }
}
