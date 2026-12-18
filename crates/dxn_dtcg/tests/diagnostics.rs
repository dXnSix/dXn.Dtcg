use dxn_dtcg::{
    DtcgDiagnostic, DtcgDiagnosticCode, DtcgDiagnosticDetail, DtcgError, ExpressionDiagnosticKind,
    ResourceId,
};
use wasm_bindgen_test::wasm_bindgen_test;

#[wasm_bindgen_test(unsupported = test)]
fn diagnostics_expose_logical_context_without_document_bodies() {
    let error = DtcgError::Token {
        resource: ResourceId::parse("tokens/private.json").unwrap(),
        path: "palette.primary".into(),
        message: "expected color, body={secret}".into(),
    };

    let diagnostic = error.diagnostic();
    assert_eq!(diagnostic, DtcgDiagnostic::from_error(&error));
    assert_eq!(diagnostic.code(), DtcgDiagnosticCode::Token);
    assert_eq!(diagnostic.code().as_str(), "token");
    assert_eq!(
        diagnostic.resource().unwrap().as_str(),
        "tokens/private.json"
    );
    assert_eq!(diagnostic.path(), Some("palette.primary"));
    assert_eq!(diagnostic.message(), "expected color, body={secret}");
    assert!(!format!("{diagnostic:?}").contains("private.json\":{\"$value"));
}

#[wasm_bindgen_test(unsupported = test)]
fn diagnostics_provide_structured_codes_and_details() {
    let unresolved = DtcgError::UnresolvedReference {
        resource: ResourceId::parse("tokens.json").unwrap(),
        path: "button.bg".into(),
        target: "missing.color".into(),
        message: "missing alias target".into(),
    };
    let diag = unresolved.diagnostic();
    assert_eq!(diag.code(), DtcgDiagnosticCode::UnresolvedReference);
    assert_eq!(diag.code().as_str(), "unresolved_reference");
    assert_eq!(diag.target(), Some("missing.color"));
    assert_eq!(
        diag.detail(),
        Some(&DtcgDiagnosticDetail::UnresolvedReference {
            target: "missing.color".into()
        })
    );

    let expr_err = DtcgError::Expression {
        resource: ResourceId::parse("tokens.json").unwrap(),
        path: "spacing.lg".into(),
        message: "SyntaxError: unexpected token at line 1, column 7".into(),
    };
    let expr_diag = expr_err.diagnostic();
    assert_eq!(expr_diag.code(), DtcgDiagnosticCode::Expression);
    assert_eq!(
        expr_diag.expression_kind(),
        Some(ExpressionDiagnosticKind::SyntaxError)
    );
    assert_eq!(expr_diag.message(), "SyntaxError at line 1, column 7");

    let type_err = DtcgError::TokenType {
        resource: ResourceId::parse("tokens.json").unwrap(),
        path: "size.sm".into(),
        message: "expected number".into(),
    };
    assert_eq!(
        type_err.diagnostic().detail(),
        Some(&DtcgDiagnosticDetail::TokenType)
    );
}
