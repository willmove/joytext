mod errors;

use cpui::Locale;
use serde::{Deserialize, Serialize};
use std::{
    fmt::{self, Display},
    str::FromStr,
};

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq, Serialize, Deserialize)]
pub enum InterfaceLanguage {
    #[serde(rename = "en")]
    English,
    #[serde(rename = "zh-Hans")]
    SimplifiedChinese,
    #[serde(rename = "zh-Hant")]
    TraditionalChinese,
    #[serde(rename = "ja")]
    Japanese,
    #[serde(rename = "ko")]
    Korean,
    #[serde(rename = "fr")]
    French,
    #[serde(rename = "de")]
    German,
    #[serde(rename = "es")]
    Spanish,
    #[default]
    #[serde(rename = "system", other)]
    System,
}

impl InterfaceLanguage {
    pub const ALL: [Self; 8] = [
        Self::English,
        Self::SimplifiedChinese,
        Self::TraditionalChinese,
        Self::Japanese,
        Self::Korean,
        Self::French,
        Self::German,
        Self::Spanish,
    ];

    pub fn resolve(self) -> Self {
        if self == Self::System {
            cpui::preferred_languages()
                .iter()
                .find_map(|tag| Self::from_tag(tag))
                .unwrap_or(Self::English)
        } else {
            self
        }
    }

    fn from_tag(tag: &str) -> Option<Self> {
        let tag = tag.split(['.', '@']).next()?;
        let mut parts = tag.split(['-', '_']);
        Some(match parts.next()?.to_ascii_lowercase().as_str() {
            "en" => Self::English,
            "zh" => {
                if parts.any(|part| {
                    ["hant", "tw", "hk", "mo"]
                        .iter()
                        .any(|tag| part.eq_ignore_ascii_case(tag))
                }) {
                    Self::TraditionalChinese
                } else {
                    Self::SimplifiedChinese
                }
            }
            "ja" => Self::Japanese,
            "ko" => Self::Korean,
            "fr" => Self::French,
            "de" => Self::German,
            "es" => Self::Spanish,
            _ => return None,
        })
    }

    pub fn name(self, current: Self) -> &'static str {
        match self {
            Self::System => current.text(Message::FollowSystem),
            Self::English => "English",
            Self::SimplifiedChinese => "简体中文",
            Self::TraditionalChinese => "繁體中文",
            Self::Japanese => "日本語",
            Self::Korean => "한국어",
            Self::French => "Français",
            Self::German => "Deutsch",
            Self::Spanish => "Español",
        }
    }

    pub fn cjk_tag(self) -> Option<&'static str> {
        match self {
            Self::SimplifiedChinese => Some("zh-CN"),
            Self::TraditionalChinese => Some("zh-TW"),
            Self::Japanese => Some("ja"),
            Self::Korean => Some("ko"),
            _ => None,
        }
    }

    pub fn cpui(self) -> Locale {
        let mut locale = match self {
            Self::SimplifiedChinese => Locale::zh_cn(),
            Self::TraditionalChinese => Locale::zh_tw(),
            Self::Japanese => Locale::ja(),
            Self::Korean => Locale::ko(),
            _ => Locale::en(),
        };
        locale.ok = self.text(Message::Ok);
        locale.cancel = self.text(Message::Cancel);
        locale.cut = self.text(Message::Cut);
        locale.copy = self.text(Message::Copy);
        locale.paste = self.text(Message::Paste);
        locale.select_all = self.text(Message::SelectAll);
        locale.clear = self.text(Message::Clear);
        locale.close = self.text(Message::Close);
        locale.search = self.text(Message::SearchLabel);
        locale.no_results = self.text(Message::NoMatches);
        locale.open_file = self.text(Message::OpenTextFile);
        locale.open_folder = self.text(Message::SelectSearchDirectory);
        locale.save_file = self.text(Message::SaveTextFile);
        locale
    }

    pub fn text(self, message: Message) -> &'static str {
        let index = match self {
            Self::System | Self::English => 0,
            Self::SimplifiedChinese => 1,
            Self::TraditionalChinese => 2,
            Self::Japanese => 3,
            Self::Korean => 4,
            Self::French => 5,
            Self::German => 6,
            Self::Spanish => 7,
        };
        message.translations()[index]
    }

    pub fn format<'a>(self, message: Message, args: &'a [&'a dyn Display]) -> impl Display + 'a {
        let template = self.text(message);
        fmt::from_fn(move |f| {
            let mut pieces = template.split('{');
            f.write_str(pieces.next().unwrap_or_default())?;
            for piece in pieces {
                let (index, rest) = piece.split_once('}').ok_or(fmt::Error)?;
                let index = usize::from_str(index).map_err(|_| fmt::Error)?;
                write!(f, "{}{rest}", args.get(index).ok_or(fmt::Error)?)?;
            }
            Ok(())
        })
    }
}

macro_rules! messages {
    ($($(#[$attr:meta])* $id:ident => [$($translation:literal),+ $(,)?];)+) => {
        #[derive(Clone, Copy, Debug)]
        pub enum Message { $($(#[$attr])* $id),+ }
        impl Message {
            #[cfg(test)]
            const ALL: &[Self] = &[$($(#[$attr])* Self::$id),+];

            const fn translations(self) -> [&'static str; 8] {
                match self { $($(#[$attr])* Self::$id => [$($translation),+],)+ }
            }
        }
    };
}

include!("messages.rs");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translations_supply_the_same_arguments() {
        fn placeholders(template: &str) -> Vec<usize> {
            let mut positions = template
                .split('{')
                .skip(1)
                .map(|part| part.split_once('}').unwrap().0.parse().unwrap())
                .collect::<Vec<_>>();
            positions.sort_unstable();
            positions.dedup();
            positions
        }
        for &message in Message::ALL {
            let baseline = placeholders(InterfaceLanguage::English.text(message));
            for language in InterfaceLanguage::ALL {
                let text = language.text(message);
                assert!(!text.is_empty());
                assert_eq!(placeholders(text), baseline, "{language:?} {message:?}");
            }
        }
    }

    #[test]
    fn matches_regional_system_language_tags() {
        use InterfaceLanguage::*;
        for (tag, language) in [
            ("zh_HK.UTF-8", TraditionalChinese),
            ("ZH-HANT", TraditionalChinese),
            ("zh-Hans-CN", SimplifiedChinese),
            ("fr-CA", French),
            ("de_AT", German),
            ("es-419", Spanish),
            ("en-GB", English),
            ("ja-JP", Japanese),
            ("ko-KR", Korean),
        ] {
            assert_eq!(InterfaceLanguage::from_tag(tag), Some(language));
        }
        assert_eq!(InterfaceLanguage::from_tag("pt-BR"), None);
    }
}
