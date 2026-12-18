use std::{fmt, sync::Arc};

use crate::{
    AffectedResolution, DocumentCatalog, DocumentKind, DocumentRequest, DtcgError, DtcgTokens,
    ModifierAxis, Resolution, ResolvedTokens, ResourceId, RuntimeLimits, RuntimeOptions,
    SelectionSpace, SourceOccurrence, StructureReport, TypeRegistry,
    catalog::parse_document,
    resolver, selection,
    source_discovery::{self, required_root},
    structure,
};

#[derive(Clone)]
pub struct DtcgRuntime {
    catalog: DocumentCatalog,
    root: Option<ResourceId>,
    options: RuntimeOptions,
    registry: TypeRegistry,
}

/// Prints the root, the options, the catalog revision and the document ids,
/// never document bodies.
impl fmt::Debug for DtcgRuntime {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DtcgRuntime")
            .field("root", &self.root)
            .field("options", &self.options)
            .field("catalog_revision", &self.catalog.revision())
            .field("documents", &self.catalog.ids().collect::<Vec<_>>())
            .finish()
    }
}

impl Default for DtcgRuntime {
    fn default() -> Self {
        Self::with_options(RuntimeOptions::default())
    }
}

impl DtcgRuntime {
    /// Creates an empty runtime with `limits` and strict DTCG values.
    pub fn with_limits(limits: RuntimeLimits) -> Self {
        Self::with_options(RuntimeOptions::default().with_limits(limits))
    }

    /// Creates an empty runtime with `options`, for example
    /// `RuntimeOptions::default().with_extensions(ValueExtensions::all())`.
    pub fn with_options(options: RuntimeOptions) -> Self {
        Self {
            catalog: DocumentCatalog::default(),
            root: None,
            options,
            registry: TypeRegistry,
        }
    }

    /// Creates a runtime from an already-loaded JSON string.
    ///
    /// ```
    /// use dxn_dtcg::{DtcgRuntime, Resolution};
    ///
    /// let runtime = DtcgRuntime::from_json(
    ///     "tokens.json",
    ///     r#"{"spacing":{"small":{"$type":"number","$value":4}}}"#,
    /// )?;
    /// assert!(matches!(runtime.resolve(&[])?, Resolution::Ready(_)));
    /// # Ok::<(), dxn_dtcg::DtcgError>(())
    /// ```
    pub fn from_json(
        resource_id: impl AsRef<str>,
        json: impl Into<Arc<str>>,
    ) -> Result<Self, DtcgError> {
        Self::from_json_with_options(resource_id, json, RuntimeOptions::default())
    }

    /// Like [`DtcgRuntime::from_json`], with `options`.
    pub fn from_json_with_options(
        resource_id: impl AsRef<str>,
        json: impl Into<Arc<str>>,
        options: RuntimeOptions,
    ) -> Result<Self, DtcgError> {
        let mut runtime = Self::with_options(options);
        runtime.provide_json(resource_id.as_ref(), json)?;
        runtime.root = Some(ResourceId::parse(resource_id)?);
        Ok(runtime)
    }

    pub fn provide_json(
        &mut self,
        resource_id: impl AsRef<str>,
        json: impl Into<Arc<str>>,
    ) -> Result<(), DtcgError> {
        self.catalog.provide(
            ResourceId::parse(resource_id)?,
            DocumentKind::Json,
            json.into(),
        )
    }

    /// Provides the JSON document a request asks for. A request for a
    /// module is a kind mismatch, and the catalog stays unchanged.
    pub fn provide_requested_json(
        &mut self,
        request: &DocumentRequest,
        json: impl Into<Arc<str>>,
    ) -> Result<(), DtcgError> {
        check_request_kind(request, DocumentKind::Json)?;
        self.catalog
            .provide(request.resource_id.clone(), DocumentKind::Json, json.into())
    }

    /// Stores the source text of a JavaScript (`.js`, `.mjs`) or TypeScript
    /// (`.ts`, `.mts`) ES module that token expressions import. It exists in
    /// every build; only a runtime with the `expressions` feature enabled
    /// imports modules. The text is not checked until a resolution imports
    /// it; an existing JSON document at the id is a kind mismatch, and the
    /// catalog stays unchanged.
    pub fn provide_module(
        &mut self,
        resource_id: impl AsRef<str>,
        source: impl Into<Arc<str>>,
    ) -> Result<(), DtcgError> {
        self.catalog.provide(
            ResourceId::parse(resource_id)?,
            DocumentKind::Module,
            source.into(),
        )
    }

    /// Provides the module a request asks for. A request for a JSON
    /// document is a kind mismatch, and the catalog stays unchanged.
    pub fn provide_requested_module(
        &mut self,
        request: &DocumentRequest,
        source: impl Into<Arc<str>>,
    ) -> Result<(), DtcgError> {
        check_request_kind(request, DocumentKind::Module)?;
        self.catalog.provide(
            request.resource_id.clone(),
            DocumentKind::Module,
            source.into(),
        )
    }

    /// Replaces a module provided before. Affected resolution does not
    /// follow module edits: resolve fully afterwards.
    pub fn replace_module(
        &mut self,
        resource_id: impl AsRef<str>,
        source: impl Into<Arc<str>>,
    ) -> Result<(), DtcgError> {
        self.catalog.replace(
            ResourceId::parse(resource_id)?,
            DocumentKind::Module,
            source.into(),
        )
    }

    pub fn provide_json_batch<I, Id, Json>(&mut self, documents: I) -> Result<(), DtcgError>
    where
        I: IntoIterator<Item = (Id, Json)>,
        Id: AsRef<str>,
        Json: Into<Arc<str>>,
    {
        let documents = documents
            .into_iter()
            .map(|(id, json)| Ok((ResourceId::parse(id)?, json.into())))
            .collect::<Result<Vec<_>, DtcgError>>()?;
        self.catalog.provide_batch(documents)
    }

    pub fn replace_json(
        &mut self,
        resource_id: impl AsRef<str>,
        json: impl Into<Arc<str>>,
    ) -> Result<(), DtcgError> {
        self.catalog.replace(
            ResourceId::parse(resource_id)?,
            DocumentKind::Json,
            json.into(),
        )
    }

    /// Replaces one loaded document and resolves only the changed tokens and
    /// their transitive dependents. The prior document is restored if the
    /// replacement cannot produce a ready affected projection.
    pub fn replace_json_and_resolve_affected(
        &mut self,
        resource_id: impl AsRef<str>,
        json: impl Into<Arc<str>>,
        selection: &[(&str, &str)],
        changed_paths: &[&str],
    ) -> Result<Resolution<AffectedResolution>, DtcgError> {
        let resource_id = ResourceId::parse(resource_id)?;
        let previous = self
            .catalog
            .get(&resource_id)
            .cloned()
            .ok_or_else(|| DtcgError::UnknownDocument(resource_id.clone()))?;
        // The flattened tokens before the edit identify removed, renamed and
        // redefined paths. When they cannot be computed, every token counts
        // as affected.
        let before = resolver::flatten_selection(
            &self.catalog,
            self.root.as_ref(),
            &self.options,
            selection,
        )
        .ok()
        .and_then(Resolution::ready);
        self.catalog
            .replace(resource_id.clone(), DocumentKind::Json, json.into())?;

        let result = resolver::resolve_affected(
            &self.catalog,
            self.root.as_ref(),
            &self.options,
            selection,
            changed_paths,
            before.as_ref(),
        );
        if matches!(&result, Ok(Resolution::Ready(_))) {
            return result;
        }

        self.catalog
            .replace(resource_id, DocumentKind::Json, previous)?;
        result
    }

    /// Removes a JSON document or a module.
    pub fn remove_document(&mut self, resource_id: impl AsRef<str>) -> Result<(), DtcgError> {
        self.catalog.remove(&ResourceId::parse(resource_id)?)
    }

    pub fn contains_document(&self, resource_id: impl AsRef<str>) -> Result<bool, DtcgError> {
        Ok(self.catalog.contains(&ResourceId::parse(resource_id)?))
    }

    pub fn catalog_revision(&self) -> u64 {
        self.catalog.revision()
    }

    pub fn set_root(&mut self, resource_id: impl AsRef<str>) -> Result<(), DtcgError> {
        self.root = Some(ResourceId::parse(resource_id)?);
        Ok(())
    }

    /// The limits every resolution, discovery and inspection call applies.
    pub fn limits(&self) -> &RuntimeLimits {
        &self.options.limits
    }

    /// The limits and value extensions this runtime applies.
    pub fn options(&self) -> &RuntimeOptions {
        &self.options
    }

    pub fn registry(&self) -> &TypeRegistry {
        &self.registry
    }

    /// The root resolver's modifiers with their contexts and defaults, in
    /// resolution order. A root that is a plain token document has no axes.
    pub fn modifiers(&self) -> Result<Resolution<Vec<ModifierAxis>>, DtcgError> {
        let root = required_root(self.root.as_ref())?;
        let Some(json) = self.catalog.json(root)? else {
            return Ok(Resolution::Missing(vec![DocumentRequest {
                resource_id: root.clone(),
                referenced_from: root.clone(),
                original_reference: root.as_str().into(),
                kind: crate::DocumentKind::Json,
            }]));
        };
        selection::modifier_axes(root, &parse_document(root, json)?).map(Resolution::Ready)
    }

    /// Returns the preserved root-level `$extensions` object of the root document (resolver
    /// or token document), validating resolver structure when the root is a resolver.
    pub fn root_extensions(
        &self,
    ) -> Result<Resolution<Option<serde_json::Map<String, serde_json::Value>>>, DtcgError> {
        let root = required_root(self.root.as_ref())?;
        let Some(json) = self.catalog.json(root)? else {
            return Ok(Resolution::Missing(vec![DocumentRequest {
                resource_id: root.clone(),
                referenced_from: root.clone(),
                original_reference: root.as_str().into(),
                kind: crate::DocumentKind::Json,
            }]));
        };
        let document = parse_document(root, json)?;
        if crate::resolver_definition::is_resolver(&document) {
            crate::resolver_definition::validate_resolver(root, &document)?;
        }
        Ok(Resolution::Ready(
            crate::resolver_definition::resolver_extensions(&document).cloned(),
        ))
    }

    /// Every selection of the root resolver's modifiers: each combination of
    /// one context per [`ModifierAxis`] of [`DtcgRuntime::modifiers`], in
    /// that order. A root that is a plain token document has one selection,
    /// the empty one. Nested resolvers' own modifiers are not axes: in each
    /// selection they follow an input of the same name or their defaults.
    pub fn selection_space(&self) -> Result<Resolution<SelectionSpace>, DtcgError> {
        Ok(self.modifiers()?.map(SelectionSpace::new))
    }

    /// Resolves every one of `selections` and compares their token
    /// structures: the result lists every path that some resolved selection
    /// lacks or whose effective type differs between them, and every
    /// selection that failed to resolve with its error. Pass the
    /// [`SelectionSpace`] of [`DtcgRuntime::selection_space`] by reference to
    /// check every selection of the root resolver.
    ///
    /// More than [`RuntimeLimits::max_selections`] selections fail with
    /// `LimitExceeded { kind: "selections" }` before any is resolved.
    /// `Missing` lists the documents every selection still needs.
    pub fn check_structure(
        &self,
        selections: impl IntoIterator<Item = Vec<(String, String)>>,
    ) -> Result<Resolution<StructureReport>, DtcgError> {
        structure::check(self, selections)
    }

    /// Validates a selection exactly as [`DtcgRuntime::resolve`] does, across
    /// every resolver the root graph reaches, and completes it with the
    /// defaults. The result lists the chosen context of every reached
    /// modifier in declaration order (the root's first) with the declared
    /// spellings, so equal selections normalize to equal vectors.
    pub fn normalize_selection(
        &self,
        selection: &[(&str, &str)],
    ) -> Result<Resolution<Vec<(String, String)>>, DtcgError> {
        let discovered = source_discovery::discover_with_inputs(
            &self.catalog,
            required_root(self.root.as_ref())?,
            &self.options.limits,
            selection,
            false,
        )?;
        match discovered {
            Resolution::Ready(discovered) => {
                source_discovery::check_inputs(selection, &[&discovered.inputs])?;
                Ok(Resolution::Ready(discovered.choices))
            }
            Resolution::Missing(requests) => Ok(Resolution::Missing(requests)),
        }
    }

    pub fn resolve(
        &self,
        selection: &[(&str, &str)],
    ) -> Result<Resolution<ResolvedTokens>, DtcgError> {
        resolver::resolve(&self.catalog, self.root.as_ref(), &self.options, selection)
    }

    pub fn validate_complete(&self) -> Result<Resolution<()>, DtcgError> {
        resolver::validate_complete(&self.catalog, self.root.as_ref(), &self.options)
    }

    /// Inspect all authored resolver-source references, including dormant sets,
    /// contexts and shallow overrides. This does not resolve token values or
    /// inspect aliases/unknown extensions. Missing documents use the normal
    /// catalog acquisition protocol.
    pub fn source_references(&self) -> Result<Resolution<Vec<crate::SourceReference>>, DtcgError> {
        crate::source_references::inspect(
            &self.catalog,
            required_root(self.root.as_ref())?,
            &self.options.limits,
        )
    }

    /// Inspect a source in the root document's resolver context without resolving
    /// token values. Ordered duplicates, empty groups and override origins remain
    /// available. `None` origins belong to the supplied inline source.
    ///
    /// Inputs are valid when the supplied source, the root resolver or any
    /// resolver the root graph reaches declares them; the root graph is
    /// discovered only when an input names none of the first two.
    pub fn inspect_source(
        &self,
        source: &serde_json::Value,
        selection: &[(&str, &str)],
    ) -> Result<Resolution<Vec<SourceOccurrence>>, DtcgError> {
        let root = required_root(self.root.as_ref())?;
        let limits = &self.options.limits;
        let inspected = match source_discovery::discover_source_with_inputs(
            &self.catalog,
            root,
            limits,
            source,
            selection,
            false,
        )? {
            Resolution::Ready(inspected) => inspected,
            Resolution::Missing(requests) => return Ok(Resolution::Missing(requests)),
        };
        if !inspected.inputs.claims_all(selection.len()) {
            let base = match source_discovery::discover_with_inputs(
                &self.catalog,
                root,
                limits,
                selection,
                false,
            )? {
                Resolution::Ready(base) => base,
                Resolution::Missing(requests) => return Ok(Resolution::Missing(requests)),
            };
            source_discovery::check_inputs(selection, &[&inspected.inputs, &base.inputs])?;
        }
        Ok(Resolution::Ready(inspected.sources))
    }

    /// Discover dependencies in every context of a supplied source. Like
    /// `validate_complete`, this validates structure, not resolved token values.
    pub fn validate_source(&self, source: &serde_json::Value) -> Result<Resolution<()>, DtcgError> {
        match source_discovery::discover_source(
            &self.catalog,
            required_root(self.root.as_ref())?,
            &self.options.limits,
            source,
            &[],
            true,
        )? {
            Resolution::Ready(_) => Ok(Resolution::Ready(())),
            Resolution::Missing(requests) => Ok(Resolution::Missing(requests)),
        }
    }

    /// Resolve with the supplied source's occurrences applied last. This uses the
    /// same discovery, ordering, alias, inheritance and limit rules as `resolve`;
    /// it does not alter catalog documents or create a synthetic resolver.
    ///
    /// Inputs are valid when the root graph or the supplied source declares
    /// them, so a draft resolver can be previewed with its own modifiers.
    pub fn preview_source(
        &self,
        source: &serde_json::Value,
        selection: &[(&str, &str)],
    ) -> Result<Resolution<ResolvedTokens>, DtcgError> {
        let root = required_root(self.root.as_ref())?;
        let limits = &self.options.limits;
        let inspected = match source_discovery::discover_source_with_inputs(
            &self.catalog,
            root,
            limits,
            source,
            selection,
            false,
        )? {
            Resolution::Ready(inspected) => inspected,
            Resolution::Missing(requests) => return Ok(Resolution::Missing(requests)),
        };
        let base = match source_discovery::discover_with_inputs(
            &self.catalog,
            root,
            limits,
            selection,
            false,
        )? {
            Resolution::Ready(base) => base,
            Resolution::Missing(requests) => return Ok(Resolution::Missing(requests)),
        };
        source_discovery::check_inputs(selection, &[&inspected.inputs, &base.inputs])?;
        self.preview_merged(base.sources, &inspected.sources)
    }

    /// Preview one terminal occurrence returned by `inspect_source`, including a
    /// shadowed source within a referenced resolver. The occurrence is a detached
    /// authored snapshot; the surrounding context is resolved from this runtime.
    ///
    /// The selection applies to the root graph only, like `resolve`: an input
    /// that only an inspected draft resolver declares is unknown here, because
    /// the occurrence already reflects the selection it was inspected with.
    /// Drop such inputs before previewing.
    pub fn preview_occurrence(
        &self,
        source: &SourceOccurrence,
        selection: &[(&str, &str)],
    ) -> Result<Resolution<ResolvedTokens>, DtcgError> {
        self.preview_sources(std::slice::from_ref(source), selection)
    }

    fn preview_sources(
        &self,
        preview: &[SourceOccurrence],
        selection: &[(&str, &str)],
    ) -> Result<Resolution<ResolvedTokens>, DtcgError> {
        let sources = match source_discovery::discover(
            &self.catalog,
            required_root(self.root.as_ref())?,
            &self.options.limits,
            selection,
            false,
        )? {
            Resolution::Ready(sources) => sources,
            Resolution::Missing(requests) => return Ok(Resolution::Missing(requests)),
        };
        self.preview_merged(sources, preview)
    }

    /// Resolves `sources` with the `preview` occurrences merged last.
    fn preview_merged(
        &self,
        mut sources: Vec<SourceOccurrence>,
        preview: &[SourceOccurrence],
    ) -> Result<Resolution<ResolvedTokens>, DtcgError> {
        if sources.len().saturating_add(preview.len()) > self.options.limits.max_documents {
            return Err(DtcgError::LimitExceeded {
                kind: "documents",
                limit: self.options.limits.max_documents,
            });
        }
        sources.extend_from_slice(preview);
        resolver::resolve_sources(&self.catalog, &sources, &self.options)
    }

    pub fn project<T: DtcgTokens>(
        &self,
        selection: &[(&str, &str)],
    ) -> Result<Resolution<T>, DtcgError> {
        match self.resolve(selection)? {
            Resolution::Ready(tokens) => T::project(&tokens, &self.registry).map(Resolution::Ready),
            Resolution::Missing(requests) => Ok(Resolution::Missing(requests)),
        }
    }
}

fn check_request_kind(request: &DocumentRequest, kind: DocumentKind) -> Result<(), DtcgError> {
    if request.kind == kind {
        return Ok(());
    }
    Err(DtcgError::InvalidDocument {
        resource: request.resource_id.clone(),
        message: format!(
            "the request asks for {}, not {}",
            request.kind.describe(),
            kind.describe()
        ),
    })
}
