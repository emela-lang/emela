use super::*;
use std::collections::HashMap;
fn tdp(l: u32, c: u32) -> TextDocumentPositionParams { TextDocumentPositionParams { text_document: TextDocumentIdentifier { uri: uri("file:///m.txt") }, position: pos(l, c) } }
pub fn run() {
    out("completion_params", &CompletionParams { text_document_position: tdp(3, 7), work_done_progress_params: Default::default(), partial_result_params: Default::default(), context: Some(CompletionContext { trigger_kind: CompletionTriggerKind::TRIGGER_CHARACTER, trigger_character: Some(".".into()) }) });
    out("completion_params_min", &CompletionParams { text_document_position: tdp(3, 7), work_done_progress_params: Default::default(), partial_result_params: Default::default(), context: None });
    out("completion_sample", &CompletionResponse::Array(vec![
        CompletionItem { label: "twice".into(), kind: Some(CompletionItemKind::FUNCTION), detail: Some("fn(Int) -> Int".into()), documentation: Some(Documentation::MarkupContent(MarkupContent { kind: MarkupKind::Markdown, value: "Doubles.".into() })), sort_text: Some("00000".into()), insert_text: None, ..Default::default() },
        CompletionItem { label: "derive".into(), kind: Some(CompletionItemKind::KEYWORD), sort_text: Some("00001".into()), insert_text: Some("derive(".into()), ..Default::default() },
    ]));
    out("completion_item_full", &CompletionItem {
        label: "f".into(),
        label_details: Some(CompletionItemLabelDetails { detail: Some("(x)".into()), description: Some("mod".into()) }),
        kind: Some(CompletionItemKind::METHOD),
        detail: Some("d".into()),
        documentation: Some(Documentation::String("doc".into())),
        deprecated: Some(false),
        preselect: Some(true),
        sort_text: Some("a".into()),
        filter_text: Some("f".into()),
        insert_text: Some("f($1)".into()),
        insert_text_format: Some(InsertTextFormat::SNIPPET),
        insert_text_mode: Some(InsertTextMode::ADJUST_INDENTATION),
        text_edit: Some(CompletionTextEdit::InsertAndReplace(InsertReplaceEdit { new_text: "f".into(), insert: rng(0, 0, 0, 1), replace: rng(0, 0, 0, 2) })),
        additional_text_edits: Some(vec![TextEdit { range: rng(0, 0, 0, 0), new_text: "use m\n".into() }]),
        command: Some(Command { title: "t".into(), command: "c".into(), arguments: None }),
        commit_characters: Some(vec!["(".into()]),
        data: Some(serde_json::json!({"id": 1})),
        tags: Some(vec![CompletionItemTag::DEPRECATED]),
    });
    out("completion_item_edit", &CompletionItem { label: "g".into(), text_edit: Some(CompletionTextEdit::Edit(TextEdit { range: rng(1, 1, 1, 2), new_text: "g".into() })), ..Default::default() });
    out("completion_list", &CompletionResponse::List(CompletionList { is_incomplete: true, items: vec![CompletionItem { label: "x".into(), ..Default::default() }] }));
    out("signature_help_params", &SignatureHelpParams { context: Some(SignatureHelpContext { trigger_kind: SignatureHelpTriggerKind::INVOKED, trigger_character: None, is_retrigger: true, active_signature_help: Some(SignatureHelp { signatures: vec![SignatureInformation { label: "f()".into(), documentation: None, parameters: None, active_parameter: None }], active_signature: None, active_parameter: None }) }), text_document_position_params: tdp(0, 2), work_done_progress_params: Default::default() });
    out("signature_help_sample", &SignatureHelp {
        signatures: vec![SignatureInformation { label: "fn twice(n: Int, m: あ) -> Int".into(), documentation: Some(Documentation::MarkupContent(MarkupContent { kind: MarkupKind::Markdown, value: "Doubles.".into() })), parameters: Some(vec![ParameterInformation { label: ParameterLabel::LabelOffsets([9, 15]), documentation: None }, ParameterInformation { label: ParameterLabel::LabelOffsets([17, 21]), documentation: None }]), active_parameter: Some(1) }],
        active_signature: Some(0),
        active_parameter: Some(1),
    });
    out("signature_simple_label", &ParameterInformation { label: ParameterLabel::Simple("n".into()), documentation: Some(Documentation::String("count".into())) });
    out("code_action_params", &CodeActionParams { text_document: TextDocumentIdentifier { uri: uri("file:///m.txt") }, range: rng(0, 0, 0, 5), context: CodeActionContext { diagnostics: vec![Diagnostic { range: rng(0, 0, 0, 1), message: "d".into(), ..Default::default() }], only: Some(vec![CodeActionKind::QUICKFIX]), trigger_kind: Some(CodeActionTriggerKind::INVOKED) }, work_done_progress_params: Default::default(), partial_result_params: Default::default() });
    out("code_actions_sample", &vec![
        CodeActionOrCommand::CodeAction(CodeAction {
            title: "Add the missing arm".into(),
            kind: Some(CodeActionKind::QUICKFIX),
            diagnostics: Some(vec![Diagnostic { range: rng(2, 2, 2, 7), severity: Some(DiagnosticSeverity::ERROR), code: Some(NumberOrString::String("E3001".into())), source: Some("demo".into()), message: "m".into(), ..Default::default() }]),
            edit: Some(WorkspaceEdit { changes: Some(HashMap::from([(uri("file:///m.txt"), vec![TextEdit { range: rng(3, 0, 3, 0), new_text: "  B => 0,\n".into() }])])), ..Default::default() }),
            ..Default::default()
        }),
        CodeActionOrCommand::Command(Command { title: "Run".into(), command: "demo.run".into(), arguments: Some(vec![serde_json::json!("x")]) }),
        CodeActionOrCommand::CodeAction(CodeAction { title: "t".into(), kind: Some(CodeActionKind::REFACTOR_REWRITE), command: Some(Command { title: "c".into(), command: "k".into(), arguments: None }), is_preferred: Some(true), disabled: Some(CodeActionDisabled { reason: "no".into() }), data: Some(serde_json::json!(null)), ..Default::default() }),
    ]);
    let mut props = HashMap::new();
    props.insert("demo.width".to_string(), FormattingProperty::Number(100));
    out("formatting_params", &DocumentFormattingParams { text_document: TextDocumentIdentifier { uri: uri("file:///m.txt") }, options: FormattingOptions { tab_size: 4, insert_spaces: true, properties: HashMap::new(), trim_trailing_whitespace: None, insert_final_newline: None, trim_final_newlines: None }, work_done_progress_params: Default::default() });
    out("formatting_options_full", &FormattingOptions { tab_size: 2, insert_spaces: false, properties: props, trim_trailing_whitespace: Some(true), insert_final_newline: Some(false), trim_final_newlines: Some(true) });
    out("range_formatting_params", &DocumentRangeFormattingParams { text_document: TextDocumentIdentifier { uri: uri("file:///m.txt") }, range: rng(1, 0, 2, 0), options: FormattingOptions { tab_size: 4, insert_spaces: true, ..Default::default() }, work_done_progress_params: WorkDoneProgressParams { work_done_token: Some(NumberOrString::Number(1)) } });
    out("rename_params", &RenameParams { text_document_position: tdp(1, 4), new_name: "next".into(), work_done_progress_params: Default::default() });
    out("prepare_rename_range", &PrepareRenameResponse::Range(rng(1, 4, 1, 8)));
    out("prepare_rename_placeholder", &PrepareRenameResponse::RangeWithPlaceholder { range: rng(1, 4, 1, 8), placeholder: "name".into() });
    out("prepare_rename_default", &PrepareRenameResponse::DefaultBehavior { default_behavior: true });
}
