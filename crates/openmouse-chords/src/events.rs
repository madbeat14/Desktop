//! Platform-neutral notifications for the settings UI and the action OSD.
//!
//! The hook and worker threads emit; the UI installs one sink at startup. A
//! missing sink is fine: events are simply dropped.

use std::sync::{Arc, OnceLock, RwLock};

use crate::config::ChordAction;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChordEvent {
    /// The physical wheel button went down and chording is enabled. The point
    /// is the press position in physical screen pixels.
    LayerDown { x: i32, y: i32 },
    /// The physical wheel button came back up for a hold announced by `LayerDown`.
    LayerUp,
    /// The chord layer stopped being armed for the rest of this hold.
    Disarmed,
    /// A chord fired and re-centred the dead zone at this physical point.
    Recentered { x: i32, y: i32 },
    /// An action finished executing; `ok` is false if any `SendInput` failed.
    ActionDone { action: ChordAction, ok: bool },
}

type Sink = Arc<dyn Fn(ChordEvent) + Send + Sync>;

static SINK: OnceLock<RwLock<Option<Sink>>> = OnceLock::new();

fn sink_cell() -> &'static RwLock<Option<Sink>> {
    SINK.get_or_init(|| RwLock::new(None))
}

/// Installs the process-wide sink. Called once by the UI at startup; replacing
/// it is also allowed and takes effect immediately.
pub fn set_event_sink(sink: Box<dyn Fn(ChordEvent) + Send + Sync>) {
    let sink: Sink = Arc::from(sink);
    match sink_cell().write() {
        Ok(mut guard) => *guard = Some(sink),
        Err(poisoned) => *poisoned.into_inner() = Some(sink),
    }
}

/// Runs the sink without holding the lock, so a slow sink can never block a
/// later `set_event_sink` call or another emitter.
pub(crate) fn emit(event: ChordEvent) {
    let sink = {
        let guard = match sink_cell().read() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.as_ref().map(Arc::clone)
    };
    if let Some(sink) = sink {
        sink(event);
    }
}

#[cfg(test)]
fn clear_event_sink() {
    match sink_cell().write() {
        Ok(mut guard) => *guard = None,
        Err(poisoned) => *poisoned.into_inner() = None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    // The sink is process-wide, so the two tests must not overlap.
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn emit_without_a_sink_is_a_no_op() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        clear_event_sink();
        emit(ChordEvent::LayerDown { x: 0, y: 0 });
        clear_event_sink();
    }

    #[test]
    fn sink_receives_events_in_order() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        clear_event_sink();
        let received = Arc::new(Mutex::new(Vec::new()));
        let sink_received = Arc::clone(&received);
        set_event_sink(Box::new(move |event| {
            if let Ok(mut events) = sink_received.lock() {
                events.push(event);
            }
        }));

        let events = [
            ChordEvent::LayerDown { x: 10, y: 20 },
            ChordEvent::Recentered { x: 11, y: 21 },
            ChordEvent::Disarmed,
            ChordEvent::ActionDone {
                action: ChordAction::VolumeDown,
                ok: true,
            },
            ChordEvent::ActionDone {
                action: ChordAction::VolumeDown,
                ok: false,
            },
            ChordEvent::LayerUp,
        ];
        for event in events {
            emit(event);
        }

        let received = received
            .lock()
            .map(|events| events.clone())
            .unwrap_or_default();
        assert_eq!(received, events);
        clear_event_sink();
    }
}
