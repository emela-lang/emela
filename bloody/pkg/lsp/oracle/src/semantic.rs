use super::*;
pub fn run() {
    out("semantic_tokens_params", &SemanticTokensParams { work_done_progress_params: Default::default(), partial_result_params: Default::default(), text_document: TextDocumentIdentifier { uri: uri("file:///m.txt") } });
    out("semantic_tokens_range_params", &SemanticTokensRangeParams { work_done_progress_params: Default::default(), partial_result_params: Default::default(), text_document: TextDocumentIdentifier { uri: uri("file:///m.txt") }, range: rng(0, 0, 9, 0) });
    out("semantic_tokens", &SemanticTokensResult::Tokens(SemanticTokens { result_id: None, data: vec![
        SemanticToken { delta_line: 1, delta_start: 4, length: 3, token_type: 0, token_modifiers_bitset: 1 },
        SemanticToken { delta_line: 0, delta_start: 6, length: 2, token_type: 0, token_modifiers_bitset: 1 },
    ] }));
    out("semantic_tokens_empty", &SemanticTokensRangeResult::Tokens(SemanticTokens { result_id: Some("r1".into()), data: vec![] }));
    out("semantic_tokens_partial", &SemanticTokensPartialResult { data: vec![SemanticToken { delta_line: 2, delta_start: 0, length: 1, token_type: 3, token_modifiers_bitset: 0 }] });
    out("semantic_tokens_legend", &SemanticTokensLegend { token_types: vec![SemanticTokenType::TYPE_PARAMETER, SemanticTokenType::ENUM_MEMBER], token_modifiers: vec![SemanticTokenModifier::DEFAULT_LIBRARY] });
    out("inlay_hint_params", &InlayHintParams { work_done_progress_params: Default::default(), text_document: TextDocumentIdentifier { uri: uri("file:///m.txt") }, range: rng(0, 0, 10, 0) });
    out("inlay_hints_sample", &vec![
        InlayHint { position: pos(1, 9), label: InlayHintLabel::String(": Int".into()), kind: Some(InlayHintKind::TYPE), text_edits: None, tooltip: None, padding_left: Some(false), padding_right: None, data: None },
        InlayHint { position: pos(2, 0), label: InlayHintLabel::String("with Console".into()), kind: Some(InlayHintKind::PARAMETER), text_edits: None, tooltip: None, padding_left: Some(true), padding_right: None, data: None },
    ]);
    out("inlay_hint_full", &InlayHint {
        position: pos(0, 1),
        label: InlayHintLabel::LabelParts(vec![InlayHintLabelPart { value: "T".into(), tooltip: Some(InlayHintLabelPartTooltip::MarkupContent(MarkupContent { kind: MarkupKind::PlainText, value: "t".into() })), location: Some(Location { uri: uri("file:///a"), range: rng(0, 0, 0, 1) }), command: Some(Command { title: "c".into(), command: "k".into(), arguments: None }) }]),
        kind: None,
        text_edits: Some(vec![TextEdit { range: rng(0, 1, 0, 1), new_text: ": T".into() }]),
        tooltip: Some(InlayHintTooltip::String("tip".into())),
        padding_left: None,
        padding_right: Some(true),
        data: Some(serde_json::json!([1, 2])),
    });
}
