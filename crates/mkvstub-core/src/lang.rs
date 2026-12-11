//! Language validation and normalisation for track and tag languages.
//!
//! Accepts ISO 639-1 (`ja`), ISO 639-2/B or /T (`ger`, `deu`), ISO 639-3
//! (`enm`) and BCP-47 tags (`pt-BR`). The result says what to write to
//! Matroska's legacy ISO 639-2 element and, when that can't express the
//! language fully, the BCP-47 element.

use std::str::FromStr;

use oxilangtag::{LanguageTag, LanguageTagParseError};
use rust_iso639::LanguageCode;
use thiserror::Error;

/// A validated language.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Language {
    iso639_2: &'static str,
    bcp47: Option<String>,
}

/// A language that couldn't be parsed or isn't a known language.
#[derive(Debug, Error)]
pub enum LanguageError {
    /// The input isn't a well-formed language tag.
    #[error("invalid language {input:?}")]
    Invalid {
        /// The language as given.
        input: String,
        /// Why it's malformed.
        source: LanguageTagParseError,
    },
    /// The tag is well-formed but its language code isn't in ISO 639.
    #[error("unknown language {code:?}")]
    Unknown {
        /// The unrecognised language code.
        code: String,
    },
}

impl Language {
    /// The undetermined language, `und`.
    pub const UNDETERMINED: Self = Self {
        iso639_2: "und",
        bcp47: None,
    };

    /// The ISO 639-2/B code for Matroska's `Language` and `TagLanguage`
    /// elements. For a language ISO 639-2 doesn't cover, that of its
    /// macrolanguage, as mkvmerge writes: `chi` for Cantonese, `yue`.
    /// Otherwise `und`.
    pub fn iso639_2(&self) -> &str {
        self.iso639_2
    }

    /// The BCP-47 tag for Matroska's `LanguageBCP47` element, needed only
    /// when the ISO 639-2 code can't express the language fully.
    pub fn bcp47(&self) -> Option<&str> {
        self.bcp47.as_deref()
    }

    /// The language as BCP-47 even when ISO 639-2 expresses it fully, with
    /// the shortest code, as mkvmerge writes `TagLanguageBCP47`: `en` for
    /// `eng`.
    pub fn bcp47_always(&self) -> String {
        self.bcp47.clone().unwrap_or_else(|| {
            lookup(self.iso639_2)
                .map_or(self.iso639_2, |code| shortest_code(&code))
                .to_owned()
        })
    }

    /// How the language is written back into a spec.
    pub fn spec_name(&self) -> &str {
        self.bcp47().unwrap_or(self.iso639_2)
    }
}

impl FromStr for Language {
    type Err = LanguageError;

    /// Parses and validates a language code or BCP-47 tag.
    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let tag = LanguageTag::parse_and_normalize(input.trim()).map_err(
            |source| LanguageError::Invalid {
                input: input.to_owned(),
                source,
            },
        )?;
        let primary = tag.primary_language();
        let code = lookup(primary).ok_or_else(|| LanguageError::Unknown {
            code: primary.to_owned(),
        })?;

        // Everything after the primary subtag: script, region, variants...
        let rest = &tag.as_str()[primary.len()..];
        let iso639_2 = if code.code_2b.is_empty() {
            macrolanguage(&code)
                .map(|macrolanguage| macrolanguage.code_2b)
                .filter(|code| !code.is_empty())
                .unwrap_or("und")
        } else {
            code.code_2b
        };
        let bcp47 = (!rest.is_empty() || code.code_2b.is_empty())
            .then(|| format!("{}{rest}", shortest_code(&code)));
        Ok(Self { iso639_2, bcp47 })
    }
}

/// Finds an ISO 639 entry by a 2- or 3-letter code of any part.
fn lookup(code: &str) -> Option<LanguageCode> {
    match code.len() {
        2 => rust_iso639::from_code_1(code),
        3 => rust_iso639::from_code_2b(code)
            .or_else(|| rust_iso639::from_code_2t(code))
            .or_else(|| rust_iso639::from_code_3(code)),
        _ => None,
    }
}

/// The macrolanguage an individual language belongs to, such as Chinese
/// for Cantonese.
///
/// This is slow: `rust_iso639` only maps macrolanguages to their individual
/// languages, not back, so it scans every ISO 639 entry (about 7,900) and
/// each one's individual languages. It's only called for languages ISO
/// 639-2 has no code for, which are rare, so it isn't worth an index.
fn macrolanguage(code: &LanguageCode) -> Option<&'static LanguageCode> {
    let individual = code.code_3;
    rust_iso639::ALL_CODES.iter().find(|macrolanguage| {
        macrolanguage
            .individual_languages
            .iter()
            .any(|language| language.code == individual)
    })
}

/// The shortest code for a language, as BCP-47 requires.
fn shortest_code(code: &LanguageCode) -> &'static str {
    [code.code, code.code_3, code.code_2t]
        .into_iter()
        .find(|c| !c.is_empty())
        .expect("every ISO 639 entry has at least one code")
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use super::*;

    fn parsed(input: &str) -> (&'static str, Option<String>) {
        let lang = input.parse::<Language>().unwrap();
        (lang.iso639_2, lang.bcp47)
    }

    #[test]
    fn plain_codes_of_every_part_agree() {
        for input in ["ja", "jpn", "JA", " ja "] {
            assert_eq!(parsed(input), ("jpn", None), "{input}");
        }
        for input in ["de", "ger", "deu"] {
            assert_eq!(parsed(input), ("ger", None), "{input}");
        }
    }

    #[test]
    fn bcp47_is_always_available_in_its_shortest_form() {
        let bcp47 =
            |input: &str| input.parse::<Language>().unwrap().bcp47_always();
        assert_eq!(bcp47("eng"), "en");
        assert_eq!(bcp47("ger"), "de");
        assert_eq!(bcp47("enm"), "enm");
        assert_eq!(bcp47("pt-BR"), "pt-BR");
    }

    #[test]
    fn iso639_3_codes_in_639_2() {
        assert_eq!(parsed("enm"), ("enm", None));
    }

    #[test]
    fn special_and_collective_codes() {
        assert_eq!(parsed("und"), ("und", None));
        assert_eq!(parsed("zxx"), ("zxx", None));
        assert_eq!(parsed("nai"), ("nai", None));
    }

    #[test]
    fn languages_outside_639_2_need_bcp47() {
        // In ISO 639-2 they're written as their macrolanguage, if any.
        assert_eq!(parsed("yue"), ("chi", Some("yue".into())));
        assert_eq!(parsed("yue-Hant"), ("chi", Some("yue-Hant".into())));
        assert_eq!(parsed("arb"), ("ara", Some("arb".into())));
        assert_eq!(parsed("aaa"), ("und", Some("aaa".into())));
    }

    #[test]
    fn regions_and_scripts_need_bcp47() {
        assert_eq!(parsed("pt-BR"), ("por", Some("pt-BR".into())));
        assert_eq!(parsed("por-br"), ("por", Some("pt-BR".into())));
        assert_eq!(parsed("zh-hant-tw"), ("chi", Some("zh-Hant-TW".into())));
    }

    #[test]
    fn constants_match_parsing() {
        assert_eq!("und".parse::<Language>().unwrap(), Language::UNDETERMINED);
    }

    #[test]
    fn spec_name_prefers_bcp47() {
        assert_eq!("ja".parse::<Language>().unwrap().spec_name(), "jpn");
        assert_eq!("pt-BR".parse::<Language>().unwrap().spec_name(), "pt-BR");
    }

    #[test]
    fn unknown_codes_are_rejected() {
        let err = "qqq".parse::<Language>().unwrap_err();
        assert_eq!(err.to_string(), "unknown language \"qqq\"");
    }

    #[test]
    fn malformed_tags_are_invalid() {
        for input in ["", "e n", "toolongcode", "en--US"] {
            let err = input.parse::<Language>().unwrap_err();
            assert!(matches!(err, LanguageError::Invalid { .. }), "{input}");
            assert!(err.source().is_some(), "{input}: parse error not kept");
        }
    }
}
