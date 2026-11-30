//! Profiles: versioned field definitions with controlled, ordered vocabularies.
//!
//! Rules that keep metadata valid as profiles evolve:
//! - field and value IDs are stable and never reused or removed;
//! - a retired value is marked `deprecated` (optionally `replaced_by`): it can no longer be
//!   entered, but values already stored keep it and stay readable;
//! - a new version must keep every field (same type and cardinality) and every value ID of the
//!   version it replaces ([`check_upgrade`]).

use crate::{Error, Issue, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

pub const PROFILE_FORMAT: &str = "vas-profile/1";
pub const PROFILE_SET_FORMAT: &str = "vas-profiles/1";

/// The profile every inventory carries: captions and scene-level fields.
pub const CORE: &str = "core";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Text {
    pub en: String,
    pub ko: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FieldType {
    Enum,
    Text,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Cardinality {
    #[default]
    Single,
    Multi,
}

/// Core fields are expected on every asset the profile applies to; extended fields are
/// optional and analyzed on request. Provisional until measured (see `tier_status`).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    Core,
    Extended,
}

/// Who fills the field. `human` fields (identity, fidelity, approval) are never requested
/// from or accepted from an AI.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AssignedBy {
    #[default]
    Ai,
    Human,
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct VocabValue {
    pub id: String,
    pub label: Text,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub guidance: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub deprecated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced_by: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub id: String,
    pub label: Text,
    #[serde(rename = "type")]
    pub kind: FieldType,
    #[serde(default)]
    pub cardinality: Cardinality,
    pub tier: Tier,
    #[serde(default)]
    pub assigned_by: AssignedBy,
    /// The vocabulary has a logical order (framing, intensity, elevation…). Values are always
    /// listed in profile order; `ordered` tells sorting to use that order rather than A–Z.
    #[serde(default, skip_serializing_if = "is_false")]
    pub ordered: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_items: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_len: Option<usize>,
    /// Required language of a text field: "ko" or "en".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub guidance: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<VocabValue>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub format: String,
    pub id: String,
    pub version: String,
    pub label: Text,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<Text>,
    /// When the profile applies to an image (instruction for the classifier).
    pub applies_when: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub always_applies: bool,
    /// "provisional" while the core/extended split has not been measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier_status: Option<String>,
    pub fields: Vec<Field>,
}

pub fn is_ident(s: &str) -> bool {
    let mut c = s.chars();
    matches!(c.next(), Some('a'..='z'))
        && s.len() <= 64
        && c.all(|ch| matches!(ch, 'a'..='z' | '0'..='9' | '_'))
}

pub fn parse_version(s: &str) -> Option<(u64, u64, u64)> {
    let mut p = s.split('.');
    let v = (p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?);
    p.next().is_none().then_some(v)
}

impl Profile {
    pub fn parse(json: &str) -> Result<Profile> {
        let p: Profile = serde_json::from_str(json)
            .map_err(|e| Error::Invalid(vec![Issue::new("malformed_profile", e.to_string())]))?;
        let issues = p.validate();
        if issues.is_empty() {
            Ok(p)
        } else {
            Err(Error::Invalid(issues))
        }
    }

    pub fn field(&self, id: &str) -> Option<&Field> {
        self.fields.iter().find(|f| f.id == id)
    }

    pub fn key(&self, field: &str) -> String {
        format!("{}.{field}", self.id)
    }

    pub fn validate(&self) -> Vec<Issue> {
        let mut out = Vec::new();
        let at = |m: String| Issue::new("bad_profile", format!("profile `{}`: {m}", self.id));
        if self.format != PROFILE_FORMAT {
            out.push(at(format!("format must be `{PROFILE_FORMAT}`")));
        }
        if !is_ident(&self.id) {
            out.push(at("id must be lower-case snake_case".into()));
        }
        if parse_version(&self.version).is_none() {
            out.push(at(format!("version `{}` is not MAJOR.MINOR.PATCH", self.version)));
        }
        if self.label.en.trim().is_empty() || self.label.ko.trim().is_empty() {
            out.push(at("label needs both `en` and `ko`".into()));
        }
        if (self.id == CORE) != self.always_applies {
            out.push(at("only the `core` profile is always_applies, and it must be".into()));
        }
        let mut ids = BTreeSet::new();
        for f in &self.fields {
            let fat = |m: String| at(format!("field `{}`: {m}", f.id));
            if !is_ident(&f.id) {
                out.push(fat("id must be lower-case snake_case".into()));
            }
            if !ids.insert(f.id.as_str()) {
                out.push(fat("duplicate field id".into()));
            }
            if f.label.en.trim().is_empty() || f.label.ko.trim().is_empty() {
                out.push(fat("label needs both `en` and `ko`".into()));
            }
            match f.kind {
                FieldType::Text => {
                    if !f.values.is_empty() {
                        out.push(fat("a text field has no vocabulary".into()));
                    }
                    if f.max_len.is_none() {
                        out.push(fat("a text field needs max_len".into()));
                    }
                    if f.cardinality == Cardinality::Multi {
                        out.push(fat("a text field is single".into()));
                    }
                    if let Some(l) = &f.lang {
                        if l != "ko" && l != "en" {
                            out.push(fat(format!("lang `{l}` must be `ko` or `en`")));
                        }
                    }
                }
                FieldType::Enum => {
                    if f.values.is_empty() {
                        out.push(fat("an enum field needs values".into()));
                    }
                    let mut vids = BTreeSet::new();
                    let mut names = BTreeSet::new();
                    for v in &f.values {
                        if !is_ident(&v.id) {
                            out.push(fat(format!("value `{}` must be lower-case snake_case", v.id)));
                        }
                        if !vids.insert(v.id.as_str()) {
                            out.push(fat(format!("duplicate value `{}`", v.id)));
                        }
                        if v.label.en.trim().is_empty() || v.label.ko.trim().is_empty() {
                            out.push(fat(format!("value `{}` label needs both `en` and `ko`", v.id)));
                        }
                        for a in &v.aliases {
                            if !names.insert(a.to_lowercase()) {
                                out.push(fat(format!("alias `{a}` used twice")));
                            }
                        }
                    }
                    for v in &f.values {
                        if v.aliases.iter().any(|a| vids.contains(a.as_str())) {
                            out.push(fat(format!("an alias of `{}` is also a value id", v.id)));
                        }
                        if let Some(r) = &v.replaced_by {
                            if !v.deprecated {
                                out.push(fat(format!("`{}` has replaced_by but is not deprecated", v.id)));
                            }
                            match f.value(r) {
                                Some(t) if !t.deprecated => {}
                                _ => out.push(fat(format!("`{}` replaced_by `{r}`, which is not a live value", v.id))),
                            }
                        }
                    }
                    if f.values.iter().all(|v| v.deprecated) && !f.values.is_empty() {
                        out.push(fat("every value is deprecated".into()));
                    }
                }
            }
        }
        out
    }
}

/// Problems with replacing `old` by `new`: same profile, a higher version, and nothing removed.
pub fn check_upgrade(old: &Profile, new: &Profile) -> Vec<Issue> {
    let mut out = Vec::new();
    let bad = |m: String| Issue::new("incompatible_profile", format!("profile `{}`: {m}", old.id));
    if old.id != new.id {
        out.push(bad(format!("cannot replace it with `{}`", new.id)));
        return out;
    }
    match (parse_version(&old.version), parse_version(&new.version)) {
        (Some(a), Some(b)) if b > a => {}
        _ => out.push(bad(format!("version {} must be higher than {}", new.version, old.version))),
    }
    for f in &old.fields {
        let Some(nf) = new.field(&f.id) else {
            out.push(bad(format!("field `{}` was removed; mark it unused instead", f.id)));
            continue;
        };
        if nf.kind != f.kind || nf.cardinality != f.cardinality {
            out.push(bad(format!("field `{}` changed type or cardinality; add a new field instead", f.id)));
        }
        for v in &f.values {
            if nf.value(&v.id).is_none() {
                out.push(bad(format!("value `{}.{}` was removed; deprecate it instead", f.id, v.id)));
            }
        }
    }
    out
}

impl Field {
    pub fn value(&self, id: &str) -> Option<&VocabValue> {
        self.values.iter().find(|v| v.id == id)
    }

    pub fn position(&self, id: &str) -> Option<usize> {
        self.values.iter().position(|v| v.id == id)
    }

    fn alias_of(&self, s: &str) -> Option<&str> {
        let l = s.to_lowercase();
        self.values
            .iter()
            .find(|v| v.aliases.iter().any(|a| a.to_lowercase() == l) || v.id == l.replace([' ', '-'], "_"))
            .map(|v| v.id.as_str())
    }

    fn check_one(&self, s: &str) -> std::result::Result<(), (String, String)> {
        match self.value(s) {
            Some(v) if v.deprecated => {
                let hint = v.replaced_by.as_ref().map(|r| format!("; use `{r}`")).unwrap_or_default();
                Err(("deprecated_value".into(), format!("`{s}` is retired{hint}")))
            }
            Some(_) => Ok(()),
            None => match self.alias_of(s) {
                Some(c) => Err(("not_canonical".into(), format!("`{s}` is not a value id; use `{c}`"))),
                None => {
                    let allowed: Vec<&str> =
                        self.values.iter().filter(|v| !v.deprecated).map(|v| v.id.as_str()).collect();
                    Err(("invalid_value".into(), format!("`{s}` is not allowed; one of: {}", allowed.join(", "))))
                }
            },
        }
    }

    /// Checks a submitted value and returns it normalized (text trimmed; multi-values in
    /// vocabulary order). Errors are (code, message).
    pub fn check_value(&self, v: &Value) -> std::result::Result<Value, (String, String)> {
        let err = |c: &str, m: String| Err((c.to_string(), m));
        match (self.kind, self.cardinality) {
            (FieldType::Text, _) => {
                let Some(s) = v.as_str() else { return err("wrong_type", "expected a string".into()) };
                let t = s.trim();
                if t.is_empty() {
                    return err("empty_value", "empty text; use state `unknown` instead".into());
                }
                let n = t.chars().count();
                if let Some(max) = self.max_len {
                    if n > max {
                        return err("too_long", format!("{n} characters; at most {max}"));
                    }
                }
                if t.chars().any(|c| c.is_control() && c != '\n') {
                    return err("bad_characters", "control characters are not allowed".into());
                }
                if let Some(lang) = &self.lang {
                    let letters = t.chars().filter(|c| c.is_alphabetic()).count().max(1);
                    let hangul = t.chars().filter(|c| is_hangul(*c)).count();
                    let share = hangul as f64 / letters as f64;
                    if lang == "ko" && share < 0.3 {
                        return err("wrong_language", "expected Korean text".into());
                    }
                    if lang == "en" && share > 0.2 {
                        return err("wrong_language", "expected English text".into());
                    }
                }
                Ok(Value::String(t.to_string()))
            }
            (FieldType::Enum, Cardinality::Single) => {
                let Some(s) = v.as_str() else { return err("wrong_type", "expected one value id (a string)".into()) };
                self.check_one(s)?;
                Ok(Value::String(s.to_string()))
            }
            (FieldType::Enum, Cardinality::Multi) => {
                let Some(arr) = v.as_array() else {
                    return err("wrong_type", "expected a list of value ids".into());
                };
                if arr.is_empty() {
                    return err("empty_value", "empty list; use state `unknown` or `not_applicable`".into());
                }
                let mut seen = BTreeSet::new();
                for x in arr {
                    let Some(s) = x.as_str() else { return err("wrong_type", "list items must be strings".into()) };
                    self.check_one(s)?;
                    if !seen.insert(s) {
                        return err("duplicate_value", format!("`{s}` listed twice"));
                    }
                }
                if let Some(max) = self.max_items {
                    if seen.len() > max {
                        return err("too_many_values", format!("{} values; at most {max}", seen.len()));
                    }
                }
                let mut ids: Vec<&str> = seen.into_iter().collect();
                ids.sort_by_key(|s| self.position(s));
                Ok(Value::Array(ids.into_iter().map(|s| Value::String(s.into())).collect()))
            }
        }
    }
}

fn is_hangul(c: char) -> bool {
    matches!(c, '\u{AC00}'..='\u{D7A3}' | '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}')
}

/// The profiles pinned in a folder (`.vas/profile.json`). `core` comes first.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ProfileSet {
    pub format: String,
    pub profiles: Vec<Profile>,
}

impl ProfileSet {
    pub fn new(mut profiles: Vec<Profile>) -> ProfileSet {
        profiles.sort_by(|a, b| (a.id != CORE, &a.id).cmp(&(b.id != CORE, &b.id)));
        ProfileSet { format: PROFILE_SET_FORMAT.into(), profiles }
    }

    pub fn get(&self, id: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    /// Resolves `profile.field`.
    pub fn field(&self, key: &str) -> Option<(&Profile, &Field)> {
        let (p, f) = key.split_once('.')?;
        let p = self.get(p)?;
        Some((p, p.field(f)?))
    }

    pub fn versions(&self) -> std::collections::BTreeMap<String, String> {
        self.profiles.iter().map(|p| (p.id.clone(), p.version.clone())).collect()
    }

    pub fn validate(&self) -> Vec<Issue> {
        let mut out: Vec<Issue> = self.profiles.iter().flat_map(|p| p.validate()).collect();
        if self.format != PROFILE_SET_FORMAT {
            out.push(Issue::new("bad_profile", format!("profile.json format must be `{PROFILE_SET_FORMAT}`")));
        }
        if self.get(CORE).is_none() {
            out.push(Issue::new("bad_profile", "the `core` profile is missing"));
        }
        let mut ids = BTreeSet::new();
        for p in &self.profiles {
            if !ids.insert(&p.id) {
                out.push(Issue::new("bad_profile", format!("profile `{}` listed twice", p.id)));
            }
        }
        out
    }
}

/// Profiles shipped with the toolkit, usable by id (`--profile character`).
pub fn builtin() -> Vec<Profile> {
    [
        include_str!("../../../taxonomy/core.v1.json"),
        include_str!("../../../taxonomy/character.v1.json"),
        include_str!("../../../taxonomy/landscape.v1.json"),
    ]
    .iter()
    .map(|s| Profile::parse(s).expect("built-in profile is valid"))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn builtin_profiles_are_valid() {
        let all = builtin();
        assert_eq!(all.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["core", "character", "landscape"]);
        assert!(ProfileSet::new(all).validate().is_empty());
    }

    fn character() -> Profile {
        builtin().into_iter().find(|p| p.id == "character").unwrap()
    }

    #[test]
    fn enum_values_are_checked_strictly() {
        let p = character();
        let f = p.field("framing").unwrap();
        assert_eq!(f.check_value(&json!("close_up")).unwrap(), json!("close_up"));
        assert_eq!(f.check_value(&json!("closeup")).unwrap_err().0, "invalid_value");
        assert_eq!(f.check_value(&json!("close up")).unwrap_err().0, "not_canonical");
        assert_eq!(f.check_value(&json!(["close_up"])).unwrap_err().0, "wrong_type");
    }

    #[test]
    fn multi_values_come_back_in_vocabulary_order() {
        let p = character();
        let f = p.field("pose").unwrap();
        assert_eq!(f.cardinality, Cardinality::Multi);
        let first = &f.values[0].id;
        let second = &f.values[1].id;
        let v = f.check_value(&json!([second, first])).unwrap();
        assert_eq!(v, json!([first, second]));
        assert_eq!(f.check_value(&json!([first, first])).unwrap_err().0, "duplicate_value");
        assert_eq!(f.check_value(&json!([])).unwrap_err().0, "empty_value");
    }

    #[test]
    fn caption_language_and_length() {
        let core = builtin().into_iter().find(|p| p.id == CORE).unwrap();
        let short = core.field("short_caption").unwrap();
        assert!(short.check_value(&json!("창가에 앉아 웃는 여성")).is_ok());
        assert_eq!(short.check_value(&json!("A woman by the window")).unwrap_err().0, "wrong_language");
        let long = "가".repeat(short.max_len.unwrap() + 1);
        assert_eq!(short.check_value(&json!(long)).unwrap_err().0, "too_long");
        let detailed = core.field("detailed_caption").unwrap();
        assert!(detailed.check_value(&json!("A woman seated by a window, smiling.")).is_ok());
        assert_eq!(detailed.check_value(&json!("창가에 앉은 여성")).unwrap_err().0, "wrong_language");
        assert_eq!(detailed.check_value(&json!("   ")).unwrap_err().0, "empty_value");
    }

    #[test]
    fn deprecated_values_are_refused_with_a_hint() {
        let mut p = character();
        let f = p.fields.iter_mut().find(|f| f.id == "framing").unwrap();
        f.values[0].deprecated = true;
        f.values[0].replaced_by = Some(f.values[1].id.clone());
        let old = f.values[0].id.clone();
        assert!(p.validate().is_empty());
        let (code, msg) = p.field("framing").unwrap().check_value(&json!(old)).unwrap_err();
        assert_eq!(code, "deprecated_value");
        assert!(msg.contains("use"));
    }

    #[test]
    fn upgrades_may_add_but_never_remove() {
        let old = character();
        let mut new = old.clone();
        new.version = "1.1.0".into();
        assert!(check_upgrade(&old, &new).is_empty());

        let mut same = old.clone();
        same.fields.pop();
        same.version = "1.1.0".into();
        assert_eq!(check_upgrade(&old, &same)[0].code, "incompatible_profile");

        let mut lower = old.clone();
        lower.version = "0.9.0".into();
        assert!(!check_upgrade(&old, &lower).is_empty());

        let mut dropped = old.clone();
        dropped.version = "2.0.0".into();
        dropped.fields[0].values.pop();
        assert!(!check_upgrade(&old, &dropped).is_empty());
    }

    #[test]
    fn bad_profiles_are_reported() {
        let mut p = character();
        let dup = p.fields[0].values[0].clone();
        p.fields[0].values.push(dup);
        p.fields[1].label.ko.clear();
        let codes = p.validate();
        assert!(codes.len() >= 2, "{codes:?}");
    }
}
