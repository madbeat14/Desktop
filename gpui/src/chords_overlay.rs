//! Chord action pop-up and native dead-zone ring.
//!
//! The hook/worker threads publish [`openmouse_chords::ChordEvent`]s; this UI
//! task turns them into a small action card. The ring itself is drawn by the
//! native `openmouse_chords::ring` thread, so it never suffers from GPUI's
//! dark transparent pop-up background.

#[cfg(windows)]
mod imp {
    use std::time::{Duration, Instant};

    use futures::channel::mpsc;
    use futures::StreamExt as _;
    use gpui_kit::component::ActiveTheme as _;
    use gpui_kit::prelude::FluentBuilder;
    use gpui_kit::*;

    use openmouse_chords::{ChordAction, ChordEvent, ChordsConfig, OverlayPos};

    const OSD_WIDTH: f32 = 168.0;
    const OSD_HEIGHT: f32 = 40.0;
    const OSD_MOVE_HEIGHT: f32 = 76.0;
    const OSD_BOTTOM_GAP: f32 = 96.0;
    const RING_DELAY: Duration = Duration::from_millis(250);
    const OSD_DURATION: Duration = Duration::from_millis(1200);

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct HudAction {
        action: ChordAction,
        count: u32,
        ok: bool,
    }

    /// Pure action-pop-up timing. Holding the wheel never shows anything; only
    /// a completed action does, for a short fixed duration after the last one.
    #[derive(Debug, Default)]
    struct HudModel {
        visible: bool,
        hide_at: Option<Instant>,
        last_action: Option<HudAction>,
        repeat_action: Option<ChordAction>,
        repeat_count: u32,
    }

    impl HudModel {
        fn new() -> Self {
            Self::default()
        }

        fn on_event(&mut self, event: ChordEvent, now: Instant) {
            match event {
                ChordEvent::LayerDown { .. } => {
                    // The counter is per hold; a visible confirmation from the
                    // previous hold may still finish its own timer.
                    self.repeat_action = None;
                    self.repeat_count = 0;
                }
                ChordEvent::ActionDone { action, ok } => {
                    if self.repeat_action == Some(action) {
                        self.repeat_count = self.repeat_count.saturating_add(1);
                    } else {
                        self.repeat_action = Some(action);
                        self.repeat_count = 1;
                    }
                    self.last_action = Some(HudAction {
                        action,
                        count: self.repeat_count,
                        ok,
                    });
                    self.visible = true;
                    self.hide_at = Some(now + OSD_DURATION);
                }
                ChordEvent::LayerUp | ChordEvent::Disarmed | ChordEvent::Recentered { .. } => {}
            }
        }

        fn tick(&mut self, now: Instant) -> bool {
            if self.hide_at.is_some_and(|deadline| now >= deadline) {
                self.visible = false;
                self.hide_at = None;
            }
            self.visible
        }

        fn next_deadline(&self) -> Option<Instant> {
            self.hide_at
        }

        fn last_action(&self) -> Option<HudAction> {
            self.last_action
        }
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    struct HudSnapshot {
        unlocked: bool,
        action: Option<(String, String, u32, bool)>,
    }

    struct HudView {
        snapshot: HudSnapshot,
    }

    impl Render for HudView {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let unlocked = self.snapshot.unlocked;
            div()
                .id("chord-osd")
                .size_full()
                .rounded(px(10.))
                .bg(cx.theme().sidebar)
                .when(unlocked, |this| {
                    this.flex()
                        .flex_col()
                        .justify_between()
                        .px_3()
                        .py_2()
                        .child(action_row(&move_sample(), cx))
                        .child(lock_button(cx))
                })
                .when(!unlocked, |this| {
                    this.flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .when_some(self.snapshot.action.as_ref(), |this, action| {
                            this.child(action_row(action, cx))
                        })
                })
                .when(unlocked, |this| {
                    this.window_control_area(WindowControlArea::Drag)
                        .on_mouse_down(MouseButton::Left, |_, window, _| {
                            window.start_window_move();
                        })
                })
        }
    }

    fn move_sample() -> (String, String, u32, bool) {
        ("−".to_string(), "Volume −".to_string(), 1, true)
    }

    fn action_row(action: &(String, String, u32, bool), cx: &Context<HudView>) -> AnyElement {
        let (glyph, label, count, ok) = action;
        let mut text = if *ok {
            label.clone()
        } else {
            format!("{label} failed")
        };
        if *count > 1 {
            text = format!("{text} ×{count}");
        }
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_none()
                    .text_lg()
                    .text_color(cx.theme().primary)
                    .child(glyph.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if *ok {
                        cx.theme().foreground
                    } else {
                        cx.theme().danger
                    })
                    .truncate()
                    .child(text),
            )
            .into_any_element()
    }

    fn lock_button(cx: &Context<HudView>) -> AnyElement {
        let primary = cx.theme().primary;
        div()
            .id("chord-osd-lock")
            .cursor_pointer()
            .px_3()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(primary)
            .bg(Hsla { a: 0.14, ..primary })
            .text_xs()
            .text_color(cx.theme().foreground)
            .child("Lock")
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| lock_position(cx))
            .into_any_element()
    }

    #[derive(Default)]
    struct HudController {
        model: HudModel,
        window: Option<AnyWindowHandle>,
        view: Option<Entity<HudView>>,
        ring_anchor: Option<(i32, i32)>,
        ring_show_at: Option<Instant>,
        ring_visible: bool,
        unlocked: bool,
    }

    impl Global for HudController {}

    enum Wake {
        Event(Option<ChordEvent>),
        Tick,
    }

    pub fn init(cx: &mut App) {
        cx.set_global(HudController::default());
        let (tx, rx) = mpsc::unbounded();
        openmouse_chords::set_event_sink(Box::new(move |event| {
            let _ = tx.unbounded_send(event);
        }));
        cx.spawn(async move |cx| event_loop(cx, rx).await).detach();
    }

    pub fn start_move_mode(cx: &mut App) {
        hide_ring(cx);
        close_hud_window(cx);
        HudController::update_global(cx, |controller, _| controller.unlocked = true);
        if ensure_window(cx) {
            refresh_view(cx);
        }
    }

    pub fn lock_position(cx: &mut App) {
        hide_ring(cx);
        let window = cx.global::<HudController>().window;
        if let Some(window) = window {
            let origin = window
                .update(cx, |_, window, _| window.bounds().origin)
                .ok()
                .map(|origin| OverlayPos {
                    x: f32::from(origin.x).round() as i32,
                    y: f32::from(origin.y).round() as i32,
                });
            if let Some(position) = origin {
                crate::chords_ui::report_config_result(openmouse_chords::update_config(|cfg| {
                    cfg.overlay_position = Some(position);
                }));
            }
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
        HudController::update_global(cx, |controller, _| {
            controller.unlocked = false;
            controller.view = None;
            controller.window = None;
            controller.model = HudModel::new();
        });
    }

    pub fn reset_position(cx: &mut App) {
        crate::chords_ui::report_config_result(openmouse_chords::update_config(|cfg| {
            cfg.overlay_position = None;
        }));
        let unlocked = cx.global::<HudController>().unlocked;
        if unlocked {
            hide_ring(cx);
            close_hud_window(cx);
            start_move_mode(cx);
        }
    }

    /// Re-applies live settings (opacity and ring style) to open windows.
    pub fn refresh_style(cx: &mut App) {
        let (window, unlocked, ring_visible) = {
            let controller = cx.global::<HudController>();
            (
                controller.window,
                controller.unlocked,
                controller.ring_visible,
            )
        };
        if let Some(window) = window {
            apply_osd_style(cx, window, unlocked);
        }
        if ring_visible {
            ensure_ring(cx);
        }
    }

    async fn event_loop(cx: &mut AsyncApp, mut rx: mpsc::UnboundedReceiver<ChordEvent>) {
        loop {
            let deadline = cx.update(|cx| next_deadline(cx));
            let wake = match deadline {
                Some(deadline) => {
                    let delay = deadline.saturating_duration_since(Instant::now());
                    let timer = cx.background_executor().timer(delay);
                    futures::pin_mut!(timer);
                    match futures::future::select(rx.next(), timer).await {
                        futures::future::Either::Left((event, _)) => Wake::Event(event),
                        futures::future::Either::Right(_) => Wake::Tick,
                    }
                }
                None => Wake::Event(rx.next().await),
            };
            let now = Instant::now();
            match wake {
                Wake::Event(Some(event)) => cx.update(|cx| handle_event(cx, event, now)),
                Wake::Event(None) => break,
                Wake::Tick => cx.update(|cx| handle_tick(cx, now)),
            }
        }
    }

    fn next_deadline(cx: &App) -> Option<Instant> {
        let controller = cx.global::<HudController>();
        if controller.unlocked {
            return None;
        }
        match (controller.ring_show_at, controller.model.next_deadline()) {
            (Some(ring), Some(osd)) => Some(ring.min(osd)),
            (ring, osd) => ring.or(osd),
        }
    }

    fn handle_event(cx: &mut App, event: ChordEvent, now: Instant) {
        let cfg = openmouse_chords::get_config();
        let unlocked = cx.global::<HudController>().unlocked;
        if unlocked {
            return;
        }
        if !cfg.enabled || !cfg.overlay_enabled {
            HudController::update_global(cx, |controller, _| {
                controller.model = HudModel::new();
            });
            hide_ring(cx);
            hide_hud(cx);
            return;
        }
        handle_ring_event(cx, event, now);
        let visible = HudController::update_global(cx, |controller, _| {
            controller.model.on_event(event, now);
            controller.model.tick(now)
        });
        if visible && ensure_window(cx) {
            refresh_view(cx);
        } else {
            hide_hud(cx);
        }
    }

    fn handle_tick(cx: &mut App, now: Instant) {
        if cx.global::<HudController>().unlocked {
            return;
        }
        let ring_due = HudController::update_global(cx, |controller, _| {
            if controller
                .ring_show_at
                .is_some_and(|deadline| now >= deadline)
            {
                controller.ring_show_at = None;
                true
            } else {
                false
            }
        });
        if ring_due {
            ensure_ring(cx);
        }
        let visible = HudController::update_global(cx, |controller, _| controller.model.tick(now));
        if visible && ensure_window(cx) {
            refresh_view(cx);
        } else {
            hide_hud(cx);
        }
    }

    fn handle_ring_event(cx: &mut App, event: ChordEvent, now: Instant) {
        match event {
            ChordEvent::LayerDown { x, y } => {
                openmouse_chords::ring_hide();
                HudController::update_global(cx, |controller, _| {
                    controller.ring_anchor = Some((x, y));
                    controller.ring_show_at = Some(now + RING_DELAY);
                    controller.ring_visible = false;
                });
            }
            ChordEvent::Recentered { x, y } => {
                HudController::update_global(cx, |controller, _| {
                    controller.ring_anchor = Some((x, y));
                    controller.ring_show_at = None;
                });
                let visible = cx.global::<HudController>().ring_visible;
                if visible {
                    openmouse_chords::ring_move(x, y);
                } else {
                    ensure_ring(cx);
                }
            }
            ChordEvent::LayerUp | ChordEvent::Disarmed => hide_ring(cx),
            ChordEvent::ActionDone { .. } => {}
        }
    }

    fn ensure_ring(cx: &mut App) {
        let cfg = openmouse_chords::get_config();
        let anchor = cx.global::<HudController>().ring_anchor;
        if !cfg.enabled || !cfg.deadzone_enabled || !cfg.deadzone_ring || !cfg.overlay_enabled {
            hide_ring(cx);
            return;
        }
        let Some((x, y)) = anchor else {
            return;
        };
        let radius = deadzone_radius(&cfg);
        let opacity = percent_to_alpha(cfg.ring_opacity.clamp(10, 100));
        let rgb = theme_rgb(cx.theme().primary);
        openmouse_chords::ring_show(x, y, radius, rgb, opacity);
        HudController::update_global(cx, |controller, _| controller.ring_visible = true);
    }

    fn hide_ring(cx: &mut App) {
        HudController::update_global(cx, |controller, _| {
            controller.ring_anchor = None;
            controller.ring_show_at = None;
            controller.ring_visible = false;
        });
        openmouse_chords::ring_hide();
    }

    fn ensure_window(cx: &mut App) -> bool {
        let (existing, unlocked) = {
            let controller = cx.global::<HudController>();
            (controller.window, controller.unlocked)
        };
        if let Some(window) = existing {
            apply_osd_style(cx, window, unlocked);
            return true;
        }

        let cfg = openmouse_chords::get_config();
        if !unlocked && !cfg.overlay_enabled {
            return false;
        }
        let Some(window) = open_osd_window(cx, &cfg, unlocked) else {
            return false;
        };
        apply_osd_style(cx, window, unlocked);
        true
    }

    fn open_osd_window(
        cx: &mut App,
        cfg: &ChordsConfig,
        unlocked: bool,
    ) -> Option<AnyWindowHandle> {
        let height = if unlocked {
            OSD_MOVE_HEIGHT
        } else {
            OSD_HEIGHT
        };
        let origin = window_origin(cx, cfg.overlay_position, height);
        let snapshot = snapshot(cx);
        let view = cx.new(|_| HudView { snapshot });
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin,
                size: size(px(OSD_WIDTH), px(height)),
            })),
            titlebar: None,
            focus: false,
            show: true,
            kind: WindowKind::PopUp,
            is_movable: true,
            is_resizable: false,
            is_minimizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        let handle = cx
            .open_window(options, {
                let view = view.clone();
                move |_, _| view.clone()
            })
            .ok()?;
        let any: AnyWindowHandle = handle.into();
        HudController::update_global(cx, |controller, _| {
            controller.window = Some(any);
            controller.view = Some(view);
        });
        Some(any)
    }

    fn refresh_view(cx: &mut App) {
        let (view, snapshot) = {
            let controller = cx.global::<HudController>();
            (controller.view.clone(), snapshot(cx))
        };
        if let Some(view) = view {
            view.update(cx, |view, cx| {
                if view.snapshot != snapshot {
                    view.snapshot = snapshot;
                    cx.notify();
                }
            });
        }
    }

    fn snapshot(cx: &App) -> HudSnapshot {
        let controller = cx.global::<HudController>();
        HudSnapshot {
            unlocked: controller.unlocked,
            action: controller.model.last_action().map(|last| {
                (
                    last.action.glyph().to_string(),
                    last.action.short_label().to_string(),
                    last.count,
                    last.ok,
                )
            }),
        }
    }

    fn hide_hud(cx: &mut App) {
        close_hud_window(cx);
    }

    fn close_hud_window(cx: &mut App) {
        let window = HudController::update_global(cx, |controller, _| {
            controller.view = None;
            controller.window.take()
        });
        if let Some(window) = window {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
    }

    fn apply_osd_style(cx: &mut App, window: AnyWindowHandle, unlocked: bool) {
        if let Some(hwnd) = hwnd_of(cx, window) {
            crate::native_window::style_osd_hwnd(hwnd);
            crate::native_window::set_overlay_style(hwnd, !unlocked, osd_alpha());
        }
    }

    fn hwnd_of(cx: &mut App, window: AnyWindowHandle) -> Option<isize> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        window
            .update(cx, |_, window, _| {
                match HasWindowHandle::window_handle(&*window).map(|handle| handle.as_raw()) {
                    Ok(RawWindowHandle::Win32(handle)) => Some(handle.hwnd.get()),
                    _ => None,
                }
            })
            .ok()
            .flatten()
    }

    fn osd_alpha() -> u8 {
        percent_to_alpha(openmouse_chords::get_config().osd_opacity.clamp(30, 100))
    }

    fn percent_to_alpha(percent: u8) -> u8 {
        ((u16::from(percent) * 255 + 50) / 100) as u8
    }

    fn theme_rgb(color: Hsla) -> (u8, u8, u8) {
        let rgba: Rgba = color.into();
        (
            (rgba.r * 255.0).round() as u8,
            (rgba.g * 255.0).round() as u8,
            (rgba.b * 255.0).round() as u8,
        )
    }

    fn deadzone_radius(cfg: &ChordsConfig) -> u32 {
        cfg.deadzone_radius.clamp(
            openmouse_chords::engine::DEADZONE_MIN_RADIUS,
            openmouse_chords::engine::DEADZONE_MAX_RADIUS,
        )
    }

    fn window_origin(cx: &App, saved: Option<OverlayPos>, height: f32) -> Point<Pixels> {
        saved
            .and_then(|position| saved_origin(cx, position))
            .unwrap_or_else(|| default_origin(cx, height))
    }

    fn saved_origin(cx: &App, position: OverlayPos) -> Option<Point<Pixels>> {
        let origin = point(px(position.x as f32), px(position.y as f32));
        let on_display = cx
            .displays()
            .iter()
            .any(|display| display.bounds().contains(&origin));
        on_display.then_some(origin)
    }

    fn default_origin(cx: &App, height: f32) -> Point<Pixels> {
        cx.primary_display()
            .map(|display| {
                let area = display.visible_bounds();
                let x = area.origin.x + (area.size.width - px(OSD_WIDTH)) * 0.5;
                let y = area.origin.y + area.size.height - px(height) - px(OSD_BOTTOM_GAP);
                point(x, y)
            })
            .unwrap_or_else(|| point(px(96.), px(96.)))
    }

    #[cfg(test)]
    mod tests {
        use std::time::{Duration, Instant};

        use openmouse_chords::{ChordAction, ChordEvent};

        use super::HudModel;

        fn model() -> HudModel {
            HudModel::new()
        }

        fn action(action: ChordAction, ok: bool) -> ChordEvent {
            ChordEvent::ActionDone { action, ok }
        }

        #[test]
        fn holding_alone_never_shows_the_osd() {
            let start = Instant::now();
            let mut hud = model();
            hud.on_event(ChordEvent::LayerDown { x: 0, y: 0 }, start);
            assert!(!hud.tick(start + Duration::from_secs(5)));
            hud.on_event(ChordEvent::LayerUp, start + Duration::from_secs(6));
            assert!(!hud.tick(start + Duration::from_secs(7)));
        }

        #[test]
        fn an_action_shows_the_osd() {
            let start = Instant::now();
            let mut hud = model();
            hud.on_event(ChordEvent::LayerDown { x: 0, y: 0 }, start);
            hud.on_event(action(ChordAction::VolumeDown, true), start);
            assert!(hud.tick(start));
            assert!(hud.last_action().is_some());
        }

        #[test]
        fn repeats_increment_the_counter() {
            let start = Instant::now();
            let mut hud = model();
            hud.on_event(ChordEvent::LayerDown { x: 0, y: 0 }, start);
            for index in 1..=3 {
                hud.on_event(
                    action(ChordAction::VolumeDown, true),
                    start + Duration::from_millis(index * 10),
                );
            }
            assert_eq!(hud.last_action().map(|last| last.count), Some(3));
        }

        #[test]
        fn a_new_hold_resets_the_counter() {
            let start = Instant::now();
            let mut hud = model();
            hud.on_event(ChordEvent::LayerDown { x: 0, y: 0 }, start);
            hud.on_event(action(ChordAction::VolumeDown, true), start);
            hud.on_event(action(ChordAction::VolumeDown, true), start);
            hud.on_event(ChordEvent::LayerUp, start + Duration::from_millis(100));
            hud.on_event(
                ChordEvent::LayerDown { x: 0, y: 0 },
                start + Duration::from_secs(1),
            );
            hud.on_event(
                action(ChordAction::VolumeDown, true),
                start + Duration::from_millis(1010),
            );
            assert_eq!(hud.last_action().map(|last| last.count), Some(1));
        }

        #[test]
        fn hides_1200ms_after_the_last_action() {
            let start = Instant::now();
            let mut hud = model();
            hud.on_event(ChordEvent::LayerDown { x: 0, y: 0 }, start);
            hud.on_event(
                action(ChordAction::CloseTab, true),
                start + Duration::from_millis(100),
            );
            hud.on_event(
                action(ChordAction::CloseTab, true),
                start + Duration::from_millis(200),
            );
            assert!(hud.tick(start + Duration::from_millis(1399)));
            assert!(!hud.tick(start + Duration::from_millis(1400)));
        }

        #[test]
        fn failed_action_is_flagged() {
            let start = Instant::now();
            let mut hud = model();
            hud.on_event(ChordEvent::LayerDown { x: 0, y: 0 }, start);
            hud.on_event(action(ChordAction::VolumeDown, false), start);
            let last = hud.last_action().expect("an action was recorded");
            assert!(!last.ok);
            assert_eq!(last.action, ChordAction::VolumeDown);
        }

        #[test]
        fn release_and_disarm_do_not_hide_a_showing_osd() {
            let start = Instant::now();
            let mut hud = model();
            hud.on_event(ChordEvent::LayerDown { x: 0, y: 0 }, start);
            hud.on_event(action(ChordAction::VolumeDown, true), start);
            hud.on_event(ChordEvent::Disarmed, start + Duration::from_millis(100));
            assert!(hud.tick(start + Duration::from_millis(200)));
            hud.on_event(ChordEvent::LayerUp, start + Duration::from_millis(300));
            assert!(hud.tick(start + Duration::from_millis(1100)));
            assert!(!hud.tick(start + Duration::from_millis(1200)));
        }

        #[test]
        fn a_new_action_restarts_the_hide_timer() {
            let start = Instant::now();
            let mut hud = model();
            hud.on_event(ChordEvent::LayerDown { x: 0, y: 0 }, start);
            hud.on_event(action(ChordAction::VolumeDown, true), start);
            hud.on_event(
                action(ChordAction::VolumeDown, true),
                start + Duration::from_millis(800),
            );
            assert!(hud.tick(start + Duration::from_millis(1999)));
            assert!(!hud.tick(start + Duration::from_millis(2000)));
        }
    }
}

#[cfg(windows)]
pub use imp::{init, lock_position, refresh_style, reset_position, start_move_mode};

#[cfg(not(windows))]
pub fn init(_cx: &mut gpui_kit::App) {}

#[cfg(not(windows))]
pub fn start_move_mode(_cx: &mut gpui_kit::App) {}

#[cfg(not(windows))]
pub fn lock_position(_cx: &mut gpui_kit::App) {}

#[cfg(not(windows))]
pub fn reset_position(_cx: &mut gpui_kit::App) {}

#[cfg(not(windows))]
pub fn refresh_style(_cx: &mut gpui_kit::App) {}
