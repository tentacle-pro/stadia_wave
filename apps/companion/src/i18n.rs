use nsh_core::prelude::Signal;
use nsh_core::storage::Storage;
use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

const STORAGE_KEY: &str = "ui.locale";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[repr(u8)]
pub enum Locale {
    #[default]
    En = 0,
    ZhHans = 1,
}

impl Locale {
    pub const ALL: &'static [Locale] = &[Locale::En, Locale::ZhHans];

    pub const fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::ZhHans => "zh-Hans",
        }
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::En => "EN",
            Self::ZhHans => "中文",
        }
    }

    #[allow(dead_code)]
    pub const fn native_name(self) -> &'static str {
        match self {
            Self::En => "English",
            Self::ZhHans => "简体中文",
        }
    }

    pub fn from_code(raw: &str) -> Option<Self> {
        let norm = raw.trim().to_ascii_lowercase();
        match norm.as_str() {
            "en" | "en-us" | "en-gb" => Some(Self::En),
            "zh" | "zh-hans" | "zh-cn" | "zh-sg" => Some(Self::ZhHans),
            _ => None,
        }
    }

    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::ZhHans,
            _ => Self::En,
        }
    }
}

static CURRENT_LOCALE: AtomicU8 = AtomicU8::new(Locale::En as u8);

static EN_MAP: OnceLock<HashMap<String, String>> = OnceLock::new();
static ZH_HANS_MAP: OnceLock<HashMap<String, String>> = OnceLock::new();

fn parse_locale_json(raw: &str) -> HashMap<String, String> {
    serde_json::from_str::<HashMap<String, String>>(raw).unwrap_or_default()
}

fn map_for(locale: Locale) -> &'static HashMap<String, String> {
    match locale {
        Locale::En => EN_MAP.get_or_init(|| parse_locale_json(include_str!("../locales/en.json"))),
        Locale::ZhHans => {
            ZH_HANS_MAP.get_or_init(|| parse_locale_json(include_str!("../locales/zh-Hans.json")))
        }
    }
}

pub fn init_locale() -> Locale {
    let locale = Storage::get_item(STORAGE_KEY)
        .and_then(|s| Locale::from_code(&s))
        .unwrap_or(Locale::En);
    CURRENT_LOCALE.store(locale as u8, Ordering::Relaxed);
    locale
}

pub fn current_locale() -> Locale {
    Locale::from_u8(CURRENT_LOCALE.load(Ordering::Relaxed))
}

pub fn set_locale(locale: Locale) {
    CURRENT_LOCALE.store(locale as u8, Ordering::Relaxed);
    let _ = Storage::set_item(STORAGE_KEY, locale.code());
}

pub fn t_for(locale: Locale, key: &str) -> &str {
    if let Some(val) = map_for(locale).get(key) {
        return val.as_str();
    }
    if locale != Locale::En
        && let Some(val) = map_for(Locale::En).get(key)
    {
        return val.as_str();
    }
    key
}

pub fn t(key: &str) -> &str {
    t_for(current_locale(), key)
}

pub fn tr(locale: Signal<Locale>, key: &str) -> String {
    t_for(locale.get(), key).to_string()
}

pub fn tf_for(locale: Locale, key: &str, args: &[(&str, &str)]) -> String {
    let mut out = t_for(locale, key).to_string();
    for (name, value) in args {
        let needle = format!("{{{name}}}");
        out = out.replace(&needle, value);
    }
    out
}

pub fn tf(key: &str, args: &[(&str, &str)]) -> String {
    tf_for(current_locale(), key, args)
}

pub fn tfr(locale: Signal<Locale>, key: &str, args: &[(&str, &str)]) -> String {
    tf_for(locale.get(), key, args)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn extract_placeholders(s: &str) -> BTreeSet<String> {
        let mut set = BTreeSet::new();
        let mut rest = s;
        while let Some(start) = rest.find('{') {
            if let Some(end) = rest[start + 1..].find('}') {
                let name = &rest[start + 1..start + 1 + end];
                if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                    set.insert(name.to_string());
                }
                rest = &rest[start + 1 + end + 1..];
            } else {
                break;
            }
        }
        set
    }

    #[test]
    fn locale_defaults_to_english() {
        assert_eq!(Locale::default(), Locale::En);
        assert_eq!(Locale::from_code("en"), Some(Locale::En));
        assert_eq!(Locale::from_code("zh-Hans"), Some(Locale::ZhHans));
        assert_eq!(Locale::from_code("zh-CN"), Some(Locale::ZhHans));
    }

    #[test]
    fn key_parity_and_placeholders_match() {
        let en = map_for(Locale::En);
        assert!(!en.is_empty(), "en.json must not be empty");
        for &loc in Locale::ALL {
            if loc == Locale::En {
                continue;
            }
            let target = map_for(loc);
            let missing: Vec<&String> = en.keys().filter(|k| !target.contains_key(*k)).collect();
            let extra: Vec<&String> = target.keys().filter(|k| !en.contains_key(*k)).collect();
            assert!(
                missing.is_empty(),
                "Locale {:?} is missing keys: {:?}",
                loc,
                missing
            );
            assert!(
                extra.is_empty(),
                "Locale {:?} has extra keys: {:?}",
                loc,
                extra
            );
            for (k, en_val) in en {
                let t_val = &target[k];
                let en_ph = extract_placeholders(en_val);
                let t_ph = extract_placeholders(t_val);
                assert_eq!(
                    en_ph, t_ph,
                    "Placeholder mismatch for key '{k}' in {:?}: en={:?}, target={:?}",
                    loc, en_ph, t_ph
                );
            }
        }
    }
}
