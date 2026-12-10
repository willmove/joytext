use super::i18n::InterfaceLanguage;
use cpui::Appearance;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    System,
    Light,
    Dark,
}

impl From<Mode> for Appearance {
    fn from(value: Mode) -> Self {
        match value {
            Mode::System => Self::System,
            Mode::Light => Self::Light,
            Mode::Dark => Self::Dark,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub wrap: bool,
    pub numbers: bool,
    pub font_size: u16,
    pub tab_width: usize,
    pub mode: Mode,
    pub language: InterfaceLanguage,
    pub recent: Vec<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            wrap: false,
            numbers: true,
            font_size: 15,
            tab_width: 4,
            mode: Mode::System,
            language: InterfaceLanguage::System,
            recent: vec![],
        }
    }
}

impl Settings {
    pub fn read(dir: &Path) -> io::Result<Self> {
        let bytes = match fs::read(dir.join("settings.json")) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            other => other?,
        };
        let mut settings: Self = serde_json::from_slice(&bytes)?;
        settings.font_size = settings.font_size.clamp(10, 32);
        settings.tab_width = settings.tab_width.clamp(1, 16);
        settings.recent.truncate(12);
        Ok(settings)
    }
    pub fn write(&self, dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer_pretty(&mut temp, self)?;
        temp.flush()?;
        temp.persist(dir.join("settings.json"))?;
        Ok(())
    }
    pub fn remember(&mut self, path: PathBuf) {
        self.recent.retain(|p| p != &path);
        self.recent.insert(0, path);
        self.recent.truncate(12);
    }
}
