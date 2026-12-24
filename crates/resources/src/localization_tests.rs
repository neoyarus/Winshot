use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use regex::Regex;
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

use super::*;

const QUOTED: &str = r#""((?:[^"\\]|\\.)*)""#;

/// Words that look like they lost their accents, as counted in the tables macshot ships.
const DIACRITIC_BUDGET: &[(&str, usize)] = &[
    ("ca", 2),
    ("cs", 17),
    ("es", 0),
    ("fr", 6),
    ("hr", 1),
    ("pl", 0),
    ("pt", 1),
    ("pt-BR", 1),
    ("ro", 45),
    ("sk", 3),
    ("sv", 1),
    ("tr", 6),
    ("vi", 33),
];

const VALID_PLAIN_WORDS: &[(&str, &[&str])] = &[
    ("vi", &["trong", "thay"]),
    ("pl", &["linie", "edycje", "aplikacje"]),
    ("es", &["video", "esta"]),
    ("pt", &["esta"]),
    ("pt-BR", &["esta"]),
    ("ca", &["copia"]),
    ("fr", &["enregistre"]),
    ("sv", &["andra", "fast"]),
    ("tr", &["imleci"]),
    ("ro", &["comanda", "scara", "continua"]),
];

fn tables() -> BTreeMap<&'static str, HashMap<String, String>> {
    LANGUAGES
        .iter()
        .map(|(code, _)| (*code, parse_strings(source(code).unwrap())))
        .collect()
}

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn shipped_locales_match_the_language_picker() {
    let files: BTreeSet<String> =
        fs::read_dir(repository().join("src/Winshot/Resources/Localization"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|e| e == "strings"))
            .map(|path| path.file_stem().unwrap().to_str().unwrap().to_owned())
            .collect();
    let codes: BTreeSet<String> = LANGUAGES
        .iter()
        .map(|(code, _)| (*code).to_owned())
        .collect();
    assert_eq!(LANGUAGES.len(), 40);
    assert_eq!(files, codes);
    assert!(LANGUAGES.iter().all(|(_, name)| !name.trim().is_empty()));
}

fn collect_sources(directory: &Path, extension: &str, sources: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for path in entries.flatten().map(|entry| entry.path()) {
        if path.is_dir() {
            if !path
                .file_name()
                .is_some_and(|name| name == "obj" || name == "bin" || name == "target")
            {
                collect_sources(&path, extension, sources);
            }
        } else if path.extension().is_some_and(|e| e == extension) {
            sources.extend(fs::read_to_string(path));
        }
    }
}

#[test]
fn every_localized_source_key_in_english_is_present_in_every_locale() {
    let mut sources = Vec::new();
    collect_sources(&repository().join("crates"), "rs", &mut sources);
    let call = Regex::new(&format!(r"\b(?:tr|tr_format)\s*\(\s*{QUOTED}")).unwrap();
    let mut keys = BTreeSet::new();
    for text in &sources {
        for found in call.captures_iter(text) {
            keys.extend(parse_strings(&format!("\"{}\" = \"\";", &found[1])).into_keys());
        }
    }

    let tables = tables();
    keys.retain(|key| tables["en"].contains_key(key));
    assert!(!keys.is_empty());
    let missing: Vec<String> = tables
        .iter()
        .flat_map(|(locale, table)| {
            keys.iter()
                .filter(|key| !table.contains_key(*key))
                .map(move |key| format!("{locale}: {key}"))
        })
        .collect();
    assert!(missing.is_empty(), "{missing:#?}");
}

#[test]
fn translations_are_nonempty_and_preserve_format_placeholders() {
    let placeholder =
        Regex::new(r"%(?:\d+\$)?[-+ #0]*[\d.*]*(?:hh|h|ll|l|q|L|z|t|j)?[@dDiuUxXoOfeEgGcCsSpaAF%]")
            .unwrap();
    let placeholders = |text: &str| {
        let mut found: Vec<String> = placeholder
            .find_iter(text)
            .map(|m| m.as_str().to_owned())
            .collect();
        found.sort();
        found
    };
    let tables = tables();
    let mut problems = Vec::new();
    for (locale, table) in &tables {
        for (key, value) in table {
            if value.trim().is_empty() {
                problems.push(format!("{locale}: {key} is empty"));
            }
            if tables["en"]
                .get(key)
                .is_some_and(|english| placeholders(english) != placeholders(value))
            {
                problems.push(format!("{locale}: {key} changes format placeholders"));
            }
        }
    }
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn all_strings_tables_parse_without_duplicate_declarations() {
    let declaration = Regex::new(&format!(r"(?m)^\s*{QUOTED}\s*=")).unwrap();
    for (locale, table) in tables() {
        let mut declared: Vec<String> = declaration
            .captures_iter(source(locale).unwrap())
            .flat_map(|found| parse_strings(&format!("\"{}\" = \"\";", &found[1])).into_keys())
            .collect();
        let mut parsed: Vec<String> = table.into_keys().collect();
        declared.sort();
        parsed.sort();
        assert_eq!(declared, parsed, "{locale}");
    }
}

fn diacritic_suspects<'a>(
    locale: &str,
    values: impl IntoIterator<Item = &'a str>,
) -> BTreeMap<String, usize> {
    let words = Regex::new(r"\p{L}[\p{L}\p{M}]*").unwrap();
    let mut accented = HashSet::new();
    let mut plain = BTreeMap::new();
    for word in values
        .into_iter()
        .flat_map(|value| words.find_iter(value))
        .map(|m| m.as_str())
    {
        if word.graphemes(true).count() < 4 {
            continue;
        }
        if word.is_ascii() {
            *plain.entry(word.to_ascii_lowercase()).or_insert(0) += 1;
        } else {
            let base: String = word
                .nfd()
                .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
                .collect();
            accented.insert(base.to_lowercase());
        }
    }
    let valid = VALID_PLAIN_WORDS
        .iter()
        .find(|(code, _)| *code == locale)
        .map_or(&[][..], |(_, words)| words);
    plain.retain(|word, _| accented.contains(word) && !valid.contains(&word.as_str()));
    plain
}

#[test]
fn translations_stay_within_their_diacritic_budgets() {
    for (locale, table) in tables().into_iter().filter(|(locale, _)| *locale != "en") {
        let suspects = diacritic_suspects(locale, table.values().map(String::as_str));
        let budget = DIACRITIC_BUDGET
            .iter()
            .find(|(code, _)| *code == locale)
            .map_or(0, |(_, budget)| *budget);
        assert_eq!(
            suspects.values().sum::<usize>(),
            budget,
            "{locale}: {suspects:?}"
        );
    }
}

#[test]
fn regional_spellings_and_homographs_do_not_hide_other_damage() {
    for (locale, values, expected) in [
        ("vi", ["trong trống", "binh bình"], "binh"),
        ("es", ["video vídeo", "camara cámara"], "camara"),
    ] {
        let suspects = diacritic_suspects(locale, values);
        assert_eq!(suspects.into_keys().collect::<Vec<_>>(), [expected]);
    }
}

#[test]
fn parser_handles_comments_escapes_and_malformed_entries() {
    let parsed = parse_strings(concat!(
        "\u{feff}/* \"no\" = \"no\"; */ // \"no\" = \"no\";\n",
        r#""a\"b" = "x\n\t\\y"; "smile" /* c */ = "\UD83D\uDE00\U2026" ;"#,
        r#" "bad" "skipped"; "bad2" = ; junk "last" = "é""#,
    ));
    let expected = [("a\"b", "x\n\t\\y"), ("smile", "😀…"), ("last", "é")];
    assert_eq!(
        parsed,
        expected.map(|(k, v)| (k.to_owned(), v.to_owned())).into()
    );
    assert!(parse_strings("/* unterminated").is_empty());
    assert!(parse_strings("\"unterminated").is_empty());
    assert!(parse_strings("\"k\" = \"\\Ué\"").contains_key("k"));
}

#[test]
fn preferred_languages_resolve_to_shipped_locales() {
    for (preferred, expected) in [
        (&["de-AT"][..], "de"),
        (&["PT-br"], "pt-BR"),
        (&["pt-PT"], "pt"),
        (&["en-US", "fr-FR"], "en"),
        (&["xx-YY", "fr-CA"], "fr"),
        (&["zh-Hans-CN"], "zh-Hans"),
        (&["zh-Hant-HK"], "zh-Hant"),
        (&["zh-CN"], "zh-Hans"),
        (&["zh-SG"], "zh-Hans"),
        (&["zh-TW"], "zh-Hant"),
        (&["zh_HK"], "zh-Hant"),
        (&["zh"], "zh-Hans"),
        (&["nn-NO"], "nb"),
        (&["no"], "nb"),
        (&["fil-PH"], "fil"),
        (&["sr-Latn-RS"], "sr"),
        (&["xx"], "en"),
        (&[""], "en"),
        (&[], "en"),
    ] {
        assert_eq!(first_supported(preferred), expected, "{preferred:?}");
    }
}

#[cfg(windows)]
#[test]
fn windows_reports_the_users_languages() {
    let languages = system_languages();
    assert!(!languages.is_empty());
    assert!(
        languages
            .iter()
            .all(|tag| !tag.is_empty() && !tag.contains('\0')),
        "{languages:?}"
    );
}

#[test]
fn catalogs_translate_fall_back_and_adapt() {
    let german = Catalog::load("de");
    assert_eq!(german.get("Copy"), "Kopieren");
    assert_eq!(
        german.get("Unknown macshot key ⌘K"),
        "Unknown Winshot key Ctrl+K"
    );
    let english = Catalog::load("en");
    assert_eq!(english.get("Quick Look"), "Preview");
    for (code, _) in LANGUAGES {
        let catalog = Catalog::load(code);
        for (key, value) in &catalog.strings {
            assert!(!value.contains("macshot"), "{code}: {key}");
            assert!(!value.contains(['⌘', '⌥', '⌃', '⇧']), "{code}: {key}");
        }
    }
}

/// The only unit test that changes the process-wide language.
#[test]
fn selecting_a_language_changes_every_lookup() {
    select_language("AR");
    assert_eq!(language(), "ar");
    assert!(is_right_to_left());
    select_language("ja");
    assert_eq!(tr("Copy"), "コピー");
    assert!(!is_right_to_left());
    select_language("not-a-language");
    assert_eq!(language(), "en");
    assert_eq!(tr_format("%d seconds", &[3.into()]), "3 seconds");
    for system in ["", "system"] {
        select_language("ja");
        select_language(system);
        assert_eq!(language(), first_supported(system_languages()));
    }
}
