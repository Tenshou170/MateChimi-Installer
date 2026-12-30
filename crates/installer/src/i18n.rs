use serde_json::Value;
use std::collections::HashMap;
use std::sync::{LazyLock, RwLock};

pub struct LocaleEntry {
    pub code: &'static str,
    pub label: &'static str,
    json: &'static str,
}

pub const LOCALES: &[LocaleEntry] = &[
    LocaleEntry { code: "en", label: "English", json: include_str!("../../../locales/en.json") },
    LocaleEntry { code: "es", label: "Español", json: include_str!("../../../locales/es.json") },
    LocaleEntry { code: "fil", label: "Filipino", json: include_str!("../../../locales/fil.json") },
    LocaleEntry { code: "id", label: "Bahasa Indonesia", json: include_str!("../../../locales/id.json") },
    LocaleEntry { code: "ja", label: "日本語", json: include_str!("../../../locales/ja.json") },
    LocaleEntry { code: "ko", label: "한국어", json: include_str!("../../../locales/ko.json") },
    LocaleEntry { code: "pt-br", label: "Português (BR)", json: include_str!("../../../locales/pt-br.json") },
    LocaleEntry { code: "ru", label: "Русский", json: include_str!("../../../locales/ru.json") },
    LocaleEntry { code: "vi", label: "Tiếng Việt", json: include_str!("../../../locales/vi.json") },
    LocaleEntry { code: "zh-cn", label: "简体中文", json: include_str!("../../../locales/zh-cn.json") },
    LocaleEntry { code: "zh-tw", label: "繁體中文", json: include_str!("../../../locales/zh-tw.json") },
];

static PARSED: LazyLock<HashMap<&'static str, HashMap<String, String>>> = LazyLock::new(|| {
    let mut map = HashMap::new();
    for entry in LOCALES {
        let mut flat = HashMap::new();
        if let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(entry.json) {
            for (k, v) in obj {
                if let Some(s) = v.as_str() {
                    flat.insert(k, s.to_owned());
                }
            }
        }
        map.insert(entry.code, flat);
    }
    map
});

static CURRENT: LazyLock<RwLock<&'static str>> = LazyLock::new(|| RwLock::new("en"));

pub fn current_locale() -> &'static str {
    *CURRENT.read().unwrap_or_else(|e| e.into_inner())
}

pub fn set_locale(code: &str) {
    let target = LOCALES
        .iter()
        .find(|l| l.code.eq_ignore_ascii_case(code))
        .map(|l| l.code)
        .unwrap_or("en");
    *CURRENT.write().unwrap_or_else(|e| e.into_inner()) = target;
}

pub fn init_system_locale() {
    let detected = system_locale_name();
    let lower = detected.to_ascii_lowercase();
    let matched = if lower.starts_with("zh-tw") || lower.starts_with("zh-hk") || lower.starts_with("zh-hant") {
        "zh-tw"
    } else if lower.starts_with("zh") {
        "zh-cn"
    } else if lower.starts_with("pt") {
        "pt-br"
    } else if lower.starts_with("ja") {
        "ja"
    } else if lower.starts_with("ko") {
        "ko"
    } else if lower.starts_with("es") {
        "es"
    } else if lower.starts_with("fil") || lower.starts_with("tl") {
        "fil"
    } else if lower.starts_with("id") {
        "id"
    } else if lower.starts_with("ru") {
        "ru"
    } else if lower.starts_with("vi") {
        "vi"
    } else {
        "en"
    };
    set_locale(matched);
}

#[cfg(target_os = "windows")]
fn system_locale_name() -> String {
    use windows::Win32::Globalization::GetUserDefaultLocaleName;
    let mut buf = [0u16; 85];
    let len = unsafe { GetUserDefaultLocaleName(&mut buf) };
    if len > 1 {
        String::from_utf16_lossy(&buf[..(len - 1) as usize])
    } else {
        "en".to_owned()
    }
}

#[cfg(not(target_os = "windows"))]
fn system_locale_name() -> String {
    std::env::var("LC_ALL")
        .or_else(|_| std::env::var("LANG"))
        .unwrap_or_else(|_| "en".to_owned())
}

pub fn tr(key: &str) -> String {
    let code = current_locale();
    if let Some(s) = PARSED.get(code).and_then(|m| m.get(key)) {
        return s.clone();
    }
    PARSED
        .get("en")
        .and_then(|m| m.get(key))
        .cloned()
        .unwrap_or_else(|| key.to_owned())
}

pub fn tr_fmt(key: &str, args: &[(&str, &str)]) -> String {
    let mut out = tr(key);
    for (k, v) in args {
        out = out.replace(&format!("{{{k}}}"), v);
    }
    out
}
