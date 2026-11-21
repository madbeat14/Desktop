//! Serialises synthetic middle-button events so the target application can
//! never observe DOWN→DOWN or UP→UP, regardless of worker lag.

#[derive(Debug, Default)]
pub struct SyntheticMiddle {
    app_down: bool,
    pending_up_failed: bool,
}

impl SyntheticMiddle {
    /// The real wheel went down; the hook guarantees it only sends this when
    /// the app is up and the physical event was allowed through.
    pub fn on_physical_down(&mut self) {
        self.app_down = true;
        self.pending_up_failed = false;
    }

    /// The real wheel came up and the hook passed it through. Sends nothing;
    /// it only stops the worker model from thinking the app is still down.
    pub fn on_physical_up(&mut self) {
        self.app_down = false;
        self.pending_up_failed = false;
    }

    /// True when an UP should be sent now (the app believes the button is down).
    pub fn up(&mut self) -> bool {
        if !self.app_down {
            return false;
        }
        self.app_down = false;
        self.pending_up_failed = false;
        true
    }

    /// True when a DOWN should be sent now (the app believes the button is up).
    pub fn down(&mut self) -> bool {
        if self.app_down {
            return false;
        }
        self.app_down = true;
        true
    }

    /// Release path used by the fail-safe: identical to [`Self::up`].
    pub fn release_if_down(&mut self) -> bool {
        self.up()
    }

    /// Records a failed send. A failed UP keeps the app marked down so a later
    /// release can retry; a failed DOWN leaves it up because it never arrived.
    pub fn send_failed(&mut self, was_up: bool) {
        if was_up {
            self.app_down = true;
            self.pending_up_failed = true;
        } else {
            self.app_down = false;
        }
    }

    pub fn app_down(&self) -> bool {
        self.app_down
    }
}

#[cfg(test)]
mod tests {
    use super::SyntheticMiddle;

    #[test]
    fn physical_down_sets_the_app_down() {
        let mut middle = SyntheticMiddle::default();
        middle.on_physical_down();
        assert!(middle.app_down());
    }

    #[test]
    fn physical_down_when_app_is_down_keeps_it_down() {
        let mut middle = SyntheticMiddle::default();
        assert!(middle.down());
        middle.on_physical_down();
        assert!(middle.app_down());
    }

    #[test]
    fn up_and_down_are_idempotent() {
        let mut middle = SyntheticMiddle::default();
        assert!(!middle.up());
        assert!(middle.down());
        assert!(!middle.down());
        assert!(middle.up());
        assert!(!middle.up());
    }

    #[test]
    fn failed_up_is_retried_by_release_if_down() {
        let mut middle = SyntheticMiddle::default();
        assert!(middle.down());
        assert!(middle.up());
        middle.send_failed(true);
        assert!(middle.app_down());
        assert!(middle.release_if_down());
        assert!(!middle.release_if_down());
    }

    #[test]
    fn failed_down_leaves_the_app_up() {
        let mut middle = SyntheticMiddle::default();
        assert!(middle.down());
        middle.send_failed(false);
        assert!(!middle.app_down());
        assert!(middle.down());
    }

    #[test]
    fn physical_up_resets_the_model() {
        let mut middle = SyntheticMiddle::default();
        middle.on_physical_down();
        assert!(middle.app_down());
        middle.on_physical_up();
        assert!(!middle.app_down());
    }

    #[test]
    fn plain_down_up_cycles_never_request_a_send() {
        let mut middle = SyntheticMiddle::default();
        for _ in 0..2 {
            middle.on_physical_down();
            assert!(middle.app_down());
            assert!(!middle.down());
            middle.on_physical_up();
            assert!(!middle.app_down());
            assert!(!middle.up());
        }
    }

    #[test]
    fn a_sequence_never_produces_duplicate_edges() {
        let mut middle = SyntheticMiddle::default();
        let mut app_down = false;
        for (want_down, action) in [(true, 0), (true, 1), (false, 2), (false, 3)] {
            let should_send = if action <= 1 {
                middle.down()
            } else {
                middle.up()
            };
            if should_send {
                assert_ne!(app_down, want_down);
                app_down = want_down;
            }
        }
        assert!(!app_down);
    }
}
