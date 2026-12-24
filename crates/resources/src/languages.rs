//! The shipped languages and their embedded `.strings` tables.

macro_rules! languages {
    ($($code:literal => $name:literal,)*) => {
        /// Every shipped locale as `(code, name in that language)`, in picker order.
        ///
        /// "System default" is not a locale, so it is not listed: a picker adds its own first row
        /// and passes `""` to [`select_language`](crate::select_language).
        pub const LANGUAGES: &[(&str, &str)] = &[$(($code, $name),)*];

        /// Raw `.strings` source of a shipped locale.
        pub(crate) fn source(code: &str) -> Option<&'static str> {
            match code {
                $($code => Some(include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../src/Winshot/Resources/Localization/", $code, ".strings"
                ))),)*
                _ => None,
            }
        }
    };
}

languages! {
    "ar" => "العربية",
    "bg" => "Български",
    "bn" => "বাংলা",
    "ca" => "Català",
    "cs" => "Čeština",
    "da" => "Dansk",
    "de" => "Deutsch",
    "el" => "Ελληνικά",
    "en" => "English",
    "es" => "Español",
    "fa" => "فارسی",
    "fi" => "Suomi",
    "fil" => "Filipino",
    "fr" => "Français",
    "he" => "עברית",
    "hi" => "हिन्दी",
    "hr" => "Hrvatski",
    "hu" => "Magyar",
    "id" => "Bahasa Indonesia",
    "it" => "Italiano",
    "ja" => "日本語",
    "ko" => "한국어",
    "ms" => "Bahasa Melayu",
    "nb" => "Norsk bokmål",
    "nl" => "Nederlands",
    "pl" => "Polski",
    "pt" => "Português",
    "pt-BR" => "Português (Brasil)",
    "ro" => "Română",
    "ru" => "Русский",
    "sk" => "Slovenčina",
    "sr" => "Српски",
    "sv" => "Svenska",
    "ta" => "தமிழ்",
    "th" => "ไทย",
    "tr" => "Türkçe",
    "uk" => "Українська",
    "vi" => "Tiếng Việt",
    "zh-Hans" => "简体中文",
    "zh-Hant" => "繁體中文",
}
