//! Never simulate global input. Only the selected, foreground application's
//! own client area receives clicks or printable text.
use super::Packet;
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::ScreenToClient,
    UI::{
        Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_SHIFT},
        WindowsAndMessaging::*,
    },
};

pub(super) fn stop_pressed() -> bool {
    // SAFETY: documented virtual-key values, no pointers.
    unsafe {
        GetAsyncKeyState(VK_CONTROL as i32) < 0
            && GetAsyncKeyState(VK_SHIFT as i32) < 0
            && GetAsyncKeyState(b'X' as i32) < 0
    }
}

#[derive(Clone, Copy)]
pub(super) struct Target {
    id: u64,
    pid: u32,
    thread: u32,
}

impl Target {
    pub(super) fn capture(id: u64) -> Option<Self> {
        let mut pid = 0;
        // SAFETY: the OS validates the window handle and writes the process id locally.
        let thread = unsafe { GetWindowThreadProcessId(id as HWND, &mut pid) };
        (thread != 0 && pid != 0 && pid != std::process::id()).then_some(Self { id, pid, thread })
    }
    pub(super) fn valid(self) -> bool {
        Self::capture(self.id).is_some_and(|t| t.pid == self.pid && t.thread == self.thread)
    }
    pub(super) fn deliver(self, packet: Packet) {
        let root = self.id as HWND;
        if !self.valid() || stop_pressed() {
            return;
        }
        // SAFETY: Win32 validates HWNDs. RECT, POINT and GUITHREADINFO are local
        // output buffers. Posted messages contain only integers, never pointers.
        unsafe {
            if GetForegroundWindow() != root || IsIconic(root) != 0 {
                return;
            }
            let mut info = GUITHREADINFO {
                cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            if GetGUIThreadInfo(self.thread, &mut info) == 0 || info.flags != 0 {
                return;
            }
            let belongs = |h: HWND| {
                !h.is_null()
                    && GetAncestor(h, GA_ROOT) == root
                    && GetWindowThreadProcessId(h, std::ptr::null_mut()) == self.thread
            };
            match packet {
                Packet::Click(x, y) => {
                    let mut rect = RECT::default();
                    if GetWindowRect(root, &mut rect) == 0 {
                        return;
                    }
                    let scale =
                        |a: i32, b: i32, v: u16| a + (((b - a) as i64 * v as i64) / 65536) as i32;
                    let mut p = POINT {
                        x: scale(rect.left, rect.right, x),
                        y: scale(rect.top, rect.bottom, y),
                    };
                    let child = WindowFromPoint(p);
                    if !belongs(child)
                        || ScreenToClient(child, &mut p) == 0
                        || GetClientRect(child, &mut rect) == 0
                        || p.x < 0
                        || p.y < 0
                        || p.x >= rect.right
                        || p.y >= rect.bottom
                    {
                        return;
                    }
                    let pos = ((p.y as isize) << 16) | p.x as isize;
                    if PostMessageW(child, WM_LBUTTONDOWN, 1, pos) != 0 {
                        PostMessageW(child, WM_LBUTTONUP, 0, pos);
                    }
                }
                Packet::Write(text)
                    if text.len() <= 120
                        && !text.chars().any(char::is_control)
                        && belongs(info.hwndFocus) =>
                {
                    for c in text.encode_utf16() {
                        if GetForegroundWindow() != root {
                            break;
                        }
                        PostMessageW(info.hwndFocus, WM_CHAR, c as usize, 1);
                    }
                }
                _ => {}
            }
        }
    }
}
