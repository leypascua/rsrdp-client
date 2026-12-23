use super::Shortcut;
use windows::Win32::{
    Foundation::{LPARAM, LRESULT, WPARAM},
    System::Threading::{GetCurrentProcessId, GetCurrentThreadId},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

#[derive(Default)]
pub struct Capture {
    worker: Option<(u32, std::thread::JoinHandle<()>)>,
}

impl Capture {
    pub fn start(&mut self, send: impl Fn(Shortcut) + Send + 'static) {
        self.stop();
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let worker = std::thread::spawn(move || {
            // SAFETY: this thread owns the hook and pumps its queue until unregistration.
            unsafe {
                let Ok(hook) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(filter), None, 0) else { return };
                let mut msg = MSG::default();
                let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                if tx.send(GetCurrentThreadId()).is_ok() {
                    pump(send);
                }
                let _ = UnhookWindowsHookEx(hook);
            }
        });
        if let Ok(id) = rx.recv() {
            self.worker = Some((id, worker));
        }
    }
    pub fn stop(&mut self) {
        let Some((id, worker)) = self.worker.take() else { return };
        // SAFETY: the ID belongs to the message pump above. No pointer payload.
        if unsafe { PostThreadMessageW(id, WM_QUIT, WPARAM(0), LPARAM(0)) }.is_ok() {
            let _ = worker.join();
        }
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        self.stop();
    }
}

fn pump(send: impl Fn(Shortcut)) {
    let mut msg = MSG::default();
    // SAFETY: msg lives through each call and no HWND is dereferenced.
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        if msg.message != WM_APP {
            continue;
        }
        match msg.wParam.0 {
            1 => send(Shortcut::Windows(msg.lParam.0 != 0)),
            2 => send(Shortcut::AltTab),
            3 => send(Shortcut::Escape),
            4 => send(Shortcut::TaskManager),
            _ => {}
        }
    }
}

fn held(key: VIRTUAL_KEY) -> bool {
    // SAFETY: only asks the OS for the specified modifier's pressed state.
    unsafe { GetAsyncKeyState(key.0.into()) < 0 }
}

fn shortcut(key: VIRTUAL_KEY) -> Option<usize> {
    match key {
        VK_LWIN | VK_RWIN => Some(1),
        VK_TAB if held(VK_MENU) => Some(2),
        VK_HOME if held(VK_CONTROL) && held(VK_MENU) => Some(3),
        VK_ESCAPE if held(VK_CONTROL) && held(VK_SHIFT) => Some(4),
        _ => None,
    }
}

unsafe extern "system" fn filter(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: WH_KEYBOARD_LL provides a live KBDLLHOOKSTRUCT only for HC_ACTION.
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
        if code != HC_ACTION as i32 || pid != GetCurrentProcessId() || l.0 == 0 {
            return CallNextHookEx(None, code, w, l);
        }
        let event = &*(l.0 as *const KBDLLHOOKSTRUCT);
        let Some(action) = shortcut(VIRTUAL_KEY(event.vkCode as u16)) else { return CallNextHookEx(None, code, w, l) };
        let down = !event.flags.contains(LLKHF_UP);
        if !down && action != 1 {
            return CallNextHookEx(None, code, w, l);
        }
        if PostThreadMessageW(GetCurrentThreadId(), WM_APP, WPARAM(action), LPARAM(down as isize)).is_err() {
            return CallNextHookEx(None, code, w, l);
        }
        if action == 3 {
            return CallNextHookEx(None, code, w, l);
        }
        LRESULT(1)
    }
}
