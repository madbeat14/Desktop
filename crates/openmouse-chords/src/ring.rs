//! Native per-pixel-alpha ring overlay.
//!
//! A single dedicated thread owns one layered pop-up so the ring never pays for
//! a GPUI window (and never renders the dark transparent area GPUI pop-ups show
//! on Windows). All public calls only enqueue a command and post `WM_APP`.

use std::ffi::c_void;
use std::ptr;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::OnceLock;
use std::thread;
use std::time::Duration;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    COLORREF, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, MonitorFromPoint,
    ReleaseDC, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC, MONITOR_DEFAULTTONEAREST, RGBQUAD,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, PostThreadMessageW,
    RegisterClassW, SetWindowPos, ShowWindow, TranslateMessage, UpdateLayeredWindow, HWND_TOPMOST,
    MSG, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WM_APP,
    WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    WS_POPUP,
};

use crate::ring_raster::ring_pixels;

const CLASS_NAME: PCWSTR = w!("OpenMouseChordRing");
const MDT_EFFECTIVE_DPI: i32 = 0;

#[link(name = "shcore")]
extern "system" {
    fn GetDpiForMonitor(monitor: isize, kind: i32, dpi_x: *mut u32, dpi_y: *mut u32) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(module_name: *const u16) -> isize;
}

enum RingCmd {
    Show {
        x: i32,
        y: i32,
        radius: u32,
        rgb: (u8, u8, u8),
        opacity: u8,
    },
    Move {
        x: i32,
        y: i32,
    },
    Hide,
}

struct Ring {
    tx: Sender<RingCmd>,
    thread_id: u32,
}

static RING: OnceLock<Option<Ring>> = OnceLock::new();

#[derive(Default)]
struct RingState {
    hwnd: HWND,
    size: i32,
    radius: u32,
    rgb: (u8, u8, u8),
    opacity: u8,
    shown: bool,
}

/// Shows or redraws the ring centred on `(x, y)` in physical screen pixels.
pub fn ring_show(x: i32, y: i32, radius: u32, rgb: (u8, u8, u8), opacity: u8) {
    send(RingCmd::Show {
        x,
        y,
        radius,
        rgb,
        opacity,
    });
}

/// Repositions the already-rendered ring without resizing or redrawing it.
pub fn ring_move(x: i32, y: i32) {
    send(RingCmd::Move { x, y });
}

pub fn ring_hide() {
    send(RingCmd::Hide);
}

/// Starts the ring thread during app startup so the first show cannot hitch.
pub(crate) fn ensure_started() {
    let _ = ring();
}

fn send(cmd: RingCmd) {
    let Some(ring) = ring() else {
        return;
    };
    let _ = ring.tx.send(cmd);
    unsafe {
        let _ = PostThreadMessageW(ring.thread_id, WM_APP, WPARAM(0), LPARAM(0));
    }
}

fn ring() -> Option<&'static Ring> {
    RING.get_or_init(start_ring).as_ref()
}

fn start_ring() -> Option<Ring> {
    let (tx, rx) = mpsc::channel();
    let (ready_tx, ready_rx) = mpsc::channel();
    let builder = thread::Builder::new().name("openmouse-ring".to_string());
    if let Err(error) = builder.spawn(move || run_ring_thread(rx, ready_tx)) {
        eprintln!("[openmouse-chords] could not start the ring thread: {error}");
        return None;
    }
    match ready_rx.recv_timeout(Duration::from_millis(500)) {
        Ok(thread_id) => Some(Ring { tx, thread_id }),
        Err(RecvTimeoutError::Timeout) => {
            eprintln!("[openmouse-chords] ring thread did not report readiness");
            None
        }
        Err(RecvTimeoutError::Disconnected) => None,
    }
}

fn run_ring_thread(rx: Receiver<RingCmd>, ready: Sender<u32>) {
    let thread_id = unsafe { GetCurrentThreadId() };
    let _ = ready.send(thread_id);

    let mut state = RingState {
        hwnd: create_ring_window(),
        ..Default::default()
    };
    let mut message = MSG::default();
    loop {
        drain(&rx, &mut state);
        if unsafe { GetMessageW(&mut message, None, 0, 0) }.0 <= 0 {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

fn drain(rx: &Receiver<RingCmd>, state: &mut RingState) {
    while let Ok(cmd) = rx.try_recv() {
        match cmd {
            RingCmd::Show {
                x,
                y,
                radius,
                rgb,
                opacity,
            } => show_ring(state, x, y, radius, rgb, opacity),
            RingCmd::Move { x, y } => move_ring(state, x, y),
            RingCmd::Hide => hide_ring(state),
        }
    }
}

unsafe extern "system" fn ring_wnd_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

fn create_ring_window() -> HWND {
    let module = unsafe { GetModuleHandleW(ptr::null()) };
    let hinstance = HINSTANCE(module as *mut c_void);
    let class = WNDCLASSW {
        lpfnWndProc: Some(ring_wnd_proc),
        hInstance: hinstance,
        lpszClassName: CLASS_NAME,
        ..Default::default()
    };
    if unsafe { RegisterClassW(&class) } == 0 {
        eprintln!("[openmouse-chords] could not register the ring window class");
    }
    let style =
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
    match unsafe {
        CreateWindowExW(
            style,
            CLASS_NAME,
            w!(""),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            hinstance,
            None,
        )
    } {
        Ok(hwnd) => hwnd,
        Err(error) => {
            eprintln!("[openmouse-chords] could not create the ring window: {error}");
            HWND::default()
        }
    }
}

fn monitor_scale(x: i32, y: i32) -> f64 {
    unsafe {
        let monitor = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let (mut dpi_x, mut dpi_y) = (96u32, 96u32);
        if !monitor.is_invalid() {
            let _ = GetDpiForMonitor(
                monitor.0 as isize,
                MDT_EFFECTIVE_DPI,
                &mut dpi_x,
                &mut dpi_y,
            );
        }
        f64::from(dpi_x.max(1)) / 96.0
    }
}

fn show_ring(state: &mut RingState, x: i32, y: i32, radius: u32, rgb: (u8, u8, u8), opacity: u8) {
    if state.hwnd.is_invalid() {
        return;
    }
    let scale = monitor_scale(x, y) as f32;
    let thickness = (2.0 * scale).round().max(2.0);
    let size = ((radius as f32 + thickness + 2.0) * 2.0).round() as i32;
    let unchanged = state.shown
        && state.size == size
        && state.radius == radius
        && state.rgb == rgb
        && state.opacity == opacity;
    if !unchanged {
        let pixels = ring_pixels(size as u32, radius as f32, thickness, rgb, opacity);
        if !draw_ring(state.hwnd, &pixels, size, x, y) {
            return;
        }
        state.size = size;
        state.radius = radius;
        state.rgb = rgb;
        state.opacity = opacity;
    }
    let left = x - size / 2;
    let top = y - size / 2;
    unsafe {
        let _ = SetWindowPos(
            state.hwnd,
            HWND_TOPMOST,
            left,
            top,
            size,
            size,
            SWP_NOACTIVATE,
        );
        let _ = ShowWindow(state.hwnd, SW_SHOWNOACTIVATE);
    }
    state.shown = true;
}

fn move_ring(state: &mut RingState, x: i32, y: i32) {
    if state.hwnd.is_invalid() || !state.shown {
        return;
    }
    unsafe {
        let _ = SetWindowPos(
            state.hwnd,
            HWND::default(),
            x - state.size / 2,
            y - state.size / 2,
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
        );
    }
}

fn hide_ring(state: &mut RingState) {
    if state.hwnd.is_invalid() {
        return;
    }
    unsafe {
        let _ = ShowWindow(state.hwnd, SW_HIDE);
    }
    state.shown = false;
}

fn draw_ring(hwnd: HWND, pixels: &[u32], size: i32, x: i32, y: i32) -> bool {
    unsafe {
        let Some((screen_dc, mem_dc, bitmap, bits)) = create_ring_surface(size) else {
            return false;
        };
        ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u32, pixels.len());
        let old = SelectObject(mem_dc, bitmap);
        let drawn = present_ring(hwnd, screen_dc, mem_dc, size, x, y);
        SelectObject(mem_dc, old);
        let _ = DeleteObject(bitmap);
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);
        drawn
    }
}

type RingSurface = (HDC, HDC, HBITMAP, *mut c_void);

unsafe fn create_ring_surface(size: i32) -> Option<RingSurface> {
    let screen_dc = GetDC(None);
    if screen_dc.is_invalid() {
        return None;
    }
    let mem_dc = CreateCompatibleDC(screen_dc);
    if mem_dc.is_invalid() {
        let _ = ReleaseDC(None, screen_dc);
        return None;
    }
    let mut bits: *mut c_void = ptr::null_mut();
    let info = bitmap_info(size);
    let bitmap = match CreateDIBSection(
        mem_dc,
        &info,
        DIB_RGB_COLORS,
        &mut bits,
        HANDLE::default(),
        0,
    ) {
        Ok(bitmap) if !bits.is_null() => bitmap,
        Ok(bitmap) => {
            let _ = DeleteObject(bitmap);
            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(None, screen_dc);
            return None;
        }
        Err(_) => {
            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(None, screen_dc);
            return None;
        }
    };
    Some((screen_dc, mem_dc, bitmap, bits))
}

unsafe fn present_ring(hwnd: HWND, screen_dc: HDC, mem_dc: HDC, size: i32, x: i32, y: i32) -> bool {
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    let destination = POINT {
        x: x - size / 2,
        y: y - size / 2,
    };
    let source = POINT { x: 0, y: 0 };
    let extent = SIZE { cx: size, cy: size };
    UpdateLayeredWindow(
        hwnd,
        screen_dc,
        Some(&destination as *const _),
        Some(&extent as *const _),
        mem_dc,
        Some(&source as *const _),
        COLORREF(0),
        Some(&blend as *const _),
        ULW_ALPHA,
    )
    .is_ok()
}

fn bitmap_info(size: i32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            biSizeImage: (size as u32).saturating_mul(size as u32).saturating_mul(4),
            ..Default::default()
        },
        bmiColors: [RGBQUAD::default()],
    }
}
