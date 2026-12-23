use super::*;
pub fn run() {
    out("severity_error", &DiagnosticSeverity::ERROR);
    out("diagnostic_min", &Diagnostic { range: rng(0, 0, 0, 0), message: "m".into(), ..Default::default() });
    out("diagnostic_full", &Diagnostic {
        range: rng(1, 2, 1, 5),
        severity: Some(DiagnosticSeverity::WARNING),
        code: Some(NumberOrString::String("W3101".into())),
        code_description: Some(CodeDescription { href: uri("https://example.com/W3101") }),
        source: Some("demo".into()),
        message: "w\nnote: n1".into(),
        related_information: Some(vec![DiagnosticRelatedInformation { location: Location { uri: uri("file:///p/src/b.txt"), range: rng(1, 0, 1, 1) }, message: "here".into() }]),
        tags: Some(vec![DiagnosticTag::UNNECESSARY, DiagnosticTag::DEPRECATED]),
        data: Some(serde_json::json!({"fix": 1})),
    });
    out("diagnostic_number_code", &Diagnostic { range: rng(0, 0, 0, 1), severity: Some(DiagnosticSeverity::HINT), code: Some(NumberOrString::Number(42)), message: "h".into(), ..Default::default() });
    out("publish_diagnostics", &PublishDiagnosticsParams { uri: uri("file:///m.txt"), diagnostics: vec![Diagnostic { range: rng(0, 0, 0, 1), severity: Some(DiagnosticSeverity::ERROR), source: Some("demo".into()), message: "e".into(), ..Default::default() }], version: Some(2) });
    out("publish_diagnostics_clear", &PublishDiagnosticsParams { uri: uri("file:///m.txt"), diagnostics: vec![], version: None });
}
