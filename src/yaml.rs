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
/// Projection rules:
/// - Nesting depth is bounded by [`MAX_JSON_PROJECTION_DEPTH`] (128).
/// - Integers in `i64::MIN..=u64::MAX` map losslessly to `serde_json::Number`
///   (including 64-bit integers outside IEEE 754 `±(2^53 - 1)`). Integers
///   outside 64-bit range are rejected.
/// - Finite floats map to `serde_json::Number`; `NaN`, `+inf`, and `-inf` are
///   rejected.
/// - Mapping keys must be YAML strings; non-string keys are rejected.
/// - Custom [`Value::Tagged`] nodes are rejected rather than silently stripped.
#[cfg(feature = "json")]
pub fn value_to_json(value: &Value) -> Result<serde_json::Value, String> {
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
                        return Err(format!("integer {i} exceeds 64-bit JSON number range"));
                    }
                }
                Value::Float(f) => {
                    if !f.is_finite() {
                        return Err(format!(
                            "non-finite float {f} cannot be represented in JSON"
                        ));
                    }
                    let num = serde_json::Number::from_f64(*f)
                        .ok_or_else(|| format!("float {f} cannot be represented in JSON"))?;
                    results.push(serde_json::Value::Number(num));
                }
                Value::String(s) => results.push(serde_json::Value::String(s.clone())),
                Value::Sequence(items) => {
                    let next_depth = depth + 1;
                    if next_depth > MAX_JSON_PROJECTION_DEPTH {
                        return Err(format!(
                            "nesting depth exceeds maximum ({MAX_JSON_PROJECTION_DEPTH})"
                        ));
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
                        return Err(format!(
                            "nesting depth exceeds maximum ({MAX_JSON_PROJECTION_DEPTH})"
                        ));
                    }
                    let mut keys = Vec::with_capacity(map.len());
                    let mut vals = Vec::with_capacity(map.len());
                    for (k, v) in map.iter() {
                        let Some(key) = k.value().as_str() else {
                            return Err(format!(
                                "non-string mapping key ({}) cannot be represented in JSON",
                                k.value().kind_name()
                            ));
                        };
                        keys.push(key.to_owned());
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
                    return Err(format!(
                        "tagged YAML value '{}' cannot be represented in JSON",
                        tagged.tag().uri()
                    ));
                }
                _ => {
                    return Err(format!(
                        "unsupported YAML value kind ({}) cannot be represented in JSON",
                        value.kind_name()
                    ));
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

    results
        .pop()
        .ok_or_else(|| "internal error: empty projection result".to_string())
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
        assert!(value_to_json(&too_big).is_err());
    }

    #[test]
    fn value_to_json_rejects_non_finite_floats() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let err = value_to_json(&Value::Float(bad)).unwrap_err();
            assert!(err.contains("non-finite float"), "err={err}");
        }
        let ok = value_to_json(&Value::Float(3.5)).expect("finite float");
        assert_eq!(ok.as_f64(), Some(3.5));
    }

    #[test]
    fn value_to_json_rejects_non_string_keys_and_tagged_values() {
        let mut map = Mapping::new();
        map.insert_new(
            Node::synthetic(Value::Int(Integer::from_i128(1))),
            Node::synthetic(Value::String("one".into())),
        )
        .unwrap();
        let err = value_to_json(&Value::Mapping(map)).unwrap_err();
        assert!(err.contains("non-string mapping key"), "err={err}");

        let tagged_val = load_value("!custom hello").expect("parse tagged");
        let err = value_to_json(&tagged_val).unwrap_err();
        assert!(err.contains("tagged YAML value"), "err={err}");
    }

    #[test]
    fn value_to_json_rejects_excessive_sequence_and_mapping_depth() {
        // Build a synthetic sequence nested deeper than MAX_JSON_PROJECTION_DEPTH.
        let mut deep_seq = Value::Null;
        for _ in 0..=MAX_JSON_PROJECTION_DEPTH {
            deep_seq = Value::Sequence(vec![Node::synthetic(deep_seq)]);
        }
        let err = value_to_json(&deep_seq).unwrap_err();
        assert!(err.contains("nesting depth exceeds maximum"), "err={err}");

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
        assert!(err.contains("nesting depth exceeds maximum"), "err={err}");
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
