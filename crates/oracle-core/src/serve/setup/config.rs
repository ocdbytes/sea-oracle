use std::collections::{BTreeMap, HashSet};
use std::fmt;

use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::ser::{Serialize, SerializeMap, Serializer};
use serde_json::Value;
use serde_json::value::RawValue;
use yaml_edit::validator::Validator;
use yaml_edit::{AsYaml, Mapping, SyntaxKind, YamlFile, YamlNode, YamlValue, yaml_eq};

type Edit = std::result::Result<Option<String>, &'static str>;

const CONFLICT: &str = "different settings are already present; choose a separate --provider-id";
const BAD_JSON: &str = "expected valid JSON with no duplicate object keys";
const BAD_YAML: &str = "expected one valid YAML mapping document with no duplicate keys";
const COMPLEX_YAML: &str =
    "cannot safely edit complex, aliased, merged, anchored or tagged keys/containers";
const LOSSY_YAML: &str = "cannot add the provider without changing existing YAML layout";

pub(super) fn claude(original: &str, existed: bool, wanted: &Value) -> Edit {
    if !existed {
        return Ok(Some(render_json(wanted)));
    }
    strict_json(original)?;
    if serde_json::from_str::<Value>(original).map_err(|_| BAD_JSON)? == *wanted {
        Ok(None)
    } else {
        Err(CONFLICT)
    }
}

pub(super) fn pi(original: &str, existed: bool, id: &str, wanted: &Value) -> Edit {
    let root = if existed {
        strict_json(original)?;
        raw_object(original).ok_or("expected a JSON object at the root")?
    } else {
        BTreeMap::new()
    };
    let providers = match root.get("providers") {
        Some(value) => raw_object(value.get()).ok_or("expected providers to be a JSON object")?,
        None => BTreeMap::new(),
    };
    if let Some(value) = providers.get(id) {
        return if serde_json::from_str::<Value>(value.get()).is_ok_and(|value| value == *wanted) {
            Ok(None)
        } else {
            Err(CONFLICT)
        };
    }
    Ok(Some(render_json(&MapEdit {
        previous: root,
        key: "providers",
        value: MapEdit {
            previous: providers,
            key: id,
            value: wanted,
        },
    })))
}

struct MapEdit<'a, V> {
    previous: BTreeMap<String, &'a RawValue>,
    key: &'a str,
    value: V,
}

impl<V: Serialize> Serialize for MapEdit<'_, V> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        // Copy unrelated values as JSON text to avoid rounding existing numeric literals.
        let size = self.previous.len() + usize::from(!self.previous.contains_key(self.key));
        let mut map = serializer.serialize_map(Some(size))?;
        for (key, value) in &self.previous {
            if key != self.key {
                map.serialize_entry(key, value)?;
            }
        }
        map.serialize_entry(self.key, &self.value)?;
        map.end()
    }
}

fn raw_object(text: &str) -> Option<BTreeMap<String, &RawValue>> {
    // serde's generic map visitor can also accept `[]` as an empty object.
    text.trim_start()
        .starts_with('{')
        .then(|| serde_json::from_str(text).ok())
        .flatten()
}

fn render_json(value: &impl Serialize) -> String {
    let mut text = serde_json::to_string_pretty(value).expect("JSON values always serialize");
    text.push('\n');
    text
}

fn strict_json(text: &str) -> std::result::Result<(), &'static str> {
    serde_json::from_str::<StrictValue>(text)
        .map(|_| ())
        .map_err(|_| BAD_JSON)
}

struct StrictValue;

impl<'de> Deserialize<'de> for StrictValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct StrictVisitor;

        impl<'de> Visitor<'de> for StrictVisitor {
            type Value = StrictValue;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON value with no duplicate object keys")
            }

            fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<StrictValue, E> {
                Ok(StrictValue)
            }

            fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<StrictValue, E> {
                Ok(StrictValue)
            }

            fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<StrictValue, E> {
                Ok(StrictValue)
            }

            fn visit_f64<E: de::Error>(self, _: f64) -> std::result::Result<StrictValue, E> {
                Ok(StrictValue)
            }

            fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<StrictValue, E> {
                Ok(StrictValue)
            }

            fn visit_unit<E: de::Error>(self) -> std::result::Result<StrictValue, E> {
                Ok(StrictValue)
            }

            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> std::result::Result<StrictValue, A::Error> {
                while seq.next_element::<StrictValue>()?.is_some() {}
                Ok(StrictValue)
            }

            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<StrictValue, A::Error> {
                let mut keys = HashSet::new();
                while let Some(key) = map.next_key::<String>()? {
                    if !keys.insert(key) {
                        return Err(de::Error::custom("duplicate object key"));
                    }
                    map.next_value::<StrictValue>()?;
                }
                Ok(StrictValue)
            }
        }

        deserializer.deserialize_any(StrictVisitor)
    }
}

pub(super) fn omp(original: &str, id: &str, wanted: &Value) -> Edit {
    let crlf = crlf_style(original)?;
    let wanted = yaml_value(wanted);
    let (file, root) = parse_yaml(original)?;
    let (file, prefix) = if let Some(root) = root {
        if let Some(providers) = providers(&root)? {
            if let Some(existing) = providers.get(id) {
                if !matches!(existing, YamlNode::Mapping(_)) || decorated(&existing) {
                    return Err(COMPLEX_YAML);
                }
                return if yaml_eq(&existing, &wanted) {
                    Ok(None)
                } else {
                    Err(CONFLICT)
                };
            }
            providers.set(id, &wanted);
        } else {
            root.set("providers", yaml_provider(id, wanted.clone()));
        }
        (file, "")
    } else {
        // An empty or comment-only stream has no mapping for the editor to extend.
        // Append a separately built document so its comments and blank lines survive.
        let file = YamlFile::new();
        let root = file.ensure_document().as_mapping().ok_or(LOSSY_YAML)?;
        root.set("providers", yaml_provider(id, wanted.clone()));
        (file, original)
    };
    let rendered = file.to_string();
    let text = if prefix.is_empty() {
        rendered
    } else {
        let separator = if prefix.ends_with('\n') { "" } else { "\n" };
        format!("{prefix}{separator}{rendered}")
    };
    let text = if crlf { with_crlf(&text) } else { text };
    if !is_insertion(original, &text) {
        return Err(LOSSY_YAML);
    }
    let (_, root) = parse_yaml(&text)?;
    let root = root.ok_or(LOSSY_YAML)?;
    let provider = providers(&root)?
        .and_then(|mapping| mapping.get(id))
        .ok_or(LOSSY_YAML)?;
    if !yaml_eq(&provider, &wanted) {
        return Err(LOSSY_YAML);
    }
    Ok(Some(text))
}

fn yaml_provider(id: &str, value: YamlValue) -> YamlValue {
    YamlValue::Mapping([(id.to_owned(), value)].into())
}

fn yaml_value(value: &Value) -> YamlValue {
    match value {
        Value::Bool(value) => YamlValue::scalar(*value),
        Value::String(value) => YamlValue::scalar(value.as_str()),
        Value::Number(value) => {
            YamlValue::scalar(value.as_i64().expect("generated counts and costs fit i64"))
        }
        Value::Array(values) => YamlValue::Sequence(values.iter().map(yaml_value).collect()),
        Value::Object(values) => YamlValue::Mapping(
            values
                .iter()
                .map(|(k, v)| (k.clone(), yaml_value(v)))
                .collect(),
        ),
        Value::Null => unreachable!("the generated provider contains no null values"),
    }
}

fn parse_yaml(text: &str) -> std::result::Result<(YamlFile, Option<Mapping>), &'static str> {
    let file = YamlFile::parse(text).to_result().map_err(|_| BAD_YAML)?;
    let mut docs = file.documents();
    let doc = docs.next();
    if docs.next().is_some() || file.to_string() != text {
        return Err(BAD_YAML);
    }
    let comments_only = text.lines().all(|line| {
        let line = line.trim_start_matches([' ', '\t']);
        line.is_empty() || line.starts_with('#')
    });
    if comments_only {
        return Ok((file, None));
    }
    let doc = doc.ok_or(BAD_YAML)?;
    if !Validator::new().validate(&doc).is_empty() {
        return Err(BAD_YAML);
    }
    let root = doc.as_mapping().ok_or(BAD_YAML)?;
    if decorated(&root) {
        return Err(COMPLEX_YAML);
    }
    plain_keys(&root)?;
    Ok((file, Some(root)))
}

fn providers(root: &Mapping) -> std::result::Result<Option<Mapping>, &'static str> {
    match root.get("providers") {
        None => Ok(None),
        Some(YamlNode::Mapping(mapping)) if !decorated(&mapping) => {
            plain_keys(&mapping)?;
            Ok(Some(mapping))
        }
        Some(_) => Err("expected providers to be an unanchored, untagged YAML mapping"),
    }
}

fn plain_keys(mapping: &Mapping) -> std::result::Result<(), &'static str> {
    for entry in mapping.entries() {
        let Some(YamlNode::Scalar(key)) = entry.key_node() else {
            return Err(COMPLEX_YAML);
        };
        let spelling = key.as_string();
        if decorated(&key)
            || !yaml_eq(&key, &spelling)
            || spelling == "<<" && !key.is_quoted() && !key.is_block()
        {
            return Err(COMPLEX_YAML);
        }
    }
    Ok(())
}

fn decorated(value: &impl AsYaml) -> bool {
    value.as_node().is_some_and(|node| {
        // An anchor can sit on a KEY or VALUE wrapper, not on the returned scalar or mapping.
        // Inspect the direct tokens at all those levels, not the contents of unrelated entries.
        node.ancestors()
            .take_while(|ancestor| {
                ancestor == node
                    || matches!(
                        ancestor.kind(),
                        SyntaxKind::KEY | SyntaxKind::VALUE | SyntaxKind::DOCUMENT
                    )
            })
            .any(|part| {
                part.children_with_tokens().any(|child| {
                    child.as_token().is_some_and(|token| {
                        matches!(
                            token.kind(),
                            SyntaxKind::ANCHOR
                                | SyntaxKind::TAG
                                | SyntaxKind::REFERENCE
                                | SyntaxKind::MERGE_KEY
                        )
                    })
                })
            })
    })
}

fn crlf_style(text: &str) -> std::result::Result<bool, &'static str> {
    let mut lf = false;
    let mut crlf = false;
    for (i, &b) in text.as_bytes().iter().enumerate() {
        match b {
            b'\r' if text.as_bytes().get(i + 1) != Some(&b'\n') => return Err(LOSSY_YAML),
            b'\n' if i > 0 && text.as_bytes()[i - 1] == b'\r' => crlf = true,
            b'\n' => lf = true,
            _ => {}
        }
    }
    if lf && crlf {
        Err(LOSSY_YAML)
    } else {
        Ok(crlf)
    }
}

fn with_crlf(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        if let Some(line) = line.strip_suffix('\n') {
            output.push_str(line.strip_suffix('\r').unwrap_or(line));
            output.push_str("\r\n");
        } else {
            output.push_str(line);
        }
    }
    output
}

fn is_insertion(before: &str, after: &str) -> bool {
    let prefix = before
        .bytes()
        .zip(after.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    after.len() > before.len() && after.as_bytes().ends_with(&before.as_bytes()[prefix..])
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn duplicate_escaped_json_key_hidden_inside_an_unrelated_array_is_rejected() {
        assert_eq!(
            pi(
                r#"{"unrelated":[{"a":1,"\u0061":2}]}"#,
                true,
                "sea-oracle",
                &json!({})
            ),
            Err(BAD_JSON)
        );
    }

    #[test]
    fn pi_edits_do_not_round_an_unrelated_providers_precise_number() {
        let text = r#"{"providers":{"custom":{"weight":0.12345678901234567890123456}}}"#;
        let wanted = json!({"api":"openai-completions"});
        let updated = pi(text, true, "sea-oracle", &wanted).unwrap().unwrap();
        assert!(updated.contains("0.12345678901234567890123456"));
        assert_eq!(pi(&updated, true, "sea-oracle", &wanted), Ok(None));
    }

    #[test]
    fn yaml_addition_keeps_crlf_comments_quotes_and_unrelated_aliases() {
        let text = "# existing\r\nshared: &base {label: 'quoted'}\r\nproviders:\r\n  custom: *base # retained\r\n";
        let wanted = json!({"models": [{"id": "null", "maxTokens": 2}]});
        let updated = omp(text, "sea-oracle", &wanted).unwrap().unwrap();
        assert!(updated.starts_with(text));
        assert_eq!(crlf_style(&updated), Ok(true));
        assert_eq!(omp(&updated, "sea-oracle", &wanted), Ok(None));
    }

    #[test]
    fn yaml_edit_path_rejects_anchors_tags_aliases_merges_and_multiple_documents() {
        for text in [
            "providers: &anchor {old: {key: value}}\n",
            "providers: !!map {old: {key: value}}\n",
            "data: &source {}\nproviders: *source\n",
            "data: &source {}\n<<: *source\n",
            "? &key providers\n: {}\n",
            "providers: {}\n---\nproviders: {}\n",
        ] {
            assert!(
                omp(text, "sea-oracle", &json!({"api":"openai-completions"})).is_err(),
                "{text}"
            );
        }
    }

    #[test]
    fn comment_only_yaml_without_final_newline_keeps_comment_and_initializes_provider() {
        let wanted = json!({"api":"openai-completions"});
        let text = omp("# keep me", "sea-oracle", &wanted).unwrap().unwrap();
        assert!(text.starts_with("# keep me\n"));
        assert_eq!(omp(&text, "sea-oracle", &wanted), Ok(None));
    }
}
