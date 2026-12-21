//! Memory-safe YAML loading, tree manipulation, and JSON projection backed by
//! `yamlprims`.
//!
//! All YAML parsing and serialization in `rsfulmen` routes through this module
//! (zero `unsafe` code, no `libyaml`).
//!
//! ## Equality semantics
//!
//! [`Node`] and [`Value`] implement `PartialEq` **including source spans**, so
//! two semantically identical trees parsed from different inputs compare
//! unequal under `==`. Use [`key_eq`] for span-insensitive semantic data
//! equality (ignores spans, alias/merge provenance, tag spelling, and mapping
//! key order).
//!
//! ## Resource limits
//!
//! Default [`Options`] enforce `yamlprims` bounded limits (8 MiB input,
//! 250,000 nodes / 100,000 expanded nodes, 64 MiB owned memory, nesting depth
//! 128). Callers parsing untrusted documents may supply tighter [`Options`] /
//! [`Limits`] via `*_with` functions.

pub use yamlprims::{
    emit, emit_with, from_node, from_slice, from_slice_with, from_str, from_str_with, key_eq, load,
    load_bytes, load_with, to_node, to_string, to_string_with, CompatQuoting, Document, EmitLimits,
    EmitOptions, Error, ErrorDetail, ErrorKind, InsertError, Integer, LimitKind, Limits, Location,
    Mapping, MergeKeys, Node, NodeSpan, Options, PathSegment, Related, RelatedRole, Site, Span,
    SyntaxKind, Tag, Tagged, UnknownTags, Value, Via,
};

/// Maximum container nesting depth accepted by [`value_to_json`].
///
/// Matches `yamlprims`'s default parser depth limit so hand-built trees via
/// [`Node::synthetic`] cannot exhaust the stack during JSON projection.
#[cfg(feature = "json")]
pub const MAX_JSON_PROJECTION_DEPTH: usize = 128;

/// Error returned when a YAML [`Value`] cannot be projected to [`serde_json::Value`].
///
/// Requires the `json` feature.
#[cfg(feature = "json")]
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum JsonProjectionError {
    /// Integer falls outside the 64-bit JSON number range (`i64::MIN..=u64::MAX`).
    IntegerOutOfRange {
        /// Decimal representation of the out-of-range integer.
        value: String,
    },
    /// Floating-point value is `NaN`, `+inf`, or `-inf` and cannot be represented in JSON.
    NonFiniteFloat {
        /// Display representation of the non-finite float.
        value: String,
    },
    /// Mapping key is neither a string nor an integer (e.g. bool, float, null, sequence, mapping).
    UnsupportedKey {
        /// YAML value kind name of the rejected key.
        kind: &'static str,
    },
    /// Two mapping keys project to the same JSON object key (for example `1:` and `"1":`).
    DuplicateProjectedKey {
        /// Colliding JSON object key.
        key: String,
    },
    /// Tagged YAML value cannot be represented losslessly in JSON.
    TaggedValue {
        /// Tag URI on the rejected node.
        tag: String,
    },
    /// Container nesting depth exceeds [`MAX_JSON_PROJECTION_DEPTH`].
    DepthExceeded {
        /// Maximum supported nesting depth.
        max_depth: usize,
    },
    /// Unrecognized [`Value`] variant.
    UnsupportedValueKind {
        /// YAML value kind name.
        kind: &'static str,
    },
}

#[cfg(feature = "json")]
impl std::fmt::Display for JsonProjectionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::IntegerOutOfRange { value } => {
                write!(f, "integer {value} exceeds 64-bit JSON number range")
            }
            Self::NonFiniteFloat { value } => {
                write!(f, "non-finite float {value} cannot be represented in JSON")
            }
            Self::UnsupportedKey { kind } => {
                write!(
                    f,
                    "unsupported mapping key ({kind}) cannot be represented in JSON"
                )
            }
            Self::DuplicateProjectedKey { key } => {
                write!(
                    f,
                    "duplicate JSON object key {key:?} after projecting mapping keys"
                )
            }
            Self::TaggedValue { tag } => {
                write!(f, "tagged YAML value '{tag}' cannot be represented in JSON")
            }
            Self::DepthExceeded { max_depth } => {
                write!(f, "nesting depth exceeds maximum ({max_depth})")
            }
            Self::UnsupportedValueKind { kind } => {
                write!(
                    f,
                    "unsupported YAML value kind ({kind}) cannot be represented in JSON"
                )
            }
        }
    }
}

#[cfg(feature = "json")]
impl std::error::Error for JsonProjectionError {}

/// Load a single YAML document from UTF-8 text and return its root [`Value`].
pub fn load_value(input: &str) -> Result<Value, Error> {
    Ok(load(input)?.into_root().into_value())
}

/// Load a single YAML document from raw bytes and return its root [`Value`].
pub fn load_value_bytes(bytes: &[u8]) -> Result<Value, Error> {
    Ok(load_bytes(bytes, &Options::default())?
        .into_root()
        .into_value())
}

/// Convert a [`Value`] tree directly to [`serde_json::Value`] iteratively
/// without a YAML emit/re-parse round-trip.
///
/// Requires the `json` feature.
///
/// Projection rules:
/// - Nesting depth is bounded by [`MAX_JSON_PROJECTION_DEPTH`] (128).
/// - Integers in `i64::MIN..=u64::MAX` map losslessly to `serde_json::Number`
///   (including 64-bit integers outside IEEE 754 `±(2^53 - 1)`). Integers
///   outside 64-bit range are rejected with [`JsonProjectionError::IntegerOutOfRange`].
/// - Finite floats map to `serde_json::Number`; `NaN`, `+inf`, and `-inf` are
///   rejected with [`JsonProjectionError::NonFiniteFloat`].
/// - Mapping keys must be YAML strings or integers (integers project to their
///   decimal string representation). Collisions between projected keys (such as
///   `1:` and `"1":`) return [`JsonProjectionError::DuplicateProjectedKey`];
///   bool, float, null, and collection keys return [`JsonProjectionError::UnsupportedKey`].
/// - [`Value::Tagged`] nodes (including custom tags and `!!binary`) are rejected
///   with [`JsonProjectionError::TaggedValue`] rather than silently stripped.
#[cfg(feature = "json")]
pub fn value_to_json(value: &Value) -> Result<serde_json::Value, JsonProjectionError> {
    enum Step<'a> {
        Visit { value: &'a Value, depth: usize },
        FinishArray { len: usize },
        FinishObject { keys: Vec<String> },
    }

    let mut work: Vec<Step<'_>> = vec![Step::Visit { value, depth: 0 }];
    let mut results: Vec<serde_json::Value> = Vec::new();

    while let Some(step) = work.pop() {
        match step {
            Step::Visit { value, depth } => match value {
                Value::Null => results.push(serde_json::Value::Null),
                Value::Bool(b) => results.push(serde_json::Value::Bool(*b)),
                Value::Int(i) => {
                    if let Some(v) = i.to_i64() {
                        results.push(serde_json::Value::Number(v.into()));
                    } else if let Some(v) = i.to_u64() {
                        results.push(serde_json::Value::Number(v.into()));
                    } else {
                        return Err(JsonProjectionError::IntegerOutOfRange {
                            value: i.to_string(),
                        });
                    }
                }
                Value::Float(f) => {
                    if !f.is_finite() {
                        return Err(JsonProjectionError::NonFiniteFloat {
                            value: f.to_string(),
                        });
                    }
                    let num = serde_json::Number::from_f64(*f).ok_or_else(|| {
                        JsonProjectionError::NonFiniteFloat {
                            value: f.to_string(),
                        }
                    })?;
                    results.push(serde_json::Value::Number(num));
                }
                Value::String(s) => results.push(serde_json::Value::String(s.clone())),
                Value::Sequence(items) => {
                    let next_depth = depth + 1;
                    if next_depth > MAX_JSON_PROJECTION_DEPTH {
                        return Err(JsonProjectionError::DepthExceeded {
                            max_depth: MAX_JSON_PROJECTION_DEPTH,
                        });
                    }
                    work.push(Step::FinishArray { len: items.len() });
                    for item in items.iter().rev() {
                        work.push(Step::Visit {
                            value: item.value(),
                            depth: next_depth,
                        });
                    }
                }
                Value::Mapping(map) => {
                    let next_depth = depth + 1;
                    if next_depth > MAX_JSON_PROJECTION_DEPTH {
                        return Err(JsonProjectionError::DepthExceeded {
                            max_depth: MAX_JSON_PROJECTION_DEPTH,
                        });
                    }
                    let mut keys = Vec::with_capacity(map.len());
                    let mut seen = std::collections::HashSet::with_capacity(map.len());
                    let mut vals = Vec::with_capacity(map.len());
                    for (k, v) in map.iter() {
                        let key = match k.value() {
                            Value::String(s) => s.clone(),
                            Value::Int(i) => i.to_string(),
                            other => {
                                return Err(JsonProjectionError::UnsupportedKey {
                                    kind: other.kind_name(),
                                });
                            }
                        };
                        if !seen.insert(key.clone()) {
                            return Err(JsonProjectionError::DuplicateProjectedKey { key });
                        }
                        keys.push(key);
                        vals.push(v.value());
                    }
                    work.push(Step::FinishObject { keys });
                    for v in vals.into_iter().rev() {
                        work.push(Step::Visit {
                            value: v,
                            depth: next_depth,
                        });
                    }
                }
                Value::Tagged(tagged) => {
                    return Err(JsonProjectionError::TaggedValue {
                        tag: tagged.tag().uri().to_string(),
                    });
                }
                _ => {
                    return Err(JsonProjectionError::UnsupportedValueKind {
                        kind: value.kind_name(),
                    });
                }
            },
            Step::FinishArray { len } => {
                let start = results.len() - len;
                let items = results.split_off(start);
                results.push(serde_json::Value::Array(items));
            }
            Step::FinishObject { keys } => {
                let start = results.len() - keys.len();
                let vals = results.split_off(start);
                let mut map = serde_json::Map::with_capacity(keys.len());
                for (k, v) in keys.into_iter().zip(vals) {
                    map.insert(k, v);
                }
                results.push(serde_json::Value::Object(map));
            }
        }
    }

    Ok(results
        .pop()
        .expect("value_to_json invariant: root visit produces one value"))
}

#[cfg(all(test, feature = "json"))]
mod tests {
    use super::*;

    #[test]
    fn value_to_json_preserves_64bit_integers_beyond_2_53() {
        let safe_max: i64 = (1_i64 << 53) - 1;
        let beyond_pos: i64 = (1_i64 << 53) + 1;
        let beyond_neg: i64 = -((1_i64 << 53) + 1);

        for n in [
            safe_max,
            -safe_max,
            beyond_pos,
            beyond_neg,
            i64::MAX,
            i64::MIN,
        ] {
            let val = Value::Int(Integer::from_i128(i128::from(n)));
            let json = value_to_json(&val).expect("64-bit int should project");
            assert_eq!(json.as_i64(), Some(n));
        }

        let u64_max = Value::Int(Integer::from_u128(u128::from(u64::MAX)));
        let json = value_to_json(&u64_max).expect("u64::MAX should project");
        assert_eq!(json.as_u64(), Some(u64::MAX));

        // 128-bit integer outside 64-bit range is refused.
        let too_big = Value::Int(Integer::from_u128(u128::from(u64::MAX) + 1));
        assert!(matches!(
            value_to_json(&too_big),
            Err(JsonProjectionError::IntegerOutOfRange { .. })
        ));
    }

    #[test]
    fn value_to_json_rejects_non_finite_floats() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let err = value_to_json(&Value::Float(bad)).unwrap_err();
            assert!(
                matches!(err, JsonProjectionError::NonFiniteFloat { .. }),
                "err={err:?}"
            );
        }
        // Also pin parsed YAML .nan / .inf / -.inf -> JSON rejection.
        for yaml_text in [".nan\n", ".inf\n", "-.inf\n"] {
            let val = load_value(yaml_text).expect("parse non-finite float");
            let err = value_to_json(&val).unwrap_err();
            assert!(
                matches!(err, JsonProjectionError::NonFiniteFloat { .. }),
                "yaml={yaml_text:?} err={err:?}"
            );
        }
        let ok = value_to_json(&Value::Float(3.5)).expect("finite float");
        assert_eq!(ok.as_f64(), Some(3.5));
    }

    #[test]
    fn value_to_json_projects_integer_keys_and_rejects_collisions() {
        let val = load_value("200: ok\n404: not found\n-1: negative\n").expect("parse int keys");
        let json = value_to_json(&val).expect("integer keys should project to decimal strings");
        assert_eq!(
            json,
            serde_json::json!({
                "200": "ok",
                "404": "not found",
                "-1": "negative",
            })
        );

        // Collision between integer key `1:` and string key `"1":` must fail.
        let colliding = load_value("1: int\n\"1\": str\n").expect("parse colliding keys");
        let err = value_to_json(&colliding).unwrap_err();
        assert_eq!(
            err,
            JsonProjectionError::DuplicateProjectedKey {
                key: "1".to_string()
            }
        );
    }

    #[test]
    fn value_to_json_rejects_bool_float_null_keys_and_tagged_values() {
        for (yaml_text, expected_kind) in [
            ("true: yes\n", "bool"),
            ("1.5: frac\n", "float"),
            ("null: empty\n", "null"),
        ] {
            let val = load_value(yaml_text).expect("parse non-string key");
            let err = value_to_json(&val).unwrap_err();
            assert_eq!(
                err,
                JsonProjectionError::UnsupportedKey {
                    kind: expected_kind
                },
                "yaml={yaml_text:?}"
            );
        }

        for yaml_text in ["!custom hello\n", "!!binary SGVsbG8=\n"] {
            let tagged_val = load_value(yaml_text).expect("parse tagged");
            let err = value_to_json(&tagged_val).unwrap_err();
            assert!(
                matches!(err, JsonProjectionError::TaggedValue { .. }),
                "yaml={yaml_text:?} err={err:?}"
            );
        }
    }

    #[test]
    fn value_to_json_rejects_excessive_sequence_and_mapping_depth() {
        // Build a synthetic sequence nested deeper than MAX_JSON_PROJECTION_DEPTH.
        let mut deep_seq = Value::Null;
        for _ in 0..=MAX_JSON_PROJECTION_DEPTH {
            deep_seq = Value::Sequence(vec![Node::synthetic(deep_seq)]);
        }
        let err = value_to_json(&deep_seq).unwrap_err();
        assert_eq!(
            err,
            JsonProjectionError::DepthExceeded {
                max_depth: MAX_JSON_PROJECTION_DEPTH
            }
        );

        // Build a synthetic mapping nested deeper than MAX_JSON_PROJECTION_DEPTH.
        let mut deep_map = Value::Null;
        for _ in 0..=MAX_JSON_PROJECTION_DEPTH {
            let mut m = Mapping::new();
            m.insert_new(
                Node::synthetic(Value::String("k".into())),
                Node::synthetic(deep_map),
            )
            .unwrap();
            deep_map = Value::Mapping(m);
        }
        let err = value_to_json(&deep_map).unwrap_err();
        assert_eq!(
            err,
            JsonProjectionError::DepthExceeded {
                max_depth: MAX_JSON_PROJECTION_DEPTH
            }
        );
    }

    #[test]
    fn yaml_1_2_core_behaviour_changes_pinned() {
        // 1. Leading-zero scalars are base-10 integers in YAML 1.2 Core (quote to keep string).
        let leading_zero = load_value("mode: 0644\nzip: 0123\nquoted: \"0644\"\n").unwrap();
        let map = leading_zero.as_mapping().unwrap();
        assert_eq!(
            map.get("mode")
                .unwrap()
                .value()
                .as_integer()
                .and_then(Integer::to_i64),
            Some(644)
        );
        assert_eq!(
            map.get("zip")
                .unwrap()
                .value()
                .as_integer()
                .and_then(Integer::to_i64),
            Some(123)
        );
        assert_eq!(map.get("quoted").unwrap().value().as_str(), Some("0644"));

        // 2. Unquoted numbers/booleans into String fields fail; quoted strings succeed.
        #[derive(serde::Deserialize, Debug)]
        struct StringFields {
            #[allow(dead_code)]
            version: String,
            #[allow(dead_code)]
            description: String,
        }
        assert!(from_str::<StringFields>("version: 1.10\ndescription: ok\n").is_err());
        assert!(from_str::<StringFields>("version: 2\ndescription: ok\n").is_err());
        assert!(from_str::<StringFields>("version: \"1.10\"\ndescription: true\n").is_err());
        let ok: StringFields =
            from_str("version: \"1.10\"\ndescription: \"true\"\n").expect("quoted strings load");
        assert_eq!(ok.version, "1.10");
        assert_eq!(ok.description, "true");

        // 3. Merge keys (`<<: *a`) are rejected under default Options.
        let merge_err = load_value("base: &a\n  x: 1\nchild:\n  <<: *a\n").unwrap_err();
        assert_eq!(merge_err.kind, ErrorKind::MergeRejected);

        // 4. Binary literal `0b11` is a string in YAML 1.2 Core.
        let bin = load_value("a: 0b11\n").unwrap();
        assert_eq!(
            bin.as_mapping().unwrap().get("a").unwrap().value().as_str(),
            Some("0b11")
        );
    }

    #[test]
    fn facade_reexports_supporting_option_and_diagnostic_types() {
        let mut opts = Options::default();
        opts.merge_keys = MergeKeys::Reject;
        opts.unknown_tags = UnknownTags::Preserve;
        let _ = EmitOptions::default();
        let _ = EmitLimits::default();
        let _ = CompatQuoting::default();
        let doc = load_with("a: 1\n", &opts).expect("load_with");
        assert!(key_eq(
            doc.root().value(),
            &load_value("a: 1\n").expect("load_value")
        ));
    }
}
