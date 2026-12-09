//! Native Win32 overlay: a topmost, frameless, non-activating layered window
//! that shows the dictation state outside the main window. Used instead of an
//! egui secondary viewport — those are unreliable with the glow renderer on
//! Windows; a plain topmost window is deterministic on Windows 11.

#![cfg(target_os = "windows")]

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateSolidBrush, DrawTextW, Ellipse, EndPaint, FillRect,
    InvalidateRect, SelectObject, SetBkMode, SetTextColor, DT_SINGLELINE, DT_VCENTER,
    HDC, HFONT, PAINTSTRUCT, TRANSPARENT,
};

use windows::Win32::Foundation::HINSTANCE;
use windows::Win32::Graphics::Gdi::HGDIOBJ;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, GetSystemMetrics,
    RegisterClassW, SetLayeredWindowAttributes, SetTimer, ShowWindow, TranslateMessage,
    LWA_ALPHA, MSG, SM_CXSCREEN, SM_CYSCREEN, SW_HIDE, SW_SHOWNOACTIVATE, WM_DESTROY,
    WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};

/// 0 = hidden, 1 = recording, 2 = processing. Set by the UI thread.
pub static OVERLAY_STATE: AtomicU32 = AtomicU32::new(0);

pub const STATE_HIDDEN: u32 = 0;
pub const STATE_RECORDING: u32 = 1;
pub const STATE_PROCESSING: u32 = 2;

extern crate alloc;

pub fn spawn() {
    log::info!("overlay: spawning window thread");
    std::thread::spawn(|| unsafe {
        if let Err(e) = run() {
            log::error!("overlay thread failed: {e:?}");
        }
    });
}

unsafe fn run() -> windows::core::Result<()> {
    let hinstance = GetModuleHandleW(None)?;
    let class_name = w!("AudioInputOverlayWnd");

    let wc = WNDCLASSW {
        lpfnWndProc: Some(wndproc),
        hInstance: hinstance.into(),
        lpszClassName: class_name,
        ..Default::default()
    };
    let atom = RegisterClassW(&wc);
    if atom == 0 {
        log::error!("overlay: RegisterClassW failed: {:?}", windows::core::Error::from_win32());
        return Ok(());
    }
    log::info!("overlay: window class registered");

    let screen_w = GetSystemMetrics(SM_CXSCREEN);
    let screen_h = GetSystemMetrics(SM_CYSCREEN);
    let (w, h) = (330, 56);
    let (x, y) = ((screen_w - w) / 2, screen_h - h - 60);

    let hwnd = match CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        class_name,
        w!(""),
        WS_POPUP,
        x,
        y,
        w,
        h,
        None,
        None,
        Some(&HINSTANCE::from(hinstance)),
        None,
    ) {
        Ok(handle) => {
            log::info!("overlay: window created at ({x},{y}) size {w}x{h}, topmost+layered");
            handle
        }
        Err(e) => {
            log::error!("overlay: CreateWindowExW failed: {e}");
            return Err(e);
        }
    };

    match SetLayeredWindowAttributes(hwnd, COLORREF(0), 240, LWA_ALPHA) {
        Ok(_) => log::info!("overlay: layered alpha set (240/255)"),
        Err(e) => log::error!("overlay: SetLayeredWindowAttributes failed: {e}"),
    }
    SetTimer(Some(&hwnd), 1, 50, None);
    ShowWindow(hwnd, SW_HIDE);
    log::info!("overlay: ready — 50ms timer running, hidden until state != 0");

    let mut msg = MSG::default();
    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    Ok(())
}

static VISIBLE: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            let state = OVERLAY_STATE.load(Ordering::Relaxed);
            static LAST_STATE: AtomicU32 = AtomicU32::new(u32::MAX);
            if LAST_STATE.swap(state, Ordering::Relaxed) != state {
                log::info!("overlay: state -> {state} (0=hidden 1=recording 2=processing)");
            }
            let want_show = state != STATE_HIDDEN;
            if want_show != VISIBLE.load(Ordering::Relaxed) {
                let cmd = if want_show { SW_SHOWNOACTIVATE } else { SW_HIDE };
                let res = ShowWindow(hwnd, cmd);
                VISIBLE.store(want_show, Ordering::Relaxed);
                log::info!("overlay: ShowWindow({cmd:?}) -> {:?} (state={state})", res);
            }
            if want_show {
                let _ = InvalidateRect(Some(&hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_PAINT => {
            paint(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            windows::Win32::UI::WindowsAndMessaging::PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe fn paint(hwnd: HWND) {
    static FIRST_PAINT: AtomicBool = AtomicBool::new(true);
    if FIRST_PAINT.swap(true, Ordering::Relaxed) {
        log::info!("overlay: first paint completed (window is visible on screen)");
    }
    let mut ps = PAINTSTRUCT::default();
    let hdc: HDC = BeginPaint(hwnd, &mut ps);
    let state = OVERLAY_STATE.load(Ordering::Relaxed);
    let recording = state == STATE_RECORDING;

    // Dark pill
    let bg = CreateSolidBrush(COLORREF(0x001E1E1E));
    FillRect(hdc, &ps.rcPaint, bg);

    // Level-driven red dot while recording (speaking = bigger dot).
    if recording {
        let level = crate::MIC_LEVEL.load(Ordering::Relaxed) as f32 / 1000.0;
        let r = (5.0 + 7.0 * level) as i32;
        let cx = 26;
        let cy = (ps.rcPaint.top + ps.rcPaint.bottom) / 2;
        let dot = CreateSolidBrush(COLORREF(0x000045FF)); // COLORREF is 0x00BBGGRR → red
        let old = SelectObject(hdc, HGDIOBJ(dot.0));
        let _ = Ellipse(hdc, cx - r, cy - r, cx + r, cy + r);
        SelectObject(hdc, old);
    }

    // Text
    SetBkMode(hdc, TRANSPARENT);
    SetTextColor(hdc, COLORREF(0x00FFFFFF));
    let font: HFONT = CreateFontW(
        -17,
        0,
        0,
        0,
        400, // FW_NORMAL
        0,
        0,
        0,
        1,   // DEFAULT_CHARSET
        0,   // OUT_DEFAULT_PRECIS
        0,   // CLIP_DEFAULT_PRECIS
        4,   // CLEARTYPE_QUALITY
        0,   // DEFAULT_PITCH
        PCWSTR(w!("Microsoft YaHei UI").as_ptr()),
    );
    let old_font = SelectObject(hdc, HGDIOBJ(font.0));

    let label: &str = if recording {
        "正在说话 — Ctrl+Space 结束"
    } else {
        "识别中…"
    };
    let mut buf: Vec<u16> = label.encode_utf16().collect();
    let mut text_rect = RECT {
        left: if recording { 46 } else { 20 },
        top: ps.rcPaint.top,
        right: ps.rcPaint.right - 12,
        bottom: ps.rcPaint.bottom,
    };
    DrawTextW(hdc, &mut buf, &mut text_rect, DT_VCENTER | DT_SINGLELINE);

    SelectObject(hdc, old_font);
    let _ = EndPaint(hwnd, &ps);
}
