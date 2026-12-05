//! Tag resolution: turning a spec's tag map into named, language-tagged
//! values, and back again.
//!
//! Keys follow ffmpeg's naming, so they read the same as in ffprobe output.
//! A key may end in a language suffix after its last `-`: `"TITLE-jpn"` is
//! the tag `TITLE` in Japanese. The suffix is a lower-case 2- or 3-letter
//! ISO 639 code, as ffmpeg writes it; being lower-case keeps it apart from
//! upper-case name parts like the `TAG` in `MY-TAG`.
//! A key without `-` has no language (`und`). In the explicit form the key is
//! the literal tag name, which is how names containing `-`, and languages
//! that need BCP-47 (e.g. `pt-BR`), are written.

use thiserror::Error;

use crate::{
    defaults,
    lang::{Language, LanguageError},
    spec::{ExplicitTag, TagValue, Tags},
};

/// A resolved tag, ready to write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    /// The tag name, e.g. `TITLE`.
    pub name: String,
    /// The tag's text.
    pub value: String,
    /// The tag's language.
    pub lang: Language,
}

/// A tag that can't be resolved.
#[derive(Debug, Error)]
pub enum TagError {
    /// The key's last `-` isn't followed by a lower-case 2- or 3-letter
    /// code.
    #[error(
        "tag {key:?} must end in a lower-case 2- or 3-letter language code \
         after its last '-'; use the explicit form for other names"
    )]
    Suffix {
        /// The tag's key as given.
        key: String,
    },
    /// The key's suffix or the explicit `lang` isn't a valid language.
    #[error("tag {key:?} has an invalid language")]
    Language {
        /// The tag's key as given.
        key: String,
        /// Why the language is invalid.
        source: LanguageError,
    },
    /// The tag name is empty, e.g. the key `"-jpn"`.
    #[error("tag {key:?} has an empty name")]
    EmptyName {
        /// The tag's key as given.
        key: String,
    },
    /// Two keys resolve to the same name and language, e.g. `TITLE-ja` and
    /// `TITLE-jpn`.
    #[error("tag {name:?} is given more than once in language {lang:?}")]
    Duplicate {
        /// The tag name.
        name: String,
        /// The language, as written in a spec.
        lang: String,
    },
    /// Two tags would need the same key in a spec. This happens when tags
    /// sharing a name both need the explicit form.
    #[error("tag {key:?} can't be written to a spec more than once")]
    Unrepresentable {
        /// The colliding spec key.
        key: String,
    },
}

/// Resolves a spec's tags, keeping their order.
pub fn resolve(tags: &Tags) -> Result<Vec<Tag>, TagError> {
    let mut resolved: Vec<Tag> = Vec::with_capacity(tags.len());
    for (key, value) in tags {
        let tag = resolve_one(key, value)?;
        if resolved
            .iter()
            .any(|seen| seen.name == tag.name && seen.lang == tag.lang)
        {
            return Err(TagError::Duplicate {
                name: tag.name,
                lang: tag.lang.spec_name().to_owned(),
            });
        }
        resolved.push(tag);
    }
    Ok(resolved)
}

/// Writes resolved tags back as a spec tag map, using the suffix form
/// wherever it can express the tag.
pub fn to_spec(tags: &[Tag]) -> Result<Tags, TagError> {
    let mut spec = Tags::with_capacity(tags.len());
    for (key, value) in tags.iter().map(spec_entry) {
        if spec.contains_key(&key) {
            return Err(TagError::Unrepresentable { key });
        }
        spec.insert(key, value);
    }
    Ok(spec)
}

/// The spec key and value for one tag.
pub(crate) fn spec_entry(tag: &Tag) -> (String, TagValue) {
    // The suffix form can't hold a name containing `-`, or a language only
    // BCP-47 can express.
    if tag.name.contains('-') || tag.lang.bcp47().is_some() {
        let value = TagValue::Explicit(ExplicitTag {
            value: tag.value.clone(),
            lang: Some(tag.lang.spec_name().to_owned()),
        });
        (tag.name.clone(), value)
    } else if tag.lang == Language::UNDETERMINED {
        (tag.name.clone(), TagValue::Text(tag.value.clone()))
    } else {
        let key = format!("{}-{}", tag.name, tag.lang.iso639_2());
        (key, TagValue::Text(tag.value.clone()))
    }
}

/// Resolves a single tag entry.
fn resolve_one(key: &str, value: &TagValue) -> Result<Tag, TagError> {
    let parse_lang = |lang: &str| {
        lang.parse().map_err(|source| TagError::Language {
            key: key.to_owned(),
            source,
        })
    };
    let (name, value, lang) = match value {
        TagValue::Text(text) => match key.rsplit_once('-') {
            Some((name, suffix)) => {
                let is_code = (2..=3).contains(&suffix.len())
                    && suffix.bytes().all(|b| b.is_ascii_lowercase());
                if !is_code {
                    return Err(TagError::Suffix {
                        key: key.to_owned(),
                    });
                }
                (name, text, parse_lang(suffix)?)
            },
            None => (key, text, Language::UNDETERMINED),
        },
        TagValue::Explicit(ExplicitTag { value, lang }) => (
            key,
            value,
            parse_lang(lang.as_deref().unwrap_or(defaults::LANGUAGE))?,
        ),
    };
    if name.is_empty() {
        return Err(TagError::EmptyName {
            key: key.to_owned(),
        });
    }
    Ok(Tag {
        name: name.to_owned(),
        value: value.clone(),
        lang,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(toml: &str) -> Tags {
        #[derive(serde::Deserialize)]
        struct Wrapper {
            tags: Tags,
        }
        toml::from_str::<Wrapper>(toml).unwrap().tags
    }

    fn lang(code: &str) -> Language {
        code.parse().unwrap()
    }

    fn tag(name: &str, value: &str, code: &str) -> Tag {
        Tag {
            name: name.into(),
            value: value.into(),
            lang: lang(code),
        }
    }

    #[test]
    fn keys_without_a_suffix_are_undetermined() {
        let resolved = resolve(&tags(r#"tags = { TITLE = "x" }"#)).unwrap();
        assert_eq!(resolved, [tag("TITLE", "x", "und")]);
    }

    #[test]
    fn suffixes_set_the_language() {
        let resolved =
            resolve(&tags(r#"tags = { "TITLE-jpn" = "a", "TITLE-de" = "b" }"#))
                .unwrap();
        assert_eq!(resolved, [
            tag("TITLE", "a", "jpn"),
            tag("TITLE", "b", "ger")
        ]);
    }

    #[test]
    fn explicit_form_keeps_the_key_as_the_name() {
        let resolved = resolve(&tags(
            r#"tags = { "MY-TAG" = { value = "v", lang = "pt-BR" }, "A-B" = { value = "w" } }"#,
        ))
        .unwrap();
        assert_eq!(resolved, [
            tag("MY-TAG", "v", "pt-BR"),
            tag("A-B", "w", "und")
        ]);
    }

    #[test]
    fn order_is_kept() {
        let resolved =
            resolve(&tags(r#"tags = { Z = "1", A = "2", "M-jpn" = "3" }"#))
                .unwrap();
        let names: Vec<_> = resolved.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["Z", "A", "M"]);
    }

    #[test]
    fn suffixes_must_be_two_or_three_lower_case_letters() {
        // `MY-TAG` and `TITLE-pt-BR` would otherwise parse as the languages
        // `tag` and `br`.
        for key in [
            "MY-TAG",
            "TITLE-pt-BR",
            "TITLE-ENG",
            "ORIGINAL-TITLE",
            "TITLE-",
            "TITLE-e1",
        ] {
            let toml = format!(r#"tags = {{ "{key}" = "x" }}"#);
            let err = resolve(&tags(&toml)).unwrap_err();
            assert!(matches!(err, TagError::Suffix { .. }), "{key}: {err}");
        }
    }

    #[test]
    fn unknown_suffixes_are_errors() {
        for key in ["TITLE-jp", "TITLE-qqq"] {
            let toml = format!(r#"tags = {{ "{key}" = "x" }}"#);
            let err = resolve(&tags(&toml)).unwrap_err();
            assert!(matches!(err, TagError::Language { .. }), "{key}: {err}");
        }
    }

    #[test]
    fn invalid_explicit_languages_are_errors() {
        let err =
            resolve(&tags(r#"tags = { A = { value = "v", lang = "qqq" } }"#))
                .unwrap_err();
        assert!(matches!(err, TagError::Language { .. }), "{err}");
    }

    #[test]
    fn empty_names_are_errors() {
        for toml in [r#"tags = { "-jpn" = "x" }"#, r#"tags = { "" = "x" }"#] {
            let err = resolve(&tags(toml)).unwrap_err();
            assert!(matches!(err, TagError::EmptyName { .. }), "{toml}: {err}");
        }
    }

    #[test]
    fn duplicates_are_errors() {
        let err =
            resolve(&tags(r#"tags = { "TITLE-ja" = "a", "TITLE-jpn" = "b" }"#))
                .unwrap_err();
        assert_eq!(
            err.to_string(),
            "tag \"TITLE\" is given more than once in language \"jpn\""
        );
    }

    #[test]
    fn to_spec_prefers_the_suffix_form() {
        let spec = to_spec(&[
            tag("TITLE", "a", "und"),
            tag("TITLE", "b", "ja"),
            tag("MY-TAG", "c", "und"),
            tag("OTHER", "d", "pt-BR"),
        ])
        .unwrap();
        let expected = tags(
            r#"tags = { TITLE = "a", "TITLE-jpn" = "b", "MY-TAG" = { value = "c", lang = "und" }, OTHER = { value = "d", lang = "pt-BR" } }"#,
        );
        assert_eq!(spec, expected);
    }

    #[test]
    fn to_spec_rejects_colliding_keys() {
        let err =
            to_spec(&[tag("MY-TAG", "a", "und"), tag("MY-TAG", "b", "fr")])
                .unwrap_err();
        assert!(
            matches!(&err, TagError::Unrepresentable { key } if key == "MY-TAG"),
            "{err}"
        );
    }

    #[test]
    fn round_trips() {
        let original = tags(
            r#"tags = { TITLE = "a", "TITLE-ja" = "b", X = { value = "c", lang = "pt-BR" }, "MY-TAG" = { value = "d", lang = "fr" } }"#,
        );
        let resolved = resolve(&original).unwrap();
        assert_eq!(resolve(&to_spec(&resolved).unwrap()).unwrap(), resolved);
    }
}
