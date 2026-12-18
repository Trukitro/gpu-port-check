//! Full-screen test pattern window, drawn with plain Win32/GDI on its own thread
//! so it can cover exactly one monitor (in physical pixels) regardless of DPI.
//!
//! Controls: left click / Space / → = next pattern, right click / ← = previous,
//! Esc = close.

use std::sync::Once;

use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

const CLASS_NAME: PCWSTR = w!("GpuPortCheckPattern");
const PATTERN_COUNT: u32 = 7;

struct State {
    mode: u32,
    title: Vec<u16>,
    subtitle: Vec<u16>,
}

pub struct PatternRequest {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub title: String,
    pub subtitle: String,
}

/// Opens a borderless, top-most window covering the given monitor rectangle.
pub fn open(req: PatternRequest) {
    std::thread::spawn(move || unsafe { run(req) });
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

unsafe fn run(req: PatternRequest) {
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None).map(|h| h.into()).unwrap_or_default();

        static REGISTER: Once = Once::new();
        REGISTER.call_once(|| {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(wndproc),
                hInstance: hinst,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: CLASS_NAME,
                ..Default::default()
            };
            RegisterClassExW(&wc);
        });

        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOPMOST,
            CLASS_NAME,
            w!("Test pattern"),
            WS_POPUP,
            req.x,
            req.y,
            req.width.max(320) as i32,
            req.height.max(240) as i32,
            None,
            None,
            Some(hinst),
            None,
        ) else {
            return;
        };

        let state = Box::new(State {
            mode: 0,
            title: wide(&req.title),
            subtitle: wide(&req.subtitle),
        });
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe fn state<'a>(hwnd: HWND) -> Option<&'a mut State> {
    unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State).as_mut() }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                if let Some(s) = state(hwnd) {
                    paint(hdc, rc, s);
                }
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_KEYDOWN => {
                match wp.0 as u32 {
                    0x1B => {
                        let _ = DestroyWindow(hwnd); // Esc
                    }
                    0x25 => step(hwnd, -1), // ←
                    _ => step(hwnd, 1),
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                step(hwnd, 1);
                LRESULT(0)
            }
            WM_RBUTTONDOWN => {
                step(hwnd, -1);
                LRESULT(0)
            }
            WM_DESTROY => {
                let p = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut State;
                if !p.is_null() {
                    drop(Box::from_raw(p));
                }
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

unsafe fn step(hwnd: HWND, dir: i32) {
    unsafe {
        if let Some(s) = state(hwnd) {
            s.mode = (s.mode as i32 + dir).rem_euclid(PATTERN_COUNT as i32) as u32;
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}

fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16)
}

unsafe fn fill(hdc: HDC, l: i32, t: i32, r: i32, b: i32, c: COLORREF) {
    unsafe {
        let brush = CreateSolidBrush(c);
        FillRect(
            hdc,
            &RECT {
                left: l,
                top: t,
                right: r,
                bottom: b,
            },
            brush,
        );
        let _ = DeleteObject(brush.into());
    }
}

unsafe fn text(hdc: HDC, s: &[u16], rc: RECT, px: i32, weight: i32, c: COLORREF) {
    unsafe {
        let font = CreateFontW(
            -px,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            w!("Segoe UI"),
        );
        let old = SelectObject(hdc, font.into());
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, c);
        let mut buf = s.to_vec();
        let mut r = rc;
        DrawTextW(
            hdc,
            &mut buf,
            &mut r,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(hdc, old);
        let _ = DeleteObject(font.into());
    }
}

unsafe fn paint(hdc: HDC, rc: RECT, s: &State) {
    unsafe {
        let (w, h) = (rc.right, rc.bottom);
        match s.mode {
            0 => {
                // Colour bars + grey ramp + info panel.
                let bars = [
                    rgb(235, 235, 235),
                    rgb(235, 235, 16),
                    rgb(16, 235, 235),
                    rgb(16, 235, 16),
                    rgb(235, 16, 235),
                    rgb(235, 16, 16),
                    rgb(16, 16, 235),
                    rgb(16, 16, 16),
                ];
                let bar_h = h * 3 / 4;
                for (i, c) in bars.iter().enumerate() {
                    let l = w * i as i32 / bars.len() as i32;
                    let r = w * (i as i32 + 1) / bars.len() as i32;
                    fill(hdc, l, 0, r, bar_h, *c);
                }
                let steps = 16;
                for i in 0..steps {
                    let v = (i * 255 / (steps - 1)) as u8;
                    let l = w * i / steps;
                    let r = w * (i + 1) / steps;
                    fill(hdc, l, bar_h, r, h, rgb(v, v, v));
                }
                // Info panel
                let pw = (w * 2 / 3).min(1100);
                let ph = (h / 4).clamp(160, 260);
                let (pl, pt) = ((w - pw) / 2, (bar_h - ph) / 2);
                fill(hdc, pl, pt, pl + pw, pt + ph, rgb(14, 16, 22));
                fill(hdc, pl, pt, pl + pw, pt + 6, rgb(118, 214, 120));
                let unit = ph / 6;
                text(
                    hdc,
                    &s.title,
                    RECT {
                        left: pl,
                        top: pt + unit / 2,
                        right: pl + pw,
                        bottom: pt + unit * 3,
                    },
                    unit * 6 / 5,
                    700,
                    rgb(255, 255, 255),
                );
                text(
                    hdc,
                    &s.subtitle,
                    RECT {
                        left: pl,
                        top: pt + unit * 3,
                        right: pl + pw,
                        bottom: pt + unit * 4 + unit / 2,
                    },
                    unit * 3 / 5,
                    400,
                    rgb(190, 196, 210),
                );
                text(
                    hdc,
                    &wide("Click or Space: next pattern   ·   Right click: back   ·   Esc: close"),
                    RECT {
                        left: pl,
                        top: pt + unit * 4 + unit / 2,
                        right: pl + pw,
                        bottom: pt + ph,
                    },
                    unit / 2,
                    400,
                    rgb(130, 136, 150),
                );
            }
            1 => fill(hdc, 0, 0, w, h, rgb(255, 255, 255)),
            2 => fill(hdc, 0, 0, w, h, rgb(255, 0, 0)),
            3 => fill(hdc, 0, 0, w, h, rgb(0, 255, 0)),
            4 => fill(hdc, 0, 0, w, h, rgb(0, 0, 255)),
            5 => fill(hdc, 0, 0, w, h, rgb(0, 0, 0)),
            _ => {
                // Smooth horizontal gradient: banding shows colour-depth problems.
                let slices = 256;
                for i in 0..slices {
                    let v = i as u8;
                    let l = w * i / slices;
                    let r = w * (i + 1) / slices;
                    fill(hdc, l, 0, r, h / 2, rgb(v, v, v));
                    fill(
                        hdc,
                        l,
                        h / 2,
                        r,
                        h,
                        rgb(v, (v as u32 * 3 / 4) as u8, 255 - v),
                    );
                }
            }
        }
    }
}
