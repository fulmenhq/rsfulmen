//! Public configuration merge and deep-copy primitives.
//!
//! Semantics match the Enterprise Three-Layer Configuration Standard:
//!
//! - **Mappings**: last-writer-wins per key; nested mappings merge recursively
//! - **Sequences**: replaced entirely (never concatenated or element-merged)
//! - **Null**: an explicit `null` overlay value deletes that key from a mapping
//! - **Scalars / type changes**: overlay replaces the base value
//!
//! Both inputs are borrowed. The result is a newly owned tree; mutating it
//! cannot alias back into `base` or `overlay`.
//!
//! ## Equality note
//!
//! [`Value`] and [`Node`] carry source spans and compare spans under `==`.
//! Merged trees combine nodes from multiple documents, so use
//! [`crate::yaml::key_eq`] for span-insensitive semantic equality rather than
//! `==`.

use crate::yaml::{Mapping, Node, Value};

/// Deep-merge `overlay` onto `base` without mutating either input.
///
/// Root-level `null` is a last-writer-wins overwrite (the result is `null`).
/// `null` deletes a key only when it appears as a mapping value.
///
/// # Examples
///
/// ```
/// use rsfulmen::config::merge;
/// use rsfulmen::yaml::{key_eq, load_value};
///
/// let base = load_value("a: 1\nnested:\n  x: 1\n  y: 2\n").unwrap();
/// let overlay = load_value("nested:\n  y: 9\n  z: 3\nb: null\n").unwrap();
/// let merged = merge(&base, &overlay);
///
/// let expected = load_value("a: 1\nnested:\n  x: 1\n  y: 9\n  z: 3\n").unwrap();
/// assert!(key_eq(&merged, &expected));
/// ```
pub fn merge(base: &Value, overlay: &Value) -> Value {
    match (base, overlay) {
        (Value::Mapping(base_map), Value::Mapping(overlay_map)) => {
            Value::Mapping(merge_mappings(base_map, overlay_map))
        }
        (_, overlay) => deep_copy(overlay),
    }
}

/// Return a deep copy of `value`.
///
/// [`Value`] is an owned tree with iterative cloning, so the returned copy
/// never aliases the source. The function exists as the public contract
/// matching gofulmen's `DeepCopyMap`.
///
/// # Examples
///
/// ```
/// use rsfulmen::config::deep_copy;
/// use rsfulmen::yaml::{key_eq, load_value, Node, Value};
///
/// let src = load_value("nested:\n  k: original\n").unwrap();
/// let mut copy = deep_copy(&src);
/// if let Value::Mapping(map) = &mut copy {
///     map.insert_new(
///         Node::synthetic(Value::String("extra".into())),
///         Node::synthetic(Value::Bool(true)),
///     )
///     .unwrap();
/// }
/// let expected = load_value("nested:\n  k: original\n").unwrap();
/// assert!(key_eq(&src, &expected));
/// ```
pub fn deep_copy(value: &Value) -> Value {
    value.clone()
}

fn upsert_mapping(map: &mut Mapping, key: Node, value: Node) {
    if map.replace_value(key.value(), value.clone()).is_none() {
        let _ = map.insert_new(key, value);
    }
}

fn merge_mappings(base: &Mapping, overlay: &Mapping) -> Mapping {
    // Mapping key order after merge is not a contract. Overwritten keys keep
    // their position in `base`; newly introduced overlay keys are appended.
    // Do not snapshot insertion order in tests or consumers.
    let mut result = base.clone();
    for (key_node, overlay_node) in overlay.iter() {
        let overlay_value = overlay_node.value();
        if matches!(overlay_value, Value::Null) {
            result.remove(key_node.value());
            continue;
        }

        let merged_node = match (
            result.get_value(key_node.value()).map(Node::value),
            overlay_value,
        ) {
            (Some(Value::Mapping(base_child)), Value::Mapping(overlay_child)) => {
                Node::synthetic(Value::Mapping(merge_mappings(base_child, overlay_child)))
            }
            _ => overlay_node.clone(),
        };
        upsert_mapping(&mut result, key_node.clone(), merged_node);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::yaml::{key_eq, load_value, Integer, Tagged};

    fn yaml(s: &str) -> Value {
        load_value(s).expect("test yaml should parse")
    }

    fn assert_yaml_eq(got: &Value, expected: &Value, context: &str) {
        assert!(
            key_eq(got, expected),
            "{context}: expected {expected:?}, got {got:?}"
        );
    }

    fn mapping(value: &Value) -> &Mapping {
        value.as_mapping().expect("expected mapping")
    }

    fn mapping_mut(value: &mut Value) -> &mut Mapping {
        match value {
            Value::Mapping(m) => m,
            other => panic!("expected mapping, got {other:?}"),
        }
    }

    fn seq_mut(value: &mut Value) -> &mut Vec<Node> {
        match value {
            Value::Sequence(s) => s,
            other => panic!("expected sequence, got {other:?}"),
        }
    }

    fn map_get_mut<'a>(map: &'a mut Mapping, key: &str) -> &'a mut Node {
        map.get_mut(&Value::String(key.to_owned()))
            .unwrap_or_else(|| panic!("missing key {key:?}"))
    }

    #[test]
    fn merge_scalars_last_writer_wins() {
        assert_yaml_eq(&merge(&yaml("1"), &yaml("2")), &yaml("2"), "int");
        assert_yaml_eq(
            &merge(&yaml("true"), &yaml("false")),
            &yaml("false"),
            "bool",
        );
        assert_yaml_eq(&merge(&yaml("keep"), &yaml("take")), &yaml("take"), "str");
    }

    #[test]
    fn merge_nested_objects_recursively() {
        let base = yaml(
            r#"
keep: base
nested:
  x: 1
  y: 2
"#,
        );
        let overlay = yaml(
            r#"
nested:
  y: 9
  z: 3
added: yes
"#,
        );
        let merged = merge(&base, &overlay);
        assert_yaml_eq(
            &merged,
            &yaml(
                r#"
keep: base
nested:
  x: 1
  y: 9
  z: 3
added: yes
"#,
            ),
            "nested merge",
        );
    }

    #[test]
    fn merge_sequences_replace_not_concat() {
        let base = yaml("list: [1, 2, {k: base}]\n");
        let overlay = yaml("list: [9]\n");
        let merged = merge(&base, &overlay);
        assert_yaml_eq(&merged, &yaml("list: [9]\n"), "list replace");
        // Overlay sequence of mappings is not element-merged.
        let base = yaml("items: [{a: 1, b: 2}, {c: 3}]\n");
        let overlay = yaml("items: [{a: 9}]\n");
        assert_yaml_eq(
            &merge(&base, &overlay),
            &yaml("items: [{a: 9}]\n"),
            "items replace",
        );
    }

    #[test]
    fn merge_null_deletes_mapping_key() {
        let base = yaml("a: 1\nb: {nested: keep}\nc: 3\n");
        let overlay = yaml("b: null\n");
        assert_yaml_eq(
            &merge(&base, &overlay),
            &yaml("a: 1\nc: 3\n"),
            "null delete",
        );
    }

    #[test]
    fn merge_nested_null_deletes_only_that_key() {
        let base = yaml("object: {remove: value, keep: value}\n");
        let overlay = yaml("object: {remove: null, added: value}\n");
        assert_yaml_eq(
            &merge(&base, &overlay),
            &yaml("object: {keep: value, added: value}\n"),
            "nested null delete",
        );
    }

    #[test]
    fn merge_root_null_overwrites() {
        let base = yaml("a: 1\n");
        assert_yaml_eq(&merge(&base, &Value::Null), &Value::Null, "root null");
        assert_yaml_eq(
            &merge(&Value::Null, &yaml("a: 1\n")),
            &yaml("a: 1\n"),
            "over root null",
        );
        assert_yaml_eq(
            &merge(&Value::Null, &Value::Null),
            &Value::Null,
            "null over null",
        );
    }

    #[test]
    fn merge_empty_overlay_mapping_is_identity_copy() {
        let base = yaml("a: 1\nnested: {x: 2}\n");
        let merged = merge(&base, &Value::Mapping(Mapping::new()));
        assert_yaml_eq(&merged, &base, "empty overlay");
    }

    #[test]
    fn merge_type_change_replaces() {
        let map = yaml("k: {inner: 1}\n");
        let scalar = yaml("k: 7\n");
        assert_yaml_eq(&merge(&map, &scalar), &yaml("k: 7\n"), "map to scalar");
        assert_yaml_eq(
            &merge(&scalar, &map),
            &yaml("k: {inner: 1}\n"),
            "scalar to map",
        );
        assert_yaml_eq(
            &merge(&yaml("[1, 2]"), &yaml("{a: 1}")),
            &yaml("{a: 1}"),
            "seq to map",
        );
    }

    #[test]
    fn merge_does_not_alias_inputs() {
        let base = yaml(
            r#"
keep: base
object:
  base: kept
  shared:
    - source: base
array:
  - base
"#,
        );
        let overlay = yaml(
            r#"
object:
  overlay:
    - source: overlay
array:
  - overlay
"#,
        );
        let mut merged = merge(&base, &overlay);

        let object_node = map_get_mut(mapping_mut(&mut merged), "object");
        let mut object_val = object_node.value().clone();
        let object = mapping_mut(&mut object_val);
        object.replace_value(
            &Value::String("base".into()),
            Node::synthetic(yaml("changed")),
        );
        *object_node = Node::synthetic(object_val);

        let arr_node = map_get_mut(mapping_mut(&mut merged), "array");
        let mut arr_val = arr_node.value().clone();
        seq_mut(&mut arr_val)[0] = Node::synthetic(yaml("changed"));
        *arr_node = Node::synthetic(arr_val);

        assert_yaml_eq(
            mapping(mapping(&base).get("object").unwrap().value())
                .get("base")
                .unwrap()
                .value(),
            &yaml("kept"),
            "base object must stay intact",
        );
        assert_yaml_eq(
            mapping(&overlay)
                .get("array")
                .unwrap()
                .value()
                .as_sequence()
                .unwrap()[0]
                .value(),
            &yaml("overlay"),
            "overlay array must stay intact",
        );
    }

    #[test]
    fn merge_non_string_mapping_keys() {
        let mut base = Mapping::new();
        base.insert_new(
            Node::synthetic(Value::Int(Integer::from_i128(1))),
            Node::synthetic(yaml("one")),
        )
        .unwrap();
        base.insert_new(
            Node::synthetic(Value::Bool(true)),
            Node::synthetic(yaml("truth")),
        )
        .unwrap();
        let mut overlay = Mapping::new();
        overlay
            .insert_new(
                Node::synthetic(Value::Int(Integer::from_i128(1))),
                Node::synthetic(yaml("uno")),
            )
            .unwrap();
        overlay
            .insert_new(
                Node::synthetic(Value::Bool(true)),
                Node::synthetic(Value::Null),
            )
            .unwrap();
        overlay
            .insert_new(
                Node::synthetic(Value::Int(Integer::from_i128(2))),
                Node::synthetic(yaml("two")),
            )
            .unwrap();

        let merged = merge(&Value::Mapping(base), &Value::Mapping(overlay));
        let map = mapping(&merged);
        assert_yaml_eq(
            map.get_value(&Value::Int(Integer::from_i128(1)))
                .unwrap()
                .value(),
            &yaml("uno"),
            "int key 1",
        );
        assert!(
            map.get_value(&Value::Bool(true)).is_none(),
            "null deletes bool key"
        );
        assert_yaml_eq(
            map.get_value(&Value::Int(Integer::from_i128(2)))
                .unwrap()
                .value(),
            &yaml("two"),
            "int key 2",
        );
    }

    #[test]
    fn deep_copy_is_independent() {
        let src = yaml("map: {slice: [{value: original}]}\n");
        let mut copy = deep_copy(&src);
        let map_node = map_get_mut(mapping_mut(&mut copy), "map");
        *map_node = Node::synthetic(yaml("changed"));

        let src_slice = mapping(mapping(&src).get("map").unwrap().value())
            .get("slice")
            .unwrap()
            .value()
            .as_sequence()
            .unwrap();
        assert_yaml_eq(
            mapping(src_slice[0].value()).get("value").unwrap().value(),
            &yaml("original"),
            "source must not see copy mutations",
        );
    }

    #[test]
    fn deep_copy_preserves_null_and_empty_containers() {
        assert_yaml_eq(&deep_copy(&Value::Null), &Value::Null, "null");
        assert_yaml_eq(
            &deep_copy(&Value::Sequence(Vec::new())),
            &Value::Sequence(Vec::new()),
            "empty seq",
        );
        assert_yaml_eq(
            &deep_copy(&Value::Mapping(Mapping::new())),
            &Value::Mapping(Mapping::new()),
            "empty map",
        );
    }

    #[test]
    fn deep_copy_tagged_value_is_independent() {
        let parsed = yaml("!custom\nnested:\n  k: original\n");
        let tag = match &parsed {
            Value::Tagged(t) => t.tag().clone(),
            other => panic!("expected tagged, got {other:?}"),
        };
        let src = Value::Tagged(Box::new(
            Tagged::new(tag, Node::synthetic(yaml("nested: {k: original}"))).unwrap(),
        ));
        let mut copy = deep_copy(&src);
        if let Value::Tagged(tagged) = &mut copy {
            let mut inner = tagged.value().value().clone();
            *map_get_mut(mapping_mut(&mut inner), "nested") = Node::synthetic(yaml("changed"));
            **tagged = Tagged::new(tagged.tag().clone(), Node::synthetic(inner)).unwrap();
        } else {
            panic!("expected tagged copy");
        }
        if let Value::Tagged(tagged) = &src {
            assert_yaml_eq(
                mapping(
                    mapping(tagged.value().value())
                        .get("nested")
                        .unwrap()
                        .value(),
                )
                .get("k")
                .unwrap()
                .value(),
                &yaml("original"),
                "tagged source must stay intact",
            );
        }
    }

    fn merge_layers(layers: &[Value]) -> Value {
        let (first, rest) = layers.split_first().expect("at least one layer");
        rest.iter()
            .fold(deep_copy(first), |acc, layer| merge(&acc, layer))
    }

    #[derive(serde::Deserialize)]
    struct GofulmenParityDoc {
        cases: Vec<GofulmenParityCase>,
    }

    #[derive(serde::Deserialize)]
    struct GofulmenParityCase {
        name: String,
        base: Value,
        overlay: Value,
        expected: Value,
    }

    #[test]
    fn gofulmen_merge_parity_fixtures() {
        // Ported from https://github.com/fulmenhq/gofulmen/blob/main/config/primitives_test.go
        let doc: GofulmenParityDoc =
            crate::yaml::from_str(include_str!("testdata/gofulmen-merge-parity.yaml"))
                .expect("parity fixture yaml should parse");
        assert!(
            !doc.cases.is_empty(),
            "parity fixture file must contain cases"
        );

        for case in &doc.cases {
            let got = merge(&case.base, &case.overlay);
            assert!(
                key_eq(&got, &case.expected),
                "parity case `{}` failed: expected {:?}, got {:?}",
                case.name,
                case.expected,
                got
            );
        }
    }

    #[test]
    fn merge_defaults_user_env_null_delete_then_restore() {
        let defaults = yaml(
            r#"
keep: from-defaults
deleted_then_restored: from-defaults
stays_deleted: from-defaults
nested:
  x: 1
  y: 2
"#,
        );
        let user = yaml(
            r#"
deleted_then_restored: null
stays_deleted: null
nested:
  y: null
  z: 3
"#,
        );
        let env = yaml(
            r#"
deleted_then_restored: from-env
nested:
  y: from-env
"#,
        );

        let merged = merge_layers(&[defaults, user, env]);
        assert_yaml_eq(
            &merged,
            &yaml(
                r#"
keep: from-defaults
deleted_then_restored: from-env
nested:
  x: 1
  z: 3
  y: from-env
"#,
            ),
            "defaults-user-env",
        );
        let map = mapping(&merged);
        assert!(
            map.get("stays_deleted").is_none(),
            "null in user with no later restore must omit the key"
        );
    }

    #[test]
    fn merge_null_missing_key_null_in_sequence_and_map_over_null_base() {
        let missing = merge(&yaml("a: 1\n"), &yaml("absent: null\n"));
        assert_yaml_eq(&missing, &yaml("a: 1\n"), "missing key null");
        assert!(
            mapping(&missing).get("absent").is_none(),
            "null for a key that was never present is a no-op, not an inserted null"
        );

        let with_seq = merge(
            &yaml("list: [1, 2]\nkeep: yes\n"),
            &yaml("list: [9, null, 8]\n"),
        );
        assert_yaml_eq(
            &with_seq,
            &yaml("keep: yes\nlist: [9, null, 8]\n"),
            "seq null",
        );
        let seq = mapping(&with_seq)
            .get("list")
            .unwrap()
            .value()
            .as_sequence()
            .expect("list must remain a sequence");
        assert!(
            key_eq(seq[1].value(), &Value::Null),
            "null inside a sequence is a value"
        );

        let over_null = merge(
            &yaml("k: null\nkeep: 1\nnested:\n  inner: null\n"),
            &yaml("k:\n  child: 2\nnested:\n  inner:\n    rebuilt: true\n"),
        );
        assert_yaml_eq(
            &over_null,
            &yaml("k:\n  child: 2\nkeep: 1\nnested:\n  inner:\n    rebuilt: true\n"),
            "map over null",
        );
    }

    #[cfg(feature = "three-layer-config")]
    #[test]
    fn three_layer_agrees_with_public_merge() {
        use crate::config::three_layer::{merge_with_provenance, ConfigLayer, Provenance};

        let cases: Vec<Vec<Value>> = vec![
            vec![
                yaml("a: 1\nnested:\n  x: 1\n  list: [1, 2]\n"),
                yaml("a: 2\nnested:\n  y: 2\n  list: [9]\n"),
                yaml("a: 3\nnested:\n  x: 10\n"),
            ],
            vec![
                yaml("keep: from-defaults\ndeleted_then_restored: from-defaults\nstays_deleted: from-defaults\n"),
                yaml("deleted_then_restored: null\nstays_deleted: null\n"),
                yaml("deleted_then_restored: from-env\n"),
            ],
            vec![yaml("k: null\n"), yaml("k:\n  child: 2\n")],
            vec![yaml("list: [1, 2]\n"), yaml("list: [9, null, 8]\n")],
            vec![yaml("a: 1\n"), yaml("absent: null\n")],
            vec![yaml("{a: 1}"), yaml("null"), yaml("{a: 2}")],
        ];

        for layers in cases {
            let via_public = merge_layers(&layers);
            let (first, rest) = layers.split_first().unwrap();
            let mut provenance = Provenance::default();
            let via_three = rest.iter().fold(deep_copy(first), |acc, overlay| {
                merge_with_provenance(
                    acc,
                    deep_copy(overlay),
                    ConfigLayer::Runtime,
                    &mut provenance,
                    "",
                )
            });
            assert!(
                key_eq(&via_public, &via_three),
                "three_layer must use the same value merge as config::merge"
            );
        }
    }
}
