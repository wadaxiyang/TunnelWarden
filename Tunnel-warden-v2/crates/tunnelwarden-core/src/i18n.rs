// Copyright (C) 2026 Wilson Glasser and Oryxis contributors
// SPDX-License-Identifier: AGPL-3.0-or-later
// Source: crates/oryxis-app/src/i18n/mod.rs (detect_os_language)
// Oryxis 16ad2af83b424780ff60b6420a6c20a3b30c7143.
// Modified 2026-10-14: two-language application setting, primary OS locale only,
// shared JSON presentation catalog; no global mutable language or iced glue.
// Modified 2026-12-10: relocate catalog into tunnelwarden-core/locales and add
// parameter/pattern message translation for the native CPUI frontend.
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, sync::OnceLock};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    #[default]
    #[serde(rename = "system")]
    System,
    #[serde(rename = "en")]
    English,
    #[serde(rename = "zh-CN")]
    Chinese,
}

impl Language {
    pub fn for_locale(locale: &str) -> Self {
        if locale
            .split(['-', '_', '.'])
            .next()
            .is_some_and(|s| s.eq_ignore_ascii_case("zh"))
        {
            Self::Chinese
        } else {
            Self::English
        }
    }

    pub fn resolved(self) -> Self {
        match self {
            Self::System => detect_os_language(),
            other => other,
        }
    }
}

/// Like Oryxis, cache the OS baseline for the process. Only the primary locale
/// is considered: non-Chinese systems use English, even with Chinese secondary.
pub fn detect_os_language() -> Language {
    static DETECTED: OnceLock<Language> = OnceLock::new();
    *DETECTED.get_or_init(|| {
        sys_locale::get_locale()
            .map(|tag| Language::for_locale(&tag))
            .unwrap_or(Language::English)
    })
}

fn chinese_catalog() -> &'static HashMap<String, String> {
    static CHINESE: OnceLock<HashMap<String, String>> = OnceLock::new();
    CHINESE.get_or_init(|| {
        serde_json::from_str(include_str!("../locales/zh-CN.json"))
            .expect("valid translation catalog")
    })
}

struct MessagePattern {
    regex: Regex,
    names: Vec<String>,
    translated: String,
}

fn chinese_patterns() -> &'static [MessagePattern] {
    static PATTERNS: OnceLock<Vec<MessagePattern>> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        let placeholder = Regex::new(r"\\\{(\w+)\\\}").expect("valid placeholder regex");
        let mut list = Vec::new();
        for (key, translated) in chinese_catalog() {
            if !key.contains('{') {
                continue;
            }
            let escaped = regex::escape(key);
            let mut names = Vec::new();
            let mut source = String::with_capacity(escaped.len() + 8);
            source.push_str("(?s)^");
            let mut last = 0;
            for cap in placeholder.captures_iter(&escaped) {
                let m = cap.get(0).unwrap();
                source.push_str(&escaped[last..m.start()]);
                source.push_str("(.+?)");
                names.push(cap[1].to_string());
                last = m.end();
            }
            source.push_str(&escaped[last..]);
            source.push('$');
            if let Ok(regex) = Regex::new(&source) {
                list.push(MessagePattern {
                    regex,
                    names,
                    translated: translated.clone(),
                });
            }
        }
        list
    })
}

fn translate_pattern(key: &str, depth: usize) -> String {
    if let Some(exact) = chinese_catalog().get(key) {
        return exact.clone();
    }
    if depth > 4 {
        return key.to_string();
    }
    for pattern in chinese_patterns() {
        let Some(captures) = pattern.regex.captures(key) else {
            continue;
        };
        let mut out = pattern.translated.clone();
        for (idx, name) in pattern.names.iter().enumerate() {
            let Some(val) = captures.get(idx + 1).map(|m| m.as_str()) else {
                continue;
            };
            let rendered = if matches!(name.as_str(), "error" | "message" | "label") {
                translate_pattern(val, depth + 1)
            } else {
                val.to_string()
            };
            out = out.replace(&format!("{{{name}}}"), &rendered);
        }
        return out;
    }
    key.to_string()
}

pub fn text(language: Language, english: &str) -> &str {
    if language.resolved() != Language::Chinese {
        return english;
    }
    chinese_catalog()
        .get(english)
        .map(String::as_str)
        .unwrap_or(english)
}

/// Translate an application-owned or parameterized message; unknown diagnostics pass through.
pub fn translate(language: Language, key: &str) -> String {
    if language.resolved() != Language::Chinese {
        return key.to_string();
    }
    translate_pattern(key, 0)
}

/// Translate a template and substitute `{name}` placeholders.
pub fn translate_with(language: Language, key: &str, params: &[(&str, &str)]) -> String {
    let mut template = if language.resolved() == Language::Chinese {
        translate_pattern(key, 0)
    } else {
        key.to_string()
    };
    for (name, value) in params {
        template = template.replace(&format!("{{{name}}}"), value);
    }
    template
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primary_locale_and_explicit_choices() {
        for tag in ["zh", "zh-CN", "zh-TW", "zh-Hant-HK", "ZH_cn.UTF-8"] {
            assert_eq!(Language::for_locale(tag), Language::Chinese);
        }
        for tag in ["en-US", "ja-JP", "de-DE", "", "zho", "fr-CH"] {
            assert_eq!(Language::for_locale(tag), Language::English);
        }
        assert_eq!(Language::English.resolved(), Language::English);
        assert_eq!(Language::Chinese.resolved(), Language::Chinese);
        assert_eq!(text(Language::Chinese, "Start"), "启动");
        assert_eq!(text(Language::English, "Start"), "Start");
        assert_eq!(
            text(Language::Chinese, "Unmodified SSH diagnostic"),
            "Unmodified SSH diagnostic"
        );
        assert_eq!(
            translate(Language::Chinese, "Host name is required"),
            "请填写主机名称"
        );
        assert_eq!(
            translate_with(Language::Chinese, "{count} running", &[("count", "3")]),
            "3 个运行中"
        );
    }
}
