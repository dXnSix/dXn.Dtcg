#![cfg(feature = "expressions")]

use dxn_dtcg::{
    DtcgDiagnosticCode, DtcgDiagnosticDetail, ExpressionDiagnosticKind, ValueExtensions,
    expressions::{
        ExpressionEvaluator, ExpressionOptions, StandaloneExpression, evaluate_expression,
    },
};
use serde_json::{Map, json};
use wasm_bindgen_test::wasm_bindgen_test;

#[wasm_bindgen_test(unsupported = test)]
fn standalone_expression_evaluates_arbitrary_json_without_synthetic_tokens() {
    let mut evaluator =
        ExpressionEvaluator::new(ExpressionOptions::default(), ValueExtensions::all()).unwrap();

    // Arbitrary string return (no fontFamily smuggling).
    let str_expr = StandaloneExpression::js("`${prefix}-${count * 2}`")
        .with_input("prefix", json!("gap"))
        .with_input("count", json!(4));
    assert_eq!(evaluator.evaluate(&str_expr).unwrap(), json!("gap-8"));

    // Arbitrary nested object / array / boolean / null return.
    let obj_expr = StandaloneExpression::js("({ ok: flag, items: [a, b, null] })")
        .with_input("flag", json!(true))
        .with_input("a", json!(10))
        .with_input("b", json!("px"));
    assert_eq!(
        evaluator.evaluate(&obj_expr).unwrap(),
        json!({ "ok": true, "items": [10, "px", null] })
    );

    // Built-in `dxn.dtcg` and `dxn.dtcg/color` imports work directly.
    let dim_expr = StandaloneExpression::js("px(base * 2)")
        .with_input("base", json!(8))
        .with_import_names("dxn.dtcg", ["px"]);
    assert_eq!(
        evaluator.evaluate_typed(&dim_expr, "dimension").unwrap(),
        json!({ "value": 16, "unit": "px" })
    );

    let color_expr = StandaloneExpression::js("toHex(mix(a, b, 0.5))")
        .with_input(
            "a",
            json!({ "colorSpace": "srgb", "components": [1, 0, 0] }),
        )
        .with_input(
            "b",
            json!({ "colorSpace": "srgb", "components": [0, 0, 1] }),
        )
        .with_import_names("dxn.dtcg/color", ["mix", "toHex"]);
    let mixed = evaluator.evaluate(&color_expr).unwrap();
    assert!(mixed.as_str().is_some_and(|hex| hex.starts_with('#')));
}

#[wasm_bindgen_test(unsupported = test)]
fn standalone_typescript_and_extension_object_binding() {
    let mut aliases = Map::new();
    aliases.insert("spacing.base".into(), json!({ "value": 4, "unit": "px" }));

    let ext = json!({
        "ts": "(() => { const v: number = base.value * 3; return px(v); })()",
        "inputs": { "base": "{spacing.base}" },
        "imports": { "dxn.dtcg": ["px"] }
    });
    let expr = StandaloneExpression::from_extension_object(&ext, &aliases).unwrap();
    let result = evaluate_expression(
        &expr,
        &ExpressionOptions::default(),
        &ValueExtensions::all(),
    )
    .unwrap();
    assert_eq!(result, json!({ "value": 12, "unit": "px" }));
}

#[wasm_bindgen_test(unsupported = test)]
fn standalone_expression_reports_structured_diagnostics_on_syntax_and_type_errors() {
    let mut evaluator =
        ExpressionEvaluator::new(ExpressionOptions::default(), ValueExtensions::all()).unwrap();

    // Syntax error -> Expression + SyntaxError
    let syntax_err = evaluator
        .evaluate(&StandaloneExpression::js("1 + * 2"))
        .unwrap_err();
    let diag = syntax_err.diagnostic();
    assert_eq!(diag.code(), DtcgDiagnosticCode::Expression);
    assert_eq!(
        diag.expression_kind(),
        Some(ExpressionDiagnosticKind::SyntaxError)
    );

    // Type validation failure -> Token + TokenType detail
    let type_err = evaluator
        .evaluate_typed(&StandaloneExpression::js("'not-a-number'"), "number")
        .unwrap_err();
    let type_diag = type_err.diagnostic();
    assert_eq!(type_diag.code(), DtcgDiagnosticCode::Token);
    assert_eq!(type_diag.detail(), Some(&DtcgDiagnosticDetail::TokenType));

    // Invalid identifier in input name -> Expression
    let bad_ident = evaluator
        .evaluate(&StandaloneExpression::js("1").with_input("not valid", json!(1)))
        .unwrap_err();
    assert_eq!(bad_ident.diagnostic_code(), DtcgDiagnosticCode::Expression);
}
