//! Tag resolution: turning a spec's tag map into named, language-tagged
//! values, and back again.
//!
//! In the shorthand form the key carries an optional language prefix, split
//! at the last `-`: `"ja-TITLE"` is the tag `TITLE` in Japanese. A key
//! without `-` is English. In the explicit form the key is the literal tag
//! name, which is how names containing `-` are written.

use thiserror::Error;

use crate::{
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
    /// The key's prefix or the explicit `lang` isn't a valid language.
    #[error("tag {key:?} has an invalid language")]
    Language {
        /// The tag's key as given.
        key: String,
        /// Why the language is invalid.
        source: LanguageError,
    },
    /// The tag name is empty, e.g. the key `"ja-"`.
    #[error("tag {key:?} has an empty name")]
    EmptyName {
        /// The tag's key as given.
        key: String,
    },
    /// Two keys resolve to the same name and language, e.g. `TITLE` and
    /// `eng-TITLE`.
    #[error("tag {name:?} is given more than once in language {lang:?}")]
    Duplicate {
        /// The tag name.
        name: String,
        /// The language, as written in a spec.
        lang: String,
    },
    /// Two tags would need the same key in a spec. This happens for a name
    /// containing `-` in more than one language, which the explicit form
    /// can't express.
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

/// Writes resolved tags back as a spec tag map, using the shorthand form
/// wherever it's unambiguous.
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
fn spec_entry(tag: &Tag) -> (String, TagValue) {
    let english = tag.lang == Language::ENGLISH;
    if tag.name.contains('-') {
        let lang = (!english).then(|| tag.lang.spec_name().to_owned());
        let value = TagValue::Explicit(ExplicitTag {
            value: tag.value.clone(),
            lang,
        });
        (tag.name.clone(), value)
    } else if english {
        (tag.name.clone(), TagValue::Text(tag.value.clone()))
    } else {
        let key = format!("{}-{}", tag.lang.spec_name(), tag.name);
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
            Some((prefix, name)) => (name, text, parse_lang(prefix)?),
            None => (key, text, Language::ENGLISH),
        },
        TagValue::Explicit(ExplicitTag { value, lang }) => {
            let lang = match lang {
                Some(lang) => parse_lang(lang)?,
                None => Language::ENGLISH,
            };
            (key, value, lang)
        },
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
    fn keys_without_a_prefix_are_english() {
        let resolved = resolve(&tags(r#"tags = { TITLE = "x" }"#)).unwrap();
        assert_eq!(resolved, [tag("TITLE", "x", "eng")]);
    }

    #[test]
    fn prefixes_set_the_language() {
        let resolved = resolve(&tags(
            r#"tags = { "ja-TITLE" = "a", "pt-BR-TITLE" = "b" }"#,
        ))
        .unwrap();
        assert_eq!(resolved, [
            tag("TITLE", "a", "jpn"),
            tag("TITLE", "b", "pt-BR")
        ]);
    }

    #[test]
    fn explicit_form_keeps_the_key_as_the_name() {
        let resolved = resolve(&tags(
            r#"tags = { "MY-TAG" = { value = "v", lang = "fr" }, "A-B" = { value = "w" } }"#,
        ))
        .unwrap();
        assert_eq!(resolved, [
            tag("MY-TAG", "v", "fre"),
            tag("A-B", "w", "eng")
        ]);
    }

    #[test]
    fn order_is_kept() {
        let resolved =
            resolve(&tags(r#"tags = { Z = "1", A = "2", "ja-M" = "3" }"#))
                .unwrap();
        let names: Vec<_> = resolved.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["Z", "A", "M"]);
    }

    #[test]
    fn invalid_prefixes_are_errors() {
        for key in ["jp-FOO", "ORIGINAL-TITLE", "-TITLE"] {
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
        for toml in [r#"tags = { "ja-" = "x" }"#, r#"tags = { "" = "x" }"#] {
            let err = resolve(&tags(toml)).unwrap_err();
            assert!(matches!(err, TagError::EmptyName { .. }), "{toml}: {err}");
        }
    }

    #[test]
    fn duplicates_are_errors() {
        let err =
            resolve(&tags(r#"tags = { TITLE = "a", "eng-TITLE" = "b" }"#))
                .unwrap_err();
        assert_eq!(
            err.to_string(),
            "tag \"TITLE\" is given more than once in language \"eng\""
        );
    }

    #[test]
    fn to_spec_prefers_the_shorthand() {
        let spec = to_spec(&[
            tag("TITLE", "a", "eng"),
            tag("TITLE", "b", "ja"),
            tag("MY-TAG", "c", "eng"),
            tag("OTHER-TAG", "d", "fr"),
        ])
        .unwrap();
        let expected = tags(
            r#"tags = { TITLE = "a", "jpn-TITLE" = "b", "MY-TAG" = { value = "c" }, "OTHER-TAG" = { value = "d", lang = "fre" } }"#,
        );
        assert_eq!(spec, expected);
    }

    #[test]
    fn to_spec_rejects_colliding_keys() {
        let err =
            to_spec(&[tag("MY-TAG", "a", "eng"), tag("MY-TAG", "b", "fr")])
                .unwrap_err();
        assert!(
            matches!(&err, TagError::Unrepresentable { key } if key == "MY-TAG"),
            "{err}"
        );
    }

    #[test]
    fn round_trips() {
        let original = tags(
            r#"tags = { TITLE = "a", "ja-TITLE" = "b", "pt-BR-X" = "c", "MY-TAG" = { value = "d", lang = "fr" } }"#,
        );
        let resolved = resolve(&original).unwrap();
        assert_eq!(resolve(&to_spec(&resolved).unwrap()).unwrap(), resolved);
    }
}
