//! Full-screen test pattern window, drawn with plain Win32/GDI on its own thread
//! so it can cover exactly one monitor (in physical pixels) regardless of DPI.
//!
//! Controls: left click / Space / → = next pattern, right click / ← = previous,
//! Esc = close.
//!
//! In confirm mode (`PatternRequest::confirm`) the window instead asks "Can you
//! see this?": click / Enter / Y = yes, Esc = the picture is wrong, and if
//! nobody answers before the timeout the monitor probably shows "no signal".

use std::sync::Once;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use crate::lang::tr;
use crate::trf;

const CLASS_NAME: PCWSTR = w!("GpuPortCheckPattern");
const PATTERN_COUNT: u32 = 8;
const MOTION_MODE: u32 = 7;
const MOTION_TIMER: usize = 1;
const CONFIRM_TIMER: usize = 2;

/// Answer from a confirm-mode window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmResult {
    /// The user saw the picture and confirmed it.
    Yes,
    /// The user saw a picture but it looked wrong.
    Problem,
    /// Nobody answered: most likely the monitor isn't showing anything.
    Timeout,
}

struct Confirm {
    tx: Sender<ConfirmResult>,
    opened: Instant,
    deadline: Instant,
}

/// Input arriving this soon after the prompt opens is ignored, so a key or click
/// that was meant for another window can't answer it by accident.
const CONFIRM_GRACE: Duration = Duration::from_millis(1200);

struct State {
    mode: u32,
    frame: u32,
    title: Vec<u16>,
    subtitle: Vec<u16>,
    confirm: Option<Confirm>,
}

pub struct PatternRequest {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub title: String,
    pub subtitle: String,
    /// Pattern to show first (0 = colour bars).
    pub start_mode: u32,
    /// Ask the user to confirm the picture; the answer is sent here.
    pub confirm: Option<(Sender<ConfirmResult>, Duration)>,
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
            mode: req.start_mode % PATTERN_COUNT,
            frame: 0,
            title: wide(&req.title),
            subtitle: wide(&req.subtitle),
            confirm: req.confirm.map(|(tx, t)| Confirm {
                tx,
                opened: Instant::now(),
                deadline: Instant::now() + t,
            }),
        });
        let confirming = (*state).confirm.is_some();
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        if confirming {
            SetTimer(Some(hwnd), CONFIRM_TIMER, 250, None);
        } else if req.start_mode % PATTERN_COUNT == MOTION_MODE {
            SetTimer(Some(hwnd), MOTION_TIMER, 8, None);
        }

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
                    // Draw off-screen, then copy in one go: no flicker during the motion test.
                    let mem = CreateCompatibleDC(Some(hdc));
                    let bmp = CreateCompatibleBitmap(hdc, rc.right, rc.bottom);
                    let old = SelectObject(mem, bmp.into());
                    paint(mem, rc, s);
                    let _ = BitBlt(hdc, 0, 0, rc.right, rc.bottom, Some(mem), 0, 0, SRCCOPY);
                    SelectObject(mem, old);
                    let _ = DeleteObject(bmp.into());
                    let _ = DeleteDC(mem);
                }
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_KEYDOWN if confirming(hwnd) => {
                match wp.0 as u32 {
                    0x1B | 0x4E => answer(hwnd, ConfirmResult::Problem), // Esc / N
                    0x0D | 0x59 => answer(hwnd, ConfirmResult::Yes),     // Enter / Y
                    _ => {}
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN if confirming(hwnd) => {
                answer(hwnd, ConfirmResult::Yes);
                LRESULT(0)
            }
            WM_RBUTTONDOWN if confirming(hwnd) => LRESULT(0),
            WM_TIMER if wp.0 == CONFIRM_TIMER => {
                let expired = state(hwnd)
                    .and_then(|s| s.confirm.as_ref())
                    .is_some_and(|c| Instant::now() >= c.deadline);
                if expired {
                    answer(hwnd, ConfirmResult::Timeout);
                } else {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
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
            WM_TIMER => {
                if let Some(s) = state(hwnd) {
                    s.frame = s.frame.wrapping_add(1);
                    let _ = InvalidateRect(Some(hwnd), None, false);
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
                let _ = KillTimer(Some(hwnd), MOTION_TIMER);
                let _ = KillTimer(Some(hwnd), CONFIRM_TIMER);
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

unsafe fn confirming(hwnd: HWND) -> bool {
    unsafe { state(hwnd).is_some_and(|s| s.confirm.is_some()) }
}

/// Sends the confirm answer (once) and closes the window.
unsafe fn answer(hwnd: HWND, r: ConfirmResult) {
    unsafe {
        let early = state(hwnd)
            .and_then(|s| s.confirm.as_ref())
            .is_some_and(|c| r != ConfirmResult::Timeout && c.opened.elapsed() < CONFIRM_GRACE);
        if early {
            return;
        }
        if let Some(c) = state(hwnd).and_then(|s| s.confirm.take()) {
            let _ = c.tx.send(r);
        }
        let _ = DestroyWindow(hwnd);
    }
}

unsafe fn step(hwnd: HWND, dir: i32) {
    unsafe {
        if let Some(s) = state(hwnd) {
            s.mode = (s.mode as i32 + dir).rem_euclid(PATTERN_COUNT as i32) as u32;
            if s.mode == MOTION_MODE {
                s.frame = 0;
                SetTimer(Some(hwnd), MOTION_TIMER, 8, None);
            } else {
                let _ = KillTimer(Some(hwnd), MOTION_TIMER);
            }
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
                let accent = if s.confirm.is_some() {
                    rgb(251, 191, 36)
                } else {
                    rgb(118, 214, 120)
                };
                fill(hdc, pl, pt, pl + pw, pt + 6, accent);
                let unit = ph / 6;
                let (title, subtitle, hint) = match &s.confirm {
                    Some(c) => {
                        let left = c
                            .deadline
                            .saturating_duration_since(Instant::now())
                            .as_secs()
                            + 1;
                        (
                            wide(tr("Can you see this picture?", "¿Ves esta imagen?")),
                            s.title.clone(),
                            wide(&trf!(
                                "Click or Enter = yes   ·   Esc = it looks wrong   ·   no answer in {left} s = no picture",
                                "Clic o Enter = sí   ·   Esc = se ve mal   ·   sin respuesta en {left} s = no hay imagen"
                            )),
                        )
                    }
                    None => (
                        s.title.clone(),
                        s.subtitle.clone(),
                        wide(tr(
                            "Click or Space: next pattern   ·   Right click: back   ·   Esc: close",
                            "Clic o Espacio: siguiente   ·   Clic derecho: anterior   ·   Esc: cerrar",
                        )),
                    ),
                };
                text(
                    hdc,
                    &title,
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
                    &subtitle,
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
                    &hint,
                    RECT {
                        left: pl,
                        top: pt + unit * 4 + unit / 2,
                        right: pl + pw,
                        bottom: pt + ph,
                    },
                    unit / 2,
                    400,
                    rgb(175, 182, 196),
                );
            }
            1 => fill(hdc, 0, 0, w, h, rgb(255, 255, 255)),
            2 => fill(hdc, 0, 0, w, h, rgb(255, 0, 0)),
            3 => fill(hdc, 0, 0, w, h, rgb(0, 255, 0)),
            4 => fill(hdc, 0, 0, w, h, rgb(0, 0, 255)),
            5 => fill(hdc, 0, 0, w, h, rgb(0, 0, 0)),
            MOTION_MODE => {
                // Moving bar: a weak port or cable shows flicker, sparkles or drop-outs.
                fill(hdc, 0, 0, w, h, rgb(0, 0, 0));
                let bar = (w / 16).max(40);
                let speed = (w / 150).max(4);
                let x = ((s.frame as i64 * speed as i64) % (w + bar) as i64) as i32 - bar;
                fill(hdc, x, 0, x + bar, h, rgb(255, 255, 255));
                let y = h / 2 + ((s.frame as f32 / 20.0).sin() * (h as f32 / 4.0)) as i32;
                fill(hdc, 0, y - 6, w, y + 6, rgb(118, 214, 120));
                text(
                    hdc,
                    &wide(tr(
                        "Motion test — watch for flicker, sparkles or the picture dropping out",
                        "Prueba de movimiento — busca parpadeos, chispas o cortes de imagen",
                    )),
                    RECT {
                        left: 0,
                        top: h - 90,
                        right: w,
                        bottom: h - 40,
                    },
                    22,
                    400,
                    rgb(150, 156, 170),
                );
            }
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
