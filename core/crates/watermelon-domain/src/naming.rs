//! Naming templates and path safety.
//!
//! The core owns final file names, not the download engine. Templates are
//! parsed into a small typed form: literals and fields with an optional filter.
//! Every rendered component passes the same sanitizer, so no title, uploader or
//! identifier can escape the output root.

use std::collections::BTreeMap;
use std::path::PathBuf;

use chrono::{DateTime, NaiveDate};
use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use crate::error::DomainError;

const MAX_COMPONENT_LEN: usize = 120;
const MAX_DEPTH: usize = 8;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NamingTemplates {
    pub video: String,
    pub audio: String,
    pub gallery: String,
}

/// The default layout is flat: every artifact lands directly in the output
/// folder. The source identifier keeps names unique, so a channel or artist
/// never becomes a folder of its own.
impl Default for NamingTemplates {
    fn default() -> Self {
        Self {
            video: "{title} [{id}]".to_string(),
            audio: "{title} [{id}]".to_string(),
            gallery: "{title} [{id}]".to_string(),
        }
    }
}

impl NamingTemplates {
    pub fn validate(&self) -> Result<(), DomainError> {
        Template::parse(&self.video)?;
        Template::parse(&self.audio)?;
        Template::parse(&self.gallery)?;
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct TemplateContext {
    fields: BTreeMap<String, String>,
    index: u32,
}

impl TemplateContext {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.fields.insert(key.into(), value.into());
    }

    pub fn with(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.insert(key, value);
        self
    }

    pub fn with_index(mut self, index: u32) -> Self {
        self.index = index;
        self
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.fields.get(key).map(String::as_str)
    }
}

#[derive(Debug, Clone)]
enum Segment {
    Literal(String),
    Field(Field),
}

#[derive(Debug, Clone)]
struct Field {
    name: String,
    padding: Option<usize>,
    filter: Option<Filter>,
}

#[derive(Debug, Clone)]
enum Filter {
    Default(String),
    Truncate(usize),
    Upper,
    Lower,
    Date(String),
}

#[derive(Debug, Clone)]
pub struct Template {
    segments: Vec<Segment>,
}

impl Template {
    /// Parses a template. Invalid syntax is rejected at configuration time, not
    /// during a download.
    pub fn parse(source: &str) -> Result<Self, DomainError> {
        if source.trim().is_empty() {
            return Err(DomainError::InvalidTemplate {
                reason: "template is empty".to_string(),
            });
        }

        let mut segments = Vec::new();
        let mut literal = String::new();
        let mut chars = source.chars().peekable();

        while let Some(character) = chars.next() {
            match character {
                '{' => {
                    if !literal.is_empty() {
                        segments.push(Segment::Literal(std::mem::take(&mut literal)));
                    }
                    let mut inner = String::new();
                    let mut closed = false;
                    for inner_character in chars.by_ref() {
                        if inner_character == '}' {
                            closed = true;
                            break;
                        }
                        inner.push(inner_character);
                    }
                    if !closed {
                        return Err(DomainError::InvalidTemplate {
                            reason: "unclosed field".to_string(),
                        });
                    }
                    segments.push(Segment::Field(Field::parse(&inner)?));
                }
                '}' => {
                    return Err(DomainError::InvalidTemplate {
                        reason: "unexpected closing brace".to_string(),
                    });
                }
                _ => literal.push(character),
            }
        }

        if !literal.is_empty() {
            segments.push(Segment::Literal(literal));
        }

        Ok(Self { segments })
    }

    pub fn render(&self, context: &TemplateContext) -> String {
        let mut rendered = String::new();
        for segment in &self.segments {
            match segment {
                Segment::Literal(value) => rendered.push_str(value),
                Segment::Field(field) => rendered.push_str(&field.render(context)),
            }
        }
        rendered
    }
}

impl Field {
    fn parse(inner: &str) -> Result<Self, DomainError> {
        let (name_part, filter_part) = match inner.split_once('|') {
            Some((name, filter)) => (name, Some(filter)),
            None => (inner, None),
        };

        let (name, padding) = match name_part.split_once(':') {
            Some((name, spec)) => {
                let width = spec
                    .parse::<usize>()
                    .map_err(|_| DomainError::InvalidTemplate {
                        reason: format!("invalid padding in field `{name}`"),
                    })?;
                if !(1..=32).contains(&width) {
                    return Err(DomainError::InvalidTemplate {
                        reason: format!("padding in field `{name}` must be between 1 and 32"),
                    });
                }
                (name, Some(width))
            }
            None => (name_part, None),
        };

        let name = name.trim();
        if name.is_empty()
            || !name
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || character == '_')
        {
            return Err(DomainError::InvalidTemplate {
                reason: format!("invalid field name `{name}`"),
            });
        }

        let filter = match filter_part {
            None => None,
            Some(raw) => {
                let (filter_name, argument) = match raw.split_once(':') {
                    Some((name, argument)) => (name, Some(argument.to_string())),
                    None => (raw, None),
                };
                Some(match filter_name {
                    "default" => {
                        Filter::Default(argument.ok_or_else(|| DomainError::InvalidTemplate {
                            reason: "default filter requires a value".to_string(),
                        })?)
                    }
                    "truncate" => {
                        let width = argument
                            .ok_or_else(|| DomainError::InvalidTemplate {
                                reason: "truncate filter requires a width".to_string(),
                            })?
                            .parse::<usize>()
                            .map_err(|_| DomainError::InvalidTemplate {
                                reason: "truncate width must be a number".to_string(),
                            })?;
                        if width == 0 || width > 200 {
                            return Err(DomainError::InvalidTemplate {
                                reason: "truncate width must be between 1 and 200".to_string(),
                            });
                        }
                        Filter::Truncate(width)
                    }
                    "upper" => Filter::Upper,
                    "lower" => Filter::Lower,
                    "date" => {
                        Filter::Date(argument.ok_or_else(|| DomainError::InvalidTemplate {
                            reason: "date filter requires a format".to_string(),
                        })?)
                    }
                    other => {
                        return Err(DomainError::InvalidTemplate {
                            reason: format!("unknown filter `{other}`"),
                        });
                    }
                })
            }
        };

        Ok(Self {
            name: name.to_string(),
            padding,
            filter,
        })
    }

    fn render(&self, context: &TemplateContext) -> String {
        let raw = if self.name == "index" {
            context.index.to_string()
        } else {
            context.fields.get(&self.name).cloned().unwrap_or_default()
        };

        let mut value = match self.padding {
            Some(width) if raw.chars().all(|character| character.is_ascii_digit()) => {
                format!("{raw:0>width$}")
            }
            _ => raw,
        };

        if value.is_empty() {
            if let Some(Filter::Default(fallback)) = &self.filter {
                value = fallback.clone();
            }
        }

        match &self.filter {
            None | Some(Filter::Default(_)) => {}
            Some(Filter::Truncate(width)) => {
                if value.chars().count() > *width {
                    value = value.chars().take(*width).collect();
                }
            }
            Some(Filter::Upper) => value = value.to_uppercase(),
            Some(Filter::Lower) => value = value.to_lowercase(),
            Some(Filter::Date(format)) => {
                if let Ok(parsed) = DateTime::parse_from_rfc3339(&value) {
                    value = parsed.format(format).to_string();
                } else if let Ok(parsed) = NaiveDate::parse_from_str(&value, "%Y%m%d") {
                    value = parsed.format(format).to_string();
                } else if let Ok(parsed) = NaiveDate::parse_from_str(&value, "%Y-%m-%d") {
                    value = parsed.format(format).to_string();
                }
            }
        }

        // A field is data, never path structure. A title that contains a slash
        // must stay one file name; only the literal parts of a template may
        // create folders. Without this step a colon-and-slash title would land
        // in a subdirectory of its own.
        value.replace(['/', '\\'], "_")
    }
}

/// Renders a template into a path that is safe to join with an output root.
pub fn render_path(
    template: &str,
    context: &TemplateContext,
) -> Result<SafeRelativePath, DomainError> {
    let parsed = Template::parse(template)?;
    let rendered = parsed.render(context);
    let mut components = Vec::new();
    for raw in rendered.split('/') {
        let clean = sanitize_component(raw);
        if clean.is_empty() {
            return Err(DomainError::UnsafePathComponent {
                component: raw.to_string(),
            });
        }
        components.push(clean);
    }
    SafeRelativePath::from_components(components)
}

/// A relative path made only of sanitized components.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SafeRelativePath {
    value: String,
}

impl SafeRelativePath {
    pub fn new(value: impl Into<String>) -> Result<Self, DomainError> {
        let value = value.into();
        if value.trim().is_empty() {
            return Err(DomainError::UnsafePathComponent { component: value });
        }
        let mut components = Vec::new();
        for raw in value.split('/') {
            let clean = sanitize_component(raw);
            if clean.is_empty() {
                return Err(DomainError::UnsafePathComponent {
                    component: raw.to_string(),
                });
            }
            components.push(clean);
        }
        Self::from_components(components)
    }

    pub fn from_components(components: Vec<String>) -> Result<Self, DomainError> {
        if components.is_empty() {
            return Err(DomainError::UnsafePathComponent {
                component: String::new(),
            });
        }
        if components.len() > MAX_DEPTH {
            return Err(DomainError::UnsafePathComponent {
                component: components.join("/"),
            });
        }
        for component in &components {
            if component.is_empty() || component == "." || component == ".." {
                return Err(DomainError::UnsafePathComponent {
                    component: component.clone(),
                });
            }
            if component.contains('/') || component.contains('\\') || component.contains('\0') {
                return Err(DomainError::UnsafePathComponent {
                    component: component.clone(),
                });
            }
        }
        Ok(Self {
            value: components.join("/"),
        })
    }

    pub fn as_str(&self) -> &str {
        &self.value
    }

    pub fn to_path_buf(&self) -> PathBuf {
        let mut path = PathBuf::new();
        for component in self.value.split('/') {
            path.push(component);
        }
        path
    }

    pub fn file_name(&self) -> &str {
        self.value.rsplit('/').next().unwrap_or(&self.value)
    }

    pub fn extension(&self) -> Option<&str> {
        let name = self.file_name();
        split_extension(name).1
    }

    /// Appends an extension to the last component without treating a dot in a
    /// title as an existing extension. A rendered template carries no file type,
    /// so `Mr. Robot [id]` must become `Mr. Robot [id].mp4`, not `Mr.mp4`.
    pub fn with_appended_extension(&self, extension: &str) -> Self {
        let mut components: Vec<String> = self.value.split('/').map(str::to_string).collect();
        if let Some(last) = components.pop() {
            components.push(format!("{last}.{}", extension.trim_start_matches('.')));
        }
        Self {
            value: components.join("/"),
        }
    }

    /// Appends a suffix to the stem of the last component and keeps the current
    /// extension. Used to resolve collisions without touching the file type.
    pub fn with_suffix(&self, suffix: &str) -> Self {
        let mut components: Vec<String> = self.value.split('/').map(str::to_string).collect();
        if let Some(last) = components.pop() {
            match split_extension(&last) {
                (stem, Some(extension)) => components.push(format!("{stem}{suffix}.{extension}")),
                (name, None) => components.push(format!("{name}{suffix}")),
            }
        }
        Self {
            value: components.join("/"),
        }
    }

    /// Appends a suffix to the stem of the last component, keeping or setting
    /// the extension. Used for subtitles and thumbnails that must share the
    /// primary file stem.
    pub fn with_stem_suffix(&self, suffix: &str, extension: &str) -> Self {
        let mut components: Vec<String> = self.value.split('/').map(str::to_string).collect();
        if let Some(last) = components.pop() {
            let (stem, _) = split_extension(&last);
            components.push(format!(
                "{stem}{suffix}.{}",
                extension.trim_start_matches('.')
            ));
        }
        Self {
            value: components.join("/"),
        }
    }

    pub fn parent(&self) -> Option<Self> {
        let mut components: Vec<String> = self.value.split('/').map(str::to_string).collect();
        if components.len() < 2 {
            return None;
        }
        components.pop();
        Some(Self {
            value: components.join("/"),
        })
    }
}

/// Splits a file name into stem and extension only when the suffix looks like a
/// real extension. A dot inside a title or a bracketed identifier is part of
/// the stem, not a file type.
fn split_extension(name: &str) -> (&str, Option<&str>) {
    let Some(dot) = name.rfind('.') else {
        return (name, None);
    };
    if dot == 0 || dot + 1 >= name.len() {
        return (name, None);
    }
    let extension = &name[dot + 1..];
    if extension.len() <= 16
        && extension
            .chars()
            .all(|character| character.is_ascii_alphanumeric())
    {
        (&name[..dot], Some(extension))
    } else {
        (name, None)
    }
}

impl std::fmt::Display for SafeRelativePath {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.value)
    }
}

/// Sanitizes a single path component for Windows and for the library.
///
/// Control characters are dropped, reserved characters are replaced, trailing
/// dots and spaces are removed, device names are prefixed and overlong names
/// get a deterministic hash suffix.
pub fn sanitize_component(raw: &str) -> String {
    let normalized: String = raw.nfc().collect();
    let mut cleaned = String::with_capacity(normalized.len());
    for character in normalized.chars() {
        if character.is_control() {
            continue;
        }
        match character {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => cleaned.push('_'),
            _ => cleaned.push(character),
        }
    }

    while cleaned.ends_with(' ') || cleaned.ends_with('.') {
        cleaned.pop();
    }
    let cleaned = cleaned.trim_start_matches(' ').to_string();

    let mut value = if cleaned.is_empty() {
        "_".to_string()
    } else {
        cleaned
    };

    if value == "." || value == ".." {
        value = "_".to_string();
    }

    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    let stem = value
        .split('.')
        .next()
        .unwrap_or(&value)
        .to_ascii_uppercase();
    if RESERVED.contains(&stem.as_str()) {
        value = format!("_{value}");
    }

    if value.chars().count() > MAX_COMPONENT_LEN {
        let hash = fnv1a(value.as_bytes());
        let keep = MAX_COMPONENT_LEN - 9;
        let prefix: String = value.chars().take(keep).collect();
        // The width in a format string is a minimum. A 64-bit hash would print
        // up to 16 characters and push the component over the limit, so only the
        // low 32 bits are kept.
        value = format!("{prefix}-{:08x}", hash as u32);
    }

    value
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_field_value_never_creates_a_folder() {
        let context = TemplateContext::new()
            .with("title", "a/b\\c")
            .with("id", "x");
        let path = render_path("{title} [{id}]", &context).expect("path");
        assert_eq!(path.as_str(), "a_b_c [x]");
    }

    #[test]
    fn a_reserved_device_name_is_prefixed() {
        assert_eq!(sanitize_component("CON"), "_CON");
        assert_eq!(sanitize_component("con.txt"), "_con.txt");
    }

    #[test]
    fn parent_traversal_is_neutralized() {
        let path = SafeRelativePath::new("../evil").expect("path");
        assert_eq!(path.as_str(), "_/evil");
    }

    #[test]
    fn an_overlong_component_is_bounded() {
        let clean = sanitize_component(&"a".repeat(200));
        assert!(clean.chars().count() <= MAX_COMPONENT_LEN);
    }

    #[test]
    fn a_suffix_keeps_the_extension() {
        let path = SafeRelativePath::new("a/b.mp4").expect("path");
        assert_eq!(path.with_suffix(" (1)").as_str(), "a/b (1).mp4");
        assert_eq!(path.with_stem_suffix(".en", "vtt").as_str(), "a/b.en.vtt");
    }

    #[test]
    fn an_invalid_template_is_rejected_at_configuration_time() {
        assert!(Template::parse("{title").is_err());
        assert!(Template::parse("title}").is_err());
        assert!(Template::parse("{title|unknown}").is_err());
    }

    #[test]
    fn padding_uses_the_written_width() {
        let context = TemplateContext::new().with_index(7);
        let path = render_path("{index:03}", &context).expect("path");
        assert_eq!(path.as_str(), "007");
    }
}
