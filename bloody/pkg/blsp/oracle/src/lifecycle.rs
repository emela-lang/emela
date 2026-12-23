use super::*;
pub fn run() {
    out("initialize_params_min", &InitializeParams::default());
    out("initialize_params_full", &InitializeParams {
        process_id: Some(4242),
        root_path: Some("/p".into()),
        root_uri: Some(uri("file:///p")),
        initialization_options: Some(serde_json::json!({"a": true})),
        capabilities: ClientCapabilities {
            workspace: Some(WorkspaceClientCapabilities {
                apply_edit: Some(true),
                workspace_edit: Some(WorkspaceEditClientCapabilities { document_changes: Some(true), resource_operations: Some(vec![ResourceOperationKind::Create, ResourceOperationKind::Rename, ResourceOperationKind::Delete]), failure_handling: Some(FailureHandlingKind::TextOnlyTransactional), normalizes_line_endings: Some(false), change_annotation_support: Some(ChangeAnnotationWorkspaceEditClientCapabilities { groups_on_label: Some(true) }) }),
                did_change_configuration: Some(DynamicRegistrationClientCapabilities { dynamic_registration: Some(false) }),
                did_change_watched_files: Some(DidChangeWatchedFilesClientCapabilities { dynamic_registration: Some(true), relative_pattern_support: None }),
                execute_command: Some(DynamicRegistrationClientCapabilities { dynamic_registration: None }),
                workspace_folders: Some(true),
                configuration: Some(true),
                semantic_tokens: Some(SemanticTokensWorkspaceClientCapabilities { refresh_support: None }),
                code_lens: Some(CodeLensWorkspaceClientCapabilities { refresh_support: Some(true) }),
                inlay_hint: Some(InlayHintWorkspaceClientCapabilities { refresh_support: Some(false) }),
                ..Default::default()
            }),
            text_document: Some(TextDocumentClientCapabilities {
                synchronization: Some(TextDocumentSyncClientCapabilities { dynamic_registration: Some(false), will_save: Some(true), will_save_wait_until: None, did_save: Some(true) }),
                hover: Some(HoverClientCapabilities { dynamic_registration: None, content_format: Some(vec![MarkupKind::Markdown, MarkupKind::PlainText]) }),
                references: Some(DynamicRegistrationClientCapabilities { dynamic_registration: Some(true) }),
                definition: Some(GotoCapability { dynamic_registration: Some(true), link_support: Some(true) }),
                document_link: Some(DocumentLinkClientCapabilities { dynamic_registration: None, tooltip_support: Some(true) }),
                rename: Some(RenameClientCapabilities { dynamic_registration: None, prepare_support: Some(true), prepare_support_default_behavior: Some(PrepareSupportDefaultBehavior::IDENTIFIER), honors_change_annotations: Some(false) }),
                publish_diagnostics: Some(PublishDiagnosticsClientCapabilities { related_information: Some(true), tag_support: Some(TagSupport { value_set: vec![DiagnosticTag::UNNECESSARY] }), version_support: Some(true), code_description_support: None, data_support: Some(false) }),
                ..Default::default()
            }),
            window: Some(WindowClientCapabilities { work_done_progress: Some(true), show_message: None, show_document: Some(ShowDocumentClientCapabilities { support: true }) }),
            general: Some(GeneralClientCapabilities {
                regular_expressions: Some(RegularExpressionsClientCapabilities { engine: "ECMAScript".into(), version: Some("ES2020".into()) }),
                markdown: Some(MarkdownClientCapabilities { parser: "marked".into(), version: None, allowed_tags: Some(vec!["b".into()]) }),
                stale_request_support: Some(StaleRequestSupportClientCapabilities { cancel: true, retry_on_content_modified: vec!["textDocument/semanticTokens/full".into()] }),
                position_encodings: Some(vec![PositionEncodingKind::UTF8, PositionEncodingKind::UTF16]),
            }),
            experimental: Some(serde_json::json!({"demo": 1})),
            ..Default::default()
        },
        trace: Some(TraceValue::Off),
        workspace_folders: Some(vec![WorkspaceFolder { uri: uri("file:///p"), name: "p".into() }]),
        client_info: Some(ClientInfo { name: "vscode".into(), version: Some("1.90".into()) }),
        locale: Some("ja".into()),
        work_done_progress_params: WorkDoneProgressParams { work_done_token: Some(NumberOrString::String("init".into())) },
    });
    out("client_info", &ClientInfo { name: "c".into(), version: None });
    out("server_info", &ServerInfo { name: "demo".into(), version: Some("0.29.2".into()) });
    out("initialized_params", &InitializedParams {});
    out("client_capabilities_empty", &ClientCapabilities::default());
}
