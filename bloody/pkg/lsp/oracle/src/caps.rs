use super::*;
// A full set of capabilities, as a server that syncs whole documents might advertise.
pub fn sample_capabilities() -> ServerCapabilities {
    ServerCapabilities {
        text_document_sync: Some(TextDocumentSyncCapability::Options(TextDocumentSyncOptions {
            open_close: Some(true),
            change: Some(TextDocumentSyncKind::FULL),
            save: Some(TextDocumentSyncSaveOptions::SaveOptions(SaveOptions { include_text: Some(false) })),
            ..TextDocumentSyncOptions::default()
        })),
        document_formatting_provider: Some(OneOf::Left(true)),
        hover_provider: Some(HoverProviderCapability::Simple(true)),
        definition_provider: Some(OneOf::Left(true)),
        references_provider: Some(OneOf::Left(true)),
        document_highlight_provider: Some(OneOf::Left(true)),
        workspace_symbol_provider: Some(OneOf::Left(true)),
        folding_range_provider: Some(FoldingRangeProviderCapability::Simple(true)),
        selection_range_provider: Some(SelectionRangeProviderCapability::Simple(true)),
        type_definition_provider: Some(TypeDefinitionProviderCapability::Simple(true)),
        implementation_provider: Some(ImplementationProviderCapability::Simple(true)),
        document_symbol_provider: Some(OneOf::Left(true)),
        document_link_provider: Some(DocumentLinkOptions { resolve_provider: Some(false), work_done_progress_options: WorkDoneProgressOptions::default() }),
        signature_help_provider: Some(SignatureHelpOptions { trigger_characters: Some(vec!["(".to_owned(), ",".to_owned()]), ..SignatureHelpOptions::default() }),
        rename_provider: Some(OneOf::Right(RenameOptions { prepare_provider: Some(true), work_done_progress_options: WorkDoneProgressOptions::default() })),
        inlay_hint_provider: Some(OneOf::Left(true)),
        semantic_tokens_provider: Some(SemanticTokensOptions {
            legend: SemanticTokensLegend { token_types: vec![SemanticTokenType::VARIABLE], token_modifiers: vec![SemanticTokenModifier::new("capability")] },
            range: Some(true),
            full: Some(SemanticTokensFullOptions::Bool(true)),
            ..SemanticTokensOptions::default()
        }.into()),
        code_action_provider: Some(CodeActionProviderCapability::Options(CodeActionOptions {
            code_action_kinds: Some(vec![CodeActionKind::REFACTOR_REWRITE, CodeActionKind::QUICKFIX]),
            ..CodeActionOptions::default()
        })),
        completion_provider: Some(CompletionOptions { trigger_characters: Some(vec![".".to_owned(), "@".to_owned()]), ..CompletionOptions::default() }),
        ..ServerCapabilities::default()
    }
}
pub fn run() {
    out("server_capabilities_empty", &ServerCapabilities::default());
    out("server_capabilities_sample", &sample_capabilities());
    out("initialize_result_sample", &serde_json::json!({ "capabilities": sample_capabilities() }));
    out("initialize_result_info", &InitializeResult { capabilities: ServerCapabilities { position_encoding: Some(PositionEncodingKind::UTF8), ..Default::default() }, server_info: Some(ServerInfo { name: "s".into(), version: Some("1".into()) }) });
    out("server_capabilities_options", &ServerCapabilities {
        text_document_sync: Some(TextDocumentSyncCapability::Kind(TextDocumentSyncKind::INCREMENTAL)),
        selection_range_provider: Some(SelectionRangeProviderCapability::RegistrationOptions(SelectionRangeRegistrationOptions { selection_range_options: SelectionRangeOptions { work_done_progress_options: WorkDoneProgressOptions { work_done_progress: Some(true) } }, registration_options: StaticTextDocumentRegistrationOptions { document_selector: None, id: Some("sel".into()) } })),
        hover_provider: Some(HoverProviderCapability::Options(HoverOptions { work_done_progress_options: WorkDoneProgressOptions { work_done_progress: Some(false) } })),
        completion_provider: Some(CompletionOptions { resolve_provider: Some(true), trigger_characters: None, all_commit_characters: Some(vec![";".into()]), work_done_progress_options: WorkDoneProgressOptions { work_done_progress: Some(true) }, completion_item: Some(CompletionOptionsCompletionItem { label_details_support: Some(true) }) }),
        signature_help_provider: Some(SignatureHelpOptions { trigger_characters: None, retrigger_characters: Some(vec![")".into()]), work_done_progress_options: WorkDoneProgressOptions { work_done_progress: Some(true) } }),
        definition_provider: Some(OneOf::Right(DefinitionOptions { work_done_progress_options: WorkDoneProgressOptions { work_done_progress: Some(true) } })),
        type_definition_provider: Some(TypeDefinitionProviderCapability::Options(StaticTextDocumentRegistrationOptions { document_selector: Some(vec![DocumentFilter { language: Some("demo".into()), scheme: None, pattern: None }]), id: None })),
        document_symbol_provider: Some(OneOf::Right(DocumentSymbolOptions { label: Some("Demo".into()), work_done_progress_options: WorkDoneProgressOptions::default() })),
        workspace_symbol_provider: Some(OneOf::Right(WorkspaceSymbolOptions { work_done_progress_options: WorkDoneProgressOptions::default(), resolve_provider: Some(false) })),
        code_action_provider: Some(CodeActionProviderCapability::Simple(false)),
        code_lens_provider: Some(CodeLensOptions { resolve_provider: Some(true) }),
        document_on_type_formatting_provider: Some(DocumentOnTypeFormattingOptions { first_trigger_character: "}".into(), more_trigger_character: Some(vec![";".into()]) }),
        folding_range_provider: Some(FoldingRangeProviderCapability::FoldingProvider(FoldingProviderOptions {})),
        declaration_provider: Some(DeclarationCapability::RegistrationOptions(DeclarationRegistrationOptions { declaration_options: DeclarationOptions { work_done_progress_options: WorkDoneProgressOptions { work_done_progress: Some(true) } }, text_document_registration_options: TextDocumentRegistrationOptions { document_selector: None }, static_registration_options: StaticRegistrationOptions { id: Some("d".into()) } })),
        execute_command_provider: Some(ExecuteCommandOptions { commands: vec!["demo.run".into()], work_done_progress_options: WorkDoneProgressOptions::default() }),
        workspace: Some(WorkspaceServerCapabilities { workspace_folders: Some(WorkspaceFoldersServerCapabilities { supported: Some(true), change_notifications: Some(OneOf::Right("folders".into())) }), file_operations: None }),
        semantic_tokens_provider: Some(SemanticTokensServerCapabilities::SemanticTokensRegistrationOptions(SemanticTokensRegistrationOptions {
            text_document_registration_options: TextDocumentRegistrationOptions { document_selector: None },
            semantic_tokens_options: SemanticTokensOptions { work_done_progress_options: WorkDoneProgressOptions::default(), legend: SemanticTokensLegend { token_types: vec![SemanticTokenType::FUNCTION], token_modifiers: vec![] }, range: None, full: Some(SemanticTokensFullOptions::Delta { delta: Some(true) }) },
            static_registration_options: StaticRegistrationOptions { id: Some("st".into()) },
        })),
        inlay_hint_provider: Some(OneOf::Right(InlayHintServerCapabilities::Options(InlayHintOptions { work_done_progress_options: WorkDoneProgressOptions::default(), resolve_provider: Some(true) }))),
        experimental: Some(serde_json::json!({"x": [1]})),
        ..Default::default()
    });
}
