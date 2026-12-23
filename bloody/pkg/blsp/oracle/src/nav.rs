use super::*;
fn tdp(l: u32, c: u32) -> TextDocumentPositionParams { TextDocumentPositionParams { text_document: TextDocumentIdentifier { uri: uri("file:///m.txt") }, position: pos(l, c) } }
fn loc(u: &str, r: Range) -> Location { Location { uri: uri(u), range: r } }
pub fn run() {
    out("hover_params", &HoverParams { text_document_position_params: tdp(2, 3), work_done_progress_params: WorkDoneProgressParams::default() });
    out("hover_params_token", &HoverParams { text_document_position_params: tdp(2, 3), work_done_progress_params: WorkDoneProgressParams { work_done_token: Some(NumberOrString::Number(5)) } });
    out("hover_markup", &Hover { contents: HoverContents::Markup(MarkupContent { kind: MarkupKind::Markdown, value: "```demo\nInt\n```".into() }), range: Some(rng(2, 1, 2, 4)) });
    out("hover_scalar", &Hover { contents: HoverContents::Scalar(MarkedString::String("s".into())), range: None });
    out("hover_array", &Hover { contents: HoverContents::Array(vec![MarkedString::String("a".into()), MarkedString::LanguageString(LanguageString { language: "demo".into(), value: "b".into() })]), range: None });
    out("goto_params", &GotoDefinitionParams { text_document_position_params: tdp(0, 1), work_done_progress_params: Default::default(), partial_result_params: PartialResultParams { partial_result_token: Some(NumberOrString::String("p".into())) } });
    out("goto_scalar", &GotoDefinitionResponse::Scalar(loc("file:///a.txt", rng(1, 0, 1, 3))));
    out("goto_array", &GotoDefinitionResponse::Array(vec![loc("file:///a.txt", rng(1, 0, 1, 3)), loc("file:///b.txt", rng(0, 0, 0, 1))]));
    out("goto_array_empty", &GotoDefinitionResponse::Array(vec![]));
    out("goto_link", &GotoDefinitionResponse::Link(vec![LocationLink { origin_selection_range: None, target_uri: uri("file:///a.txt"), target_range: rng(0, 0, 2, 0), target_selection_range: rng(0, 3, 0, 4) }]));
    out("reference_params", &ReferenceParams { text_document_position: tdp(4, 2), work_done_progress_params: Default::default(), partial_result_params: Default::default(), context: ReferenceContext { include_declaration: true } });
    out("highlight_params", &DocumentHighlightParams { text_document_position_params: tdp(1, 1), work_done_progress_params: Default::default(), partial_result_params: Default::default() });
    out("highlights", &vec![DocumentHighlight { range: rng(0, 4, 0, 5), kind: Some(DocumentHighlightKind::TEXT) }, DocumentHighlight { range: rng(1, 0, 1, 1), kind: None }]);
    out("document_symbol_params", &DocumentSymbolParams { text_document: TextDocumentIdentifier { uri: uri("file:///m.txt") }, work_done_progress_params: Default::default(), partial_result_params: Default::default() });
    out("document_symbols_nested", &DocumentSymbolResponse::Nested(vec![DocumentSymbol { name: "Shape".into(), detail: None, kind: SymbolKind::ENUM, tags: None, deprecated: None, range: rng(0, 0, 3, 1), selection_range: rng(0, 5, 0, 10), children: Some(vec![DocumentSymbol { name: "Circle".into(), detail: Some("d".into()), kind: SymbolKind::ENUM_MEMBER, tags: Some(vec![SymbolTag::DEPRECATED]), deprecated: Some(true), range: rng(1, 2, 1, 8), selection_range: rng(1, 2, 1, 8), children: None }]) }]));
    out("document_symbols_flat", &DocumentSymbolResponse::Flat(vec![SymbolInformation { name: "main".into(), kind: SymbolKind::FUNCTION, tags: None, deprecated: None, location: loc("file:///m.txt", rng(0, 0, 0, 4)), container_name: None }]));
    out("workspace_symbol_params", &WorkspaceSymbolParams { partial_result_params: Default::default(), work_done_progress_params: Default::default(), query: "ma".into() });
    out("symbol_information", &vec![SymbolInformation { name: "area".into(), kind: SymbolKind::METHOD, tags: None, deprecated: None, location: loc("file:///m.txt", rng(5, 3, 5, 7)), container_name: Some("Shape".into()) }]);
    out("workspace_symbols_nested", &WorkspaceSymbolResponse::Nested(vec![WorkspaceSymbol { name: "x".into(), kind: SymbolKind::CONSTANT, tags: None, container_name: None, location: OneOf::Right(WorkspaceLocation { uri: uri("file:///w") }), data: Some(serde_json::json!(3)) }]));
    out("document_link_params", &DocumentLinkParams { text_document: TextDocumentIdentifier { uri: uri("file:///m.txt") }, work_done_progress_params: Default::default(), partial_result_params: Default::default() });
    out("document_links", &vec![DocumentLink { range: rng(0, 11, 0, 20), target: Some(uri("file:///p/host.js")), tooltip: None, data: None }]);
    out("folding_range_params", &FoldingRangeParams { text_document: TextDocumentIdentifier { uri: uri("file:///m.txt") }, work_done_progress_params: Default::default(), partial_result_params: Default::default() });
    out("folding_ranges", &vec![
        FoldingRange { start_line: 0, start_character: Some(10), end_line: 3, end_character: Some(1), kind: Some(FoldingRangeKind::Region), collapsed_text: None },
        FoldingRange { start_line: 5, start_character: None, end_line: 6, end_character: None, kind: Some(FoldingRangeKind::Imports), collapsed_text: Some("...".into()) },
        FoldingRange { start_line: 8, start_character: Some(0), end_line: 9, end_character: Some(2), kind: Some(FoldingRangeKind::Comment), collapsed_text: None },
    ]);
    out("selection_range_params", &SelectionRangeParams { text_document: TextDocumentIdentifier { uri: uri("file:///m.txt") }, positions: vec![pos(1, 2), pos(3, 4)], work_done_progress_params: Default::default(), partial_result_params: Default::default() });
    out("selection_ranges", &vec![
        SelectionRange { range: rng(1, 2, 1, 3), parent: Some(Box::new(SelectionRange { range: rng(1, 0, 1, 9), parent: Some(Box::new(SelectionRange { range: rng(0, 0, 4, 0), parent: None })) })) },
        SelectionRange { range: rng(3, 4, 3, 5), parent: None },
    ]);
}
