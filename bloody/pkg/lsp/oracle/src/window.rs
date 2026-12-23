use super::*;
pub fn run() {
    out("show_message", &ShowMessageParams { typ: MessageType::WARNING, message: "careful".into() });
    out("log_message", &LogMessageParams { typ: MessageType::LOG, message: "l".into() });
    out("show_document", &ShowDocumentParams { uri: uri("file:///a"), external: Some(false), take_focus: Some(true), selection: Some(rng(0, 0, 0, 1)) });
    out("show_document_result", &ShowDocumentResult { success: true });
    out("cancel_params", &CancelParams { id: NumberOrString::Number(7) });
    out("cancel_params_string", &CancelParams { id: NumberOrString::String("demo/watchFiles".into()) });
    out("trace_value", &TraceValue::Messages);
    out("set_trace", &SetTraceParams { value: TraceValue::Verbose });
    out("log_trace", &LogTraceParams { message: "m".into(), verbose: Some("v".into()) });
    out("progress_create", &WorkDoneProgressCreateParams { token: NumberOrString::String("index".into()) });
    out("progress_cancel", &WorkDoneProgressCancelParams { token: NumberOrString::Number(1) });
    out("progress_begin", &ProgressParams { token: NumberOrString::String("index".into()), value: ProgressParamsValue::WorkDone(WorkDoneProgress::Begin(WorkDoneProgressBegin { title: "Indexing".into(), cancellable: Some(false), message: Some("0/3".into()), percentage: Some(0) })) });
    out("progress_report", &ProgressParams { token: NumberOrString::String("index".into()), value: ProgressParamsValue::WorkDone(WorkDoneProgress::Report(WorkDoneProgressReport { cancellable: None, message: None, percentage: Some(50) })) });
    out("progress_report_empty", &WorkDoneProgress::Report(WorkDoneProgressReport { cancellable: None, message: None, percentage: None }));
    out("progress_end", &ProgressParams { token: NumberOrString::Number(2), value: ProgressParamsValue::WorkDone(WorkDoneProgress::End(WorkDoneProgressEnd { message: Some("done".into()) })) });
}
