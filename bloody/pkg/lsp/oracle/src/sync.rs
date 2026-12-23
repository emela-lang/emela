use super::*;
pub fn run() {
    out("sync_kind_full", &TextDocumentSyncKind::FULL);
    out("sync_capability_kind", &TextDocumentSyncCapability::Kind(TextDocumentSyncKind::INCREMENTAL));
    out("sync_capability_options", &TextDocumentSyncCapability::Options(TextDocumentSyncOptions { open_close: Some(true), change: Some(TextDocumentSyncKind::FULL), save: Some(TextDocumentSyncSaveOptions::SaveOptions(SaveOptions { include_text: Some(false) })), ..Default::default() }));
    out("sync_options_all", &TextDocumentSyncOptions { open_close: Some(false), change: Some(TextDocumentSyncKind::NONE), will_save: Some(true), will_save_wait_until: Some(false), save: Some(TextDocumentSyncSaveOptions::Supported(true)) });
    out("did_open", &DidOpenTextDocumentParams { text_document: TextDocumentItem { uri: uri("file:///m.txt"), language_id: "demo".into(), version: 1, text: "fn main() { x }\n".into() } });
    out("did_change_full", &DidChangeTextDocumentParams { text_document: VersionedTextDocumentIdentifier { uri: uri("file:///m.txt"), version: 2 }, content_changes: vec![TextDocumentContentChangeEvent { range: None, range_length: None, text: "y".into() }] });
    out("did_change_range", &DidChangeTextDocumentParams { text_document: VersionedTextDocumentIdentifier { uri: uri("file:///m.txt"), version: 3 }, content_changes: vec![TextDocumentContentChangeEvent { range: Some(rng(0, 1, 0, 2)), range_length: Some(1), text: "z".into() }] });
    out("did_save", &DidSaveTextDocumentParams { text_document: TextDocumentIdentifier { uri: uri("file:///m.txt") }, text: None });
    out("did_save_text", &DidSaveTextDocumentParams { text_document: TextDocumentIdentifier { uri: uri("file:///m.txt") }, text: Some("t".into()) });
    out("did_close", &DidCloseTextDocumentParams { text_document: TextDocumentIdentifier { uri: uri("file:///m.txt") } });
    out("will_save", &WillSaveTextDocumentParams { text_document: TextDocumentIdentifier { uri: uri("file:///m.txt") }, reason: TextDocumentSaveReason::AFTER_DELAY });
    out("did_change_watched_files", &DidChangeWatchedFilesParams { changes: vec![FileEvent { uri: uri("file:///p/config.toml"), typ: FileChangeType::CHANGED }, FileEvent { uri: uri("file:///p/src"), typ: FileChangeType::DELETED }] });
    out("did_change_configuration", &DidChangeConfigurationParams { settings: serde_json::json!({"demo": {"trace": "off"}}) });
    out("watched_files_client_caps", &DidChangeWatchedFilesClientCapabilities { dynamic_registration: Some(true), relative_pattern_support: Some(false) });
    let opts = DidChangeWatchedFilesRegistrationOptions { watchers: vec![
        FileSystemWatcher { glob_pattern: GlobPattern::String("**/*.txt".into()), kind: None },
        FileSystemWatcher { glob_pattern: GlobPattern::String("**/config.toml".into()), kind: Some(WatchKind::Create | WatchKind::Delete) },
        FileSystemWatcher { glob_pattern: GlobPattern::Relative(RelativePattern { base_uri: OneOf::Right(uri("file:///p")), pattern: "*.lock".into() }), kind: Some(WatchKind::Change) },
        FileSystemWatcher { glob_pattern: GlobPattern::Relative(RelativePattern { base_uri: OneOf::Left(WorkspaceFolder { uri: uri("file:///w"), name: "w".into() }), pattern: "x".into() }), kind: None },
    ] };
    out("watchers", &opts);
    out("registration_params", &RegistrationParams { registrations: vec![Registration { id: "demo/watchFiles".into(), method: "workspace/didChangeWatchedFiles".into(), register_options: Some(serde_json::to_value(DidChangeWatchedFilesRegistrationOptions { watchers: vec![FileSystemWatcher { glob_pattern: GlobPattern::String("**/*.txt".into()), kind: None }] }).unwrap()) }] });
    out("registration_no_options", &Registration { id: "r".into(), method: "textDocument/hover".into(), register_options: None });
    out("unregistration_params", &UnregistrationParams { unregisterations: vec![Unregistration { id: "r".into(), method: "textDocument/hover".into() }] });
}
