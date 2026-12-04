//! Advanced validator tests: from_schema, boolean schemas, boundaries,
//! nested arrays, multiple errors, and ValidationResult helpers.

use super::*;
use serde_json::json;

// ── ValidationResult helpers ──────────────────────────────────────────────

#[test]
fn test_validation_result_into_result_ok() {
    let r = ValidationResult { errors: vec![] };
    assert!(r.into_result().is_ok());
}

#[test]
fn test_validation_result_into_result_err() {
    let r = ValidationResult {
        errors: vec![ValidationError {
            path: "params.x".into(),
            message: "bad".into(),
        }],
    };
    let err = r.into_result().unwrap_err();
    assert!(err.contains("params.x"));
}

// ── from_schema ───────────────────────────────────────────────────────────

#[test]
fn test_from_schema_direct() {
    let schema = json!({ "type": "string", "minLength": 1 });
    let v = ToolValidator::from_schema(schema);
    assert!(v.validate_input(&json!("hello")).is_valid());
    assert!(!v.validate_input(&json!("")).is_valid());
}

// ── boolean schema (JSON Schema `true`/`false`) ───────────────────────────

#[test]
fn test_boolean_schema_true_accepts_anything() {
    // `true` schema: any value is valid
    let v = ToolValidator::from_schema(json!(true));
    assert!(v.validate_input(&json!(null)).is_valid());
    assert!(v.validate_input(&json!(42)).is_valid());
    assert!(v.validate_input(&json!("hello")).is_valid());
    assert!(v.validate_input(&json!({"x": 1})).is_valid());
}

#[test]
fn test_boolean_schema_false_accepts_anything() {
    // Our validator skips validation for non-object schemas (incl. `false`)
    // so no errors are generated — matches lenient "unknown schema → skip" policy.
    let v = ToolValidator::from_schema(json!(false));
    assert!(v.validate_input(&json!(null)).is_valid());
}

// ── deeply nested array items ─────────────────────────────────────────────

#[test]
fn test_nested_array_items_type_check() {
    // Array of arrays of numbers
    let v = ToolValidator::from_schema(json!({
        "type": "array",
        "items": {
            "type": "array",
            "items": { "type": "number" }
        }
    }));
    assert!(v.validate_input(&json!([[1.0, 2.0], [3.0]])).is_valid());
    let result = v.validate_input(&json!([[1.0, "bad"], [3.0]]));
    assert!(!result.is_valid());
    // Path should include both array indices
    assert!(result.errors[0].path.contains("[0]"));
    assert!(result.errors[0].path.contains("[1]"));
}

// ── enum inside property ──────────────────────────────────────────────────

#[test]
fn test_enum_inside_property() {
    let v = ToolValidator::from_schema(json!({
        "type": "object",
        "properties": {
            "mode": { "enum": ["read", "write", "append"] }
        }
    }));
    assert!(v.validate_input(&json!({"mode": "read"})).is_valid());
    let result = v.validate_input(&json!({"mode": "invalid"}));
    assert!(!result.is_valid());
    assert!(result.errors[0].path.contains("mode"));
}

// ── multiple errors accumulate ────────────────────────────────────────────

#[test]
fn test_multiple_errors_accumulate() {
    let v = ToolValidator::from_schema(json!({
        "type": "object",
        "required": ["x", "y"],
        "properties": {
            "x": { "type": "number", "minimum": 0.0 },
            "y": { "type": "string", "maxLength": 5 }
        }
    }));
    // x wrong type, y too long
    let result = v.validate_input(&json!({"x": "bad", "y": "toolong"}));
    assert!(!result.is_valid());
    // Should have at least 2 errors (type mismatch for x + length for y)
    assert!(result.errors.len() >= 2);
}

// ── array with both minItems and items schema ─────────────────────────────

#[test]
fn test_array_min_items_and_items_schema() {
    let v = ToolValidator::from_schema(json!({
        "type": "array",
        "minItems": 2,
        "items": { "type": "number" }
    }));
    assert!(v.validate_input(&json!([1.0, 2.0])).is_valid());
    // Too short
    assert!(!v.validate_input(&json!([1.0])).is_valid());
    // Correct length but wrong item type
    let result = v.validate_input(&json!([1.0, "oops"]));
    assert!(!result.is_valid());
}

// ── string boundary at exact limits ──────────────────────────────────────

#[test]
fn test_string_exact_min_max_length() {
    let v = ToolValidator::from_schema(json!({
        "type": "string",
        "minLength": 3,
        "maxLength": 5
    }));
    assert!(v.validate_input(&json!("abc")).is_valid()); // exactly 3
    assert!(v.validate_input(&json!("abcde")).is_valid()); // exactly 5
    assert!(!v.validate_input(&json!("ab")).is_valid()); // 2 < min
    assert!(!v.validate_input(&json!("abcdef")).is_valid()); // 6 > max
}

// ── numeric boundary at exact limits ─────────────────────────────────────

#[test]
fn test_numeric_exact_min_max() {
    let v = ToolValidator::from_schema(json!({
        "type": "number",
        "minimum": 0.0,
        "maximum": 1.0
    }));
    assert!(v.validate_input(&json!(0.0)).is_valid()); // exactly min
    assert!(v.validate_input(&json!(1.0)).is_valid()); // exactly max
    assert!(!v.validate_input(&json!(-0.001)).is_valid());
    assert!(!v.validate_input(&json!(1.001)).is_valid());
}

// ── error message format ──────────────────────────────────────────────────

#[test]
fn test_validation_error_display() {
    let e = ValidationError {
        path: "params.radius".into(),
        message: "must be >= 0".into(),
    };
    assert_eq!(e.to_string(), "params.radius: must be >= 0");
}

// ── recursion depth guard & zero-clone validate_schema ───────────────────

fn nested_object_schema_and_value(levels: usize) -> (serde_json::Value, serde_json::Value) {
    let mut schema = json!({ "type": "number", "minimum": 0.0 });
    let mut value = json!(1.0);
    for _ in 0..levels {
        schema = json!({
            "type": "object",
            "properties": { "nested": schema }
        });
        value = json!({ "nested": value });
    }
    (schema, value)
}

fn nested_array_schema_and_value(levels: usize) -> (serde_json::Value, serde_json::Value) {
    let mut schema = json!({ "type": "number" });
    let mut value = json!(42.0);
    for _ in 0..levels {
        schema = json!({
            "type": "array",
            "items": schema
        });
        value = json!([value]);
    }
    (schema, value)
}

#[test]
fn test_validate_schema_parity_with_validator_new() {
    let meta = ToolMeta {
        name: "create_sphere".into(),
        dcc: "maya".into(),
        input_schema: json!({
            "type": "object",
            "required": ["radius"],
            "properties": { "radius": { "type": "number", "minimum": 0.0 } }
        }),
        ..Default::default()
    };
    let validator = ToolValidator::new(&meta);
    let good = json!({ "radius": 2.5 });
    let bad = json!({ "radius": -1.0 });

    assert!(ToolValidator::validate_schema(&meta.input_schema, &good).is_valid());
    assert_eq!(
        ToolValidator::validate_schema(&meta.input_schema, &bad).errors,
        validator.validate_input(&bad).errors
    );
}

#[test]
fn test_validator_allows_63_deep_objects_and_arrays() {
    let (obj_schema, obj_val) = nested_object_schema_and_value(MAX_VALIDATION_DEPTH - 1);
    assert!(ToolValidator::validate_schema(&obj_schema, &obj_val).is_valid());

    let (arr_schema, arr_val) = nested_array_schema_and_value(MAX_VALIDATION_DEPTH - 1);
    assert!(ToolValidator::validate_schema(&arr_schema, &arr_val).is_valid());
}

#[test]
fn test_validator_rejects_over_max_depth_objects() {
    let (schema, val) = nested_object_schema_and_value(MAX_VALIDATION_DEPTH + 1);
    let res = ToolValidator::validate_schema(&schema, &val);
    assert!(!res.is_valid());
    assert!(
        res.errors
            .iter()
            .any(|e| e.message.contains("depth exceeded maximum"))
    );
}

#[test]
fn test_validator_rejects_over_max_depth_arrays() {
    let (schema, val) = nested_array_schema_and_value(MAX_VALIDATION_DEPTH + 1);
    let res = ToolValidator::validate_schema(&schema, &val);
    assert!(!res.is_valid());
    assert!(
        res.errors
            .iter()
            .any(|e| e.message.contains("depth exceeded maximum"))
    );
}
