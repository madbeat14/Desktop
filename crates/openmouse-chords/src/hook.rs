use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use windows::core::w;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, SetLastError, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, HANDLE, LPARAM,
    LRESULT, POINT, WPARAM,
};
use windows::Win32::System::Threading::{
    CreateMutexW, GetCurrentThread, GetCurrentThreadId, SetThreadPriority,
    THREAD_PRIORITY_TIME_CRITICAL,
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::config::{self, ChordAction};
use crate::engine::{Button, ChordEngine, Decision, Input, Point, SideKey};
use crate::events::{self, ChordEvent};
use crate::synthetic::SyntheticMiddle;

/// Custom marker placed in dwExtraInfo so synthetic inputs are never re-processed.
pub const SYNTHETIC_MARKER: usize = 0x4F4D4143; // "OMAC" (OpenMouse Action Chord)

/// Mirrors `engine.tracking_moves()` so the mouse-move and wheel fast paths can
/// avoid touching the engine, the config or any lock.
static TRACK_MOVES: AtomicBool = AtomicBool::new(false);
/// Mirrors the worker's `SyntheticMiddle::app_down()`. The hook reads it only to
/// heal a stale synthetic DOWN before passing a new physical DOWN.
static APP_MIDDLE_DOWN: AtomicBool = AtomicBool::new(false);
/// A synthetic UP failed; the physical UP must pass so elevated windows release.
static SYNTHETIC_UP_FAILED: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WorkerCmd {
    PhysicalDown,
    PhysicalUp,
    MiddleUp,
    MiddleDown,
    ReleaseIfDown,
    Action(ChordAction),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HookStatus {
    NotStarted,
    Active,
    AlreadyRunning,
    Failed(String),
}

static STATUS: Mutex<HookStatus> = Mutex::new(HookStatus::NotStarted);

fn status_lock() -> std::sync::MutexGuard<'static, HookStatus> {
    match STATUS.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

pub fn hook_status() -> HookStatus {
    status_lock().clone()
}

fn set_status(status: HookStatus) {
    *status_lock() = status;
}

thread_local! {
    // Hook callbacks always run on the hook thread, so no lock is needed.
    static ENGINE: RefCell<ChordEngine> = RefCell::new(ChordEngine::new());
    static WORKER_TX: RefCell<Option<Sender<WorkerCmd>>> = const { RefCell::new(None) };
    // Tracks whether the OSD was told about this hold's layer so a mid-hold
    // disable still emits the matching LayerUp.
    static LAYER_EMITTED: Cell<bool> = const { Cell::new(false) };
}

fn mouse_input(msg: u32, mouse_data: u32) -> Option<Input> {
    match msg {
        WM_LBUTTONDOWN => Some(Input::MouseDown(Button::Left)),
        WM_LBUTTONUP => Some(Input::MouseUp(Button::Left)),
        WM_RBUTTONDOWN => Some(Input::MouseDown(Button::Right)),
        WM_RBUTTONUP => Some(Input::MouseUp(Button::Right)),
        WM_MBUTTONDOWN => Some(Input::MouseDown(Button::Middle)),
        WM_MBUTTONUP => Some(Input::MouseUp(Button::Middle)),
        WM_XBUTTONDOWN => xbutton(mouse_data).map(Input::MouseDown),
        WM_XBUTTONUP => xbutton(mouse_data).map(Input::MouseUp),
        _ => None,
    }
}

fn xbutton(mouse_data: u32) -> Option<Button> {
    // HIWORD(mouseData): 1 = X1 (back), 2 = X2 (forward).
    match (mouse_data >> 16) as u16 {
        1 => Some(Button::X1),
        2 => Some(Button::X2),
        _ => None,
    }
}

fn key_input(msg: u32, vk: u32) -> Option<Input> {
    let down = match msg {
        WM_KEYDOWN | WM_SYSKEYDOWN => true,
        WM_KEYUP | WM_SYSKEYUP => false,
        _ => return None,
    };
    // Terra Pro side buttons arrive as PageDown/PageUp or Browser Back/Forward.
    let key = match VIRTUAL_KEY(vk as u16) {
        VK_NEXT | VK_BROWSER_BACK => SideKey::Btn4,
        VK_PRIOR | VK_BROWSER_FORWARD => SideKey::Btn5,
        _ => return None,
    };
    Some(if down {
        Input::KeyDown(key)
    } else {
        Input::KeyUp(key)
    })
}

fn process(input: Input, pos: Point) -> bool {
    let cfg = config::current();
    let (decision, track_moves, physical_down, physical_up) =
        ENGINE.with(|cell| match cell.try_borrow_mut() {
            Ok(mut engine) => {
                if input == Input::MouseDown(Button::Middle) {
                    engine.set_app_down_hint(APP_MIDDLE_DOWN.load(Ordering::Relaxed));
                }
                if input == Input::MouseUp(Button::Middle) {
                    engine.set_synthetic_up_failed(SYNTHETIC_UP_FAILED.load(Ordering::Relaxed));
                }
                if chord_source_down(input)
                    && engine.middle_held()
                    && !engine.synthetic_used()
                    && middle_button_is_up()
                {
                    engine.end_stale_hold();
                }
                let decision = engine.handle(input, pos, &cfg);
                (
                    decision,
                    engine.tracking_moves(),
                    input == Input::MouseDown(Button::Middle),
                    input == Input::MouseUp(Button::Middle),
                )
            }
            Err(_) => (Decision::default(), false, false, false),
        });
    TRACK_MOVES.store(track_moves, Ordering::Relaxed);
    queue_decision(input, pos, &cfg, decision, physical_down, physical_up);
    decision.suppress
}

fn queue_decision(
    input: Input,
    pos: Point,
    cfg: &config::ChordsConfig,
    decision: Decision,
    physical_down: bool,
    physical_up: bool,
) {
    if decision.heal {
        // The physical down was suppressed; re-press the app after releasing
        // the stale synthetic down.
        queue_cmd(WorkerCmd::MiddleUp);
        queue_cmd(WorkerCmd::MiddleDown);
    }
    if physical_down && !decision.suppress {
        queue_cmd(WorkerCmd::PhysicalDown);
    }
    emit_layer_event(input, pos, cfg);
    if decision.disarmed && cfg.enabled {
        events::emit(ChordEvent::Disarmed);
    }
    if decision.dismiss_autoscroll {
        queue_cmd(WorkerCmd::MiddleUp);
    }
    if let Some(action) = decision.action {
        events::emit(ChordEvent::Recentered { x: pos.x, y: pos.y });
        queue_cmd(WorkerCmd::Action(action));
    }
    if decision.resume_autoscroll {
        queue_cmd(WorkerCmd::MiddleDown);
    }
    if physical_up && !decision.suppress {
        queue_cmd(WorkerCmd::PhysicalUp);
    }
    if decision.release_synthetic {
        queue_cmd(WorkerCmd::ReleaseIfDown);
    }
}

fn chord_source_down(input: Input) -> bool {
    matches!(
        input,
        Input::MouseDown(Button::Left | Button::Right | Button::X1 | Button::X2)
            | Input::KeyDown(SideKey::Btn4 | SideKey::Btn5)
    )
}

fn middle_button_is_up() -> bool {
    // The high bit is set while the physical wheel button is down.
    (unsafe { GetAsyncKeyState(VK_MBUTTON.0 as i32) } as u16 & 0x8000) == 0
}

fn emit_layer_event(input: Input, pos: Point, cfg: &config::ChordsConfig) {
    match input {
        Input::MouseDown(Button::Middle) => {
            if cfg.enabled {
                LAYER_EMITTED.with(|emitted| emitted.set(true));
                events::emit(ChordEvent::LayerDown { x: pos.x, y: pos.y });
            }
        }
        Input::MouseUp(Button::Middle) => {
            let had_layer = LAYER_EMITTED.with(|emitted| emitted.replace(false));
            if cfg.enabled || had_layer {
                events::emit(ChordEvent::LayerUp);
            }
        }
        _ => {}
    }
}

fn queue_cmd(cmd: WorkerCmd) {
    WORKER_TX.with(|slot| {
        if let Some(sender) = slot.borrow().as_ref() {
            // The channel is unbounded, so sending never blocks the hook thread.
            let _ = sender.send(cmd);
        }
    });
}

fn cursor_position() -> Point {
    let mut point = POINT::default();
    match unsafe { GetCursorPos(&mut point) } {
        Ok(()) => Point {
            x: point.x,
            y: point.y,
        },
        Err(_) => Point::default(),
    }
}

/// A cursor position worth feeding to the engine: only non-synthetic moves are
/// read while movement is being tracked.
fn tracked_move(l_param: LPARAM) -> Option<Point> {
    if !TRACK_MOVES.load(Ordering::Relaxed) || l_param.0 == 0 {
        return None;
    }
    let mouse = unsafe { *(l_param.0 as *const MSLLHOOKSTRUCT) };
    if mouse.dwExtraInfo == SYNTHETIC_MARKER {
        return None;
    }
    Some(Point {
        x: mouse.pt.x,
        y: mouse.pt.y,
    })
}

fn send_middle_up() -> bool {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: MOUSEEVENTF_MIDDLEUP,
                dwExtraInfo: SYNTHETIC_MARKER,
                ..Default::default()
            },
        },
    };
    unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) == 1 }
}

fn send_middle_down() -> bool {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: MOUSEEVENTF_MIDDLEDOWN,
                dwExtraInfo: SYNTHETIC_MARKER,
                ..Default::default()
            },
        },
    };
    unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) == 1 }
}

unsafe extern "system" fn mouse_hook_callback(
    n_code: i32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    if n_code < 0 {
        return unsafe { CallNextHookEx(None, n_code, w_param, l_param) };
    }

    let msg = w_param.0 as u32;
    // Fast path: wheel scrolling never reads the struct, and cursor motion only
    // does so while the engine is tracking either the dead zone or a resume.
    if msg == WM_MOUSEWHEEL || msg == WM_MOUSEHWHEEL {
        if TRACK_MOVES.load(Ordering::Relaxed) {
            // Wheel is never suppressed; it only disarms the chord layer.
            let _ = process(Input::Wheel, Point::default());
        }
        return unsafe { CallNextHookEx(None, n_code, w_param, l_param) };
    }
    if msg == WM_MOUSEMOVE {
        if let Some(pos) = tracked_move(l_param) {
            // Motion is never suppressed; the engine only records a resume.
            let _ = process(Input::MouseMove(pos), pos);
        }
        return unsafe { CallNextHookEx(None, n_code, w_param, l_param) };
    }
    if l_param.0 == 0 {
        return unsafe { CallNextHookEx(None, n_code, w_param, l_param) };
    }

    let mouse = unsafe { *(l_param.0 as *const MSLLHOOKSTRUCT) };
    if mouse.dwExtraInfo == SYNTHETIC_MARKER {
        return unsafe { CallNextHookEx(None, n_code, w_param, l_param) };
    }
    let Some(input) = mouse_input(msg, mouse.mouseData) else {
        return unsafe { CallNextHookEx(None, n_code, w_param, l_param) };
    };
    let pos = Point {
        x: mouse.pt.x,
        y: mouse.pt.y,
    };

    if process(input, pos) {
        LRESULT(1)
    } else {
        unsafe { CallNextHookEx(None, n_code, w_param, l_param) }
    }
}

unsafe extern "system" fn keyboard_hook_callback(
    n_code: i32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    if n_code < 0 {
        return unsafe { CallNextHookEx(None, n_code, w_param, l_param) };
    }
    if l_param.0 == 0 {
        return unsafe { CallNextHookEx(None, n_code, w_param, l_param) };
    }

    let keyboard = unsafe { *(l_param.0 as *const KBDLLHOOKSTRUCT) };
    if keyboard.dwExtraInfo == SYNTHETIC_MARKER {
        return unsafe { CallNextHookEx(None, n_code, w_param, l_param) };
    }
    // Map before touching the config: ordinary keys pass through immediately.
    let Some(input) = key_input(w_param.0 as u32, keyboard.vkCode) else {
        return unsafe { CallNextHookEx(None, n_code, w_param, l_param) };
    };

    if process(input, cursor_position()) {
        LRESULT(1)
    } else {
        unsafe { CallNextHookEx(None, n_code, w_param, l_param) }
    }
}

fn run_action_worker(receiver: Receiver<WorkerCmd>) {
    let mut synthetic = SyntheticMiddle::default();
    while let Ok(cmd) = receiver.recv() {
        match cmd {
            WorkerCmd::Action(action) => {
                let ok = execute_action(action);
                events::emit(ChordEvent::ActionDone { action, ok });
            }
            other => apply_middle_cmd(&mut synthetic, other),
        }
    }
}

fn apply_middle_cmd(synthetic: &mut SyntheticMiddle, cmd: WorkerCmd) {
    match cmd {
        WorkerCmd::PhysicalDown => {
            SYNTHETIC_UP_FAILED.store(false, Ordering::Relaxed);
            synthetic.on_physical_down();
        }
        WorkerCmd::PhysicalUp => {
            SYNTHETIC_UP_FAILED.store(false, Ordering::Relaxed);
            synthetic.on_physical_up();
        }
        WorkerCmd::MiddleUp => try_send_up(synthetic),
        WorkerCmd::MiddleDown => {
            if synthetic.down() {
                let ok = send_middle_down();
                if !ok {
                    synthetic.send_failed(false);
                }
            }
        }
        WorkerCmd::ReleaseIfDown => try_send_up(synthetic),
        WorkerCmd::Action(_) => {}
    }
    mirror_app_down(synthetic);
}

fn try_send_up(synthetic: &mut SyntheticMiddle) {
    if !synthetic.up() {
        return;
    }
    if send_middle_up() {
        SYNTHETIC_UP_FAILED.store(false, Ordering::Relaxed);
    } else {
        synthetic.send_failed(true);
        SYNTHETIC_UP_FAILED.store(true, Ordering::Relaxed);
    }
}

fn mirror_app_down(synthetic: &SyntheticMiddle) {
    APP_MIDDLE_DOWN.store(synthetic.app_down(), Ordering::Relaxed);
}

fn execute_action(action: ChordAction) -> bool {
    match action {
        ChordAction::CloseTab => send_key_combo(&[VK_CONTROL, VIRTUAL_KEY(0x57)]), // Ctrl+W
        ChordAction::VolumeDown => send_single_key(VK_VOLUME_DOWN),
        ChordAction::VolumeUp => send_single_key(VK_VOLUME_UP),
        ChordAction::VolumeMute => send_single_key(VK_VOLUME_MUTE),
        ChordAction::PrevTab => send_key_combo(&[VK_CONTROL, VK_SHIFT, VK_TAB]),
        ChordAction::NextTab => send_key_combo(&[VK_CONTROL, VK_TAB]),
        ChordAction::ReopenTab => send_key_combo(&[VK_CONTROL, VK_SHIFT, VIRTUAL_KEY(0x54)]), // Ctrl+Shift+T
        ChordAction::PlayPause => send_single_key(VK_MEDIA_PLAY_PAUSE),
        ChordAction::Copy => send_key_combo(&[VK_CONTROL, VIRTUAL_KEY(0x43)]), // Ctrl+C
        ChordAction::Paste => send_key_combo(&[VK_CONTROL, VIRTUAL_KEY(0x56)]), // Ctrl+V
        ChordAction::None => true,
    }
}

fn key_event(key: VIRTUAL_KEY, up: bool, extended: bool) -> INPUT {
    let scan = unsafe { MapVirtualKeyW(key.0 as u32, MAPVK_VK_TO_VSC) } as u16;
    let mut flags = if extended {
        KEYEVENTF_EXTENDEDKEY
    } else {
        KEYBD_EVENT_FLAGS(0)
    };
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                wScan: scan,
                dwFlags: flags,
                dwExtraInfo: SYNTHETIC_MARKER,
                ..Default::default()
            },
        },
    }
}

fn send_events(inputs: &[INPUT], what: &str) -> bool {
    let inserted = unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) };
    if inserted == inputs.len() as u32 {
        return true;
    }
    let error = unsafe { GetLastError() };
    eprintln!(
        "[openmouse-chords] SendInput inserted {inserted}/{} events while sending {what} (GetLastError={})",
        inputs.len(),
        error.0
    );
    false
}

fn send_single_key(key: VIRTUAL_KEY) -> bool {
    let up = key_event(key, true, true);
    let ok = send_events(&[key_event(key, false, true), up], "media key");
    if !ok {
        // Best effort so the key cannot stay logically pressed.
        let _ = send_events(&[up], "media key release");
    }
    ok
}

fn send_key_combo(keys: &[VIRTUAL_KEY]) -> bool {
    let down: Vec<INPUT> = keys
        .iter()
        .map(|key| key_event(*key, false, false))
        .collect();
    let up: Vec<INPUT> = keys
        .iter()
        .rev()
        .map(|key| key_event(*key, true, false))
        .collect();

    let down_ok = send_events(&down, "shortcut");
    thread::sleep(Duration::from_millis(15));
    let up_ok = send_events(&up, "shortcut release");
    if !up_ok {
        // Duplicate key-ups are harmless and prevent logically stuck modifiers.
        let _ = send_events(&up, "shortcut release retry");
    }
    down_ok && up_ok
}

pub struct ChordGuard {
    thread_id: u32,
    mutex: Option<HANDLE>,
    _sender: Option<Sender<WorkerCmd>>,
}

impl ChordGuard {
    fn inert() -> Self {
        Self {
            thread_id: 0,
            mutex: None,
            _sender: None,
        }
    }
}

impl Drop for ChordGuard {
    fn drop(&mut self) {
        if self.thread_id != 0 {
            let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        }
        if let Some(handle) = self.mutex.take() {
            let _ = unsafe { CloseHandle(handle) };
        }
        // Dropping `_sender` closes the channel, ending the action worker.
    }
}

enum InstanceLock {
    Acquired(Option<HANDLE>),
    AlreadyRunning,
}

fn acquire_instance_lock() -> InstanceLock {
    // Clear the stale last error so a newly created mutex is not mistaken for
    // one that already existed.
    unsafe { SetLastError(ERROR_SUCCESS) };
    match unsafe { CreateMutexW(None, false, w!("Local\\OpenMouseChords")) } {
        Ok(handle) => {
            if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
                let _ = unsafe { CloseHandle(handle) };
                InstanceLock::AlreadyRunning
            } else {
                InstanceLock::Acquired(Some(handle))
            }
        }
        Err(error) => {
            eprintln!(
                "[openmouse-chords] could not create the single-instance mutex: {error}; continuing without it"
            );
            InstanceLock::Acquired(None)
        }
    }
}

pub fn spawn() -> ChordGuard {
    config::init_config();

    let mutex = match acquire_instance_lock() {
        InstanceLock::Acquired(mutex) => mutex,
        InstanceLock::AlreadyRunning => {
            set_status(HookStatus::AlreadyRunning);
            eprintln!(
                "[openmouse-chords] chording is handled by another OpenMouse instance; not installing hooks"
            );
            return ChordGuard::inert();
        }
    };
    crate::ring::ensure_started();

    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || run_action_worker(receiver));

    let hook_sender = sender.clone();
    let (ready_sender, ready_receiver) = mpsc::channel();
    thread::spawn(move || run_hook_thread(hook_sender, ready_sender));

    // The hook thread records its id and installs hooks before replying, so the
    // guard can never miss the thread and PostThreadMessageW always has a target.
    let thread_id = ready_receiver.recv().unwrap_or(0);
    if thread_id == 0 {
        set_status(HookStatus::Failed(
            "hook thread exited before starting".to_string(),
        ));
    }

    ChordGuard {
        thread_id,
        mutex,
        _sender: Some(sender),
    }
}

fn run_hook_thread(sender: Sender<WorkerCmd>, ready: Sender<u32>) {
    let thread_id = unsafe { GetCurrentThreadId() };
    WORKER_TX.with(|slot| {
        *slot.borrow_mut() = Some(sender);
    });
    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };

    let Some((mouse_hook, keyboard_hook)) = install_hooks(thread_id, &ready) else {
        return;
    };

    set_status(HookStatus::Active);
    eprintln!("[openmouse-chords] low-level chording hooks active.");
    let _ = ready.send(thread_id);

    run_message_loop();

    let _ = unsafe { UnhookWindowsHookEx(mouse_hook) };
    if let Some(hook) = keyboard_hook {
        let _ = unsafe { UnhookWindowsHookEx(hook) };
    }
    ENGINE.with(|cell| {
        if let Ok(mut engine) = cell.try_borrow_mut() {
            engine.reset();
        }
    });
    TRACK_MOVES.store(false, Ordering::Relaxed);
    APP_MIDDLE_DOWN.store(false, Ordering::Relaxed);
    SYNTHETIC_UP_FAILED.store(false, Ordering::Relaxed);
    LAYER_EMITTED.with(|emitted| emitted.set(false));
}

fn install_hooks(thread_id: u32, ready: &Sender<u32>) -> Option<(HHOOK, Option<HHOOK>)> {
    let mouse_hook =
        match unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook_callback), None, 0) } {
            Ok(hook) => hook,
            Err(error) => {
                eprintln!("[openmouse-chords] failed to install the mouse hook: {error}");
                set_status(HookStatus::Failed(format!("mouse hook: {error}")));
                let _ = ready.send(thread_id);
                return None;
            }
        };
    let keyboard_hook = match unsafe {
        SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook_callback), None, 0)
    } {
        Ok(hook) => Some(hook),
        Err(error) => {
            eprintln!(
                    "[openmouse-chords] failed to install the keyboard hook: {error}; side-button keys will not chord"
                );
            None
        }
    };
    Some((mouse_hook, keyboard_hook))
}

fn run_message_loop() {
    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_messages_map_to_inputs() {
        assert_eq!(
            mouse_input(WM_LBUTTONDOWN, 0),
            Some(Input::MouseDown(Button::Left))
        );
        assert_eq!(
            mouse_input(WM_LBUTTONUP, 0),
            Some(Input::MouseUp(Button::Left))
        );
        assert_eq!(
            mouse_input(WM_RBUTTONDOWN, 0),
            Some(Input::MouseDown(Button::Right))
        );
        assert_eq!(
            mouse_input(WM_RBUTTONUP, 0),
            Some(Input::MouseUp(Button::Right))
        );
        assert_eq!(
            mouse_input(WM_MBUTTONDOWN, 0),
            Some(Input::MouseDown(Button::Middle))
        );
        assert_eq!(
            mouse_input(WM_MBUTTONUP, 0),
            Some(Input::MouseUp(Button::Middle))
        );
        assert_eq!(
            mouse_input(WM_XBUTTONDOWN, 1 << 16),
            Some(Input::MouseDown(Button::X1))
        );
        assert_eq!(
            mouse_input(WM_XBUTTONUP, 1 << 16),
            Some(Input::MouseUp(Button::X1))
        );
        assert_eq!(
            mouse_input(WM_XBUTTONDOWN, 2 << 16),
            Some(Input::MouseDown(Button::X2))
        );
        assert_eq!(
            mouse_input(WM_XBUTTONUP, 2 << 16),
            Some(Input::MouseUp(Button::X2))
        );
        assert_eq!(mouse_input(WM_XBUTTONDOWN, 3 << 16), None);
        assert_eq!(mouse_input(WM_MOUSEMOVE, 0), None);
        assert_eq!(mouse_input(WM_MOUSEWHEEL, 0), None);
        assert_eq!(mouse_input(WM_MOUSEHWHEEL, 0), None);
    }

    #[test]
    fn key_messages_map_side_keys() {
        let page_down = VK_NEXT.0 as u32;
        let page_up = VK_PRIOR.0 as u32;
        let browser_back = VK_BROWSER_BACK.0 as u32;
        let browser_forward = VK_BROWSER_FORWARD.0 as u32;

        assert_eq!(
            key_input(WM_KEYDOWN, page_down),
            Some(Input::KeyDown(SideKey::Btn4))
        );
        assert_eq!(
            key_input(WM_KEYUP, page_down),
            Some(Input::KeyUp(SideKey::Btn4))
        );
        assert_eq!(
            key_input(WM_SYSKEYDOWN, browser_back),
            Some(Input::KeyDown(SideKey::Btn4))
        );
        assert_eq!(
            key_input(WM_SYSKEYUP, browser_back),
            Some(Input::KeyUp(SideKey::Btn4))
        );
        assert_eq!(
            key_input(WM_KEYDOWN, page_up),
            Some(Input::KeyDown(SideKey::Btn5))
        );
        assert_eq!(
            key_input(WM_KEYUP, page_up),
            Some(Input::KeyUp(SideKey::Btn5))
        );
        assert_eq!(
            key_input(WM_SYSKEYDOWN, browser_forward),
            Some(Input::KeyDown(SideKey::Btn5))
        );
        assert_eq!(
            key_input(WM_SYSKEYUP, browser_forward),
            Some(Input::KeyUp(SideKey::Btn5))
        );
        assert_eq!(key_input(WM_KEYDOWN, VK_CONTROL.0 as u32), None);
        assert_eq!(key_input(WM_MOUSEMOVE, page_down), None);
    }
}
