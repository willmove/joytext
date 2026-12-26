use super::{commands, i18n::InterfaceLanguage};
use cpui::{
    Appearance, Font, FontKind, FontSet, FontSpec, FontStack, FontWeight, GenericFamily, Keymap,
};
use joytext::document::{Encoding, Eol};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

pub const FONT_SIZE_MIN: u16 = 10;
pub const FONT_SIZE_MAX: u16 = 36;
pub const FONT_SIZE_DEFAULT: u16 = 14;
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
    pub preview_sync_scroll: bool,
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
            preview_sync_scroll: true,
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

    /// The fonts to open the window with: those of [`Self::build_font_set`], or the same with
    /// reserve fonts when the system fonts they need cannot be opened. CPUI stops without a
    /// font, as after a damaged fontconfig cache. `true` when the reserves are in use.
    pub fn startup_font_set(&self, locale: InterfaceLanguage) -> (FontSet, Option<String>, bool) {
        let (mut fonts, loaded) = self.build_font_set(locale);
        if fonts_open(&fonts) {
            return (fonts, loaded, false);
        }
        fonts.mono = reserve_fonts(true);
        fonts.ui = reserve_fonts(false);
        (fonts, loaded, true)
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

/// The font bundled with JoyText, drawn when no system font opens. Its license is in
/// `assets/fonts/LICENSE.txt`.
const RESERVE_FONT: &[u8] = include_bytes!("../../assets/fonts/DejaVuSansMono.ttf");

/// For the monospaced and the interface text: families that systems and desktops ship with,
/// and the files CPUI names as fixed candidates. The first found comes before the bundled font.
const RESERVE_FAMILIES: [&[&str]; 2] = [
    &[
        "DejaVu Sans Mono",
        "Noto Sans Mono",
        "Liberation Mono",
        "Ubuntu Mono",
        "Cascadia Mono",
        "Consolas",
        "Menlo",
    ],
    &[
        "DejaVu Sans",
        "Noto Sans",
        "Liberation Sans",
        "Ubuntu",
        "Cantarell",
        "Segoe UI",
        "Helvetica",
    ],
];
const RESERVE_FILES: [&[&str]; 2] = [
    &[
        "DejaVuSansMono.ttf",
        "NotoSansMono-Regular.ttf",
        "LiberationMono-Regular.ttf",
        "consola.ttf",
        "Menlo.ttc",
    ],
    &[
        "DejaVuSans.ttf",
        "NotoSans-Regular.ttf",
        "LiberationSans-Regular.ttf",
        "segoeui.ttf",
        "SFNS.ttf",
    ],
];

/// The reserve font file called `name`, when that is one.
fn reserve_file(name: &str) -> Option<&'static str> {
    RESERVE_FILES
        .iter()
        .flat_map(|files| files.iter())
        .copied()
        .find(|file| *file == name)
}

/// Whether CPUI can open the fonts of `fonts`, as it checks before drawing a window.
pub(super) fn fonts_open(fonts: &FontSet) -> bool {
    cpui::Offscreen::with_fonts(1.0, 1.0, 1.0, fonts).is_ok()
}

/// The fonts an editor starts with on this machine: the system's, or the reserves where none
/// opens. Tests draw with them, so that a damaged font setup fails no test but the app's own
/// fallback.
#[cfg(test)]
pub(super) fn start_fonts() -> FontSet {
    Settings::default()
        .startup_font_set(InterfaceLanguage::English)
        .0
}

/// The fonts tried in order when the system's own cannot be opened: families it may still
/// name, their files in the usual font folders, and at the end the bundled font, which opens
/// everywhere. CPUI keeps the first 16 of a list, so that font stays within them.
pub(super) fn reserve_fonts(monospaced: bool) -> Vec<FontSpec> {
    let index = usize::from(!monospaced);
    let mut specs: Vec<FontSpec> = RESERVE_FAMILIES[index]
        .iter()
        .map(|&family| FontSpec::Name(family.to_owned()))
        .collect();
    let files = font_files();
    specs.extend(
        RESERVE_FILES[index]
            .iter()
            .filter_map(|name| files.get(*name))
            .map(|path| FontSpec::Path(path.clone())),
    );
    specs.push(FontSpec::Bytes(RESERVE_FONT));
    specs
}

/// The folders where systems keep fonts, the user's included.
fn font_folders() -> Vec<PathBuf> {
    let mut folders = vec![
        PathBuf::from("/usr/share/fonts"),
        PathBuf::from("/usr/local/share/fonts"),
    ];
    // Where the fonts a user installs are kept.
    #[cfg(target_os = "linux")]
    {
        folders.extend(dirs::data_dir().map(|data| data.join("fonts")));
        folders.extend(dirs::home_dir().map(|home| home.join(".fonts")));
    }
    #[cfg(target_os = "macos")]
    folders.extend(
        [
            dirs::home_dir().map(|home| home.join("Library").join("Fonts")),
            Some(PathBuf::from("/System/Library/Fonts")),
            Some(PathBuf::from("/Library/Fonts")),
        ]
        .into_iter()
        .flatten(),
    );
    #[cfg(windows)]
    folders.extend(
        [
            std::env::var_os("SystemRoot").map(|root| Path::new(&root).join("Fonts")),
            dirs::data_local_dir().map(|data| data.join("Microsoft").join("Windows").join("Fonts")),
        ]
        .into_iter()
        .flatten(),
    );
    folders
}

/// The reserve font files by name, in the font folders two levels down at most. Only read
/// when the reserves are needed, so a large collection costs nothing otherwise.
fn font_files() -> HashMap<&'static str, PathBuf> {
    const VISITS: usize = 4096;
    let mut found = HashMap::new();
    let mut pending: Vec<(PathBuf, u8)> =
        font_folders().into_iter().map(|path| (path, 0)).collect();
    let mut visits = 0;
    while let Some((folder, depth)) = pending.pop() {
        let Ok(entries) = fs::read_dir(folder) else {
            continue;
        };
        for entry in entries.flatten() {
            visits += 1;
            if visits > VISITS {
                return found;
            }
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if depth < 2 {
                    pending.push((path, depth + 1));
                }
            } else if kind.is_file()
                && let Some(name) = path.file_name().and_then(|name| name.to_str())
                && let Some(wanted) = reserve_file(name)
                && !found.contains_key(wanted)
            {
                found.insert(wanted, path.clone());
            }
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
