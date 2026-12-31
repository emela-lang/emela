//! The server loop: handles messages, updates open files and republishes diagnostics.

// `Uri` holds a `Cell` internally, but equality and hashing depend only on the string (`as_str`),
// so it is safe as a key.
#![allow(clippy::mutable_key_type)]

mod navigation;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

use emela_driver::{
    Analysis, CodeActionKind, Diagnostic, FileId, FileSystem, Frontend, InlayHint, Input, NavTarget,
};
use emela_pome::project::PomeError;
use lsp_server::{
    Connection, ErrorCode, Message, Notification, ProtocolError, Request, RequestId, Response,
};
use lsp_types::notification::{
    DidChangeTextDocument, DidChangeWatchedFiles, DidCloseTextDocument, DidOpenTextDocument,
    DidSaveTextDocument, Notification as _, PublishDiagnostics,
};
use lsp_types::request::{
    CodeActionRequest, Completion, DocumentHighlightRequest, DocumentSymbolRequest,
    FoldingRangeRequest, Formatting, GotoDefinition, GotoImplementation, GotoTypeDefinition,
    HoverRequest, InlayHintRequest, PrepareRenameRequest, References, RegisterCapability, Rename,
    Request as _, SelectionRangeRequest, SemanticTokensFullRequest, SemanticTokensRangeRequest,
    SignatureHelpRequest, WorkspaceSymbolRequest,
};
use lsp_types::{self as lsp, Uri};

use crate::bundled::{Bundled, Copies, Place};
use crate::cache::{CheckCache, Checked};
use crate::convert::{self, path_to_uri, uri_to_path};
use crate::overlay::Overlay;

/// The project marker file (spec 4.1). Diagnostics without a location attach to it.
const PROJECT_FILE: &str = "Pome.toml";

/// The lock next to `Pome.toml` (spec 4.7). Whether it exists decides E2306.
const LOCK_FILE: &str = "Pome.lock";

/// The files whose contents on disk can change a check, as glob patterns for the client's file
/// watcher: sources, manifests and locks at any depth (nested projects included).
const WATCHED_GLOBS: [&str; 4] = ["**/*.emel", "**/*.emelx", "**/Pome.toml", "**/Pome.lock"];

/// The id of the one request the server sends. A string, so it never collides with the client's
/// own numbering in logs.
const REGISTER_WATCHERS_ID: &str = "emela/watchFiles";

/// Text is synced in full.
pub fn capabilities() -> lsp::ServerCapabilities {
    lsp::ServerCapabilities {
        text_document_sync: Some(lsp::TextDocumentSyncCapability::Options(
            lsp::TextDocumentSyncOptions {
                open_close: Some(true),
                change: Some(lsp::TextDocumentSyncKind::FULL),
                save: Some(lsp::TextDocumentSyncSaveOptions::SaveOptions(
                    lsp::SaveOptions {
                        include_text: Some(false),
                    },
                )),
                ..lsp::TextDocumentSyncOptions::default()
            },
        )),
        document_formatting_provider: Some(lsp::OneOf::Left(true)),
        hover_provider: Some(lsp::HoverProviderCapability::Simple(true)),
        definition_provider: Some(lsp::OneOf::Left(true)),
        references_provider: Some(lsp::OneOf::Left(true)),
        document_highlight_provider: Some(lsp::OneOf::Left(true)),
        workspace_symbol_provider: Some(lsp::OneOf::Left(true)),
        folding_range_provider: Some(lsp::FoldingRangeProviderCapability::Simple(true)),
        selection_range_provider: Some(lsp::SelectionRangeProviderCapability::Simple(true)),
        type_definition_provider: Some(lsp::TypeDefinitionProviderCapability::Simple(true)),
        implementation_provider: Some(lsp::ImplementationProviderCapability::Simple(true)),
        document_symbol_provider: Some(lsp::OneOf::Left(true)),
        document_link_provider: Some(lsp::DocumentLinkOptions {
            resolve_provider: Some(false),
            work_done_progress_options: lsp::WorkDoneProgressOptions::default(),
        }),
        signature_help_provider: Some(lsp::SignatureHelpOptions {
            trigger_characters: Some(vec!["(".to_owned(), ",".to_owned()]),
            ..lsp::SignatureHelpOptions::default()
        }),
        rename_provider: Some(lsp::OneOf::Right(lsp::RenameOptions {
            prepare_provider: Some(true),
            work_done_progress_options: lsp::WorkDoneProgressOptions::default(),
        })),
        inlay_hint_provider: Some(lsp::OneOf::Left(true)),
        semantic_tokens_provider: Some(
            lsp::SemanticTokensOptions {
                legend: convert::semantic_tokens_legend(),
                range: Some(true),
                full: Some(lsp::SemanticTokensFullOptions::Bool(true)),
                ..lsp::SemanticTokensOptions::default()
            }
            .into(),
        ),
        code_action_provider: Some(lsp::CodeActionProviderCapability::Options(
            lsp::CodeActionOptions {
                code_action_kinds: Some(vec![
                    lsp::CodeActionKind::REFACTOR_REWRITE,
                    lsp::CodeActionKind::QUICKFIX,
                    convert::FIX_ALL,
                ]),
                ..lsp::CodeActionOptions::default()
            },
        )),
        completion_provider: Some(lsp::CompletionOptions {
            // `@` opens attribute names, `{` the names of an import, an effect set or an
            // interpolation (`[lsp.completion]`).
            trigger_characters: Some(vec![".".to_owned(), "@".to_owned(), "{".to_owned()]),
            ..lsp::CompletionOptions::default()
        }),
        ..lsp::ServerCapabilities::default()
    }
}

/// Performs the initialize handshake, then keeps publishing diagnostics until `exit`.
///
/// `frontend` is called for every analysis to make a fresh frontend (pass the same one as
/// `emela check`). `bundled` is where the files of the bundled core and std are
/// (`[lsp.bundled-source]`); without it, a definition in them is `null`.
pub fn serve<Fs, F>(
    connection: &Connection,
    fs: Fs,
    bundled: Option<Bundled>,
    frontend: impl FnMut() -> F,
) -> Result<(), Error>
where
    Fs: FileSystem,
    F: Frontend,
{
    let capabilities =
        serde_json::to_value(capabilities()).expect("capabilities serialize to JSON");
    let params = connection.initialize(capabilities)?;
    let params: lsp::InitializeParams = serde_json::from_value(params)?;
    // The server holds its own handles on the same channels.
    let handles = Connection {
        sender: connection.sender.clone(),
        receiver: connection.receiver.clone(),
    };
    let mut server = Server::new(handles, Overlay::new(fs), frontend);
    server.copies = bundled.map(Copies::new);
    server.set_workspace(&params);
    if can_register_watchers(&params.capabilities) {
        server.register_watchers();
    }
    Ok(server.run()?)
}

/// A server driven one message at a time, for a host that cannot wait for the next message (the
/// compiler for the browser, emela-playground). It answers the same requests as [`serve`].
///
/// [`serve`] waits on its connection; here the host passes each message from the client to
/// [`Session::handle`] and gets back what the server sends. Analysis runs inside `handle`, after
/// the message that changed a file, so diagnostics come back with it. The server does not ask the
/// client to watch files, and writes no copies of the bundled core and std: a definition in them
/// is `null`.
pub struct Session<Fs, M, F: Frontend> {
    server: Server<Fs, M, F>,
    /// The client's ends of the channels: what the server sends is read from here.
    client: Connection,
    initialized: bool,
}

impl<Fs, M, F> Session<Fs, M, F>
where
    Fs: FileSystem,
    M: FnMut() -> F,
    F: Frontend,
{
    /// `frontend` is called for every analysis to make a fresh frontend, as in [`serve`].
    pub fn new(fs: Fs, frontend: M) -> Self {
        let (server, client) = Connection::memory();
        Session {
            server: Server::new(server, Overlay::new(fs), frontend),
            client,
            initialized: false,
        }
    }

    /// Handles one message from the client and returns the messages the server sends because of
    /// it, in order: the response to a request, and diagnostics after a change.
    ///
    /// Before `initialize`, a request gets `ServerNotInitialized` and a notification is ignored.
    /// `shutdown` is answered here rather than by the connection, which would wait for `exit`.
    pub fn handle(&mut self, message: Message) -> Vec<Message> {
        match message {
            Message::Request(request) if !self.initialized => {
                let response = if request.method == "initialize" {
                    match serde_json::from_value::<lsp::InitializeParams>(request.params) {
                        Ok(params) => {
                            self.server.set_workspace(&params);
                            self.initialized = true;
                            Response::new_ok(
                                request.id,
                                serde_json::json!({ "capabilities": capabilities() }),
                            )
                        }
                        Err(err) => Response::new_err(
                            request.id,
                            ErrorCode::InvalidParams as i32,
                            format!("invalid params: {err}"),
                        ),
                    }
                } else {
                    Response::new_err(
                        request.id,
                        ErrorCode::ServerNotInitialized as i32,
                        "the server is not initialized".to_owned(),
                    )
                };
                self.server.send(response.into());
            }
            Message::Request(request) if request.method == "shutdown" => {
                self.server
                    .send(Response::new_ok(request.id, serde_json::Value::Null).into());
            }
            _ if !self.initialized => {}
            message => {
                // A protocol error here can only come from the connection's own handling of
                // `shutdown`, which is answered above.
                if let Ok(Step::Changed) = self.server.handle(message) {
                    let diagnostics = self.server.analyze();
                    self.server.publish(diagnostics);
                }
            }
        }
        self.client.receiver.try_iter().collect()
    }
}

/// Whether the client lets the server register `workspace/didChangeWatchedFiles` with
/// `client/registerCapability`. A client without it may still send the notification on its own,
/// and it is handled the same way.
fn can_register_watchers(capabilities: &lsp::ClientCapabilities) -> bool {
    capabilities
        .workspace
        .as_ref()
        .and_then(|workspace| workspace.did_change_watched_files.as_ref())
        .and_then(|watched| watched.dynamic_registration)
        .unwrap_or(false)
}

/// Errors that stop the server: protocol errors, bad initialize params, I/O errors.
pub type Error = Box<dyn std::error::Error + Send + Sync>;

enum Step {
    /// An open file, or a file on disk that a check reads, changed, so diagnostics must be
    /// republished.
    Changed,
    Unchanged,
    Exit,
}

struct Document {
    /// The absolute path the driver uses.
    path: PathBuf,
    version: i32,
}

/// Scrolling changes the requested range, but the hints depend on the checked project.
/// Keep only the last file's hints and let the check cache evict the analysis.
struct FileHints {
    analysis: Weak<Analysis>,
    file: FileId,
    hints: Vec<InlayHint>,
}

struct Folder {
    /// The path as it came from the editor.
    original: PathBuf,
    /// The absolute path the driver uses (symlinks resolved).
    path: PathBuf,
}

struct Server<Fs, M, F: Frontend> {
    /// The server's ends of the channels to the client.
    connection: Connection,
    fs: Overlay<Fs>,
    make_frontend: M,
    /// Shared by diagnostics and requests, so the requests that follow an edit reuse its check.
    checks: CheckCache<F::Program>,
    last_hints: Option<FileHints>,
    /// Folders with a `Pome.toml` are analyzed even if no file is open.
    workspace: Vec<Folder>,
    documents: HashMap<Uri, Document>,
    /// Paths that diagnostics were last published for, with the URI used. When a file's
    /// diagnostics go away, an empty array is sent. Compared by path because the same file can
    /// come with differently encoded URIs (`%` escapes).
    published: HashMap<PathBuf, Uri>,
    /// The copies of the bundled core and std (`[lsp.bundled-source]`). `None` when the server
    /// writes none.
    copies: Option<Copies>,
}

impl<Fs, M, F> Server<Fs, M, F>
where
    Fs: FileSystem,
    M: FnMut() -> F,
    F: Frontend,
{
    fn new(connection: Connection, fs: Overlay<Fs>, make_frontend: M) -> Self {
        Server {
            connection,
            fs,
            make_frontend,
            checks: CheckCache::default(),
            last_hints: None,
            workspace: Vec::new(),
            documents: HashMap::new(),
            published: HashMap::new(),
            copies: None,
        }
    }

    fn set_workspace(&mut self, params: &lsp::InitializeParams) {
        #[allow(deprecated)] // Also read rootUri for old clients that do not send workspaceFolders.
        let uris: Vec<&Uri> = match (&params.workspace_folders, &params.root_uri) {
            (Some(folders), _) if !folders.is_empty() => folders.iter().map(|f| &f.uri).collect(),
            (_, Some(root)) => vec![root],
            _ => Vec::new(),
        };
        self.workspace = uris
            .into_iter()
            .filter_map(uri_to_path)
            .map(|original| Folder {
                path: self.fs.normalize(&original),
                original,
            })
            .collect();
    }

    /// Asks the client to watch [`WATCHED_GLOBS`]. Sent once the handshake, `initialized`
    /// included, has finished in `serve`, and before the first analysis. The kind is left out, so
    /// creation, change and deletion are all reported.
    fn register_watchers(&self) {
        let options = lsp::DidChangeWatchedFilesRegistrationOptions {
            watchers: WATCHED_GLOBS
                .iter()
                .map(|glob| lsp::FileSystemWatcher {
                    glob_pattern: lsp::GlobPattern::String((*glob).to_owned()),
                    kind: None,
                })
                .collect(),
        };
        let params = lsp::RegistrationParams {
            registrations: vec![lsp::Registration {
                id: DidChangeWatchedFiles::METHOD.to_owned(),
                method: DidChangeWatchedFiles::METHOD.to_owned(),
                register_options: Some(
                    serde_json::to_value(options).expect("watcher options serialize to JSON"),
                ),
            }],
        };
        let id = RequestId::from(REGISTER_WATCHERS_ID.to_owned());
        self.send(Request::new(id, RegisterCapability::METHOD.to_owned(), params).into());
    }

    fn run(&mut self) -> Result<(), ProtocolError> {
        // Workspace projects get diagnostics before any file is opened.
        let mut dirty = true;
        loop {
            // Drain all pending messages before analyzing, so a burst of didChange is analyzed once.
            match self.drain()? {
                Step::Exit => return Ok(()),
                Step::Changed => dirty = true,
                Step::Unchanged => {}
            }
            while dirty {
                let diagnostics = self.analyze();
                // If an edit arrived during analysis, the result is stale: discard it and redo.
                match self.drain()? {
                    Step::Exit => return Ok(()),
                    Step::Changed => continue,
                    Step::Unchanged => {}
                }
                self.publish(diagnostics);
                dirty = false;
            }
            let Ok(message) = self.connection.receiver.recv() else {
                return Ok(());
            };
            match self.handle(message)? {
                Step::Exit => return Ok(()),
                Step::Changed => dirty = true,
                Step::Unchanged => {}
            }
        }
    }

    /// Handles every message already received, without waiting.
    fn drain(&mut self) -> Result<Step, ProtocolError> {
        let mut step = Step::Unchanged;
        while let Ok(message) = self.connection.receiver.try_recv() {
            match self.handle(message)? {
                Step::Exit => return Ok(Step::Exit),
                Step::Changed => step = Step::Changed,
                Step::Unchanged => {}
            }
        }
        Ok(step)
    }

    fn handle(&mut self, message: Message) -> Result<Step, ProtocolError> {
        match message {
            Message::Request(request) => self.request(request),
            Message::Notification(notification) => Ok(self.notification(notification)),
            // The only request the server sends is the watcher registration. If the client refuses
            // it, diagnostics still follow open, change, save and close, so the answer, success or
            // error, changes nothing.
            Message::Response(_) => Ok(Step::Unchanged),
        }
    }

    fn request(&mut self, request: Request) -> Result<Step, ProtocolError> {
        if self.connection.handle_shutdown(&request)? {
            return Ok(Step::Exit);
        }
        let response = match request.method.as_str() {
            Formatting::METHOD => respond(request, |params| self.format(&params)),
            HoverRequest::METHOD => respond(request, |params| self.hover(&params)),
            InlayHintRequest::METHOD => respond(request, |params| self.inlay_hints(&params)),
            SemanticTokensFullRequest::METHOD => {
                respond(request, |params| self.semantic_tokens_full(&params))
            }
            SemanticTokensRangeRequest::METHOD => {
                respond(request, |params| self.semantic_tokens_range(&params))
            }
            CodeActionRequest::METHOD => respond(request, |params| self.code_actions(&params)),
            Completion::METHOD => respond(request, |params| self.complete(&params)),
            SignatureHelpRequest::METHOD => respond(request, |params| self.signature_help(&params)),
            PrepareRenameRequest::METHOD => respond(request, |params| self.prepare_rename(&params)),
            Rename::METHOD => match serde_json::from_value(request.params) {
                Ok(params) => match self.rename(&params) {
                    Ok(edit) => Response::new_ok(request.id, edit),
                    Err(message) => {
                        Response::new_err(request.id, ErrorCode::RequestFailed as i32, message)
                    }
                },
                Err(err) => Response::new_err(
                    request.id,
                    ErrorCode::InvalidParams as i32,
                    format!("invalid params: {err}"),
                ),
            },
            DocumentHighlightRequest::METHOD => {
                respond(request, |params| self.document_highlights(&params))
            }
            WorkspaceSymbolRequest::METHOD => {
                respond(request, |params| self.workspace_symbols(&params))
            }
            FoldingRangeRequest::METHOD => respond(request, |params| self.folding_ranges(&params)),
            SelectionRangeRequest::METHOD => {
                respond(request, |params| self.selection_ranges(&params))
            }
            GotoTypeDefinition::METHOD => respond(request, |params| self.type_definition(&params)),
            GotoImplementation::METHOD => respond(request, |params| self.implementations(&params)),
            GotoDefinition::METHOD => respond(request, |params| self.definition(&params)),
            References::METHOD => respond(request, |params| self.references(&params)),
            DocumentSymbolRequest::METHOD => {
                respond(request, |params| self.document_symbols(&params))
            }
            lsp_types::request::DocumentLinkRequest::METHOD => {
                respond(request, |params| self.document_links(&params))
            }
            _ => Response::new_err(
                request.id,
                ErrorCode::MethodNotFound as i32,
                format!("unsupported request `{}`", request.method),
            ),
        };
        self.send(response.into());
        Ok(Step::Unchanged)
    }

    /// Same as `emela fmt`. Uses the unsaved contents if the file is open, otherwise the file on
    /// disk. Returns an empty array if already formatted, or one edit replacing the whole text.
    /// Returns `null` if the file cannot be formatted (e.g. syntax errors) rather than an error
    /// response, since the diagnostics are already published. Width and indentation use the
    /// defaults, ignoring `options`.
    fn format(&self, params: &lsp::DocumentFormattingParams) -> Option<Vec<lsp::TextEdit>> {
        let uri = &params.text_document.uri;
        let path = match self.documents.get(uri) {
            Some(document) => document.path.clone(),
            None => self.fs.normalize(&uri_to_path(uri)?),
        };
        let text = self.fs.read_to_string(&path).ok()?;
        let formatted = emela_driver::format_source(&path, &text).ok()?;
        Some(match formatted {
            None => Vec::new(),
            Some(formatted) => vec![lsp::TextEdit {
                range: convert::whole_range(&text),
                new_text: formatted,
            }],
        })
    }

    /// The type (and E) of the name or expression under the cursor. Rechecks the project
    /// containing the file on the spot. `null` for frontends without types, files that cannot be
    /// checked, and positions with nothing there.
    fn hover(&mut self, params: &lsp::HoverParams) -> Option<lsp::Hover> {
        let at = self.check_at_or_copy(&params.text_document_position_params)?;
        let index = at.analysis.sources[at.file].line_index();
        let info = F::hover(&at.program, &at.analysis, at.file, at.offset)?;
        Some(lsp::Hover {
            contents: lsp::HoverContents::Markup(lsp::MarkupContent {
                kind: lsp::MarkupKind::Markdown,
                value: info.contents,
            }),
            range: Some(convert::range(index, info.range)),
        })
    }

    /// Shows the types, E and R left unwritten (spec 9.3). `null` for files that cannot be
    /// checked.
    fn inlay_hints(&mut self, params: &lsp::InlayHintParams) -> Option<Vec<lsp::InlayHint>> {
        let (analysis, program, file) = self.check_file(&params.text_document.uri)?;
        let index = analysis.sources[file].line_index();
        let start = convert::offset(index, params.range.start)?;
        // If the range ends past the file (beyond the last line), clamp to the end of the file.
        let end = convert::offset(index, params.range.end)
            .unwrap_or(index.len())
            .max(start);
        let range = line_index::TextRange::new(start, end);
        let key = Rc::downgrade(&analysis);
        let saved = match &mut self.last_hints {
            Some(saved) if saved.file == file && saved.analysis.ptr_eq(&key) => saved,
            slot => slot.insert(FileHints {
                analysis: key,
                file,
                hints: F::inlay_hints(
                    &program,
                    &analysis,
                    file,
                    line_index::TextRange::up_to(index.len()),
                ),
            }),
        };
        Some(
            saved
                .hints
                .iter()
                .filter(|hint| range.contains_inclusive(hint.offset))
                .map(|hint| convert::inlay_hint(index, hint))
                .collect(),
        )
    }

    /// Marks capability values (spec 8.2) for the whole file. `null` for files that cannot be
    /// checked.
    fn semantic_tokens_full(
        &mut self,
        params: &lsp::SemanticTokensParams,
    ) -> Option<lsp::SemanticTokensResult> {
        self.semantic_tokens(&params.text_document.uri, None)
            .map(lsp::SemanticTokensResult::Tokens)
    }

    fn semantic_tokens_range(
        &mut self,
        params: &lsp::SemanticTokensRangeParams,
    ) -> Option<lsp::SemanticTokensRangeResult> {
        self.semantic_tokens(&params.text_document.uri, Some(params.range))
            .map(lsp::SemanticTokensRangeResult::Tokens)
    }

    fn semantic_tokens(
        &mut self,
        uri: &Uri,
        range: Option<lsp::Range>,
    ) -> Option<lsp::SemanticTokens> {
        let (analysis, program, file) = self.check_file(uri)?;
        let index = analysis.sources[file].line_index();
        let range = match range {
            None => line_index::TextRange::up_to(index.len()),
            Some(range) => {
                let start = convert::offset(index, range.start)?;
                let end = convert::offset(index, range.end)
                    .unwrap_or(index.len())
                    .max(start);
                line_index::TextRange::new(start, end)
            }
        };
        let tokens = F::semantic_tokens(&program, &analysis, file, range);
        Some(convert::semantic_tokens(index, &tokens))
    }

    /// Refactorings and diagnostic-linked quick fixes, and the automatic ones of the whole document
    /// when `context.only` asks for them. `null` for files that cannot be checked.
    fn code_actions(
        &mut self,
        params: &lsp::CodeActionParams,
    ) -> Option<Vec<lsp::CodeActionOrCommand>> {
        let uri = &params.text_document.uri;
        let (analysis, program, file) = self.check_file(uri)?;
        let index = analysis.sources[file].line_index();
        let only = params.context.only.as_deref();
        // Whatever the range is, so its position is not looked at.
        let fix_all = only
            .is_some_and(|only| only.iter().any(|kind| includes(kind, &convert::FIX_ALL)))
            .then(|| F::fix_all(&program, &analysis, file))
            .flatten();
        let range = convert::offset(index, params.range.start)
            .zip(convert::offset(index, params.range.end))
            .map(|(start, end)| line_index::TextRange::new(start, end.max(start)));
        if range.is_none() && fix_all.is_none() {
            return None;
        }
        let mut actions = range.map_or_else(Vec::new, |range| {
            F::code_actions(&program, &analysis, file, range)
        });
        actions.retain(|action| {
            let kind = convert::code_action_kind(action.kind);
            only.is_none_or(|only| {
                only.iter()
                    .any(|asked| asked.as_str().is_empty() || includes(asked, &kind))
            })
        });
        // The quick fix of W3003 is the refactoring of the same fn, tied to the diagnostic. The
        // refactoring is left out only when the response has that quick fix.
        let quickfixes: Vec<_> = actions
            .iter()
            .filter(|action| action.kind == CodeActionKind::QuickFix)
            .map(|action| action.edits.clone())
            .collect();
        actions.retain(|action| {
            action.kind != CodeActionKind::RefactorRewrite || !quickfixes.contains(&action.edits)
        });
        let actions = actions
            .into_iter()
            .chain(fix_all)
            .map(|action| {
                let diagnostics = action
                    .diagnostics
                    .iter()
                    .map(|d| {
                        convert::diagnostic(
                            d,
                            &analysis.sources,
                            analysis.sources[file].path(),
                            &|p| self.uri_of(p),
                        )
                        .1
                    })
                    .collect::<Vec<_>>();
                let edits = action
                    .edits
                    .iter()
                    .map(|(range, text)| lsp::TextEdit {
                        range: convert::range(index, *range),
                        new_text: text.clone(),
                    })
                    .collect();
                lsp::CodeActionOrCommand::CodeAction(lsp::CodeAction {
                    title: action.title,
                    kind: Some(convert::code_action_kind(action.kind)),
                    diagnostics: (!diagnostics.is_empty()).then_some(diagnostics),
                    edit: Some(lsp::WorkspaceEdit {
                        changes: Some(HashMap::from([(uri.clone(), edits)])),
                        ..lsp::WorkspaceEdit::default()
                    }),
                    ..lsp::CodeAction::default()
                })
            })
            .collect();
        Some(actions)
    }

    /// Rechecks on the spot, like hover. Filtering by the partially typed name is left to the
    /// editor. `null` for files that cannot be checked. Nothing when the client asks because of a
    /// `{` that opens a block.
    fn complete(&mut self, params: &lsp::CompletionParams) -> Option<lsp::CompletionResponse> {
        let at = self.check_at(&params.text_document_position)?;
        let by_brace = params.context.as_ref().is_some_and(|context| {
            context.trigger_kind == lsp::CompletionTriggerKind::TRIGGER_CHARACTER
                && context.trigger_character.as_deref() == Some("{")
        });
        if by_brace && !emela_driver::brace_opens_names(&at.analysis, at.file, at.offset) {
            return Some(lsp::CompletionResponse::Array(Vec::new()));
        }
        let items = F::complete(&at.program, &at.analysis, at.file, at.offset)
            .iter()
            .enumerate()
            .map(|(i, item)| convert::completion_item(i, item))
            .collect();
        Some(lsp::CompletionResponse::Array(items))
    }

    /// The signature of the call whose parentheses contain the cursor. `null` outside a call or
    /// when the callee's type is unknown.
    fn signature_help(&mut self, params: &lsp::SignatureHelpParams) -> Option<lsp::SignatureHelp> {
        let at = self.check_at(&params.text_document_position_params)?;
        let info = F::signature_help(&at.program, &at.analysis, at.file, at.offset)?;
        Some(convert::signature_help(&info))
    }

    /// The range of the name if it can be renamed, otherwise `null`.
    fn prepare_rename(
        &mut self,
        params: &lsp::TextDocumentPositionParams,
    ) -> Option<lsp::PrepareRenameResponse> {
        let at = self.check_at(params)?;
        let range = F::prepare_rename(&at.program, &at.analysis, at.file, at.offset)?;
        let index = at.analysis.sources[at.file].line_index();
        Some(lsp::PrepareRenameResponse::Range(convert::range(
            index, range,
        )))
    }

    /// Names that cannot be renamed, and new names of the wrong lexical class, are error
    /// responses.
    fn rename(&mut self, params: &lsp::RenameParams) -> Result<lsp::WorkspaceEdit, String> {
        let not_renamable = || emela_driver::RenameError::NotRenamable.to_string();
        let at = self
            .check_at(&params.text_document_position)
            .ok_or_else(not_renamable)?;
        let edits = F::rename(
            &at.program,
            &at.analysis,
            at.file,
            at.offset,
            &params.new_name,
        )
        .map_err(|err| err.to_string())?;
        let mut changes: HashMap<Uri, Vec<lsp::TextEdit>> = HashMap::new();
        for (target, new_text) in edits {
            let Some(location) = self.location(&at.analysis, target) else {
                continue;
            };
            changes
                .entry(location.uri)
                .or_default()
                .push(lsp::TextEdit {
                    range: location.range,
                    new_text,
                });
        }
        Ok(lsp::WorkspaceEdit {
            changes: Some(changes),
            ..lsp::WorkspaceEdit::default()
        })
    }

    /// Rechecks on the spot, like hover. `null` for definitions without source, for positions
    /// without a name, and for definitions in the bundled core and std when their copies cannot
    /// be written.
    fn definition(
        &mut self,
        params: &lsp::GotoDefinitionParams,
    ) -> Option<lsp::GotoDefinitionResponse> {
        let at = self.check_at_or_copy(&params.text_document_position_params)?;
        let target = F::definition(&at.program, &at.analysis, at.file, at.offset)?;
        let location = self.location(&at.analysis, target)?;
        Some(lsp::GotoDefinitionResponse::Scalar(location))
    }

    /// Only within the checked project (for a single file, the files reachable from the entry).
    /// `null` for positions without a name.
    fn references(&mut self, params: &lsp::ReferenceParams) -> Option<Vec<lsp::Location>> {
        let at = self.check_at(&params.text_document_position)?;
        let declaration = params.context.include_declaration;
        let targets = F::references(&at.program, &at.analysis, at.file, at.offset, declaration);
        if targets.is_empty() {
            return None;
        }
        Some(
            targets
                .into_iter()
                .filter_map(|target| self.location(&at.analysis, target))
                .collect(),
        )
    }

    /// Built from the syntax tree alone, without checking. Uses the unsaved contents if the file
    /// is open.
    fn document_symbols(
        &self,
        params: &lsp::DocumentSymbolParams,
    ) -> Option<lsp::DocumentSymbolResponse> {
        let uri = &params.text_document.uri;
        let path = self.path_of(uri)?;
        let text = self.fs.read_to_string(&path).ok()?;
        let index = line_index::LineIndex::new(&text);
        let symbols = emela_driver::document_symbols(&path, &text)
            .iter()
            .map(|symbol| convert::document_symbol(&index, symbol))
            .collect();
        Some(lsp::DocumentSymbolResponse::Nested(symbols))
    }

    /// The host files that `@external` names, built from the syntax tree alone like document
    /// symbols. Uses the unsaved contents if the file is open.
    fn document_links(&self, params: &lsp::DocumentLinkParams) -> Option<Vec<lsp::DocumentLink>> {
        let uri = &params.text_document.uri;
        let path = self.path_of(uri)?;
        let text = self.fs.read_to_string(&path).ok()?;
        let index = line_index::LineIndex::new(&text);
        let links = emela_driver::document_links(&self.fs, &path, &text)
            .into_iter()
            .filter_map(|link| {
                Some(lsp::DocumentLink {
                    range: convert::range(&index, link.range),
                    // Spelled as the editor knows the file, as for diagnostics.
                    target: Some(self.uri_of(&link.target)?),
                    tooltip: None,
                    data: None,
                })
            })
            .collect();
        Some(links)
    }

    /// [`Server::check_at`], or for a position in an opened copy of a bundled module, any check
    /// and the bundled module's file in it (`[lsp.bundled-source]`). Only definition,
    /// typeDefinition and hover answer in a copy.
    fn check_at_or_copy(
        &mut self,
        position: &lsp::TextDocumentPositionParams,
    ) -> Option<CheckedAt<F::Program>> {
        let Some(rel) = self.copy_of(&position.text_document.uri) else {
            return self.check_at(position);
        };
        let dir = self.copies.as_ref()?.dir()?;
        // Every check reads the bundled modules, so a check of nothing gives them. Its root is
        // the directory of copies, read shallowly as a single file's directory is; the contents
        // of the copies are not read, nor is an `.emel` directly in it, since there is no entry.
        let input = Input {
            root: dir.clone(),
            entry: None,
            library_only: false,
            base: dir,
            single_file: true,
            dependencies: Default::default(),
            tests: None,
            experimental: Vec::new(),
        };
        let Checked { analysis, program } = self.check(&input, None);
        let program = program?;
        let file = analysis.bundled_file(&rel)?;
        let offset = convert::offset(analysis.sources[file].line_index(), position.position)?;
        Some(CheckedAt {
            analysis,
            program,
            file,
            offset,
        })
    }

    /// The path of the copy relative to the directory of copies, if the document is under the
    /// directory of the running version.
    fn copy_of(&self, uri: &Uri) -> Option<PathBuf> {
        match self.place(&uri_to_path(uri)?) {
            Place::Copy(rel) => Some(rel),
            Place::Other | Place::Outside => None,
        }
    }

    fn place(&self, path: &Path) -> Place {
        match &self.copies {
            Some(copies) => copies.place(path, |p| self.fs.normalize(p)),
            None => Place::Outside,
        }
    }

    /// Checks the project containing the file (or just the file if it is standalone).
    fn check_at(
        &mut self,
        position: &lsp::TextDocumentPositionParams,
    ) -> Option<CheckedAt<F::Program>> {
        let (analysis, program, file) = self.check_file(&position.text_document.uri)?;
        let offset = convert::offset(analysis.sources[file].line_index(), position.position)?;
        Some(CheckedAt {
            analysis,
            program,
            file,
            offset,
        })
    }

    /// Checks the project containing the file (or just the file if it is standalone).
    ///
    /// The check is reused only while every file it read is unchanged ([`CheckCache`]), so an
    /// answer is never computed from contents older than the request (`[lsp.project]`).
    fn check_file(&mut self, uri: &Uri) -> Option<(Rc<Analysis>, Rc<F::Program>, FileId)> {
        let path = self.path_of(uri)?;
        let input = match Input::resolve(&self.fs, &path).ok()? {
            input if !input.single_file => Input::resolve(&self.fs, &input.base).ok()?,
            input => input,
        };
        let (input, problem) = with_dependencies(&self.fs, input);
        let Checked { analysis, program } = self.check(&input, problem.as_ref());
        let program = program?;
        let file = analysis.sources.file_id(&path)?;
        Some((analysis, program, file))
    }

    /// The check of `emela lint` (`[lsp.project]`). `problem` is an error found before it, with
    /// which there are no lints.
    fn check(&mut self, input: &Input, problem: Option<&Diagnostic>) -> Checked<F::Program> {
        let make_frontend = &mut self.make_frontend;
        let lints = !problem.is_some_and(Diagnostic::is_error);
        self.checks.get_or_check(&self.fs, input, lints, |fs| {
            let mut frontend = make_frontend();
            if lints {
                emela_driver::lint_with_all_std(fs, input, &mut frontend)
            } else {
                emela_driver::check_with_all_std(fs, input, &mut frontend)
            }
        })
    }

    /// The absolute path the driver uses. `None` under the directory of copies of the bundled
    /// core and std, whose documents are not checked (`[lsp.bundled-source]`).
    fn path_of(&self, uri: &Uri) -> Option<PathBuf> {
        match self.documents.get(uri) {
            Some(document) => Some(document.path.clone()),
            None => {
                let path = uri_to_path(uri)?;
                if self.place(&path) != Place::Outside {
                    return None;
                }
                Some(self.fs.normalize(&path))
            }
        }
    }

    /// A target in a bundled module is in its copy, which is written here the first time it is
    /// needed (`[lsp.bundled-source]`). `None` if the copies cannot be written.
    fn location(&self, analysis: &Analysis, target: NavTarget) -> Option<lsp::Location> {
        let source = &analysis.sources[target.file];
        let uri = match analysis.bundled_path(target.file) {
            Some(rel) => {
                let dir = self.copies.as_ref()?.ensure(&analysis.bundled_sources())?;
                path_to_uri(&dir.join(rel))?
            }
            None => self.uri_of(source.path())?,
        };
        Some(lsp::Location {
            uri,
            range: convert::range(source.line_index(), target.range),
        })
    }

    fn notification(&mut self, notification: Notification) -> Step {
        match notification.method.as_str() {
            "exit" => Step::Exit,
            DidOpenTextDocument::METHOD => {
                let Some(params) = parse::<DidOpenTextDocument>(notification) else {
                    return Step::Unchanged;
                };
                let document = params.text_document;
                self.open(document.uri, document.version, document.text)
            }
            DidChangeTextDocument::METHOD => {
                let Some(params) = parse::<DidChangeTextDocument>(notification) else {
                    return Step::Unchanged;
                };
                // Full sync, so the last change is the whole new text.
                let Some(change) = params.content_changes.into_iter().last() else {
                    return Step::Unchanged;
                };
                let document = params.text_document;
                self.open(document.uri, document.version, change.text)
            }
            DidSaveTextDocument::METHOD => {
                let Some(params) = parse::<DidSaveTextDocument>(notification) else {
                    return Step::Unchanged;
                };
                let uri = params.text_document.uri;
                match (params.text, self.documents.get(&uri)) {
                    (Some(text), Some(document)) => {
                        let version = document.version;
                        self.open(uri, version, text)
                    }
                    // Open contents are already overlaid, but other files on disk may have
                    // changed, so reanalyze.
                    _ => Step::Changed,
                }
            }
            DidCloseTextDocument::METHOD => {
                let Some(params) = parse::<DidCloseTextDocument>(notification) else {
                    return Step::Unchanged;
                };
                match self.documents.remove(&params.text_document.uri) {
                    Some(document) => {
                        self.fs.remove(&document.path);
                        Step::Changed
                    }
                    None => Step::Unchanged,
                }
            }
            DidChangeWatchedFiles::METHOD => {
                let Some(params) = parse::<DidChangeWatchedFiles>(notification) else {
                    return Step::Unchanged;
                };
                if params.changes.iter().any(|event| self.affects_check(event)) {
                    Step::Changed
                } else {
                    Step::Unchanged
                }
            }
            _ => Step::Unchanged,
        }
    }

    /// Whether a change on disk can change diagnostics. Every analysis checks all workspace
    /// projects and the projects and single files of all open documents from scratch, so a
    /// relevant change just makes the next analysis run. Narrowing it to the project the file
    /// belongs to would save nothing, and `publish` needs the whole result to clear old files.
    ///
    /// - An open document is read from its buffer, not the disk, so a change to it on disk does
    ///   not matter until it is closed (closing re-reads the disk).
    /// - A check reads only sources, `Pome.toml` and `Pome.lock`. Other files are ignored, since
    ///   a client may watch more than the server registered.
    /// - Any deletion counts: deleting a directory can be reported as one event for the
    ///   directory, without events for the sources in it.
    fn affects_check(&self, event: &lsp::FileEvent) -> bool {
        let Some(path) = uri_to_path(&event.uri) else {
            return false;
        };
        let read_by_check = path
            .extension()
            .is_some_and(|ext| ext == "emel" || ext == "emelx")
            || path
                .file_name()
                .is_some_and(|name| name == PROJECT_FILE || name == LOCK_FILE);
        if !read_by_check && event.typ != lsp::FileChangeType::DELETED {
            return false;
        }
        let path = self.fs.normalize(&path);
        !self
            .documents
            .values()
            .any(|document| document.path == path)
    }

    /// URIs other than `file:` are ignored, and so are documents under the directory of copies
    /// of the bundled core and std: their contents are not read and they are not checked
    /// (`[lsp.bundled-source]`).
    fn open(&mut self, uri: Uri, version: i32, text: String) -> Step {
        let Some(path) = uri_to_path(&uri) else {
            return Step::Unchanged;
        };
        if self.place(&path) != Place::Outside {
            return Step::Unchanged;
        }
        let path = match self.documents.get(&uri) {
            Some(document) => document.path.clone(),
            None => self.fs.normalize(&path),
        };
        self.fs.set(path.clone(), text);
        self.documents.insert(uri, Document { path, version });
        Step::Changed
    }

    /// Checks the projects of all open files and all workspace projects. Returns diagnostics
    /// per file path.
    fn analyze(&mut self) -> BTreeMap<PathBuf, Vec<lsp::Diagnostic>> {
        let mut result: BTreeMap<PathBuf, Vec<lsp::Diagnostic>> = BTreeMap::new();
        let mut inputs: Vec<Input> = Vec::new();
        for folder in &self.workspace {
            // A folder without `Pome.toml` is handled per open file, as standalone files.
            if let Ok(input) = Input::resolve(&self.fs, &folder.path) {
                inputs.push(input);
            }
        }
        let mut paths: Vec<&PathBuf> = self.documents.values().map(|d| &d.path).collect();
        paths.sort();
        for path in paths {
            let input = match Input::resolve(&self.fs, path) {
                // Check a project from its directory, like `emela check <project>`.
                Ok(input) if !input.single_file => Input::resolve(&self.fs, &input.base),
                other => other,
            };
            match input {
                Ok(input) => {
                    if !inputs.contains(&input) {
                        inputs.push(input);
                    }
                }
                Err(diagnostic) => {
                    // E.g. outside the source root. Attach to the start of the open file.
                    let lsp = self.convert(&diagnostic, &Default::default(), path).1;
                    result.entry(path.clone()).or_default().push(lsp);
                }
            }
        }

        for input in inputs {
            let (input, problem) = with_dependencies(&self.fs, input);
            let input = &input;
            let analysis = self.check(input, problem.as_ref()).analysis;
            // Diagnostics without a location attach to the entry, or to `Pome.toml` if none.
            let anchor = input
                .entry
                .clone()
                .unwrap_or_else(|| input.base.join(PROJECT_FILE));
            for diagnostic in analysis.diagnostics.iter().chain(&problem) {
                let (path, lsp) = self.convert(diagnostic, &analysis.sources, &anchor);
                // Nothing is published for the files of core and std.
                if self.place(&path) != Place::Outside {
                    continue;
                }
                // Several standalone files open in the same directory would duplicate the
                // diagnostic.
                let entry = result.entry(path).or_default();
                if !entry.contains(&lsp) {
                    entry.push(lsp);
                }
            }
        }
        result
    }

    fn convert(
        &self,
        diagnostic: &Diagnostic,
        sources: &emela_driver::SourceDb,
        anchor: &Path,
    ) -> (PathBuf, lsp::Diagnostic) {
        convert::diagnostic(diagnostic, sources, anchor, &|path| self.uri_of(path))
    }

    /// Uses the editor's URI for open files. Otherwise, a path under a workspace folder is joined
    /// onto the folder path as the editor sent it: sending a symlink-resolved path would make the
    /// editor treat it as a different file.
    fn uri_of(&self, path: &Path) -> Option<Uri> {
        if let Some((uri, _)) = self.documents.iter().find(|(_, d)| d.path == path) {
            return Some(uri.clone());
        }
        let original = self.workspace.iter().find_map(|folder| {
            let rest = path.strip_prefix(&folder.path).ok()?;
            Some(folder.original.join(rest))
        });
        path_to_uri(original.as_deref().unwrap_or(path))
    }

    fn publish(&mut self, diagnostics: BTreeMap<PathBuf, Vec<lsp::Diagnostic>>) {
        let mut published = HashMap::new();
        for path in diagnostics.keys() {
            if let Some(uri) = self.uri_of(path) {
                published.insert(path.clone(), uri);
            }
        }
        // Send an empty array to clear files that had diagnostics before but have none now, and
        // the old URI of files whose URI spelling changed. Clearing goes first so that new
        // diagnostics survive even if the editor treats both spellings as the same file.
        let mut cleared: Vec<Uri> = self
            .published
            .iter()
            .filter(|(path, uri)| published.get(*path) != Some(*uri))
            .map(|(_, uri)| uri.clone())
            .collect();
        cleared.sort();
        for uri in cleared {
            self.publish_one(uri, Vec::new());
        }
        for (path, diagnostics) in diagnostics {
            if let Some(uri) = published.get(&path) {
                self.publish_one(uri.clone(), diagnostics);
            }
        }
        self.published = published;
    }

    fn publish_one(&self, uri: Uri, diagnostics: Vec<lsp::Diagnostic>) {
        let version = self.documents.get(&uri).map(|d| d.version);
        let params = lsp::PublishDiagnosticsParams {
            uri,
            diagnostics,
            version,
        };
        self.send(Notification::new(PublishDiagnostics::METHOD.to_owned(), params).into());
    }

    fn send(&self, message: Message) {
        // If the peer is gone, the next recv ends the loop.
        let _ = self.connection.sender.send(message);
    }
}

struct CheckedAt<P> {
    analysis: Rc<Analysis>,
    program: Rc<P>,
    file: FileId,
    offset: line_index::TextSize,
}

/// Whether `kind` is `asked` or a kind under it (`source.fixAll.emela` is under `source`).
fn includes(asked: &lsp::CodeActionKind, kind: &lsp::CodeActionKind) -> bool {
    kind.as_str()
        .strip_prefix(asked.as_str())
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// Reads the request's params and builds the response; InvalidParams if they cannot be read.
fn respond<P, R>(request: Request, f: impl FnOnce(P) -> R) -> Response
where
    P: serde::de::DeserializeOwned,
    R: serde::Serialize,
{
    match serde_json::from_value(request.params) {
        Ok(params) => Response::new_ok(request.id, f(params)),
        Err(err) => Response::new_err(
            request.id,
            ErrorCode::InvalidParams as i32,
            format!("invalid params: {err}"),
        ),
    }
}

fn parse<N: lsp::notification::Notification>(notification: Notification) -> Option<N::Params> {
    notification.extract(N::METHOD).ok()
}

/// Adds the project's dependencies from the cache. The language server does not go to the
/// network (spec 4.7): a dependency missing from the cache, or a missing lock, is a diagnostic on
/// `Pome.toml`, and the project is checked without dependencies. The test root and
/// `[dev-dependencies]` are read too, like `emela check`.
fn with_dependencies(fs: &dyn FileSystem, input: Input) -> (Input, Option<Diagnostic>) {
    if input.single_file {
        return (input, None);
    }
    let mut input = input.with_tests(fs);
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    let result = emela_pome::fetch::config::Config::from_env(|k| std::env::var(k).ok(), home)
        .map_err(PomeError::Usage)
        .and_then(|mut config| {
            config.sources.clear();
            let fetcher = emela_pome::fetch::Fetcher::new(config, Offline);
            emela_driver::project_dependencies(fs, &input.base, &fetcher, true)
        });
    match result {
        Ok(dependencies) => {
            input.dependencies = dependencies;
            (input, None)
        }
        Err(e) => {
            let diagnostic = emela_driver::dependency_diagnostic(&e).unwrap_or_else(|| {
                let unusable = Diagnostic::error(format!("the dependencies cannot be used: {e}"))
                    .with_code(emela_driver::code::DEPENDENCIES_NOT_READY)
                    .at(emela_driver::Location::Path(input.base.join(PROJECT_FILE)));
                match e {
                    PomeError::Lock(_) | PomeError::Fetch(_) => {
                        unusable.with_note("run `emela pome install` to get them")
                    }
                    // It stops at the others too, such as a mistake in `Pome.toml`.
                    _ => unusable,
                }
            });
            (input, Some(diagnostic))
        }
    }
}

/// The transport of the language server's fetcher, which reads dependencies only from the cache
/// (spec 4.7): with the sources cleared, nothing is fetched, and a GET would be a bug.
struct Offline;

impl emela_pome::fetch::transport::Transport for Offline {
    fn get(&self, url: &str) -> Result<emela_pome::fetch::transport::Response, String> {
        Err(format!(
            "the language server does not go to the network ({url})"
        ))
    }
}
