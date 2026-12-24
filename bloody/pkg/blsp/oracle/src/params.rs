//! What `serde_json::from_value` makes of a method's params, read the way `lsp-server` reads them:
//! the whole message goes through `serde_json::from_str::<lsp_server::Message>`, then the params
//! through `serde_json::from_value` into the `lsp-types` params of the method.
use lsp_server::Message;
use lsp_types::*;
use std::io::BufRead;

fn read<P: serde::de::DeserializeOwned>(params: serde_json::Value) -> String {
    match serde_json::from_value::<P>(params) {
        Ok(_) => "ok".to_string(),
        Err(e) => format!("err\t{e}"),
    }
}

/// `ok`, `err<TAB>message`, or `bad message` when the message does not read.
pub fn check(method: &str, params: &str) -> String {
    let text = format!(r#"{{"jsonrpc":"2.0","id":1,"method":{},"params":{params}}}"#, serde_json::to_string(method).unwrap());
    let params = match serde_json::from_str::<Message>(&text) {
        Ok(Message::Request(r)) => r.params,
        _ => return "bad message".to_string(),
    };
    match method {
        "initialize" => read::<InitializeParams>(params),
        "textDocument/completion" => read::<CompletionParams>(params),
        "textDocument/hover" => read::<HoverParams>(params),
        "textDocument/signatureHelp" => read::<SignatureHelpParams>(params),
        "textDocument/declaration" | "textDocument/definition" | "textDocument/typeDefinition"
        | "textDocument/implementation" => read::<GotoDefinitionParams>(params),
        "textDocument/references" => read::<ReferenceParams>(params),
        "textDocument/documentHighlight" => read::<DocumentHighlightParams>(params),
        "textDocument/documentSymbol" => read::<DocumentSymbolParams>(params),
        "workspace/symbol" => read::<WorkspaceSymbolParams>(params),
        "textDocument/codeAction" => read::<CodeActionParams>(params),
        "textDocument/documentLink" => read::<DocumentLinkParams>(params),
        "textDocument/formatting" => read::<DocumentFormattingParams>(params),
        "textDocument/rangeFormatting" => read::<DocumentRangeFormattingParams>(params),
        "textDocument/rename" => read::<RenameParams>(params),
        "textDocument/prepareRename" => read::<TextDocumentPositionParams>(params),
        "textDocument/foldingRange" => read::<FoldingRangeParams>(params),
        "textDocument/selectionRange" => read::<SelectionRangeParams>(params),
        "textDocument/semanticTokens/full" => read::<SemanticTokensParams>(params),
        "textDocument/semanticTokens/range" => read::<SemanticTokensRangeParams>(params),
        "textDocument/inlayHint" => read::<InlayHintParams>(params),
        "$/cancelRequest" => read::<CancelParams>(params),
        "$/setTrace" => read::<SetTraceParams>(params),
        "textDocument/didOpen" => read::<DidOpenTextDocumentParams>(params),
        "textDocument/didChange" => read::<DidChangeTextDocumentParams>(params),
        "textDocument/didSave" => read::<DidSaveTextDocumentParams>(params),
        "textDocument/didClose" => read::<DidCloseTextDocumentParams>(params),
        "textDocument/willSave" => read::<WillSaveTextDocumentParams>(params),
        "workspace/didChangeWatchedFiles" => read::<DidChangeWatchedFilesParams>(params),
        "workspace/didChangeConfiguration" => read::<DidChangeConfigurationParams>(params),
        "window/workDoneProgress/cancel" => read::<WorkDoneProgressCancelParams>(params),
        _ => panic!("no params type for {method}"),
    }
}

/// Reads `method<TAB>params` lines and prints `check` for each.
pub fn stdin() {
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        let (method, params) = line.split_once('\t').unwrap();
        println!("{}", check(method, params));
    }
}

/// The ranges of characters that `str`'s `Debug` writes as `\u{...}`, as `first-last` in hex.
pub fn escapes() {
    let mut start: Option<u32> = None;
    let mut out = Vec::new();
    for n in 0..=0x10FFFFu32 {
        let escaped = match char::from_u32(n) {
            Some(c) => {
                let alone = format!("{:?}", c.to_string());
                let inside = format!("{:?}", format!("a{c}"));
                assert_eq!(alone.starts_with("\"\\u{"), inside.starts_with("\"a\\u{"), "{n:x}");
                alone.starts_with("\"\\u{")
            }
            None => false,
        };
        match (escaped, start) {
            (true, None) => start = Some(n),
            (false, Some(s)) => {
                out.push(format!("{s:x}-{:x}", n - 1));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        out.push(format!("{s:x}-10ffff"));
    }
    println!("{}", out.join(" "));
}

/// Reads bodies, one JSON string per line, as `lsp-server` reads a message and prints `ok` or
/// the error its reader stops with.
pub fn bodies() {
    for line in std::io::stdin().lock().lines() {
        let text: String = serde_json::from_str(&line.unwrap()).unwrap();
        match serde_json::from_str::<Message>(&text) {
            Ok(_) => println!("ok"),
            Err(e) => println!("{}", serde_json::to_string(&format!("malformed LSP payload `{e:?}`: {text:?}")).unwrap()),
        }
    }
}
