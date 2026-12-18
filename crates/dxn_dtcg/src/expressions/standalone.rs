//! Standalone expression evaluation in the hardened QuickJS DTCG sandbox.
//!
//! Unlike token-bound evaluation through [`crate::DtcgRuntime`], this module evaluates a
//! JavaScript or TypeScript expression directly against arbitrary JSON inputs and returns the
//! raw JSON result (number, string, boolean, array, object, null, DTCG color, dimension, etc.)
//! with zero synthetic token-document wrapping.

use serde_json::{Map, Value};

use super::{
    ExpressionOptions, Failure, Session, Trip,
    format::{Expression, Import, Language, check_identifier, is_relative},
};
use crate::{
    DtcgError, ResourceId, RuntimeLimits, ValueExtensions, token_resolution::MAX_VALUE_DEPTH,
    validate_value_with,
};

const STANDALONE_RESOURCE: &str = "<standalone>";
const STANDALONE_PATH: &str = "<expression>";

/// Language of a [`StandaloneExpression`].
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum ExpressionLanguage {
    #[default]
    JavaScript,
    TypeScript,
}

impl From<ExpressionLanguage> for Language {
    fn from(language: ExpressionLanguage) -> Self {
        match language {
            ExpressionLanguage::JavaScript => Language::JavaScript,
            ExpressionLanguage::TypeScript => Language::TypeScript,
        }
    }
}

/// Module import binding declared by a [`StandaloneExpression`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ExpressionImport {
    /// Named export imports (`import { a, b } from "module"`).
    Names(Vec<String>),
    /// Namespace import (`import * as ns from "module"`).
    Namespace(String),
}

/// A standalone expression with typed/arbitrary JSON inputs and bare-specifier module imports,
/// evaluated directly inside the hardened QuickJS DTCG sandbox.
#[derive(Clone, Debug, PartialEq)]
pub struct StandaloneExpression {
    pub language: ExpressionLanguage,
    pub source: String,
    /// Input names and their JSON values, in declaration order.
    pub inputs: Vec<(String, Value)>,
    /// Module specifiers and their import bindings, in declaration order.
    pub imports: Vec<(String, ExpressionImport)>,
}

impl StandaloneExpression {
    /// Creates a standalone JavaScript expression.
    pub fn js(source: impl Into<String>) -> Self {
        Self {
            language: ExpressionLanguage::JavaScript,
            source: source.into(),
            inputs: Vec::new(),
            imports: Vec::new(),
        }
    }

    /// Creates a standalone TypeScript expression.
    pub fn ts(source: impl Into<String>) -> Self {
        Self {
            language: ExpressionLanguage::TypeScript,
            source: source.into(),
            inputs: Vec::new(),
            imports: Vec::new(),
        }
    }

    /// Binds one input identifier to any JSON value.
    pub fn with_input(mut self, name: impl Into<String>, value: Value) -> Self {
        self.inputs.push((name.into(), value));
        self
    }

    /// Binds multiple input identifiers to JSON values in iteration order.
    pub fn with_inputs<I, K>(mut self, inputs: I) -> Self
    where
        I: IntoIterator<Item = (K, Value)>,
        K: Into<String>,
    {
        for (name, value) in inputs {
            self.inputs.push((name.into(), value));
        }
        self
    }

    /// Adds named imports from a bare module specifier (such as `"dxn.dtcg"` or `"dxn.dtcg/color"`).
    pub fn with_import_names<I, S>(mut self, specifier: impl Into<String>, names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.imports.push((
            specifier.into(),
            ExpressionImport::Names(names.into_iter().map(Into::into).collect()),
        ));
        self
    }

    /// Adds a namespace import from a bare module specifier.
    pub fn with_import_namespace(
        mut self,
        specifier: impl Into<String>,
        namespace: impl Into<String>,
    ) -> Self {
        self.imports.push((
            specifier.into(),
            ExpressionImport::Namespace(namespace.into()),
        ));
        self
    }

    /// Parses a `dxn.dtcg.expressions`-shaped JSON object (`{ js|ts, inputs?, imports? }`)
    /// into a [`StandaloneExpression`]. Any input value in `inputs` is used directly as JSON
    /// unless it is a `{alias}` string present in `resolved_aliases`, in which case it is
    /// replaced with the caller-supplied JSON value from `resolved_aliases`.
    pub fn from_extension_object(
        object: &Value,
        resolved_aliases: &Map<String, Value>,
    ) -> Result<Self, DtcgError> {
        let resource = standalone_resource();
        let error = |message: String| DtcgError::Expression {
            resource: resource.clone(),
            path: STANDALONE_PATH.into(),
            message,
        };
        let obj = object
            .as_object()
            .ok_or_else(|| error("expression must be a JSON object".into()))?;
        if let Some(member) = obj
            .keys()
            .find(|key| !matches!(key.as_str(), "js" | "ts" | "inputs" | "imports"))
        {
            return Err(error(format!("unknown expression member `{member}`")));
        }
        let (language, (member, source_val)) = match (obj.get("js"), obj.get("ts")) {
            (Some(_), Some(_)) => {
                return Err(error(
                    "an expression has either `js` or `ts`, not both".into(),
                ));
            }
            (Some(source), None) => (ExpressionLanguage::JavaScript, ("js", source)),
            (None, Some(source)) => (ExpressionLanguage::TypeScript, ("ts", source)),
            (None, None) => return Err(error("an expression needs `js` or `ts`".into())),
        };
        let source = source_val
            .as_str()
            .ok_or_else(|| error(format!("`{member}` must be a string")))?
            .to_owned();

        let mut inputs = Vec::new();
        if let Some(raw_inputs) = obj.get("inputs") {
            let map = raw_inputs
                .as_object()
                .ok_or_else(|| error("`inputs` must be an object".into()))?;
            for (name, val) in map {
                let bound = match val.as_str() {
                    Some(text) => lookup_alias(resolved_aliases, text).unwrap_or(val).clone(),
                    None => val.clone(),
                };
                inputs.push((name.clone(), bound));
            }
        }

        let mut imports = Vec::new();
        if let Some(raw_imports) = obj.get("imports") {
            let map = raw_imports
                .as_object()
                .ok_or_else(|| error("`imports` must be an object".into()))?;
            for (specifier, imported) in map {
                let import = match imported {
                    Value::String(ns) => ExpressionImport::Namespace(ns.clone()),
                    Value::Array(names) => {
                        let mut list = Vec::with_capacity(names.len());
                        for name in names {
                            let s = name.as_str().ok_or_else(|| {
                                error(format!(
                                    "`imports` `{specifier}`: imported names must be strings"
                                ))
                            })?;
                            list.push(s.to_owned());
                        }
                        ExpressionImport::Names(list)
                    }
                    _ => {
                        return Err(error(format!(
                            "`imports` `{specifier}` must be an array of export names or a namespace name"
                        )));
                    }
                };
                imports.push((specifier.clone(), import));
            }
        }

        Ok(Self {
            language,
            source,
            inputs,
            imports,
        })
    }

    fn validate_and_lower(&self) -> Result<(Expression, Vec<Value>), DtcgError> {
        let resource = standalone_resource();
        let error = |message: String| DtcgError::Expression {
            resource: resource.clone(),
            path: STANDALONE_PATH.into(),
            message,
        };
        let mut names = Vec::<String>::new();
        let mut declare = |name: &str, member: &str| -> Result<(), DtcgError> {
            check_identifier(name)
                .map_err(|problem| error(format!("{member}: `{name}` {problem}")))?;
            if names.iter().any(|existing| existing == name) {
                return Err(error(format!("{member}: duplicate local name `{name}`")));
            }
            names.push(name.to_owned());
            Ok(())
        };

        let mut expr_inputs = Vec::with_capacity(self.inputs.len());
        let mut values = Vec::with_capacity(self.inputs.len());
        for (name, value) in &self.inputs {
            declare(name, "`inputs`")?;
            expr_inputs.push((name.clone(), Value::Null));
            values.push(value.clone());
        }

        let mut expr_imports = Vec::with_capacity(self.imports.len());
        for (specifier, import) in &self.imports {
            if specifier.is_empty() {
                return Err(error(
                    "`imports`: a module specifier must not be empty".into(),
                ));
            }
            if is_relative(specifier) {
                return Err(error(format!(
                    "`imports`: `{specifier}` is relative; standalone expressions import modules by bare specifier"
                )));
            }
            let member = format!("`imports` `{specifier}`");
            let lowered = match import {
                ExpressionImport::Namespace(ns) => {
                    declare(ns, &member)?;
                    Import::Namespace(ns.clone())
                }
                ExpressionImport::Names(list) => {
                    let mut out = Vec::with_capacity(list.len());
                    for name in list {
                        declare(name, &member)?;
                        out.push(name.clone());
                    }
                    Import::Names(out)
                }
            };
            expr_imports.push((specifier.clone(), lowered));
        }

        Ok((
            Expression {
                language: self.language.into(),
                source: self.source.clone(),
                inputs: expr_inputs,
                imports: expr_imports,
            },
            values,
        ))
    }
}

/// Reusable single-threaded QuickJS evaluator for [`StandaloneExpression`]s.
///
/// Reuses the underlying hardened QuickJS sandbox and compiled expression cache across calls
/// without requiring any DTCG token document.
pub struct ExpressionEvaluator {
    session: Session,
    options: ExpressionOptions,
    extensions: ValueExtensions,
    max_value_nodes: usize,
}

impl ExpressionEvaluator {
    /// Creates a new hardened QuickJS standalone evaluator with `options` and `extensions`.
    pub fn new(options: ExpressionOptions, extensions: ValueExtensions) -> Result<Self, DtcgError> {
        let max_value_nodes = RuntimeLimits::default().max_value_nodes;
        let session = Session::new(&options, None, &extensions)
            .map_err(|failure| map_failure(failure, &options, max_value_nodes))?;
        Ok(Self {
            session,
            options,
            extensions,
            max_value_nodes,
        })
    }

    /// Sets the maximum number of JSON nodes an evaluated expression may return.
    pub fn with_max_value_nodes(mut self, max_value_nodes: usize) -> Self {
        self.max_value_nodes = max_value_nodes;
        self
    }

    /// Evaluates `expression` directly and returns its raw JSON [`Value`].
    pub fn evaluate(&mut self, expression: &StandaloneExpression) -> Result<Value, DtcgError> {
        let (lowered, values) = expression.validate_and_lower()?;
        self.session
            .evaluate(&lowered, &values, self.max_value_nodes)
            .map_err(|failure| map_failure(failure, &self.options, self.max_value_nodes))
    }

    /// Evaluates `expression` and validates the returned JSON value against `token_type`
    /// using this evaluator's [`ValueExtensions`].
    pub fn evaluate_typed(
        &mut self,
        expression: &StandaloneExpression,
        token_type: &str,
    ) -> Result<Value, DtcgError> {
        let value = self.evaluate(expression)?;
        validate_value_with(token_type, &value, &self.extensions).map_err(|err| {
            DtcgError::TokenType {
                resource: standalone_resource(),
                path: STANDALONE_PATH.into(),
                message: err.to_string(),
            }
        })?;
        Ok(value)
    }
}

/// One-shot convenience helper that evaluates `expression` directly in a fresh hardened QuickJS
/// sandbox and returns its raw JSON value.
pub fn evaluate_expression(
    expression: &StandaloneExpression,
    options: &ExpressionOptions,
    extensions: &ValueExtensions,
) -> Result<Value, DtcgError> {
    let mut evaluator = ExpressionEvaluator::new(options.clone(), extensions.clone())?;
    evaluator.evaluate(expression)
}

fn standalone_resource() -> ResourceId {
    ResourceId::parse("standalone.expr.json").unwrap_or_else(|_| {
        // Unreachable: literal is a valid logical resource id.
        unreachable!("{STANDALONE_RESOURCE}")
    })
}

fn lookup_alias<'a>(resolved_aliases: &'a Map<String, Value>, raw: &str) -> Option<&'a Value> {
    if let Some(val) = resolved_aliases.get(raw) {
        return Some(val);
    }
    if let Some(inner) = raw.strip_prefix('{').and_then(|s| s.strip_suffix('}'))
        && let Some(val) = resolved_aliases.get(inner)
    {
        return Some(val);
    }
    None
}

fn map_failure(failure: Failure, options: &ExpressionOptions, max_value_nodes: usize) -> DtcgError {
    let resource = standalone_resource();
    match failure {
        Failure::Message(message) => DtcgError::Expression {
            resource,
            path: STANDALONE_PATH.into(),
            message,
        },
        Failure::Module {
            resource: Some(mod_resource),
            specifier,
            message,
        } => DtcgError::Expression {
            resource: mod_resource,
            path: specifier,
            message,
        },
        Failure::Module {
            resource: None,
            specifier,
            message,
        } => DtcgError::Expression {
            resource,
            path: STANDALONE_PATH.into(),
            message: format!("module `{specifier}`: {message}"),
        },
        Failure::Limit(Trip::Steps) => DtcgError::LimitExceeded {
            kind: "expression steps",
            limit: options.step_budget.max(1),
        },
        Failure::Limit(Trip::Memory) => DtcgError::LimitExceeded {
            kind: "expression memory",
            limit: options.memory_limit,
        },
        Failure::Limit(Trip::Stack) => DtcgError::Expression {
            resource,
            path: STANDALONE_PATH.into(),
            message: format!(
                "stack overflow: the evaluation exceeded the stack limit of {} bytes",
                options.stack_limit
            ),
        },
        Failure::ValueDepth => DtcgError::LimitExceeded {
            kind: "value depth",
            limit: MAX_VALUE_DEPTH,
        },
        Failure::ValueNodes => DtcgError::LimitExceeded {
            kind: "value nodes",
            limit: max_value_nodes,
        },
    }
}
