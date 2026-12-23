use super::*;
use std::collections::HashMap;
pub fn run() {
    out("workspace_edit_empty", &WorkspaceEdit::default());
    out("workspace_edit_empty_changes", &WorkspaceEdit { changes: Some(HashMap::new()), ..Default::default() });
    out("workspace_edit_changes", &WorkspaceEdit { changes: Some(HashMap::from([(uri("file:///a.txt"), vec![TextEdit { range: rng(0, 0, 0, 3), new_text: "abc".into() }])])), ..Default::default() });
    out("workspace_edit_document_changes", &WorkspaceEdit {
        document_changes: Some(DocumentChanges::Edits(vec![TextDocumentEdit {
            text_document: OptionalVersionedTextDocumentIdentifier { uri: uri("file:///a.txt"), version: Some(3) },
            edits: vec![OneOf::Left(TextEdit { range: rng(0, 0, 0, 1), new_text: "x".into() })],
        }])),
        change_annotations: Some(HashMap::from([("a1".to_string(), ChangeAnnotation { label: "rename".into(), needs_confirmation: Some(true), description: None })])),
        ..Default::default()
    });
    out("workspace_edit_operations", &WorkspaceEdit {
        document_changes: Some(DocumentChanges::Operations(vec![
            DocumentChangeOperation::Op(ResourceOp::Create(CreateFile { uri: uri("file:///new.txt"), options: Some(CreateFileOptions { overwrite: Some(false), ignore_if_exists: Some(true) }), annotation_id: None })),
            DocumentChangeOperation::Op(ResourceOp::Rename(RenameFile { old_uri: uri("file:///a.txt"), new_uri: uri("file:///b.txt"), options: None, annotation_id: Some("a1".into()) })),
            DocumentChangeOperation::Op(ResourceOp::Delete(DeleteFile { uri: uri("file:///c.txt"), options: Some(DeleteFileOptions { recursive: Some(true), ignore_if_not_exists: None, annotation_id: None }) })),
            DocumentChangeOperation::Edit(TextDocumentEdit { text_document: OptionalVersionedTextDocumentIdentifier { uri: uri("file:///b.txt"), version: None }, edits: vec![OneOf::Left(TextEdit { range: rng(0, 0, 0, 0), new_text: "y".into() })] }),
        ])),
        ..Default::default()
    });
}
