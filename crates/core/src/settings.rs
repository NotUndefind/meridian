//! Réglages de l'application (`settings.json`) : thème, taille de page, police de l'éditeur.
//! Le chargement n'échoue jamais : fichier absent, illisible ou champ invalide → valeurs par défaut.
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{CoreError, Result};

const PAGE_SIZE: std::ops::RangeInclusive<u32> = 100..=1000;
const FONT_SIZE: std::ops::RangeInclusive<u32> = 10..=24;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: Theme,
    pub page_size: u32,
    pub editor_font_size: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            page_size: 300,
            editor_font_size: 13,
        }
    }
}

/// Nombre du JSON borné à `range` ; tout ce qui n'est pas un nombre → `default`.
fn clamped(v: Option<&Value>, range: &std::ops::RangeInclusive<u32>, default: u32) -> u32 {
    match v.and_then(Value::as_f64) {
        Some(n) if n.is_finite() => {
            (n.round().clamp(*range.start() as f64, *range.end() as f64)) as u32
        }
        _ => default,
    }
}

impl Settings {
    pub const FILE_NAME: &'static str = "settings.json";

    /// Jamais d'erreur : fichier absent ou illisible → défauts ; valeurs hors bornes → bornées.
    pub fn load(dir: &Path) -> Settings {
        let defaults = Settings::default();
        let Ok(text) = std::fs::read_to_string(dir.join(Self::FILE_NAME)) else {
            return defaults;
        };
        let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&text) else {
            return defaults;
        };
        Settings {
            theme: map
                .get("theme")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or(defaults.theme),
            page_size: clamped(map.get("page_size"), &PAGE_SIZE, defaults.page_size),
            editor_font_size: clamped(
                map.get("editor_font_size"),
                &FONT_SIZE,
                defaults.editor_font_size,
            ),
        }
    }

    /// Bornées avant écriture ; écriture atomique (.tmp puis rename).
    pub fn save(&self, dir: &Path) -> Result<()> {
        let io = |e: std::io::Error| CoreError::Io(e.to_string());
        std::fs::create_dir_all(dir).map_err(io)?;
        let json = serde_json::to_string_pretty(&self.clone().normalized())
            .map_err(|e| CoreError::Io(e.to_string()))?;
        let tmp = dir.join(format!("{}.tmp", Self::FILE_NAME));
        std::fs::write(&tmp, json).map_err(io)?;
        std::fs::rename(&tmp, dir.join(Self::FILE_NAME)).map_err(io)
    }

    pub fn normalized(self) -> Settings {
        Settings {
            page_size: self.page_size.clamp(*PAGE_SIZE.start(), *PAGE_SIZE.end()),
            editor_font_size: self
                .editor_font_size
                .clamp(*FONT_SIZE.start(), *FONT_SIZE.end()),
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir_with(content: &str) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join(Settings::FILE_NAME), content).unwrap();
        d
    }

    #[test]
    fn load_missing_file_gives_defaults() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(Settings::load(d.path()), Settings::default());
        assert_eq!(Settings::default().page_size, 300);
    }

    #[test]
    fn load_corrupt_json_gives_defaults() {
        let d = dir_with("{oops");
        assert_eq!(Settings::load(d.path()), Settings::default());
    }

    #[test]
    fn load_unknown_theme_gives_default_theme() {
        let d = dir_with(r#"{"theme":"sepia","page_size":500}"#);
        let s = Settings::load(d.path());
        assert_eq!(s.theme, Theme::System);
        assert_eq!(s.page_size, 500);
    }

    #[test]
    fn load_partial_file_fills_missing_fields() {
        let d = dir_with(r#"{"theme":"dark"}"#);
        let s = Settings::load(d.path());
        assert_eq!(
            (s.theme, s.page_size, s.editor_font_size),
            (Theme::Dark, 300, 13)
        );
    }

    #[test]
    fn load_clamps_out_of_range() {
        let d = dir_with(r#"{"page_size":5,"editor_font_size":3}"#);
        let s = Settings::load(d.path());
        assert_eq!((s.page_size, s.editor_font_size), (100, 10));
        let d = dir_with(r#"{"page_size":99999,"editor_font_size":99}"#);
        let s = Settings::load(d.path());
        assert_eq!((s.page_size, s.editor_font_size), (1000, 24));
        let d = dir_with(r#"{"page_size":-4,"editor_font_size":"big"}"#);
        let s = Settings::load(d.path());
        assert_eq!((s.page_size, s.editor_font_size), (100, 13));
    }

    #[test]
    fn load_ignores_unknown_fields() {
        let d = dir_with(r#"{"foo":1}"#);
        assert_eq!(Settings::load(d.path()), Settings::default());
    }

    #[test]
    fn save_then_load_roundtrip_and_no_tmp_left() {
        let d = tempfile::tempdir().unwrap();
        let s = Settings {
            theme: Theme::Light,
            page_size: 450,
            editor_font_size: 16,
        };
        s.save(d.path()).unwrap();
        assert_eq!(Settings::load(d.path()), s);
        assert!(!d.path().join("settings.json.tmp").exists());
    }

    #[test]
    fn save_clamps_before_writing() {
        let d = tempfile::tempdir().unwrap();
        Settings {
            theme: Theme::Dark,
            page_size: 5,
            editor_font_size: 99,
        }
        .save(d.path())
        .unwrap();
        let raw = std::fs::read_to_string(d.path().join("settings.json")).unwrap();
        assert!(raw.contains("\"page_size\": 100") && raw.contains("\"editor_font_size\": 24"));
    }
}
