use lsp_server::{ErrorCode, Message, Notification, Request, RequestId, Response, ResponseError};
fn write(name: &str, m: &Message) {
    let mut buf = Vec::new();
    m.write(&mut buf).unwrap();
    let text = String::from_utf8(buf).unwrap();
    // The frame header and body, with \r\n made visible for the table.
    println!("{name}\t{}", text.replace("\r\n", "<CRLF>"));
}
fn read(name: &str, input: &str) {
    let mut cur = std::io::Cursor::new(input.as_bytes().to_vec());
    let mut outs = Vec::new();
    loop {
        match Message::read(&mut cur) {
            Ok(Some(m)) => {
                let mut buf = Vec::new();
                m.write(&mut buf).unwrap();
                let t = String::from_utf8(buf).unwrap();
                outs.push(t[t.find("\r\n\r\n").unwrap() + 4..].to_string());
            }
            Ok(None) => { outs.push("END".into()); break; }
            Err(_) => { outs.push("ERR".into()); break; }
        }
    }
    println!("{name}\t{}", outs.join(" | "));
}
pub fn run() {
    write("msg_request", &Request::new(RequestId::from(1), "textDocument/hover".into(), serde_json::json!({"textDocument": {"uri": "file:///m.txt"}, "position": {"line": 0, "character": 1}})).into());
    write("msg_request_str_id", &Request::new(RequestId::from("demo/watchFiles".to_string()), "client/registerCapability".into(), serde_json::json!({"registrations": []})).into());
    write("msg_request_no_params", &Request::new(RequestId::from(2), "shutdown".into(), serde_json::Value::Null).into());
    write("msg_notification", &Notification::new("textDocument/publishDiagnostics".into(), serde_json::json!({"uri": "file:///m.txt", "diagnostics": []})).into());
    write("msg_notification_no_params", &Notification::new("exit".into(), serde_json::Value::Null).into());
    write("msg_response_null", &Response::new_ok(RequestId::from(3), serde_json::Value::Null).into());
    write("msg_response_unit", &Response::new_ok(RequestId::from(3), ()).into());
    write("msg_response_result", &Response::new_ok(RequestId::from(-4), serde_json::json!([{"label": "x"}])).into());
    write("msg_response_error", &Response::new_err(RequestId::from(5), ErrorCode::MethodNotFound as i32, "unsupported request `x`".into()).into());
    write("msg_response_error_data", &Message::Response(Response { id: RequestId::from("s".to_string()), response_result: Err(ResponseError { code: -32803, message: "failed".into(), data: Some(serde_json::json!({"why": 1})) }) }));
    write("msg_unicode", &Notification::new("window/logMessage".into(), serde_json::json!({"type": 4, "message": "あ😀\n\"q\""})).into());
    let f = |b: &str| format!("Content-Length: {}\r\n\r\n{}", b.len(), b);
    read("read_shutdown_null_params", &f(r#"{"jsonrpc": "2.0","id": 3,"method": "shutdown", "params": null }"#));
    read("read_no_jsonrpc", &f(r#"{"id":1,"method":"m"}"#));
    read("read_notification", &f(r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#));
    read("read_null_id_notification", &f(r#"{"jsonrpc":"2.0","id":null,"method":"x"}"#));
    read("read_float_id_notification", &f(r#"{"jsonrpc":"2.0","id":1.5,"method":"x"}"#));
    read("read_response_result_null", &f(r#"{"jsonrpc":"2.0","id":"a","result":null}"#));
    read("read_response_error", &f(r#"{"jsonrpc":"2.0","id":7,"error":{"code":-32601,"message":"no","data":[1, 2]}}"#));
    read("read_unknown_keys", &f(r#"{"jsonrpc":"2.0","id":1,"method":"m","params":[1, 2],"extra":{"a":1}}"#));
    read("read_not_a_message", &f(r#"{"jsonrpc":"2.0"}"#));
    read("read_bad_json", &f(r#"{"jsonrpc":"#));
    read("read_response_null_id", &f(r#"{"jsonrpc":"2.0","id":null,"result":1}"#));
    let two = format!("{}{}", f(r#"{"jsonrpc":"2.0","method":"a"}"#), f(r#"{"jsonrpc":"2.0","method":"b"}"#));
    read("read_two_messages", &two);
    read("read_content_type", &format!("Content-Length: 30\r\nContent-Type: application/vscode-jsonrpc; charset=utf-8\r\n\r\n{}", r#"{"jsonrpc":"2.0","method":"a"}"#));
    read("read_header_case", &format!("content-length: 30\r\n\r\n{}", r#"{"jsonrpc":"2.0","method":"a"}"#));
    read("read_header_plus", &format!("Content-Length: +30\r\n\r\n{}", r#"{"jsonrpc":"2.0","method":"a"}"#));
    read("read_header_last_wins", &format!("Content-Length: 99\r\nContent-Length: 30\r\n\r\n{}", r#"{"jsonrpc":"2.0","method":"a"}"#));
    read("read_header_bare_lf", &format!("Content-Length: 30\n\r\n{}", r#"{"jsonrpc":"2.0","method":"a"}"#));
    read("read_header_no_colon", &format!("Content-Length 30\r\n\r\n{}", r#"{"jsonrpc":"2.0","method":"a"}"#));
    read("read_header_no_space", &format!("Content-Length:30\r\n\r\n{}", r#"{"jsonrpc":"2.0","method":"a"}"#));
    read("read_header_bad_number", &format!("Content-Length: 3x\r\n\r\n{}", r#"{"jsonrpc":"2.0","method":"a"}"#));
    read("read_header_space_value", &format!("Content-Length:  30\r\n\r\n{}", r#"{"jsonrpc":"2.0","method":"a"}"#));
    read("read_no_content_length", &format!("Content-Type: x\r\n\r\n{}", r#"{"jsonrpc":"2.0","method":"a"}"#));
    read("read_empty", "");
    read("read_eof_after_headers", "Content-Length: 30\r\n");
    read("read_eof_mid_header", "Content-Len");
    read("read_eof_mid_body", "Content-Length: 30\r\n\r\n{\"js");
}
