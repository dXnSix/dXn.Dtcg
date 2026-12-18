//! Structured, redacted diagnostics for Test Suite, DevKit harnesses, and runtime consumers.
//!
//! Exposes stable machine-readable error codes, logical identifiers, paths, and structured detail
//! payloads without copying raw document bodies or secret JSON values.

use crate::{DtcgError, ResourceId};

/// A stable category for a DTCG failure. New codes may be added together with
/// new [`DtcgError`] variants.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[non_exhaustive]
pub enum DtcgDiagnosticCode {
    InvalidResourceId,
    InvalidPointer,
    InvalidJson,
    InvalidDocument,
    UnknownDocument,
    DuplicateDocument,
    LimitExceeded,
    DocumentCycle,
    Token,
    /// [`DtcgError::UnresolvedReference`]: a missing alias or `$extends` target.
    UnresolvedReference,
    Projection,
    Reference,
    Selection,
    /// [`DtcgError::InvalidInput`]: malformed resolver inputs.
    InvalidInput,
    /// [`DtcgError::Expression`]: an invalid or failing token expression.
    Expression,
}

impl DtcgDiagnosticCode {
    /// Returns a stable machine-readable `snake_case` identifier for this diagnostic code.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidResourceId => "invalid_resource_id",
            Self::InvalidPointer => "invalid_pointer",
            Self::InvalidJson => "invalid_json",
            Self::InvalidDocument => "invalid_document",
            Self::UnknownDocument => "unknown_document",
            Self::DuplicateDocument => "duplicate_document",
            Self::LimitExceeded => "limit_exceeded",
            Self::DocumentCycle => "document_cycle",
            Self::Token => "token",
            Self::UnresolvedReference => "unresolved_reference",
            Self::Projection => "projection",
            Self::Reference => "reference",
            Self::Selection => "selection",
            Self::InvalidInput => "invalid_input",
            Self::Expression => "expression",
        }
    }
}

/// Structured classification of an expression failure (`DtcgError::Expression`).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[non_exhaustive]
pub enum ExpressionDiagnosticKind {
    Error,
    AggregateError,
    EvalError,
    InternalError,
    RangeError,
    ReferenceError,
    SyntaxError,
    TypeError,
    UriError,
    UncaughtException,
    StackOverflow,
    NonJsonResult,
    NestingDepth,
    DynamicImport,
    InvalidExpression,
}

impl ExpressionDiagnosticKind {
    /// Returns the redacted display label used in [`DtcgDiagnostic::message`].
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "Error",
            Self::AggregateError => "AggregateError",
            Self::EvalError => "EvalError",
            Self::InternalError => "InternalError",
            Self::RangeError => "RangeError",
            Self::ReferenceError => "ReferenceError",
            Self::SyntaxError => "SyntaxError",
            Self::TypeError => "TypeError",
            Self::UriError => "URIError",
            Self::UncaughtException => "uncaught exception",
            Self::StackOverflow => "stack overflow",
            Self::NonJsonResult => "result is not a JSON value",
            Self::NestingDepth => "source nests too deeply",
            Self::DynamicImport => "dynamic import",
            Self::InvalidExpression => "invalid expression",
        }
    }
}

/// Structured, variant-specific payload attached to a [`DtcgDiagnostic`] so consumers never
/// need prose substring matching on error strings.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum DtcgDiagnosticDetail {
    /// Token value failed DTCG type validation (`DtcgError::TokenType`).
    TokenType,
    /// Unresolved alias or `$extends` target (`DtcgError::UnresolvedReference`).
    UnresolvedReference { target: String },
    /// Runtime limit exceeded (`DtcgError::LimitExceeded`).
    LimitExceeded { kind: &'static str, limit: usize },
    /// Selection named an unknown or ambiguous modifier (`DtcgError::UnknownModifier`).
    UnknownModifier {
        modifier: String,
        known: Vec<String>,
    },
    /// Selection named an unknown/duplicate/missing modifier context (`DtcgError::UnknownContext`).
    UnknownContext {
        modifier: String,
        context: String,
        allowed: Vec<String>,
    },
    /// Expression failure classification (`DtcgError::Expression`).
    Expression { kind: ExpressionDiagnosticKind },
}

/// Redacted diagnostic information derived from a [`DtcgError`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DtcgDiagnostic {
    code: DtcgDiagnosticCode,
    resource: Option<ResourceId>,
    path: Option<String>,
    message: String,
    detail: Option<DtcgDiagnosticDetail>,
}

impl DtcgDiagnostic {
    /// Creates a diagnostic without retaining document text or JSON values.
    pub fn from_error(error: &DtcgError) -> Self {
        let (code, resource, path, message, detail) = match error {
            DtcgError::InvalidResourceId(message) => (
                DtcgDiagnosticCode::InvalidResourceId,
                None,
                None,
                message.clone(),
                None,
            ),
            DtcgError::InvalidPointer(message) => (
                DtcgDiagnosticCode::InvalidPointer,
                None,
                None,
                message.clone(),
                None,
            ),
            DtcgError::InvalidJson { resource, message } => (
                DtcgDiagnosticCode::InvalidJson,
                Some(resource.clone()),
                None,
                message.clone(),
                None,
            ),
            DtcgError::InvalidDocument { resource, message } => (
                DtcgDiagnosticCode::InvalidDocument,
                Some(resource.clone()),
                None,
                message.clone(),
                None,
            ),
            DtcgError::UnknownDocument(resource) => (
                DtcgDiagnosticCode::UnknownDocument,
                Some(resource.clone()),
                None,
                String::new(),
                None,
            ),
            DtcgError::DuplicateDocument(resource) => (
                DtcgDiagnosticCode::DuplicateDocument,
                Some(resource.clone()),
                None,
                String::new(),
                None,
            ),
            DtcgError::LimitExceeded { kind, limit } => (
                DtcgDiagnosticCode::LimitExceeded,
                None,
                Some((*kind).into()),
                limit.to_string(),
                Some(DtcgDiagnosticDetail::LimitExceeded {
                    kind,
                    limit: *limit,
                }),
            ),
            DtcgError::DocumentCycle(path) => (
                DtcgDiagnosticCode::DocumentCycle,
                None,
                Some(path.clone()),
                String::new(),
                None,
            ),
            DtcgError::Token {
                resource,
                path,
                message,
            } => (
                DtcgDiagnosticCode::Token,
                Some(resource.clone()),
                Some(path.clone()),
                message.clone(),
                None,
            ),
            DtcgError::TokenType {
                resource,
                path,
                message,
            } => (
                DtcgDiagnosticCode::Token,
                Some(resource.clone()),
                Some(path.clone()),
                message.clone(),
                Some(DtcgDiagnosticDetail::TokenType),
            ),
            DtcgError::UnresolvedReference {
                resource,
                path,
                target,
                message,
            } => (
                DtcgDiagnosticCode::UnresolvedReference,
                Some(resource.clone()),
                Some(path.clone()),
                format!("unresolved reference `{target}`: {message}"),
                Some(DtcgDiagnosticDetail::UnresolvedReference {
                    target: target.clone(),
                }),
            ),
            DtcgError::Projection { path, message } => (
                DtcgDiagnosticCode::Projection,
                None,
                Some(path.clone()),
                message.clone(),
                None,
            ),
            DtcgError::InvalidReference {
                resource,
                reference,
                message,
            } => (
                DtcgDiagnosticCode::Reference,
                Some(resource.clone()),
                Some(reference.clone()),
                message.clone(),
                None,
            ),
            DtcgError::Expression {
                resource,
                path,
                message,
            } => {
                let (kind, redacted) = classify_and_redact_expression_message(message);
                (
                    DtcgDiagnosticCode::Expression,
                    Some(resource.clone()),
                    Some(path.clone()),
                    redacted,
                    Some(DtcgDiagnosticDetail::Expression { kind }),
                )
            }
            DtcgError::InvalidInput { message } => (
                DtcgDiagnosticCode::InvalidInput,
                None,
                None,
                message.clone(),
                None,
            ),
            DtcgError::UnknownModifier { modifier, known } => (
                DtcgDiagnosticCode::Selection,
                None,
                Some(modifier.clone()),
                error.to_string(),
                Some(DtcgDiagnosticDetail::UnknownModifier {
                    modifier: modifier.clone(),
                    known: known.clone(),
                }),
            ),
            DtcgError::UnknownContext {
                modifier,
                context,
                allowed,
                ..
            } => (
                DtcgDiagnosticCode::Selection,
                None,
                Some(modifier.clone()),
                error.to_string(),
                Some(DtcgDiagnosticDetail::UnknownContext {
                    modifier: modifier.clone(),
                    context: context.clone(),
                    allowed: allowed.clone(),
                }),
            ),
        };
        Self {
            code,
            resource,
            path,
            message,
            detail,
        }
    }

    pub fn code(&self) -> DtcgDiagnosticCode {
        self.code
    }

    pub fn resource(&self) -> Option<&ResourceId> {
        self.resource.as_ref()
    }

    pub fn path(&self) -> Option<&str> {
        self.path.as_deref()
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    /// Returns structured variant-specific detail when available.
    pub fn detail(&self) -> Option<&DtcgDiagnosticDetail> {
        self.detail.as_ref()
    }

    /// Convenience accessor for the unresolved alias/extends target when
    /// `self.code() == DtcgDiagnosticCode::UnresolvedReference`.
    pub fn target(&self) -> Option<&str> {
        match self.detail.as_ref() {
            Some(DtcgDiagnosticDetail::UnresolvedReference { target }) => Some(target.as_str()),
            _ => None,
        }
    }

    /// Convenience accessor for the expression failure classification when
    /// `self.code() == DtcgDiagnosticCode::Expression`.
    pub fn expression_kind(&self) -> Option<ExpressionDiagnosticKind> {
        match self.detail.as_ref() {
            Some(DtcgDiagnosticDetail::Expression { kind }) => Some(*kind),
            _ => None,
        }
    }
}

/// The kind of an expression failure and its authored position, without
/// the JavaScript message, which may quote document text or thrown values:
/// `TypeError at line 2, column 5`, `invalid expression`.
fn classify_and_redact_expression_message(message: &str) -> (ExpressionDiagnosticKind, String) {
    let position = message
        .rfind(" at line ")
        .map(|index| &message[index..])
        .filter(|tail| {
            tail.strip_prefix(" at line ")
                .and_then(|rest| rest.split_once(", column "))
                .is_some_and(|(line, column)| {
                    !line.is_empty()
                        && !column.is_empty()
                        && line
                            .bytes()
                            .chain(column.bytes())
                            .all(|byte| byte.is_ascii_digit())
                })
        })
        .unwrap_or_default();
    // Expression code sets an error's name, so only the standard names are
    // kept; any other `…Error` name could carry document text.
    let class = message
        .split_once(':')
        .map(|(head, _)| head)
        .filter(|head| {
            head.ends_with("Error") && head.bytes().all(|byte| byte.is_ascii_alphanumeric())
        })
        .map(|head| match head {
            "AggregateError" => ExpressionDiagnosticKind::AggregateError,
            "EvalError" => ExpressionDiagnosticKind::EvalError,
            "InternalError" => ExpressionDiagnosticKind::InternalError,
            "RangeError" => ExpressionDiagnosticKind::RangeError,
            "ReferenceError" => ExpressionDiagnosticKind::ReferenceError,
            "SyntaxError" => ExpressionDiagnosticKind::SyntaxError,
            "TypeError" => ExpressionDiagnosticKind::TypeError,
            "URIError" => ExpressionDiagnosticKind::UriError,
            _ => ExpressionDiagnosticKind::Error,
        });
    let kind = match class {
        Some(class) => class,
        None if message.starts_with("uncaught exception") => {
            ExpressionDiagnosticKind::UncaughtException
        }
        None if message.starts_with("stack overflow") => ExpressionDiagnosticKind::StackOverflow,
        None if message.contains("not a JSON value") => ExpressionDiagnosticKind::NonJsonResult,
        None if message.starts_with("the source nests too deeply") => {
            ExpressionDiagnosticKind::NestingDepth
        }
        None if message.starts_with("dynamic `import()`") => {
            ExpressionDiagnosticKind::DynamicImport
        }
        None => ExpressionDiagnosticKind::InvalidExpression,
    };
    (kind, format!("{}{position}", kind.as_str()))
}
