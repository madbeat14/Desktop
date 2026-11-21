use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChordAction {
    CloseTab,
    VolumeDown,
    VolumeUp,
    VolumeMute,
    PrevTab,
    NextTab,
    ReopenTab,
    PlayPause,
    Copy,
    Paste,
    None,
}

impl ChordAction {
    pub const ALL: [ChordAction; 11] = [
        ChordAction::CloseTab,
        ChordAction::VolumeDown,
        ChordAction::VolumeUp,
        ChordAction::VolumeMute,
        ChordAction::PrevTab,
        ChordAction::NextTab,
        ChordAction::ReopenTab,
        ChordAction::PlayPause,
        ChordAction::Copy,
        ChordAction::Paste,
        ChordAction::None,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            ChordAction::CloseTab => "Close Tab (Ctrl+W)",
            ChordAction::VolumeDown => "Volume Down",
            ChordAction::VolumeUp => "Volume Up",
            ChordAction::VolumeMute => "Mute Volume",
            ChordAction::PrevTab => "Previous Tab (Ctrl+Shift+Tab)",
            ChordAction::NextTab => "Next Tab (Ctrl+Tab)",
            ChordAction::ReopenTab => "Reopen Tab (Ctrl+Shift+T)",
            ChordAction::PlayPause => "Play / Pause",
            ChordAction::Copy => "Copy (Ctrl+C)",
            ChordAction::Paste => "Paste (Ctrl+V)",
            ChordAction::None => "Disabled",
        }
    }

    /// Compact label for the action OSD.
    pub fn short_label(&self) -> &'static str {
        match self {
            ChordAction::CloseTab => "Close tab",
            ChordAction::VolumeDown => "Volume −",
            ChordAction::VolumeUp => "Volume +",
            ChordAction::VolumeMute => "Mute",
            ChordAction::PrevTab => "Prev tab",
            ChordAction::NextTab => "Next tab",
            ChordAction::ReopenTab => "Reopen tab",
            ChordAction::PlayPause => "Play / Pause",
            ChordAction::Copy => "Copy",
            ChordAction::Paste => "Paste",
            ChordAction::None => "Disabled",
        }
    }

    /// Icon-like glyph for the action OSD.
    pub fn glyph(&self) -> &'static str {
        match self {
            ChordAction::CloseTab => "✕",
            ChordAction::VolumeDown => "−",
            ChordAction::VolumeUp => "+",
            ChordAction::VolumeMute => "⊘",
            ChordAction::PrevTab => "‹",
            ChordAction::NextTab => "›",
            ChordAction::ReopenTab => "↺",
            ChordAction::PlayPause => "⏯",
            ChordAction::Copy => "⧉",
            ChordAction::Paste => "📋",
            ChordAction::None => "",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChordSlot {
    Left,
    Right,
    Btn4,
    Btn5,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverlayPos {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ChordsConfig {
    pub enabled: bool,
    pub resume_autoscroll: bool,
    pub deadzone_enabled: bool,
    pub deadzone_radius: u32,
    pub deadzone_ring: bool,
    pub ring_opacity: u8,
    pub overlay_enabled: bool,
    pub osd_opacity: u8,
    pub overlay_position: Option<OverlayPos>,
    pub middle_right: ChordAction,
    pub middle_btn4: ChordAction,
    pub middle_btn5: ChordAction,
    pub middle_left: ChordAction,
}

impl Default for ChordsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            resume_autoscroll: true,
            deadzone_enabled: true,
            deadzone_radius: 40,
            deadzone_ring: true,
            ring_opacity: 60,
            overlay_enabled: true,
            osd_opacity: 85,
            overlay_position: None,
            middle_right: ChordAction::CloseTab,
            middle_btn4: ChordAction::VolumeDown,
            middle_btn5: ChordAction::VolumeUp,
            middle_left: ChordAction::None,
        }
    }
}

impl ChordsConfig {
    pub fn action_for(&self, slot: ChordSlot) -> ChordAction {
        match slot {
            ChordSlot::Left => self.middle_left,
            ChordSlot::Right => self.middle_right,
            ChordSlot::Btn4 => self.middle_btn4,
            ChordSlot::Btn5 => self.middle_btn5,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigError {
    NotFound,
    Io(String),
    Parse(String),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::NotFound => write!(f, "configuration file not found"),
            ConfigError::Io(message) => write!(f, "I/O error: {message}"),
            ConfigError::Parse(message) => write!(f, "invalid configuration: {message}"),
        }
    }
}

impl std::error::Error for ConfigError {}

/// Loads a configuration file. Missing files are reported separately so callers
/// can distinguish a first run from a damaged configuration worth warning about.
pub fn load_from(path: &Path) -> Result<ChordsConfig, ConfigError> {
    match std::fs::read_to_string(path) {
        Ok(content) => {
            serde_json::from_str(&content).map_err(|error| ConfigError::Parse(error.to_string()))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(ConfigError::NotFound),
        Err(error) => Err(ConfigError::Io(error.to_string())),
    }
}

/// Writes through a temporary file so a crash mid-write cannot truncate the
/// previous configuration.
pub fn save_to(path: &Path, cfg: &ChordsConfig) -> Result<(), ConfigError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| ConfigError::Io(error.to_string()))?;
    }
    let json =
        serde_json::to_string_pretty(cfg).map_err(|error| ConfigError::Parse(error.to_string()))?;
    let mut tmp_name = path.as_os_str().to_owned();
    tmp_name.push(".tmp");
    let tmp = PathBuf::from(tmp_name);
    std::fs::write(&tmp, json).map_err(|error| ConfigError::Io(error.to_string()))?;
    if let Err(error) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(ConfigError::Io(error.to_string()));
    }
    Ok(())
}

/// Default location used by the app: `%APPDATA%\openmouse\chords.json`.
/// The directory is intentionally not created here.
pub fn default_path() -> Option<PathBuf> {
    let app_data = std::env::var_os("APPDATA")?;
    if app_data.is_empty() {
        return None;
    }
    Some(
        PathBuf::from(app_data)
            .join("openmouse")
            .join("chords.json"),
    )
}

static CONFIG: RwLock<Option<Arc<ChordsConfig>>> = RwLock::new(None);

fn read_lock() -> std::sync::RwLockReadGuard<'static, Option<Arc<ChordsConfig>>> {
    match CONFIG.read() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

fn write_lock() -> std::sync::RwLockWriteGuard<'static, Option<Arc<ChordsConfig>>> {
    match CONFIG.write() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Loads the configuration once, before any hook is installed. A corrupt file
/// is reported but never overwritten so the user can recover their settings.
pub fn init_config() {
    let mut lock = write_lock();
    if lock.is_some() {
        return;
    }
    let cfg = match default_path() {
        Some(path) => match load_from(&path) {
            Ok(cfg) => cfg,
            Err(ConfigError::NotFound) => ChordsConfig::default(),
            Err(error) => {
                eprintln!(
                    "[openmouse-chords] could not load {}: {error}; using defaults and leaving the file untouched",
                    path.display()
                );
                ChordsConfig::default()
            }
        },
        None => ChordsConfig::default(),
    };
    *lock = Some(Arc::new(cfg));
}

/// Snapshot for the hook callback: read lock only, poisoned locks never panic.
pub fn current() -> Arc<ChordsConfig> {
    {
        let lock = read_lock();
        if let Some(cfg) = lock.as_ref() {
            return Arc::clone(cfg);
        }
    }
    init_config();
    let lock = read_lock();
    match lock.as_ref() {
        Some(cfg) => Arc::clone(cfg),
        None => Arc::new(ChordsConfig::default()),
    }
}

pub fn get_config() -> ChordsConfig {
    (*current()).clone()
}

/// Applies a change in memory first (instant effect for the running hook) and
/// then persists it. The in-memory value is kept even if saving fails.
pub fn update_config(f: impl FnOnce(&mut ChordsConfig)) -> Result<(), ConfigError> {
    let mut cfg = get_config();
    f(&mut cfg);
    set_config(cfg)
}

pub fn set_config(cfg: ChordsConfig) -> Result<(), ConfigError> {
    {
        let mut lock = write_lock();
        *lock = Some(Arc::new(cfg.clone()));
    }
    match default_path() {
        Some(path) => save_to(&path, &cfg),
        None => Err(ConfigError::Io("APPDATA is not set".to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default();
        let dir = std::env::temp_dir().join(format!(
            "openmouse-chords-test-{}-{tag}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn test_config_serde() {
        let default = ChordsConfig::default();
        let json = serde_json::to_string(&default).unwrap();
        let parsed: ChordsConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(default.middle_right, parsed.middle_right);
        assert_eq!(default.middle_btn4, parsed.middle_btn4);
        assert_eq!(default.middle_btn5, parsed.middle_btn5);
        assert_eq!(default.middle_left, parsed.middle_left);
        assert_eq!(default.enabled, parsed.enabled);
        assert_eq!(default.resume_autoscroll, parsed.resume_autoscroll);
        assert_eq!(default.deadzone_enabled, parsed.deadzone_enabled);
        assert_eq!(default.deadzone_radius, parsed.deadzone_radius);
        assert_eq!(default.deadzone_ring, parsed.deadzone_ring);
        assert_eq!(default.ring_opacity, parsed.ring_opacity);
        assert_eq!(default.overlay_enabled, parsed.overlay_enabled);
        assert_eq!(default.osd_opacity, parsed.osd_opacity);
        assert_eq!(default.overlay_position, parsed.overlay_position);
    }

    #[test]
    fn test_chord_action_labels() {
        for action in ChordAction::ALL {
            assert!(!action.label().is_empty());
        }
    }

    #[test]
    fn every_action_has_short_label_and_glyph() {
        for action in ChordAction::ALL {
            assert!(!action.short_label().is_empty(), "{action:?}");
            if action == ChordAction::None {
                assert!(action.glyph().is_empty(), "{action:?}");
            } else {
                assert!(!action.glyph().is_empty(), "{action:?}");
            }
        }
    }

    #[test]
    fn test_custom_config() {
        let custom = ChordsConfig {
            enabled: false,
            resume_autoscroll: false,
            deadzone_enabled: false,
            deadzone_radius: 70,
            deadzone_ring: false,
            ring_opacity: 25,
            overlay_enabled: false,
            osd_opacity: 40,
            overlay_position: Some(OverlayPos { x: 12, y: -34 }),
            middle_right: ChordAction::None,
            middle_btn4: ChordAction::VolumeMute,
            middle_btn5: ChordAction::PlayPause,
            middle_left: ChordAction::Copy,
        };
        let json = serde_json::to_string(&custom).unwrap();
        let parsed: ChordsConfig = serde_json::from_str(&json).unwrap();
        assert!(!parsed.enabled);
        assert!(!parsed.resume_autoscroll);
        assert!(!parsed.deadzone_enabled);
        assert_eq!(parsed.deadzone_radius, 70);
        assert!(!parsed.deadzone_ring);
        assert_eq!(parsed.ring_opacity, 25);
        assert!(!parsed.overlay_enabled);
        assert_eq!(parsed.osd_opacity, 40);
        assert_eq!(parsed.overlay_position, Some(OverlayPos { x: 12, y: -34 }));
        assert_eq!(parsed.middle_btn4, ChordAction::VolumeMute);
        assert_eq!(parsed.middle_btn5, ChordAction::PlayPause);
        assert_eq!(parsed.middle_left, ChordAction::Copy);
    }

    #[test]
    fn action_for_maps_every_slot() {
        let cfg = ChordsConfig {
            enabled: true,
            resume_autoscroll: true,
            middle_right: ChordAction::Copy,
            middle_btn4: ChordAction::Paste,
            middle_btn5: ChordAction::ReopenTab,
            middle_left: ChordAction::NextTab,
            ..ChordsConfig::default()
        };
        assert_eq!(cfg.action_for(ChordSlot::Left), ChordAction::NextTab);
        assert_eq!(cfg.action_for(ChordSlot::Right), ChordAction::Copy);
        assert_eq!(cfg.action_for(ChordSlot::Btn4), ChordAction::Paste);
        assert_eq!(cfg.action_for(ChordSlot::Btn5), ChordAction::ReopenTab);
    }

    #[test]
    fn save_and_load_roundtrip() {
        let dir = temp_dir("roundtrip");
        let path = dir.join("chords.json");
        let cfg = ChordsConfig {
            enabled: false,
            resume_autoscroll: true,
            middle_right: ChordAction::None,
            middle_btn4: ChordAction::VolumeDown,
            middle_btn5: ChordAction::VolumeUp,
            middle_left: ChordAction::PlayPause,
            ..ChordsConfig::default()
        };
        save_to(&path, &cfg).unwrap();
        let loaded = load_from(&path).unwrap();
        assert_eq!(
            serde_json::to_string(&cfg).unwrap(),
            serde_json::to_string(&loaded).unwrap()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_missing_fields_uses_defaults() {
        let dir = temp_dir("missing-fields");
        let path = dir.join("chords.json");
        std::fs::write(&path, r#"{"enabled": false}"#).unwrap();
        let loaded = load_from(&path).unwrap();
        let defaults = ChordsConfig::default();
        assert!(!loaded.enabled);
        assert_eq!(loaded.middle_right, defaults.middle_right);
        assert_eq!(loaded.middle_btn4, defaults.middle_btn4);
        assert_eq!(loaded.middle_btn5, defaults.middle_btn5);
        assert_eq!(loaded.middle_left, defaults.middle_left);
        assert_eq!(loaded.resume_autoscroll, defaults.resume_autoscroll);
        assert_eq!(loaded.deadzone_enabled, defaults.deadzone_enabled);
        assert_eq!(loaded.deadzone_radius, defaults.deadzone_radius);
        assert_eq!(loaded.deadzone_ring, defaults.deadzone_ring);
        assert_eq!(loaded.ring_opacity, defaults.ring_opacity);
        assert_eq!(loaded.overlay_enabled, defaults.overlay_enabled);
        assert_eq!(loaded.osd_opacity, defaults.osd_opacity);
        assert_eq!(loaded.overlay_position, defaults.overlay_position);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resume_autoscroll_defaults_to_true() {
        assert!(ChordsConfig::default().resume_autoscroll);
    }

    #[test]
    fn deadzone_and_opacity_defaults() {
        let defaults = ChordsConfig::default();
        assert!(defaults.deadzone_enabled);
        assert_eq!(defaults.deadzone_radius, 40);
        assert!(defaults.deadzone_ring);
        assert_eq!(defaults.ring_opacity, 60);
        assert_eq!(defaults.osd_opacity, 85);
    }

    #[test]
    fn overlay_defaults_to_shown_at_the_default_position() {
        let defaults = ChordsConfig::default();
        assert!(defaults.overlay_enabled);
        assert_eq!(defaults.overlay_position, None);
    }

    #[test]
    fn corrupt_json_is_parse_error() {
        let dir = temp_dir("corrupt");
        let path = dir.join("chords.json");
        std::fs::write(&path, "{ this is not json").unwrap();
        assert!(matches!(load_from(&path), Err(ConfigError::Parse(_))));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "{ this is not json"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_file_is_not_found() {
        let dir = temp_dir("missing-file");
        let path = dir.join("chords.json");
        assert!(matches!(load_from(&path), Err(ConfigError::NotFound)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_creates_parent_dir_and_leaves_no_tmp_file() {
        let dir = temp_dir("nested");
        let nested = dir.join("openmouse");
        let path = nested.join("chords.json");
        save_to(&path, &ChordsConfig::default()).unwrap();
        assert!(nested.is_dir());
        assert!(path.is_file());
        let mut tmp_name = path.as_os_str().to_owned();
        tmp_name.push(".tmp");
        assert!(!PathBuf::from(tmp_name).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
