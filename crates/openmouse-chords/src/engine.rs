use crate::config::{ChordAction, ChordSlot, ChordsConfig};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
    X1,
    X2,
}

/// Side buttons that report as keyboard keys instead of mouse buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SideKey {
    Btn4,
    Btn5,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    MouseDown(Button),
    MouseUp(Button),
    MouseMove(Point),
    Wheel,
    KeyDown(SideKey),
    KeyUp(SideKey),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Decision {
    pub suppress: bool,
    pub dismiss_autoscroll: bool,
    pub resume_autoscroll: bool,
    pub release_synthetic: bool,
    pub heal: bool,
    pub disarmed: bool,
    pub action: Option<ChordAction>,
}

/// Movement from the chord's anchor that brings autoscroll back.
const RESUME_DISTANCE_PX: u32 = 4;
/// The dead zone radius is clamped to these bounds wherever it is used.
pub const DEADZONE_MIN_RADIUS: u32 = 8;
pub const DEADZONE_MAX_RADIUS: u32 = 200;

fn deadzone_radius(cfg: &ChordsConfig) -> u32 {
    cfg.deadzone_radius
        .clamp(DEADZONE_MIN_RADIUS, DEADZONE_MAX_RADIUS)
}

/// Squared Euclidean distance, so no square root is needed and i64 avoids
/// overflow for the i32 coordinate range.
fn outside_deadzone(point: Point, center: Point, radius: u32) -> bool {
    let dx = i64::from(point.x) - i64::from(center.x);
    let dy = i64::from(point.y) - i64::from(center.y);
    let radius = i64::from(radius);
    dx * dx + dy * dy > radius * radius
}

#[derive(Debug, Clone, Copy)]
enum Source {
    Left,
    Right,
    X1,
    X2,
    KeyBtn4,
    KeyBtn5,
}

/// X1/X2 and the two key-mapped side buttons each need their own flag so one
/// button's up can never swallow or orphan another button's up.
#[derive(Debug, Default)]
struct Owned {
    left: bool,
    right: bool,
    x1: bool,
    x2: bool,
    key_btn4: bool,
    key_btn5: bool,
}

#[derive(Debug, Default)]
pub struct ChordEngine {
    middle_held: bool,
    /// The engine's logical view of what the target should have received.
    app_middle_down: bool,
    /// This hold has requested at least one dismiss/resume synthetic event.
    synthetic_used: bool,
    /// The last synthetic UP failed, so the physical UP must be allowed through.
    synthetic_up_failed: bool,
    /// A stale hold was ended; release on the next decision if synthetic events
    /// were used.
    pending_release: bool,
    /// The worker mirror said the app still believed middle was down at press.
    app_down_hint: bool,
    resume_pending: bool,
    anchor: Point,
    armed: bool,
    zone_center: Point,
    owned: Owned,
    btn4_down: bool,
    btn5_down: bool,
}

impl ChordEngine {
    pub fn new() -> Self {
        Self::default()
    }

    /// State is tracked even while chording is disabled so toggling the feature
    /// mid-hold can never leave a stuck button.
    pub fn handle(&mut self, input: Input, pos: Point, cfg: &ChordsConfig) -> Decision {
        let mut decision = Decision {
            release_synthetic: std::mem::take(&mut self.pending_release),
            ..Decision::default()
        };
        match input {
            Input::MouseDown(Button::Middle) => self.begin_hold(pos, &mut decision),
            Input::MouseUp(Button::Middle) => self.end_hold(&mut decision),
            Input::MouseMove(point) => self.handle_move(point, cfg, &mut decision),
            Input::Wheel => self.handle_wheel(cfg, &mut decision),
            Input::MouseDown(button) => {
                if let Some((source, slot)) = mouse_source(button) {
                    // Fail-safe: a fresh chord button after a lost release should
                    // clear any synthetic middle that is still logically down.
                    if !self.middle_held {
                        decision.release_synthetic = true;
                    }
                    self.fire(source, slot, pos, cfg, &mut decision);
                }
            }
            Input::MouseUp(button) => {
                if let Some((source, _)) = mouse_source(button) {
                    if self.take_owned(source) {
                        decision.suppress = true;
                    }
                }
            }
            Input::KeyDown(key) => self.handle_key_down(key, pos, cfg, &mut decision),
            Input::KeyUp(key) => {
                self.set_key_down(key, false);
                if self.take_owned(key_source(key).0) {
                    decision.suppress = true;
                }
            }
        }
        decision
    }

    fn begin_hold(&mut self, pos: Point, decision: &mut Decision) {
        let heal = std::mem::take(&mut self.app_down_hint);
        self.middle_held = true;
        // The worker re-presses after a heal, so the engine must end the press
        // believing the app is down either way.
        self.app_middle_down = true;
        self.synthetic_used = heal;
        self.synthetic_up_failed = false;
        self.pending_release = false;
        self.resume_pending = false;
        self.armed = true;
        self.zone_center = pos;
        if heal {
            decision.suppress = true;
            decision.heal = true;
        }
    }

    fn end_hold(&mut self, decision: &mut Decision) {
        self.middle_held = false;
        self.resume_pending = false;
        self.armed = false;
        if self.synthetic_used {
            // A synthetic event touched this hold. A failed synthetic UP means
            // the physical UP is the only thing that can still release an
            // elevated target, so let it through.
            decision.suppress = !self.synthetic_up_failed;
            decision.release_synthetic = true;
        }
        self.app_middle_down = false;
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn middle_held(&self) -> bool {
        self.middle_held
    }

    pub fn synthetic_used(&self) -> bool {
        self.synthetic_used
    }

    /// The hook feeds the shared failed-UP flag here before a physical middle UP.
    pub fn set_synthetic_up_failed(&mut self, failed: bool) {
        self.synthetic_up_failed = failed;
    }

    /// The hook feeds the worker mirror here before a physical middle DOWN.
    pub fn set_app_down_hint(&mut self, app_down: bool) {
        self.app_down_hint = app_down;
    }

    /// Drops a hold whose physical UP was lost (UAC, Ctrl+Alt+Del, focus loss).
    /// The next decision releases the synthetic middle if this hold used one.
    pub fn end_stale_hold(&mut self) {
        self.middle_held = false;
        self.armed = false;
        self.resume_pending = false;
        self.app_middle_down = false;
        if self.synthetic_used {
            self.pending_release = true;
        }
    }

    pub fn resume_pending(&self) -> bool {
        self.resume_pending
    }

    /// Movement events matter while autoscroll is waiting to resume or while
    /// leaving the dead zone would disarm the chord layer.
    pub fn tracking_moves(&self) -> bool {
        self.resume_pending || (self.middle_held && self.armed)
    }

    fn handle_move(&mut self, point: Point, cfg: &ChordsConfig, decision: &mut Decision) {
        if self.middle_held
            && self.armed
            && cfg.deadzone_enabled
            && outside_deadzone(point, self.zone_center, deadzone_radius(cfg))
        {
            self.armed = false;
            decision.disarmed = true;
        }
        // Resume is independent of arming: moving with autoscroll dismissed
        // brings it back even after the dead zone was left.
        if !self.resume_pending || !self.middle_held {
            return;
        }
        let distance = point
            .x
            .abs_diff(self.anchor.x)
            .max(point.y.abs_diff(self.anchor.y));
        if distance >= RESUME_DISTANCE_PX {
            self.resume_pending = false;
            self.app_middle_down = true;
            self.synthetic_used = true;
            decision.resume_autoscroll = true;
        }
    }

    fn handle_wheel(&mut self, cfg: &ChordsConfig, decision: &mut Decision) {
        // With the dead zone off the layer stays armed for the whole hold, so a
        // wheel roll must not hide the action pop-up on the user.
        if cfg.deadzone_enabled && self.middle_held && self.armed {
            self.armed = false;
            decision.disarmed = true;
        }
    }

    fn handle_key_down(
        &mut self,
        key: SideKey,
        pos: Point,
        cfg: &ChordsConfig,
        decision: &mut Decision,
    ) {
        let (source, slot) = key_source(key);
        if self.key_is_down(key) {
            // Auto-repeat: an owned source keeps swallowing repeats (and never
            // re-fires), an unowned one belongs to the keyboard and passes.
            if *self.owned(source) {
                decision.suppress = true;
            }
            return;
        }
        self.set_key_down(key, true);
        self.fire(source, slot, pos, cfg, decision);
    }

    fn fire(
        &mut self,
        source: Source,
        slot: ChordSlot,
        pos: Point,
        cfg: &ChordsConfig,
        decision: &mut Decision,
    ) {
        let action = cfg.action_for(slot);
        if cfg.enabled
            && self.middle_held
            && (self.armed || !cfg.deadzone_enabled)
            && action != ChordAction::None
        {
            *self.owned_mut(source) = true;
            decision.action = Some(action);
            decision.suppress = true;
            decision.dismiss_autoscroll = self.app_middle_down;
            if self.app_middle_down {
                self.synthetic_used = true;
            }
            self.app_middle_down = false;
            self.zone_center = pos;
            if cfg.resume_autoscroll {
                self.resume_pending = true;
                self.anchor = pos;
            } else {
                self.resume_pending = false;
            }
        } else {
            *self.owned_mut(source) = false;
        }
    }

    fn owned(&self, source: Source) -> &bool {
        match source {
            Source::Left => &self.owned.left,
            Source::Right => &self.owned.right,
            Source::X1 => &self.owned.x1,
            Source::X2 => &self.owned.x2,
            Source::KeyBtn4 => &self.owned.key_btn4,
            Source::KeyBtn5 => &self.owned.key_btn5,
        }
    }

    fn owned_mut(&mut self, source: Source) -> &mut bool {
        match source {
            Source::Left => &mut self.owned.left,
            Source::Right => &mut self.owned.right,
            Source::X1 => &mut self.owned.x1,
            Source::X2 => &mut self.owned.x2,
            Source::KeyBtn4 => &mut self.owned.key_btn4,
            Source::KeyBtn5 => &mut self.owned.key_btn5,
        }
    }

    fn take_owned(&mut self, source: Source) -> bool {
        let owned = self.owned_mut(source);
        let was_owned = *owned;
        *owned = false;
        was_owned
    }

    fn key_is_down(&self, key: SideKey) -> bool {
        match key {
            SideKey::Btn4 => self.btn4_down,
            SideKey::Btn5 => self.btn5_down,
        }
    }

    fn set_key_down(&mut self, key: SideKey, down: bool) {
        match key {
            SideKey::Btn4 => self.btn4_down = down,
            SideKey::Btn5 => self.btn5_down = down,
        }
    }
}

fn mouse_source(button: Button) -> Option<(Source, ChordSlot)> {
    match button {
        Button::Left => Some((Source::Left, ChordSlot::Left)),
        Button::Right => Some((Source::Right, ChordSlot::Right)),
        Button::X1 => Some((Source::X1, ChordSlot::Btn4)),
        Button::X2 => Some((Source::X2, ChordSlot::Btn5)),
        Button::Middle => None,
    }
}

fn key_source(key: SideKey) -> (Source, ChordSlot) {
    match key {
        SideKey::Btn4 => (Source::KeyBtn4, ChordSlot::Btn4),
        SideKey::Btn5 => (Source::KeyBtn5, ChordSlot::Btn5),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;
    use crate::synthetic::SyntheticMiddle;

    fn config() -> ChordsConfig {
        ChordsConfig::default()
    }

    fn step(engine: &mut ChordEngine, input: Input, cfg: &ChordsConfig) -> Decision {
        engine.handle(input, Point::default(), cfg)
    }

    fn releases_synthetic() -> Decision {
        Decision {
            release_synthetic: true,
            ..Decision::default()
        }
    }

    fn expected_after_release(button: Button) -> Decision {
        if button == Button::Middle {
            Decision::default()
        } else {
            releases_synthetic()
        }
    }

    #[test]
    fn quick_middle_tap_passes_through() {
        let mut engine = ChordEngine::new();
        let cfg = config();

        let down = step(&mut engine, Input::MouseDown(Button::Middle), &cfg);
        assert_eq!(down, Decision::default());
        assert!(engine.middle_held());

        let up = step(&mut engine, Input::MouseUp(Button::Middle), &cfg);
        assert_eq!(up, Decision::default());
        assert!(!engine.middle_held());
    }

    #[test]
    fn hold_middle_right_fires_close_tab_and_suppresses_up() {
        let mut engine = ChordEngine::new();
        let cfg = config();

        step(&mut engine, Input::MouseDown(Button::Middle), &cfg);
        let down = step(&mut engine, Input::MouseDown(Button::Right), &cfg);
        assert!(down.suppress);
        assert!(down.dismiss_autoscroll);
        assert_eq!(down.action, Some(ChordAction::CloseTab));

        assert!(step(&mut engine, Input::MouseUp(Button::Right), &cfg).suppress);
        assert!(step(&mut engine, Input::MouseUp(Button::Middle), &cfg).suppress);
    }

    #[test]
    fn five_x1_taps_in_one_hold_each_fire() {
        let mut engine = ChordEngine::new();
        let cfg = config();

        step(&mut engine, Input::MouseDown(Button::Middle), &cfg);
        for tap in 0..5 {
            let down = step(&mut engine, Input::MouseDown(Button::X1), &cfg);
            assert!(down.suppress);
            assert_eq!(down.action, Some(ChordAction::VolumeDown));
            assert_eq!(down.dismiss_autoscroll, tap == 0);
            assert!(!down.resume_autoscroll);
            assert!(engine.resume_pending());
            assert!(step(&mut engine, Input::MouseUp(Button::X1), &cfg).suppress);
        }
        // No movement happened, so no synthetic middle-down is ever requested.
        assert!(step(&mut engine, Input::MouseUp(Button::Middle), &cfg).suppress);
    }

    #[test]
    fn five_key_btn4_taps_in_one_hold_each_fire() {
        let mut engine = ChordEngine::new();
        let cfg = config();

        step(&mut engine, Input::MouseDown(Button::Middle), &cfg);
        for tap in 0..5 {
            let down = step(&mut engine, Input::KeyDown(SideKey::Btn4), &cfg);
            assert!(down.suppress);
            assert_eq!(down.action, Some(ChordAction::VolumeDown));
            assert_eq!(down.dismiss_autoscroll, tap == 0);
            assert!(step(&mut engine, Input::KeyUp(SideKey::Btn4), &cfg).suppress);
        }
        assert!(step(&mut engine, Input::MouseUp(Button::Middle), &cfg).suppress);
    }

    #[test]
    fn held_btn5_key_autorepeat_fires_once() {
        let mut engine = ChordEngine::new();
        let cfg = config();

        step(&mut engine, Input::MouseDown(Button::Middle), &cfg);
        let down = step(&mut engine, Input::KeyDown(SideKey::Btn5), &cfg);
        assert!(down.suppress);
        assert!(down.dismiss_autoscroll);
        assert_eq!(down.action, Some(ChordAction::VolumeUp));

        for _ in 0..3 {
            let repeat = step(&mut engine, Input::KeyDown(SideKey::Btn5), &cfg);
            assert!(repeat.suppress);
            assert!(!repeat.dismiss_autoscroll);
            assert_eq!(repeat.action, None);
        }

        let up = step(&mut engine, Input::KeyUp(SideKey::Btn5), &cfg);
        assert!(up.suppress);
        assert_eq!(up.action, None);
    }

    #[test]
    fn middle_released_while_key_btn4_held_keeps_suppressing() {
        let mut engine = ChordEngine::new();
        let cfg = config();

        step(&mut engine, Input::MouseDown(Button::Middle), &cfg);
        let down = step(&mut engine, Input::KeyDown(SideKey::Btn4), &cfg);
        assert_eq!(down.action, Some(ChordAction::VolumeDown));

        assert!(step(&mut engine, Input::MouseUp(Button::Middle), &cfg).suppress);

        for _ in 0..2 {
            let repeat = step(&mut engine, Input::KeyDown(SideKey::Btn4), &cfg);
            assert!(repeat.suppress);
            assert_eq!(repeat.action, None);
        }
        assert!(step(&mut engine, Input::KeyUp(SideKey::Btn4), &cfg).suppress);

        let next_down = step(&mut engine, Input::KeyDown(SideKey::Btn4), &cfg);
        assert_eq!(next_down, Decision::default());
        assert_eq!(
            step(&mut engine, Input::KeyUp(SideKey::Btn4), &cfg),
            Decision::default()
        );
    }

    #[test]
    fn release_middle_before_right_keeps_right_up_suppressed() {
        let mut engine = ChordEngine::new();
        let cfg = config();

        step(&mut engine, Input::MouseDown(Button::Middle), &cfg);
        assert!(step(&mut engine, Input::MouseDown(Button::Right), &cfg).suppress);
        assert!(step(&mut engine, Input::MouseUp(Button::Middle), &cfg).suppress);
        assert!(step(&mut engine, Input::MouseUp(Button::Right), &cfg).suppress);

        assert_eq!(
            step(&mut engine, Input::MouseDown(Button::Right), &cfg),
            releases_synthetic()
        );
        assert_eq!(
            step(&mut engine, Input::MouseUp(Button::Right), &cfg),
            Decision::default()
        );
    }

    #[test]
    fn after_release_every_button_passes_normally() {
        let mut engine = ChordEngine::new();
        let cfg = config();

        step(&mut engine, Input::MouseDown(Button::Middle), &cfg);
        step(&mut engine, Input::MouseDown(Button::Right), &cfg);
        step(&mut engine, Input::MouseUp(Button::Right), &cfg);
        step(&mut engine, Input::MouseDown(Button::X1), &cfg);
        step(&mut engine, Input::MouseUp(Button::X1), &cfg);
        step(&mut engine, Input::MouseDown(Button::X2), &cfg);
        step(&mut engine, Input::MouseUp(Button::X2), &cfg);
        step(&mut engine, Input::KeyDown(SideKey::Btn4), &cfg);
        step(&mut engine, Input::KeyUp(SideKey::Btn4), &cfg);
        step(&mut engine, Input::KeyDown(SideKey::Btn5), &cfg);
        step(&mut engine, Input::KeyUp(SideKey::Btn5), &cfg);
        assert!(step(&mut engine, Input::MouseUp(Button::Middle), &cfg).suppress);

        for button in [
            Button::Left,
            Button::Right,
            Button::X1,
            Button::X2,
            Button::Middle,
        ] {
            assert_eq!(
                step(&mut engine, Input::MouseDown(button), &cfg),
                expected_after_release(button),
                "{button:?} down should pass"
            );
            assert_eq!(
                step(&mut engine, Input::MouseUp(button), &cfg),
                Decision::default(),
                "{button:?} up should pass"
            );
        }
        for key in [SideKey::Btn4, SideKey::Btn5] {
            assert_eq!(
                step(&mut engine, Input::KeyDown(key), &cfg),
                Decision::default(),
                "{key:?} down should pass"
            );
            assert_eq!(
                step(&mut engine, Input::KeyUp(key), &cfg),
                Decision::default(),
                "{key:?} up should pass"
            );
        }
    }

    #[test]
    fn slot_mapped_to_none_passes_through() {
        let mut engine = ChordEngine::new();
        let mut cfg = config();
        cfg.middle_right = ChordAction::None;

        step(&mut engine, Input::MouseDown(Button::Middle), &cfg);
        assert_eq!(
            step(&mut engine, Input::MouseDown(Button::Right), &cfg),
            Decision::default()
        );
        assert_eq!(
            step(&mut engine, Input::MouseUp(Button::Right), &cfg),
            Decision::default()
        );
        assert_eq!(
            step(&mut engine, Input::MouseUp(Button::Middle), &cfg),
            Decision::default()
        );
    }

    #[test]
    fn left_chord_disabled_passes_while_middle_held() {
        let mut engine = ChordEngine::new();
        let cfg = config();

        step(&mut engine, Input::MouseDown(Button::Middle), &cfg);
        assert_eq!(
            step(&mut engine, Input::MouseDown(Button::Left), &cfg),
            Decision::default()
        );
        assert_eq!(
            step(&mut engine, Input::MouseUp(Button::Left), &cfg),
            Decision::default()
        );
        assert_eq!(
            step(&mut engine, Input::MouseUp(Button::Middle), &cfg),
            Decision::default()
        );
    }

    #[test]
    fn left_chord_enabled_fires_and_is_suppressed() {
        let mut engine = ChordEngine::new();
        let mut cfg = config();
        cfg.middle_left = ChordAction::Copy;

        step(&mut engine, Input::MouseDown(Button::Middle), &cfg);
        let down = step(&mut engine, Input::MouseDown(Button::Left), &cfg);
        assert!(down.suppress);
        assert!(down.dismiss_autoscroll);
        assert_eq!(down.action, Some(ChordAction::Copy));
        assert!(step(&mut engine, Input::MouseUp(Button::Left), &cfg).suppress);
        assert!(step(&mut engine, Input::MouseUp(Button::Middle), &cfg).suppress);
    }

    #[test]
    fn disabled_config_has_no_effect_but_tracks_middle() {
        let mut engine = ChordEngine::new();
        let mut cfg = config();
        cfg.enabled = false;

        assert_eq!(
            step(&mut engine, Input::MouseDown(Button::Middle), &cfg),
            Decision::default()
        );
        assert!(engine.middle_held());

        for button in [Button::Left, Button::Right, Button::X1, Button::X2] {
            assert_eq!(
                step(&mut engine, Input::MouseDown(button), &cfg),
                Decision::default()
            );
            assert_eq!(
                step(&mut engine, Input::MouseUp(button), &cfg),
                Decision::default()
            );
        }
        assert_eq!(
            step(&mut engine, Input::KeyDown(SideKey::Btn4), &cfg),
            Decision::default()
        );
        assert_eq!(
            step(&mut engine, Input::KeyUp(SideKey::Btn4), &cfg),
            Decision::default()
        );

        assert_eq!(
            step(&mut engine, Input::MouseUp(Button::Middle), &cfg),
            Decision::default()
        );
        assert!(!engine.middle_held());
    }

    #[test]
    fn disable_mid_hold_then_middle_up_re_enable_has_no_stuck_state() {
        let mut engine = ChordEngine::new();
        let mut cfg = config();

        step(&mut engine, Input::MouseDown(Button::Middle), &cfg);
        cfg.enabled = false;
        assert_eq!(
            step(&mut engine, Input::MouseUp(Button::Middle), &cfg),
            Decision::default()
        );
        cfg.enabled = true;

        assert_eq!(
            step(&mut engine, Input::MouseDown(Button::Right), &cfg),
            releases_synthetic()
        );
        assert_eq!(
            step(&mut engine, Input::MouseUp(Button::Right), &cfg),
            Decision::default()
        );
    }

    #[test]
    fn disable_after_autoscroll_dismissed_still_suppresses_middle_up() {
        let mut engine = ChordEngine::new();
        let mut cfg = config();

        step(&mut engine, Input::MouseDown(Button::Middle), &cfg);
        assert!(step(&mut engine, Input::MouseDown(Button::Right), &cfg).suppress);
        cfg.enabled = false;

        assert!(step(&mut engine, Input::MouseUp(Button::Middle), &cfg).suppress);
        assert!(!engine.middle_held());

        cfg.enabled = true;
        assert_eq!(
            step(&mut engine, Input::MouseDown(Button::Right), &cfg),
            releases_synthetic()
        );
        assert_eq!(
            step(&mut engine, Input::MouseUp(Button::Right), &cfg),
            Decision::default()
        );
    }

    #[test]
    fn x1_and_x2_ownership_is_independent() {
        let mut engine = ChordEngine::new();
        let cfg = config();

        step(&mut engine, Input::MouseDown(Button::Middle), &cfg);

        let x1 = step(&mut engine, Input::MouseDown(Button::X1), &cfg);
        assert!(x1.suppress);
        assert!(x1.dismiss_autoscroll);
        assert_eq!(x1.action, Some(ChordAction::VolumeDown));

        let x2 = step(&mut engine, Input::MouseDown(Button::X2), &cfg);
        assert!(x2.suppress);
        assert!(!x2.dismiss_autoscroll);
        assert_eq!(x2.action, Some(ChordAction::VolumeUp));

        assert!(step(&mut engine, Input::MouseUp(Button::X1), &cfg).suppress);
        assert!(step(&mut engine, Input::MouseUp(Button::X2), &cfg).suppress);
        assert!(step(&mut engine, Input::MouseUp(Button::Middle), &cfg).suppress);
    }

    #[test]
    fn lost_middle_up_recovers() {
        let mut engine = ChordEngine::new();
        let cfg = config();

        step(&mut engine, Input::MouseDown(Button::Middle), &cfg);
        step(&mut engine, Input::MouseDown(Button::Middle), &cfg);
        assert_eq!(
            step(&mut engine, Input::MouseUp(Button::Middle), &cfg),
            Decision::default()
        );
        assert!(!engine.middle_held());

        assert_eq!(
            step(&mut engine, Input::MouseDown(Button::Right), &cfg),
            releases_synthetic()
        );
        assert_eq!(
            step(&mut engine, Input::MouseUp(Button::Right), &cfg),
            Decision::default()
        );
    }

    #[test]
    fn key_held_before_middle_passes_through() {
        let mut engine = ChordEngine::new();
        let cfg = config();

        assert_eq!(
            step(&mut engine, Input::KeyDown(SideKey::Btn4), &cfg),
            Decision::default()
        );
        step(&mut engine, Input::MouseDown(Button::Middle), &cfg);
        assert_eq!(
            step(&mut engine, Input::KeyDown(SideKey::Btn4), &cfg),
            Decision::default()
        );
        assert_eq!(
            step(&mut engine, Input::KeyUp(SideKey::Btn4), &cfg),
            Decision::default()
        );
        assert_eq!(
            step(&mut engine, Input::MouseUp(Button::Middle), &cfg),
            Decision::default()
        );
    }

    #[test]
    fn reset_clears_everything() {
        let mut engine = ChordEngine::new();
        let cfg = config();

        step(&mut engine, Input::MouseDown(Button::Middle), &cfg);
        step(&mut engine, Input::MouseDown(Button::Right), &cfg);
        step(&mut engine, Input::KeyDown(SideKey::Btn4), &cfg);
        engine.reset();

        assert!(!engine.middle_held());
        assert_eq!(
            step(&mut engine, Input::MouseUp(Button::Right), &cfg),
            Decision::default()
        );
        assert_eq!(
            step(&mut engine, Input::KeyUp(SideKey::Btn4), &cfg),
            Decision::default()
        );
        assert_eq!(
            step(&mut engine, Input::MouseDown(Button::Right), &cfg),
            releases_synthetic()
        );
    }

    #[test]
    fn chord_then_move_at_least_four_pixels_resumes_once() {
        let mut engine = ChordEngine::new();
        let cfg = config();
        let anchor = Point { x: 100, y: 100 };

        engine.handle(Input::MouseDown(Button::Middle), anchor, &cfg);
        let chord = engine.handle(Input::MouseDown(Button::Right), anchor, &cfg);
        assert!(chord.dismiss_autoscroll);
        assert!(engine.resume_pending());

        let edge = Point { x: 104, y: 96 };
        let resume = engine.handle(Input::MouseMove(edge), edge, &cfg);
        assert!(resume.resume_autoscroll);
        assert!(!resume.suppress);
        assert!(!engine.resume_pending());

        let further = Point { x: 130, y: 140 };
        assert!(
            !engine
                .handle(Input::MouseMove(further), further, &cfg)
                .resume_autoscroll
        );
    }

    #[test]
    fn chord_then_three_pixel_move_does_not_resume() {
        let mut engine = ChordEngine::new();
        let cfg = config();
        let anchor = Point { x: 100, y: 100 };

        engine.handle(Input::MouseDown(Button::Middle), anchor, &cfg);
        engine.handle(Input::MouseDown(Button::Right), anchor, &cfg);

        let close = Point { x: 103, y: 97 };
        let decision = engine.handle(Input::MouseMove(close), close, &cfg);
        assert!(!decision.resume_autoscroll);
        assert!(engine.resume_pending());
    }

    #[test]
    fn every_chord_after_a_resume_dismisses_and_resumes_again() {
        let mut engine = ChordEngine::new();
        let cfg = config();
        let anchor = Point { x: 100, y: 100 };

        engine.handle(Input::MouseDown(Button::Middle), anchor, &cfg);
        let first = engine.handle(Input::MouseDown(Button::Right), anchor, &cfg);
        assert!(first.dismiss_autoscroll);

        let resume_at = Point { x: 104, y: 100 };
        assert!(
            engine
                .handle(Input::MouseMove(resume_at), resume_at, &cfg)
                .resume_autoscroll
        );

        engine.handle(Input::MouseUp(Button::Right), resume_at, &cfg);
        let second = engine.handle(Input::MouseDown(Button::Right), resume_at, &cfg);
        assert!(second.dismiss_autoscroll);
        assert!(engine.resume_pending());

        let second_resume = Point { x: 104, y: 104 };
        assert!(
            engine
                .handle(Input::MouseMove(second_resume), second_resume, &cfg)
                .resume_autoscroll
        );
    }

    #[test]
    fn middle_up_after_a_resume_releases_synthetic() {
        let mut engine = ChordEngine::new();
        let cfg = config();
        let anchor = Point { x: 100, y: 100 };

        engine.handle(Input::MouseDown(Button::Middle), anchor, &cfg);
        engine.handle(Input::MouseDown(Button::Right), anchor, &cfg);
        let moved = Point { x: 110, y: 100 };
        engine.handle(Input::MouseMove(moved), moved, &cfg);

        let up = engine.handle(Input::MouseUp(Button::Middle), moved, &cfg);
        assert!(up.suppress);
        assert!(up.release_synthetic);
        assert!(!engine.middle_held());
    }

    #[test]
    fn middle_up_without_movement_is_suppressed_and_never_resumes() {
        let mut engine = ChordEngine::new();
        let cfg = config();
        let anchor = Point { x: 100, y: 100 };

        engine.handle(Input::MouseDown(Button::Middle), anchor, &cfg);
        engine.handle(Input::MouseDown(Button::Right), anchor, &cfg);

        assert!(
            engine
                .handle(Input::MouseUp(Button::Middle), anchor, &cfg)
                .suppress
        );
        assert!(!engine.resume_pending());

        let far = Point { x: 500, y: 500 };
        assert!(
            !engine
                .handle(Input::MouseMove(far), far, &cfg)
                .resume_autoscroll
        );
    }

    #[test]
    fn resume_disabled_in_config_never_resumes() {
        let mut engine = ChordEngine::new();
        let mut cfg = config();
        cfg.resume_autoscroll = false;
        let anchor = Point { x: 100, y: 100 };

        engine.handle(Input::MouseDown(Button::Middle), anchor, &cfg);
        let first = engine.handle(Input::MouseDown(Button::Right), anchor, &cfg);
        assert!(first.dismiss_autoscroll);
        assert!(!engine.resume_pending());
        engine.handle(Input::MouseUp(Button::Right), anchor, &cfg);

        let second = engine.handle(Input::MouseDown(Button::Right), anchor, &cfg);
        assert!(!second.dismiss_autoscroll);

        let far = Point { x: 300, y: 300 };
        assert!(
            !engine
                .handle(Input::MouseMove(far), far, &cfg)
                .resume_autoscroll
        );
        assert!(
            engine
                .handle(Input::MouseUp(Button::Middle), far, &cfg)
                .suppress
        );
    }

    #[test]
    fn jitter_inside_deadzone_still_fires_chords() {
        let mut engine = ChordEngine::new();
        let cfg = config();
        let press = Point { x: 200, y: 200 };

        engine.handle(Input::MouseDown(Button::Middle), press, &cfg);
        for jitter in [
            Point { x: 210, y: 205 },
            Point { x: 195, y: 215 },
            Point { x: 222, y: 190 },
        ] {
            let decision = engine.handle(Input::MouseMove(jitter), jitter, &cfg);
            assert!(!decision.disarmed);
            assert!(engine.tracking_moves());
        }

        let chord = engine.handle(Input::MouseDown(Button::Right), press, &cfg);
        assert!(chord.action.is_some());
        assert!(chord.suppress);
    }

    #[test]
    fn moving_outside_the_deadzone_passes_the_chord_button_through() {
        let mut engine = ChordEngine::new();
        let cfg = config();
        let press = Point { x: 100, y: 100 };

        engine.handle(Input::MouseDown(Button::Middle), press, &cfg);
        let far = Point { x: 141, y: 100 };
        let disarm = engine.handle(Input::MouseMove(far), far, &cfg);
        assert!(disarm.disarmed);
        assert!(!disarm.suppress);
        assert!(!engine.tracking_moves());

        let down = engine.handle(Input::MouseDown(Button::Right), far, &cfg);
        assert_eq!(down, Decision::default());
        assert_eq!(
            engine.handle(Input::MouseUp(Button::Right), far, &cfg),
            Decision::default()
        );
    }

    #[test]
    fn wheel_roll_disarms_and_the_next_chord_passes() {
        let mut engine = ChordEngine::new();
        let cfg = config();
        let press = Point { x: 100, y: 100 };

        engine.handle(Input::MouseDown(Button::Middle), press, &cfg);
        let wheel = engine.handle(Input::Wheel, press, &cfg);
        assert!(wheel.disarmed);
        assert!(!wheel.suppress);
        assert_eq!(wheel.action, None);
        assert!(!engine.tracking_moves());

        assert_eq!(
            engine.handle(Input::MouseDown(Button::Right), press, &cfg),
            Decision::default()
        );
        assert_eq!(
            engine.handle(Input::MouseUp(Button::Right), press, &cfg),
            Decision::default()
        );
    }

    #[test]
    fn a_chord_recenters_the_deadzone() {
        let mut engine = ChordEngine::new();
        let cfg = config();
        let press = Point { x: 100, y: 100 };

        engine.handle(Input::MouseDown(Button::Middle), press, &cfg);
        let drift = Point { x: 130, y: 100 };
        assert!(!engine.handle(Input::MouseMove(drift), drift, &cfg).disarmed);
        assert!(engine
            .handle(Input::MouseDown(Button::Right), drift, &cfg)
            .action
            .is_some());
        engine.handle(Input::MouseUp(Button::Right), drift, &cfg);

        // 30 px from the chord point, 60 px from the press point.
        let still_inside = Point { x: 160, y: 100 };
        let decision = engine.handle(Input::MouseMove(still_inside), still_inside, &cfg);
        assert!(!decision.disarmed);

        let second = engine.handle(Input::MouseDown(Button::Right), still_inside, &cfg);
        assert_eq!(second.action, Some(ChordAction::CloseTab));
        assert!(second.suppress);
    }

    #[test]
    fn leaving_the_recentered_deadzone_disarms() {
        let mut engine = ChordEngine::new();
        let cfg = config();
        let press = Point { x: 100, y: 100 };

        engine.handle(Input::MouseDown(Button::Middle), press, &cfg);
        let chord_at = Point { x: 130, y: 100 };
        engine.handle(Input::MouseMove(chord_at), chord_at, &cfg);
        engine.handle(Input::MouseDown(Button::Right), chord_at, &cfg);
        engine.handle(Input::MouseUp(Button::Right), chord_at, &cfg);

        let outside = Point { x: 171, y: 100 };
        assert!(
            engine
                .handle(Input::MouseMove(outside), outside, &cfg)
                .disarmed
        );
        assert_eq!(
            engine.handle(Input::MouseDown(Button::Right), outside, &cfg),
            Decision::default()
        );
    }

    #[test]
    fn disarm_keeps_an_owned_button_release_suppressed() {
        let mut engine = ChordEngine::new();
        let cfg = config();
        let press = Point { x: 100, y: 100 };

        engine.handle(Input::MouseDown(Button::Middle), press, &cfg);
        let chord = engine.handle(Input::MouseDown(Button::X1), press, &cfg);
        assert_eq!(chord.action, Some(ChordAction::VolumeDown));

        let far = Point { x: 100, y: 200 };
        assert!(engine.handle(Input::MouseMove(far), far, &cfg).disarmed);
        assert!(
            engine
                .handle(Input::MouseUp(Button::X1), far, &cfg)
                .suppress
        );
        // The release released ownership; a fresh press passes normally.
        assert_eq!(
            engine.handle(Input::MouseDown(Button::X1), far, &cfg),
            Decision::default()
        );
    }

    #[test]
    fn deadzone_disabled_allows_chords_after_far_movement() {
        let mut engine = ChordEngine::new();
        let mut cfg = config();
        cfg.deadzone_enabled = false;
        let press = Point { x: 100, y: 100 };

        engine.handle(Input::MouseDown(Button::Middle), press, &cfg);
        let far = Point { x: 900, y: 900 };
        let move_decision = engine.handle(Input::MouseMove(far), far, &cfg);
        assert!(!move_decision.disarmed);

        let chord = engine.handle(Input::MouseDown(Button::Right), far, &cfg);
        assert_eq!(chord.action, Some(ChordAction::CloseTab));
        assert!(chord.suppress);
    }

    #[test]
    fn the_next_middle_press_rearms_after_a_disarm() {
        let mut engine = ChordEngine::new();
        let cfg = config();
        let first_press = Point { x: 100, y: 100 };
        let far = Point { x: 200, y: 100 };

        engine.handle(Input::MouseDown(Button::Middle), first_press, &cfg);
        assert!(engine.handle(Input::MouseMove(far), far, &cfg).disarmed);
        assert!(
            !engine
                .handle(Input::MouseUp(Button::Middle), far, &cfg)
                .suppress
        );
        assert!(!engine.middle_held());

        let second_press = Point { x: 300, y: 300 };
        engine.handle(Input::MouseDown(Button::Middle), second_press, &cfg);
        let chord = engine.handle(Input::MouseDown(Button::Right), second_press, &cfg);
        assert_eq!(chord.action, Some(ChordAction::CloseTab));
        assert!(chord.suppress);
    }

    #[test]
    fn disarmed_is_reported_exactly_once() {
        let mut engine = ChordEngine::new();
        let cfg = config();
        let press = Point { x: 100, y: 100 };

        engine.handle(Input::MouseDown(Button::Middle), press, &cfg);
        assert!(engine.handle(Input::Wheel, press, &cfg).disarmed);
        assert!(!engine.handle(Input::Wheel, press, &cfg).disarmed);

        let far = Point { x: 300, y: 100 };
        assert!(!engine.handle(Input::MouseMove(far), far, &cfg).disarmed);
    }

    #[test]
    fn second_chord_before_the_resume_drain_still_releases() {
        let mut engine = ChordEngine::new();
        let cfg = config();
        let press = Point { x: 100, y: 100 };

        engine.handle(Input::MouseDown(Button::Middle), press, &cfg);
        let first = engine.handle(Input::MouseDown(Button::Right), press, &cfg);
        assert!(first.dismiss_autoscroll);
        engine.handle(Input::MouseUp(Button::Right), press, &cfg);

        let moved = Point { x: 110, y: 100 };
        let resume = engine.handle(Input::MouseMove(moved), moved, &cfg);
        assert!(resume.resume_autoscroll);

        let second = engine.handle(Input::MouseDown(Button::Right), moved, &cfg);
        assert!(second.action.is_some());
        assert!(second.dismiss_autoscroll);
        engine.handle(Input::MouseUp(Button::Right), moved, &cfg);

        let up = engine.handle(Input::MouseUp(Button::Middle), moved, &cfg);
        assert!(up.suppress);
        assert!(up.release_synthetic);
    }

    #[test]
    fn two_plain_holds_in_a_row_never_heal() {
        let mut engine = ChordEngine::new();
        let cfg = config();
        let press = Point { x: 100, y: 100 };

        for _ in 0..2 {
            engine.set_app_down_hint(false);
            let down = engine.handle(Input::MouseDown(Button::Middle), press, &cfg);
            assert!(!down.suppress);
            assert!(!down.heal);
            let up = engine.handle(Input::MouseUp(Button::Middle), press, &cfg);
            assert!(!up.suppress);
            assert!(!up.release_synthetic);
        }
    }

    #[test]
    fn a_plain_hold_after_a_chord_hold_never_heals() {
        let mut engine = ChordEngine::new();
        let cfg = config();
        let press = Point { x: 100, y: 100 };

        engine.handle(Input::MouseDown(Button::Middle), press, &cfg);
        engine.handle(Input::MouseDown(Button::Right), press, &cfg);
        engine.handle(Input::MouseUp(Button::Right), press, &cfg);
        let first_up = engine.handle(Input::MouseUp(Button::Middle), press, &cfg);
        assert!(first_up.suppress);
        assert!(first_up.release_synthetic);

        engine.set_app_down_hint(false);
        let down = engine.handle(Input::MouseDown(Button::Middle), press, &cfg);
        assert!(!down.suppress);
        assert!(!down.heal);
        let up = engine.handle(Input::MouseUp(Button::Middle), press, &cfg);
        assert!(!up.suppress);
        assert!(!up.release_synthetic);
    }

    #[test]
    fn an_app_down_hint_heals_the_press_and_releases_on_up() {
        let mut engine = ChordEngine::new();
        let cfg = config();
        let press = Point { x: 100, y: 100 };

        engine.set_app_down_hint(true);
        let down = engine.handle(Input::MouseDown(Button::Middle), press, &cfg);
        assert!(down.suppress);
        assert!(down.heal);
        assert!(!down.release_synthetic);

        let up = engine.handle(Input::MouseUp(Button::Middle), press, &cfg);
        assert!(up.suppress);
        assert!(up.release_synthetic);
    }

    #[test]
    fn a_failed_synthetic_up_lets_the_physical_up_pass() {
        let mut engine = ChordEngine::new();
        let cfg = config();
        let press = Point { x: 100, y: 100 };

        engine.handle(Input::MouseDown(Button::Middle), press, &cfg);
        engine.handle(Input::MouseDown(Button::Right), press, &cfg);
        engine.handle(Input::MouseUp(Button::Right), press, &cfg);
        assert!(engine.synthetic_used());

        engine.set_synthetic_up_failed(true);
        let up = engine.handle(Input::MouseUp(Button::Middle), press, &cfg);
        assert!(!up.suppress);
        assert!(up.release_synthetic);
    }

    #[test]
    fn a_plain_hold_passes_its_middle_up_without_a_release() {
        let mut engine = ChordEngine::new();
        let cfg = config();
        let press = Point { x: 100, y: 100 };

        engine.handle(Input::MouseDown(Button::Middle), press, &cfg);
        let up = engine.handle(Input::MouseUp(Button::Middle), press, &cfg);
        assert!(!up.suppress);
        assert!(!up.release_synthetic);
    }

    #[test]
    fn a_left_down_after_release_requests_a_release_without_suppression() {
        let mut engine = ChordEngine::new();
        let cfg = config();
        let press = Point { x: 100, y: 100 };

        engine.handle(Input::MouseDown(Button::Middle), press, &cfg);
        engine.handle(Input::MouseUp(Button::Middle), press, &cfg);

        let left = engine.handle(Input::MouseDown(Button::Left), press, &cfg);
        assert!(left.release_synthetic);
        assert!(!left.suppress);
        assert_eq!(left.action, None);
    }

    #[test]
    fn end_stale_hold_prevents_a_chord_and_requests_a_release() {
        let mut engine = ChordEngine::new();
        let cfg = config();
        let press = Point { x: 100, y: 100 };

        engine.handle(Input::MouseDown(Button::Middle), press, &cfg);
        engine.handle(Input::MouseDown(Button::Right), press, &cfg);
        engine.handle(Input::MouseUp(Button::Right), press, &cfg);
        assert!(engine.synthetic_used());

        engine.end_stale_hold();
        assert!(!engine.middle_held());

        let right = engine.handle(Input::MouseDown(Button::Right), press, &cfg);
        assert_eq!(right.action, None);
        assert!(!right.suppress);
        assert!(right.release_synthetic);
    }

    struct Lcg(u64);

    impl Lcg {
        fn new(seed: u64) -> Self {
            Self(seed.wrapping_mul(6364136223846793005).wrapping_add(1))
        }

        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            self.0
        }

        fn range(&mut self, upper: u64) -> u64 {
            self.next() % upper.max(1)
        }
    }

    #[derive(Clone, Copy, Debug)]
    enum SimCmd {
        PhysicalDown,
        PhysicalUp,
        MiddleUp,
        MiddleDown,
        ReleaseIfDown,
        Action,
    }

    struct Sim {
        engine: ChordEngine,
        cfg: ChordsConfig,
        queue: VecDeque<SimCmd>,
        synthetic: SyntheticMiddle,
        app_down: bool,
        physical_held: bool,
        pos: Point,
        rng: Lcg,
        action_while_up: bool,
        synthetic_up_failed: bool,
        faults: u64,
        flag_passes: u64,
        chord_fired: bool,
        healed_this_hold: bool,
        step_events: Vec<bool>,
        down_then_up_in_press: bool,
    }

    impl Sim {
        fn new(seed: u64) -> Self {
            Self {
                engine: ChordEngine::new(),
                cfg: ChordsConfig::default(),
                queue: VecDeque::new(),
                synthetic: SyntheticMiddle::default(),
                app_down: false,
                physical_held: false,
                pos: Point { x: 500, y: 500 },
                rng: Lcg::new(seed),
                action_while_up: false,
                synthetic_up_failed: false,
                faults: 0,
                flag_passes: 0,
                chord_fired: false,
                healed_this_hold: false,
                step_events: Vec::new(),
                down_then_up_in_press: false,
            }
        }

        fn set_app(&mut self, down: bool) {
            self.app_down = down;
            self.step_events.push(down);
        }

        fn enqueue_decision(&mut self, input: Input, decision: Decision) {
            if decision.heal {
                self.queue.push_back(SimCmd::MiddleUp);
                self.queue.push_back(SimCmd::MiddleDown);
            }
            if input == Input::MouseDown(Button::Middle) && !decision.suppress {
                self.queue.push_back(SimCmd::PhysicalDown);
            }
            if decision.dismiss_autoscroll {
                self.queue.push_back(SimCmd::MiddleUp);
            }
            if decision.action.is_some() {
                self.chord_fired = true;
                if !self.physical_held {
                    self.action_while_up = true;
                }
                self.queue.push_back(SimCmd::Action);
            }
            if decision.resume_autoscroll {
                self.queue.push_back(SimCmd::MiddleDown);
            }
            if input == Input::MouseUp(Button::Middle) && !decision.suppress {
                self.queue.push_back(SimCmd::PhysicalUp);
            }
            if decision.release_synthetic {
                self.queue.push_back(SimCmd::ReleaseIfDown);
            }
        }

        fn feed(&mut self, input: Input) -> Decision {
            let decision = self.engine.handle(input, self.pos, &self.cfg);
            if !decision.suppress {
                match input {
                    Input::MouseDown(Button::Middle) => self.set_app(true),
                    Input::MouseUp(Button::Middle) => self.set_app(false),
                    _ => {}
                }
            }
            self.enqueue_decision(input, decision);
            decision
        }

        fn physical_down(&mut self) {
            if self.physical_held {
                return;
            }
            self.physical_held = true;
            self.chord_fired = false;
            self.step_events.clear();
            let hint = self.synthetic.app_down();
            self.engine.set_app_down_hint(hint);
            let decision = self.feed(Input::MouseDown(Button::Middle));
            // The heal commands are queued after the physical event; the worker
            // applies them in order when it drains, exactly like the real hook.
            self.healed_this_hold = decision.heal;
            if self.step_events.windows(2).any(|pair| pair[0] && !pair[1]) {
                self.down_then_up_in_press = true;
            }
        }

        fn physical_up(&mut self) {
            if !self.physical_held {
                return;
            }
            self.physical_held = false;
            let had_failed_up = self.synthetic_up_failed;
            self.engine
                .set_synthetic_up_failed(self.synthetic_up_failed);
            let decision = self.feed(Input::MouseUp(Button::Middle));
            if !decision.suppress && had_failed_up {
                self.flag_passes += 1;
            }
        }

        fn send_synthetic_up(&mut self) -> bool {
            if !self.synthetic.up() {
                return false;
            }
            if self.physical_held && self.rng.range(100) < 5 {
                self.synthetic.send_failed(true);
                self.synthetic_up_failed = true;
                self.faults += 1;
                false
            } else {
                self.set_app(false);
                self.synthetic_up_failed = false;
                true
            }
        }

        fn worker(&mut self, cmd: SimCmd) {
            match cmd {
                SimCmd::PhysicalDown => {
                    self.synthetic_up_failed = false;
                    self.synthetic.on_physical_down();
                }
                SimCmd::PhysicalUp => {
                    self.synthetic_up_failed = false;
                    self.synthetic.on_physical_up();
                }
                SimCmd::MiddleUp => {
                    self.send_synthetic_up();
                }
                SimCmd::MiddleDown => {
                    if self.synthetic.down() {
                        self.set_app(true);
                    }
                }
                SimCmd::ReleaseIfDown => {
                    self.send_synthetic_up();
                }
                SimCmd::Action => {}
            }
        }

        fn drain(&mut self, count: usize) {
            for _ in 0..count {
                let Some(cmd) = self.queue.pop_front() else {
                    break;
                };
                self.worker(cmd);
            }
        }

        fn drain_all(&mut self) {
            while let Some(cmd) = self.queue.pop_front() {
                self.worker(cmd);
            }
        }

        fn tap_mouse(&mut self, button: Button) {
            self.feed(Input::MouseDown(button));
            self.feed(Input::MouseUp(button));
        }

        fn tap_key(&mut self, key: SideKey) {
            self.feed(Input::KeyDown(key));
            self.feed(Input::KeyUp(key));
        }

        fn nudge(&mut self, magnitude: i32) {
            let dx = (self.rng.range(2 * magnitude as u64 + 1) as i32) - magnitude;
            let dy = (self.rng.range(2 * magnitude as u64 + 1) as i32) - magnitude;
            self.pos = Point {
                x: (self.pos.x + dx).clamp(-10_000, 10_000),
                y: (self.pos.y + dy).clamp(-10_000, 10_000),
            };
            self.feed(Input::MouseMove(self.pos));
        }

        fn random_step(&mut self) {
            match self.rng.range(14) {
                0 => self.physical_down(),
                1 => self.physical_up(),
                2 => self.nudge(3),
                3 => self.nudge(20),
                4 => self.nudge(300),
                5 => {
                    self.feed(Input::Wheel);
                }
                6 => self.cfg.enabled = !self.cfg.enabled,
                7 => self.cfg.resume_autoscroll = !self.cfg.resume_autoscroll,
                8 => self.cfg.deadzone_enabled = !self.cfg.deadzone_enabled,
                9 => self.tap_mouse(Button::Right),
                10 => self.tap_mouse(Button::Left),
                11 => self.tap_mouse(Button::X1),
                12 => self.tap_mouse(Button::X2),
                _ => match self.rng.range(2) {
                    0 => self.tap_key(SideKey::Btn4),
                    _ => self.tap_key(SideKey::Btn5),
                },
            }
        }
    }

    #[test]
    fn model_fuzz_never_leaves_the_middle_button_down() {
        let mut faults = 0u64;
        let mut flag_passes = 0u64;
        for seed in 0..20_000u64 {
            let mut sim = Sim::new(seed);
            let steps = 5 + sim.rng.range(56);
            for _ in 0..steps {
                let drain = sim.rng.range(8) as usize;
                sim.drain(drain);
                sim.random_step();
                assert!(
                    !(sim.physical_held
                        && !sim.chord_fired
                        && !sim.healed_this_hold
                        && !sim.app_down),
                    "seed {seed}: app middle up while the wheel is held"
                );
                assert!(
                    !sim.down_then_up_in_press,
                    "seed {seed}: app saw DOWN then UP within a physical press"
                );
            }
            sim.physical_up();
            sim.drain_all();

            assert!(!sim.app_down, "seed {seed}: app middle stuck down");
            assert!(
                !sim.action_while_up,
                "seed {seed}: action while wheel not physically held"
            );
            assert!(!sim.engine.middle_held(), "seed {seed}: engine still held");
            faults += sim.faults;
            flag_passes += sim.flag_passes;
        }
        assert!(faults > 0, "no synthetic UP fault was exercised");
        assert!(flag_passes > 0, "no failed-UP physical pass was exercised");
    }

    #[test]
    fn healing_path_with_a_forced_down_app_ends_up() {
        let mut sim = Sim::new(7);
        // Force both the app and the worker model to believe middle is down.
        assert!(sim.synthetic.down());
        sim.set_app(true);

        // The hook heals before the real down; a plain physical up then passes.
        sim.physical_down();
        sim.physical_up();
        sim.drain_all();

        assert!(!sim.app_down);
    }
}
