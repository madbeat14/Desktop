pub mod config;
pub mod engine;
pub mod events;
#[cfg(windows)]
mod hook;
#[cfg(windows)]
mod ring;
pub mod ring_raster;
pub mod synthetic;

pub use config::{
    current, get_config, init_config, set_config, update_config, ChordAction, ChordSlot,
    ChordsConfig, ConfigError, OverlayPos,
};
pub use events::{set_event_sink, ChordEvent};
#[cfg(windows)]
pub use hook::{hook_status, spawn, ChordGuard, HookStatus, SYNTHETIC_MARKER};
#[cfg(windows)]
pub use ring::{ring_hide, ring_move, ring_show};
