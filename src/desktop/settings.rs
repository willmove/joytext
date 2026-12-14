use super::{commands, i18n::InterfaceLanguage};
use cpui::{
    Appearance, Font, FontKind, FontSet, FontSpec, FontStack, FontWeight, GenericFamily, Keymap,
};
use joytext::document::{Encoding, Eol};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

pub const FONT_SIZE_MIN: u16 = 10;
pub const FONT_SIZE_MAX: u16 = 36;
pub const FONT_SIZE_DEFAULT: u16 = 15;
pub const LINE_HEIGHT_MIN: f32 = 1.0;
pub const LINE_HEIGHT_MAX: f32 = 3.0;
pub const LINE_HEIGHT_DEFAULT: f32 = 1.5;
pub const PARAGRAPH_SPACING_MAX: u16 = 48;
pub const AUTO_SAVE_MIN: u16 = 1;
pub const AUTO_SAVE_MAX: u16 = 300;
pub const AUTO_SAVE_DEFAULT: u16 = 30;

pub const SERIF_FONT_KIND: FontKind = FontKind::Custom(0);
pub const CUSTOM_FONT_KIND: FontKind = FontKind::Custom(1);

pub const FONT_WEIGHTS: [u16; 5] = [300, 400, 500, 600, 700];

const CANDIDATE_FONTS: &[&str] = &[
    "JetBrains Mono",
    "Fira Code",
    "Cascadia Mono",
    "Cascadia Code",
    "SF Mono",
    "Menlo",
    "Monaco",
    "Consolas",
    "Source Code Pro",
    "IBM Plex Mono",
    "Iosevka",
    "Hack",
    "Inconsolata",
    "Ubuntu Mono",
    "DejaVu Sans Mono",
    "Liberation Mono",
    "Noto Sans Mono",
    "Noto Mono",
    "Courier New",
    "Courier 10 Pitch",
    "Nimbus Mono PS",
    "Source Han Mono SC",
    "Source Han Mono TC",
    "Sarasa Mono SC",
    "Sarasa Term SC",
    "Maple Mono",
    "WenQuanYi Micro Hei Mono",
    "WenQuanYi Zen Hei Mono",
    "PingFang SC",
    "Microsoft YaHei",
    "Source Han Sans SC",
    "Source Han Serif SC",
    "Noto Sans CJK SC",
    "Noto Serif CJK SC",
    "SimSun",
    "KaiTi",
    "Songti SC",
    "Hiragino Sans",
    "Yu Gothic",
    "Georgia",
    "DejaVu Sans",
    "DejaVu Serif",
];

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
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

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FontPreset {
    #[default]
    Monospace,
    SansSerif,
    Serif,
    Custom,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DefaultEol {
    #[default]
    System,
    Lf,
    CrLf,
    Cr,
}

impl DefaultEol {
    pub fn resolve(self) -> Eol {
        match self {
            Self::System => Eol::default(),
            Self::Lf => Eol::Lf,
            Self::CrLf => Eol::CrLf,
            Self::Cr => Eol::Cr,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub wrap: bool,
    pub numbers: bool,
    pub font_preset: FontPreset,
    pub font_family: String,
    pub font_size: u16,
    pub font_weight: u16,
    pub line_height: f32,
    pub paragraph_spacing: u16,
    pub tab_width: usize,
    pub mode: Mode,
    pub language: InterfaceLanguage,
    pub auto_save: bool,
    pub auto_save_interval: u16,
    pub trim_trailing_on_save: bool,
    pub insert_final_newline: bool,
    pub default_encoding: Encoding,
    pub default_eol: DefaultEol,
    pub crash_recovery: bool,
    pub restore_session: bool,
    pub session_files: Vec<PathBuf>,
    pub session_active: usize,
    pub recent: Vec<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            wrap: false,
            numbers: true,
            font_preset: FontPreset::Monospace,
            font_family: String::new(),
            font_size: FONT_SIZE_DEFAULT,
            font_weight: 400,
            line_height: LINE_HEIGHT_DEFAULT,
            paragraph_spacing: 0,
            tab_width: 4,
            mode: Mode::System,
            language: InterfaceLanguage::System,
            auto_save: false,
            auto_save_interval: AUTO_SAVE_DEFAULT,
            trim_trailing_on_save: false,
            insert_final_newline: false,
            default_encoding: Encoding::Utf8,
            default_eol: DefaultEol::System,
            crash_recovery: true,
            restore_session: false,
            session_files: vec![],
            session_active: 0,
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
        settings.sanitize();
        Ok(settings)
    }

    pub fn sanitize(&mut self) {
        self.font_family = self.font_family.trim().to_owned();
        if self.font_preset == FontPreset::Custom && self.font_family.is_empty() {
            self.font_preset = FontPreset::Monospace;
        }
        self.font_size = self.font_size.clamp(FONT_SIZE_MIN, FONT_SIZE_MAX);
        self.font_weight = ((self.font_weight.clamp(300, 700) + 50) / 100) * 100;
        self.line_height = sanitize_line_height(self.line_height);
        self.paragraph_spacing = self.paragraph_spacing.min(PARAGRAPH_SPACING_MAX);
        self.tab_width = self.tab_width.clamp(1, 16);
        self.auto_save_interval = self.auto_save_interval.clamp(AUTO_SAVE_MIN, AUTO_SAVE_MAX);
        self.recent.truncate(12);
        self.session_files.truncate(64);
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

    pub fn build_font_set(&self, locale: InterfaceLanguage) -> (FontSet, Option<String>) {
        let mut fonts = FontSet::default();
        fonts.cjk_language = locale.cjk_tag().map(str::to_owned);
        let serif = fonts.add(FontStack::proportional(vec![FontSpec::Generic(
            GenericFamily::Serif,
        )]));
        debug_assert_eq!(serif, SERIF_FONT_KIND);

        let family = self.font_family.trim();
        let loaded_custom = if !family.is_empty() {
            let spec = font_spec_from_input(family);
            let custom = fonts.add(FontStack::monospaced(vec![spec]));
            debug_assert_eq!(custom, CUSTOM_FONT_KIND);
            Some(family.to_owned())
        } else {
            None
        };
        (fonts, loaded_custom)
    }

    pub fn editor_font(&self, loaded_custom_font: Option<&str>) -> Font {
        let kind = match self.font_preset {
            FontPreset::Monospace => FontKind::Mono,
            FontPreset::SansSerif => FontKind::Ui,
            FontPreset::Serif => SERIF_FONT_KIND,
            FontPreset::Custom => {
                if self.custom_font_loaded(loaded_custom_font) {
                    CUSTOM_FONT_KIND
                } else {
                    FontKind::Mono
                }
            }
        };
        Font::new(kind, f32::from(self.font_size)).weight(FontWeight(self.font_weight))
    }

    pub fn custom_font_loaded(&self, loaded_custom_font: Option<&str>) -> bool {
        let wanted = self.font_family.trim();
        !wanted.is_empty()
            && loaded_custom_font.is_some_and(|loaded| loaded.eq_ignore_ascii_case(wanted))
    }

    pub fn font_restart_needed(&self, loaded_custom_font: Option<&str>) -> bool {
        self.font_preset == FontPreset::Custom
            && !self.font_family.trim().is_empty()
            && !self.custom_font_loaded(loaded_custom_font)
    }
}

pub fn sanitize_line_height(value: f32) -> f32 {
    if !value.is_finite() {
        return LINE_HEIGHT_DEFAULT;
    }
    let clamped = value.clamp(LINE_HEIGHT_MIN, LINE_HEIGHT_MAX);
    (clamped * 20.0).round() / 20.0
}

pub fn font_spec_from_input(input: &str) -> FontSpec {
    let trimmed = input.trim();
    let path = Path::new(trimmed);
    if path.is_file() {
        FontSpec::Path(path.to_path_buf())
    } else {
        FontSpec::Name(trimmed.to_owned())
    }
}

pub fn discover_installed_fonts() -> Vec<String> {
    let mut found = Vec::new();
    for &name in CANDIDATE_FONTS {
        if FontSpec::Name(name.to_owned()).check().is_ok() {
            found.push(name.to_owned());
        }
    }
    found
}

pub fn write_keymap(dir: &Path, keymap: &Keymap) -> io::Result<()> {
    let path = dir.join("keymap.conf");
    let text = commands::serialize_overrides(keymap);
    if text.is_empty() {
        match fs::remove_file(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            other => return other,
        }
    }
    fs::create_dir_all(dir)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    temp.write_all(text.as_bytes())?;
    temp.flush()?;
    temp.persist(path)?;
    Ok(())
}
