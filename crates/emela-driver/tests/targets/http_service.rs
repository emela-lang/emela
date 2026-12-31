//! HTTP services on the JS target (`[lib.http-service]`, `[target.js.module]`, `[cmd.build]`): the
//! `fetch` of the default export of `main.mjs`, called by a harness the way Bun and Workers
//! call it, and `serve.mjs`, which `emela run` starts.
//!
//! Needs node; the WASM test also needs wasmtime (`EMELA_WASMTIME` or `wasmtime`), and is skipped
//! with a message without it.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use emela_driver::{
    CoreJs, CoreWasm, Input, Lower, MemoryFiles, Output, RunOptions, Target, build, run,
    wasmtime_program,
};

/// A per-test output directory. Leftovers from earlier runs are removed.
fn out_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "emela-driver-http-service-{}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap()
}

/// Builds `main` as `app/src/main.emel` into `dir` and returns the directory.
fn build_service(name: &str, main: &str) -> PathBuf {
    build_service_with(name, main, &[])
}

/// [`build_service`] with more files of the project: (path under `app/src`, source).
fn build_service_with(name: &str, main: &str, more: &[(&str, &str)]) -> PathBuf {
    let more: Vec<(String, &str)> = more
        .iter()
        .map(|(path, source)| (format!("app/src/{path}"), *source))
        .collect();
    let sources = [("app/Pome.toml", ""), ("app/src/main.emel", main)]
        .into_iter()
        .chain(more.iter().map(|(path, source)| (path.as_str(), *source)));
    let fs = MemoryFiles::new(sources);
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let dir = out_dir(name);
    let (analysis, entry) = build(&fs, &input, &mut Lower::default(), &mut CoreJs, &dir);
    assert!(
        crate::only_deprecations(&analysis),
        "{:?}",
        analysis.diagnostics
    );
    assert!(entry.is_some());
    dir
}

/// Runs the node module `harness` next to the output in `dir`: (stdout, stderr).
fn harness(dir: &Path, harness: &str) -> (String, String) {
    std::fs::write(dir.join("harness.mjs"), harness).unwrap();
    let out = Command::new("node")
        .arg("harness.mjs")
        .current_dir(dir)
        .output()
        .expect("cannot start node");
    (text(&out.stdout).to_owned(), text(&out.stderr).to_owned())
}

/// The prelude of a harness: `show(request)` calls `fetch` and prints the status, the headers and
/// the body of the response on one line.
const SHOW: &str = r#"import service from "./main.mjs";
const show = async (request) => {
  const res = await service.fetch(request);
  console.log(res.status, JSON.stringify([...res.headers]), JSON.stringify(await res.text()));
};
"#;

const APP: &str = r##"import Std.Http
import Std.Http.Request.{Request, Get, Post}
import Std.Http.Response.{Response}
import Std.Console.{Console, SystemConsole}
import Std.Clock.{Clock, SystemClock}

error Teapot(reason: String) derive Show

effect Note {
  fn note(text: String) -> ()
}

handler Noted: Note {
  init {
    console <- Console
    console.print_line("init")
    Self
  }
  fn note(text) {
    console <- Console
    console.print_line(text)
  }
  release {
    console <- Console
    console.print_line("release")
  }
}

@entry(Http.serve)
pub fn app(request: Request) -> Response fails Teapot {
  with SystemConsole, SystemClock, Noted() {
    note <- Note
    note.note("#{request.method} #{request.url}")
    (request.method, Request.segments(request)) match {
      (Get, ["echo", ..rest]) -> Response.new(
        200,
        "#{rest} #{Request.query(request)} #{request.headers} #{request.body}",
      )
      (Post, ["echo"]) -> Response.new(200, request.body)
      (_, ["slow", ms]) -> {
        clock <- Clock
        clock.sleep(Int.parse(ms) escape { ParseError(input: _) -> 0 })
        note.note("woke #{ms}")
        Response.new(200, ms)
      }
      (_, ["typed"]) -> Response.new(201, "{}") |> Response.add_header("Content-Type", "application/json")
      (_, ["empty"]) -> Response.new(204, "")
      (_, ["headers"]) -> Response.new(200, "")
        |> Response.add_header("x-b", "1")
        |> Response.add_header("x-a", "2")
        |> Response.add_header("x-a", "3")
        |> Response.add_header("set-cookie", "a=1")
        |> Response.add_header("set-cookie", "b=2")
      (_, ["fail"]) -> fail Teapot(reason: "short and stout")
      (_, ["defect"]) -> panic("boom")
      (_, ["status"]) -> Response.new(99, "")
      (_, ["no-content"]) -> Response.new(204, "x")
      (_, ["name"]) -> Response.new(200, "") |> Response.add_header("bad name", "x")
      (_, ["value"]) -> Response.new(200, "") |> Response.add_header("x-v", "a\nb")
      (_, ["latin"]) -> Response.new(200, "") |> Response.add_header("x-v", "é")
      _ -> Response.new(404, "")
    }
  }
}
"##;

/// The conversions of a request and a response (`[lib.http-service]`).
#[test]
fn fetch_converts_requests_and_responses() {
    let dir = build_service("convert", APP);
    let (stdout, stderr) = harness(
        &dir,
        &format!(
            r#"{SHOW}
await show(new Request("http://example.com/echo/a%20b/%E6%9D%B1?q=%E6%9D%B1+x&flag", {{
  headers: [["X-B", "2"], ["x-a", "1"], ["X-A", "0"], ["Set-Cookie", "s=1"], ["set-cookie", "t=2"]],
}}));
await show(new Request("http://example.com/echo", {{ method: "POST", body: "﻿東京" }}));
await show(new Request("http://example.com/typed"));
await show(new Request("http://example.com/empty"));
await show(new Request("http://example.com/headers"));
await show(new Request("http://example.com/echo", {{ method: "PROPFIND" }}));
await show(new Request("http://example.com/echo", {{ method: "POST", body: new Uint8Array([0x41, 0xff]) }}));
await show(new Request("http://example.com/echo/%zz"));
await show(new Request("http://example.com/echo/%C0%80"));
await show(new Request("http://example.com/echo?a=%E6"));
"#
        ),
    );
    let _ = std::fs::remove_dir_all(&dir);
    let text_plain = r#"["content-type","text/plain;charset=UTF-8"]"#;
    assert_eq!(
        stdout,
        format!(
            "init\nGet http://example.com/echo/a%20b/%E6%9D%B1?q=%E6%9D%B1+x&flag\nrelease\n\
             200 [{text_plain}] \"[\\\"a b\\\", \\\"東\\\"] [(\\\"q\\\", \\\"東 x\\\"), (\\\"flag\\\", \\\"\\\")] [(\\\"set-cookie\\\", \\\"s=1\\\"), (\\\"set-cookie\\\", \\\"t=2\\\"), (\\\"x-a\\\", \\\"1, 0\\\"), (\\\"x-b\\\", \\\"2\\\")] \"\n\
             init\nPost http://example.com/echo\nrelease\n\
             200 [{text_plain}] \"東京\"\n\
             init\nGet http://example.com/typed\nrelease\n\
             201 [[\"content-type\",\"application/json\"]] \"{{}}\"\n\
             init\nGet http://example.com/empty\nrelease\n\
             204 [] \"\"\n\
             init\nGet http://example.com/headers\nrelease\n\
             200 [[\"set-cookie\",\"a=1\"],[\"set-cookie\",\"b=2\"],[\"x-a\",\"2, 3\"],[\"x-b\",\"1\"]] \"\"\n\
             405 [[\"allow\",\"GET, HEAD, POST, PUT, PATCH, DELETE, OPTIONS\"],{text_plain}] \"Method Not Allowed\"\n\
             400 [{text_plain}] \"Bad Request\"\n\
             400 [{text_plain}] \"Bad Request\"\n\
             400 [{text_plain}] \"Bad Request\"\n\
             400 [{text_plain}] \"Bad Request\"\n"
        )
    );
    assert_eq!(stderr, "");
}

/// An error, a defect, or a response the host cannot send: one line on standard error and 500,
/// without the cause in the response. The `with` inside the app releases first.
#[test]
fn fetch_answers_failures_with_500() {
    let dir = build_service("failures", APP);
    let (stdout, stderr) = harness(
        &dir,
        &format!(
            r#"{SHOW}
for (const path of ["fail", "defect", "status", "no-content", "name", "value", "latin"]) {{
  await show(new Request(`http://example.com/${{path}}`));
}}
"#
        ),
    );
    let _ = std::fs::remove_dir_all(&dir);
    let internal =
        "500 [[\"content-type\",\"text/plain;charset=UTF-8\"]] \"Internal Server Error\"\n";
    let launches: String = [
        "fail",
        "defect",
        "status",
        "no-content",
        "name",
        "value",
        "latin",
    ]
    .iter()
    .map(|path| format!("init\nGet http://example.com/{path}\nrelease\n{internal}"))
    .collect();
    assert_eq!(stdout, launches);
    assert_eq!(
        stderr,
        "error: Teapot(reason: \"short and stout\")\n\
         defect: boom\n\
         invalid response: status 99\n\
         invalid response: status 204 cannot have a body\n\
         invalid response: header name `bad name`\n\
         invalid response: header value of `x-v`\n\
         invalid response: header value of `x-v`\n"
    );
}

/// The host may call again before an earlier call returns; each call is its own launch, and they
/// switch at suspension points (`[lib.http-service]`).
#[test]
fn fetch_runs_launches_concurrently() {
    let dir = build_service("concurrent", APP);
    let (stdout, stderr) = harness(
        &dir,
        &format!(
            r#"{SHOW}
await Promise.all([
  show(new Request("http://example.com/slow/40")),
  show(new Request("http://example.com/slow/1")),
]);
"#
        ),
    );
    let _ = std::fs::remove_dir_all(&dir);
    let ok =
        |body: &str| format!("200 [[\"content-type\",\"text/plain;charset=UTF-8\"]] \"{body}\"\n");
    assert_eq!(
        stdout,
        format!(
            "init\nGet http://example.com/slow/40\ninit\nGet http://example.com/slow/1\n\
             woke 1\nrelease\n{}woke 40\nrelease\n{}",
            ok("1"),
            ok("40")
        )
    );
    assert_eq!(stderr, "");
}

/// The server `emela run` starts (`[target.js.module]`, `[cmd.build]`).
struct Server {
    child: Child,
    port: u16,
}

impl Server {
    /// Starts `serve.mjs` in `dir` with `args` and `env`, and waits for its `listening on` line.
    fn start(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> Server {
        let mut command = Command::new("node");
        command
            .arg("serve.mjs")
            .args(args)
            .current_dir(dir)
            .env_remove("HOST")
            .env_remove("PORT")
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        for (name, value) in env {
            command.env(name, value);
        }
        let mut child = command.spawn().expect("cannot start node");
        let mut line = String::new();
        BufReader::new(child.stderr.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let port = line
            .trim_end()
            .strip_prefix("listening on http://127.0.0.1:")
            .unwrap_or_else(|| panic!("unexpected first line {line:?}"))
            .parse()
            .unwrap();
        Server { child, port }
    }

    /// Sends `request` (an HTTP/1.1 request without `host` and `connection`) and returns the
    /// status line, the headers other than date, connection, keep-alive and content-length, and
    /// the body.
    fn send(&self, request: &str) -> String {
        let (head, body) = request.split_once("\r\n\r\n").unwrap_or((request, ""));
        self.send_as_is(&format!(
            "{head}\r\nhost: 127.0.0.1\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}",
            body.len()
        ))
    }

    /// `send` for a request with all of its headers.
    fn send_as_is(&self, request: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        let (head, body) = response.split_once("\r\n\r\n").unwrap();
        let kept: Vec<&str> = head
            .lines()
            .filter(|line| {
                let name = line.split(':').next().unwrap().to_ascii_lowercase();
                !matches!(
                    name.as_str(),
                    "date" | "connection" | "keep-alive" | "content-length" | "transfer-encoding"
                )
            })
            .collect();
        format!("{}\n{body}", kept.join("\n"))
    }

    /// Sends `requests` on one connection, and nothing after them if `ends`. Returns the status, the
    /// `connection` header and the body of each response up to the end of the connection.
    fn answers(&self, requests: impl AsRef<[u8]>, ends: bool) -> Vec<String> {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(60)))
            .unwrap();
        stream.write_all(requests.as_ref()).unwrap();
        if ends {
            stream.shutdown(Shutdown::Write).unwrap();
        }
        let mut received = String::new();
        stream.read_to_string(&mut received).unwrap();
        let mut rest = received.as_str();
        let mut answers = Vec::new();
        while !rest.is_empty() {
            let (head, after) = rest.split_once("\r\n\r\n").unwrap();
            let header = |wanted: &str| {
                head.lines().find_map(|line| {
                    let (name, value) = line.split_once(": ")?;
                    name.eq_ignore_ascii_case(wanted).then_some(value)
                })
            };
            let status = &head["HTTP/1.1 ".len()..][..3];
            if status == "100" {
                rest = after;
                continue;
            }
            let length = header("content-length").unwrap().parse().unwrap();
            let (body, next) = after
                .split_at_checked(length)
                .unwrap_or_else(|| panic!("{received}"));
            answers.push(format!("{status} {} {body}", header("connection").unwrap()));
            rest = next;
        }
        answers
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn serve_mjs_passes_requests_to_fetch() {
    let dir = build_service("serve-mjs", APP);
    assert!(dir.join("serve.mjs").exists());
    let server = Server::start(&dir, &["--addr", "127.0.0.1:0"], &[]);
    let echo = server.send("GET /echo/x?y=1 HTTP/1.1\r\nX-One: 1");
    let post = server.send("POST /echo HTTP/1.1\r\n\r\nbody");
    let headers = server.send("GET /headers HTTP/1.1");
    let trace = server.send("TRACE / HTTP/1.1");
    let defect = server.send("GET /defect HTTP/1.1");
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        echo,
        "HTTP/1.1 200 OK\ncontent-type: text/plain;charset=UTF-8\n[\"x\"] [(\"y\", \"1\")] \
         [(\"content-length\", \"0\"), (\"x-one\", \"1\")] "
    );
    assert_eq!(
        post,
        "HTTP/1.1 200 OK\ncontent-type: text/plain;charset=UTF-8\nbody"
    );
    assert_eq!(
        headers,
        "HTTP/1.1 200 OK\nx-a: 2, 3\nx-b: 1\nset-cookie: a=1\nset-cookie: b=2\n"
    );
    assert_eq!(
        trace,
        "HTTP/1.1 405 Method Not Allowed\nallow: GET, HEAD, POST, PUT, PATCH, DELETE, OPTIONS\n\
         content-type: text/plain;charset=UTF-8\nMethod Not Allowed"
    );
    assert_eq!(
        defect,
        "HTTP/1.1 500 Internal Server Error\ncontent-type: text/plain;charset=UTF-8\nInternal Server Error"
    );
}

/// `[lib.http-service]`: a method that is not one of `Method` is answered with 405 and `allow`,
/// also CONNECT and the methods node does not know, for which it does not call the listener of
/// requests. Other requests the server cannot pass on are answered with the status of their
/// failure, and the server goes on.
#[test]
fn serve_mjs_answers_requests_it_cannot_pass_on() {
    let dir = build_service("serve-refused", APP);
    let server = Server::start(&dir, &["--addr", "127.0.0.1:0"], &[]);
    let connect = server.send("CONNECT h.test:80 HTTP/1.1");
    let unknown = server.send("FOO /echo HTTP/1.1");
    let known = server.send("PROPFIND /echo HTTP/1.1");
    let host = server.send_as_is("GET /echo HTTP/1.1\r\nhost: a b\r\nconnection: close\r\n\r\n");
    let malformed = server.send("GET /echo HTTP/1.1\r\nno colon");
    let large = server.send(&format!("GET /echo HTTP/1.1\r\nx: {}", "x".repeat(20000)));
    let echo = server.send("POST /echo HTTP/1.1\r\n\r\nstill here");
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
    let not_allowed = "HTTP/1.1 405 Method Not Allowed\n\
         allow: GET, HEAD, POST, PUT, PATCH, DELETE, OPTIONS\n\
         content-type: text/plain;charset=UTF-8\nMethod Not Allowed";
    assert_eq!(connect, not_allowed);
    assert_eq!(unknown, not_allowed);
    assert_eq!(known, not_allowed);
    assert_eq!(
        host,
        "HTTP/1.1 400 Bad Request\ncontent-type: text/plain;charset=UTF-8\nBad Request"
    );
    // Without a body: the request may be a HEAD.
    assert_eq!(malformed, "HTTP/1.1 400 Bad Request\n");
    assert_eq!(large, "HTTP/1.1 431 Request Header Fields Too Large\n");
    assert_eq!(
        echo,
        "HTTP/1.1 200 OK\ncontent-type: text/plain;charset=UTF-8\nstill here"
    );
}

/// The requests of one connection are answered in order (RFC 9112, 9.3.2) and once each, also when
/// the server cannot pass on the last one and when the client stops sending after it.
#[test]
fn serve_mjs_answers_the_requests_of_a_connection_in_order() {
    let request =
        |line: &str, headers: &str| format!("{line} HTTP/1.1\r\nhost: h.test\r\n{headers}\r\n");
    let slow = request("GET /slow/30", "");
    let known = request("PROPFIND /echo", "");
    let chunked = "transfer-encoding: chunked\r\n";
    let broken = |method: &str| {
        let head = request(&format!("{method} /echo"), chunked);
        format!("{head}no size\r\n")
    };
    let first = "200 keep-alive 30";
    let refused = "405 close Method Not Allowed";
    let bad = "400 close Bad Request";
    let refusals = [
        (request("CONNECT h.test:80", ""), vec![refused]),
        (request("FOO /echo", ""), vec![refused]),
        (
            format!("{known}{}", request("GET /echo", "no colon\r\n")),
            vec!["405 keep-alive Method Not Allowed", "400 close "],
        ),
        (broken("POST"), vec![bad]),
        (broken("GET"), vec![bad]),
        // Methods of other protocols that the parser of node knows.
        (request("PLAY /echo", ""), vec![refused]),
        (request("PRI /echo", ""), vec![refused]),
        // The body breaks off after the answer.
        (
            broken("PROPFIND"),
            vec!["405 keep-alive Method Not Allowed"],
        ),
        (
            format!("POST /echo HTTP/1.1\r\n{chunked}\r\nno size\r\n"),
            vec!["400 keep-alive Bad Request"],
        ),
    ];
    let with_expect = |line: &str, value: &str| {
        let headers = format!("expect: {value}\r\nconnection: close\r\ncontent-length: 3\r\n");
        format!("{}abc", request(line, &headers))
    };
    let expectations = [
        (
            with_expect("POST /echo", "100-continue"),
            vec!["200 close abc"],
        ),
        (with_expect("POST /echo", "other"), vec!["200 close abc"]),
        (with_expect("PROPFIND /echo", "other"), vec![refused]),
    ];
    let dir = build_service("serve-order", APP);
    let server = Server::start(&dir, &["--addr", "127.0.0.1:0"], &[]);
    let mut wrong = Vec::new();
    let mut check = |sent: &str, ends: bool, expected: &[&str]| {
        let answers = server.answers(sent, ends);
        if answers != expected {
            wrong.push(format!("{sent}({ends}) {answers:?}, not {expected:?}"));
        }
    };
    for (sent, expected) in &refusals {
        check(sent, false, expected);
    }
    for (sent, expected) in refusals.iter().chain(&expectations) {
        let expected = [&[first], &expected[..]].concat();
        check(&format!("{slow}{sent}"), false, &expected);
    }
    for (sent, expected) in &refusals {
        let expected = [&[first], &expected[..]].concat();
        check(&format!("{slow}{sent}"), true, &expected);
    }
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// `[lib.http-service]`: the body is read whatever the method is, although a Fetch API Request cannot
/// be made with a body for GET.
#[test]
fn serve_mjs_reads_the_body_of_a_get() {
    let get = |body: &[u8]| {
        let length = body.len();
        let head = format!(
            "GET /echo HTTP/1.1\r\nhost: h.test\r\nconnection: close\r\ncontent-length: {length}\r\n\r\n"
        );
        [head.as_bytes(), body].concat()
    };
    let dir = build_service("serve-get-body", APP);
    let server = Server::start(&dir, &["--addr", "127.0.0.1:0"], &[]);
    let echo = server.answers(get("\u{feff}東京".as_bytes()), false);
    let not_utf8 = server.answers(get(b"\xff"), false);
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(echo, ["200 close [] [] [(\"content-length\", \"9\")] 東京"]);
    assert_eq!(not_utf8, ["400 close Bad Request"]);
}

/// The address: `--addr`, otherwise HOST and PORT (either alone), otherwise 127.0.0.1:8080. A
/// malformed one stops the server with a message.
#[test]
fn serve_mjs_address() {
    let dir = build_service("serve-address", APP);
    let server = Server::start(&dir, &[], &[("PORT", "0")]);
    assert_ne!(server.port, 8080);
    drop(server);
    let server = Server::start(&dir, &[], &[("HOST", "127.0.0.1"), ("PORT", "0")]);
    drop(server);
    let server = Server::start(&dir, &["--addr", "127.0.0.1:0"], &[("PORT", "1")]);
    drop(server);
    let bad = |args: &[&str], env: &[(&str, &str)]| {
        let mut command = Command::new("node");
        command.arg("serve.mjs").args(args).current_dir(&dir);
        command.env_remove("HOST").env_remove("PORT");
        for (name, value) in env {
            command.env(name, value);
        }
        let out = command.output().unwrap();
        (out.status.code(), text(&out.stderr).to_owned())
    };
    let addr = bad(&["--addr", "8080"], &[]);
    let port = bad(&[], &[("PORT", "http")]);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        addr,
        (
            Some(2),
            "error: --addr takes <host>:<port>, got `8080`\n".to_owned()
        )
    );
    assert_eq!(
        port,
        (
            Some(2),
            "error: PORT must be a port number, got `http`\n".to_owned()
        )
    );
}

/// A script standing in for node: `--version` prints a version new enough for `[target]`, and
/// anything else prints its arguments, so the command that started it shows.
#[cfg(unix)]
fn echo_node(dir: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    std::fs::create_dir_all(dir).unwrap();
    let path = dir.join("node");
    std::fs::write(
        &path,
        "#!/bin/sh\nif [ \"$1\" = --version ]; then echo v22.0.0; exit 0; fi\necho \"$@\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// `emela run` of an HTTP service needs no `main` (no E2009) and runs `node serve.mjs` with the
/// arguments after `--` (`[cmd.build]`). [`echo_node`] stands in for node, so the command shows.
#[cfg(unix)]
#[test]
fn run_starts_serve_mjs() {
    let sources = [("app/Pome.toml", ""), ("app/src/main.emel", APP)];
    let fs = MemoryFiles::new(sources.iter().copied());
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let node_dir = out_dir("run-node");
    let options = RunOptions {
        out_dir: out_dir("run"),
        js_host: echo_node(&node_dir),
        args: vec!["--addr".into(), "127.0.0.1:0".into()],
        output: Output::Capture,
    };
    let (analysis, output) = run(
        &fs,
        &input,
        &mut Lower::default(),
        &mut CoreJs,
        &options,
        |_, _| {},
    );
    let serve = options.out_dir.join("serve.mjs");
    let exists = serve.exists();
    let _ = std::fs::remove_dir_all(&options.out_dir);
    let _ = std::fs::remove_dir_all(&node_dir);
    assert!(
        crate::only_deprecations(&analysis),
        "{:?}",
        analysis.diagnostics
    );
    assert!(exists);
    assert_eq!(
        text(&output.unwrap().stdout),
        format!("{} --addr 127.0.0.1:0\n", serve.display())
    );
}

/// Without `@entry(Http.serve)`, no `serve.mjs` is written.
#[test]
fn no_serve_mjs_without_a_service() {
    let dir = build_service("no-service", "fn main() {}\n");
    let exists = dir.join("serve.mjs").exists();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!exists);
}

/// The code of `[lib.http-service]` and of `[api.std.http]`, with the imports and the fn they
/// leave out, type-checks (these examples use std, which the type checker's own spec examples do
/// not load).
#[test]
fn spec_examples_check() {
    let service = r##"import Std.Http
import Std.Http.Request.{Request}
import Std.Http.Response.{Response}
import Std.Platform.{Platform}

fn route(request: Request) -> Response { Response.new(200, request.url) } # 補

@entry(Http.serve)
pub fn app(request: Request) -> Response {
  with Platform() { route(request) }
}
"##;
    let client = r##"import Std.Http.{Http, TestServer, TestHttp}
import Std.Http.Response
import Std.State.{State}

@test
fn fetches() {
  server = TestServer(respond: |req, n| Some(Response.new(200, "ok")), sent: [])
  (res, after) = State.run(server, || with TestHttp { Http.get("https://example.com") })
  assert res.body == "ok"
  assert List.length(after.sent) == 1
}

fn main() {}
"##;
    let spawns = r##"import Std.Http
import Std.Http.Request.{Request}
import Std.Http.Response.{Response}
import Std.Task.{Spawn}
import Routes

fn audit(request: Request) -> () uses { Async } { () } # 補

@entry(Http.serve)
pub fn app(request: Request) -> Response uses { Spawn[{}, { Async }] } {
  spawn <- Spawn
  spawn.start(|| audit(request))
  Routes.route(request)
}
"##;
    let routes = r##"import Std.Http.Request.{Request}
import Std.Http.Response.{Response}

pub fn route(request: Request) -> Response { Response.new(200, request.url) }
"##;
    for (name, main) in [("spec-service", service), ("spec-client", client)] {
        let dir = build_service(name, main);
        let _ = std::fs::remove_dir_all(&dir);
    }
    let dir = build_service_with("spec-spawns", spawns, &[("routes.emel", routes)]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A server of the service, for the test that compares the targets: `serve.mjs` on node, or
/// `wasmtime serve`. Standard output and standard error are collected in a file.
struct Served {
    child: Child,
    base: String,
    log: PathBuf,
}

impl Served {
    /// Starts `command` with its output in `log`, and waits for the line that names the address
    /// (`listening on <base>` or `Serving HTTP on <base>/`).
    fn start(mut command: Command, log: PathBuf) -> Served {
        let file = std::fs::File::create(&log).unwrap();
        command
            .stdout(file.try_clone().unwrap())
            .stderr(file)
            .env_remove("HOST")
            .env_remove("PORT");
        // Made before waiting, so that `Drop` stops the server if it does not start.
        let mut served = Served {
            child: command.spawn().expect("cannot start the server"),
            base: String::new(),
            log,
        };
        let started = std::time::Instant::now();
        loop {
            let text = std::fs::read_to_string(&served.log).unwrap_or_default();
            // Only lines the server has finished writing: a line read halfway (`Serving HTTP on
            // http:`) would give a broken address.
            let complete = &text[..text.rfind('\n').map_or(0, |i| i + 1)];
            let found = complete.lines().find_map(|line| {
                line.strip_prefix("listening on ")
                    .or_else(|| line.strip_prefix("Serving HTTP on "))
            });
            if let Some(base) = found {
                served.base = base.trim_end_matches('/').to_owned();
                return served;
            }
            assert!(
                started.elapsed().as_secs() < 30,
                "the server did not start:\n{text}"
            );
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    /// The lines the program wrote, without the address and without the lines of the server
    /// itself. `wasmtime serve` puts `stdout [n] :: ` or `stderr [n] :: ` before each line.
    fn program_lines(&self) -> String {
        let text = std::fs::read_to_string(&self.log).unwrap();
        let port = self.base.rsplit(':').next().unwrap();
        text.lines()
            .filter(|line| {
                !line.starts_with("listening on ") && !line.starts_with("Serving HTTP on ")
            })
            .map(|line| {
                let line = match line.split_once(" :: ") {
                    Some((prefix, rest)) if prefix.starts_with("std") => rest,
                    _ => line,
                };
                format!("{}\n", line.replace(port, "PORT"))
            })
            .collect()
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Sends the requests of `REQUESTS` to `base` one after another with the Fetch API of node, and
/// prints each response: the status, the headers other than date and the framing ones, sorted,
/// and the body. The port is written as `PORT`.
fn fetch_all(dir: &Path, base: &str) -> String {
    let script = format!(
        r#"const base = {base:?};
const port = new URL(base).port;
const requests = [
  ["GET", "/echo/a%20b/%E6%9D%B1?q=%E6%9D%B1+x&flag", {{ "X-B": "2", "x-a": "1", "X-L": "\u00e9" }}],
  ["POST", "/echo", {{}}, "\uFEFF東京"],
  ["POST", "/echo", {{}}, new Uint8Array([0x41, 0xff])],
  ["GET", "/typed"],
  ["GET", "/empty"],
  ["GET", "/headers"],
  ["PROPFIND", "/echo"],
  ["GET", "/echo/%zz"],
  ["GET", "/echo?a=%E6"],
  ["GET", "/fail"],
  ["GET", "/defect"],
  ["GET", "/status"],
  ["GET", "/no-content"],
  ["GET", "/name"],
  ["GET", "/value"],
  ["GET", "/slow/5"],
];
const skip = new Set(["date", "connection", "keep-alive", "content-length", "transfer-encoding"]);
for (const [method, path, headers = {{}}, body] of requests) {{
  const res = await fetch(base + path, {{ method, headers, body }});
  const kept = [...res.headers].filter(([name]) => !skip.has(name)).sort();
  const text = (await res.text()).replaceAll(port, "PORT");
  console.log(method, path, res.status, JSON.stringify(kept), JSON.stringify(text));
}}
"#
    );
    std::fs::write(dir.join("fetch_all.mjs"), script).unwrap();
    let out = Command::new("node")
        .arg("fetch_all.mjs")
        .current_dir(dir)
        .output()
        .expect("cannot start node");
    assert_eq!(text(&out.stderr), "");
    text(&out.stdout).to_owned()
}

/// Whether wasmtime starts; prints why the test is skipped otherwise.
fn have_wasmtime() -> bool {
    let wasmtime = wasmtime_program();
    let ok = Command::new(&wasmtime)
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("skipping: cannot start `{}`", wasmtime.display());
    }
    ok
}

/// The same requests give the same responses and the same output on JS (`serve.mjs`) and on WASM
/// (`wasmtime serve`, `[target.wasm.output]`, `[target.wasm.run]`). Only the order of the response
/// headers and the authority of `url` can differ (`[lib.http-service]`). The headers are
/// compared sorted. The WASM host may supply the request authority or leave it empty.
#[test]
fn wasm_serves_the_same_as_js() {
    if !have_wasmtime() {
        return;
    }
    let js = build_service("same-js", APP);
    let sources = [("app/Pome.toml", ""), ("app/src/main.emel", APP)];
    let fs = MemoryFiles::new(sources.iter().copied());
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let wasm = out_dir("same-wasm");
    let (analysis, entry) = build(
        &fs,
        &input,
        &mut Lower::default().with_target(Target::Wasm),
        &mut CoreWasm::default(),
        &wasm,
    );
    assert!(
        crate::only_deprecations(&analysis),
        "{:?}",
        analysis.diagnostics
    );
    let component = entry.unwrap();

    let mut node = Command::new("node");
    node.arg("serve.mjs")
        .arg("--addr")
        .arg("127.0.0.1:0")
        .current_dir(&js);
    let served = Served::start(node, js.join("served.log"));
    let js_responses = fetch_all(&js, &served.base);
    std::thread::sleep(std::time::Duration::from_millis(100));
    let js_lines = served.program_lines();
    drop(served);

    let mut wasmtime = Command::new(wasmtime_program());
    wasmtime
        .args(["serve", "-S", "p3=y,cli=y", "--addr", "127.0.0.1:0"])
        .arg(&component);
    let served = Served::start(wasmtime, wasm.join("served.log"));
    let wasm_responses = fetch_all(&wasm, &served.base);
    std::thread::sleep(std::time::Duration::from_millis(100));
    let wasm_lines = served.program_lines();
    drop(served);
    let _ = std::fs::remove_dir_all(&js);
    let _ = std::fs::remove_dir_all(&wasm);

    assert_eq!(wasm_responses, js_responses);
    // Wasmtime 52 supplies the same authority as JS. Wasmtime 49 leaves it empty
    // on every request. Compare the entire trace in either case.
    if wasm_lines != js_lines {
        assert_eq!(
            wasm_lines,
            js_lines.replace("http://127.0.0.1:PORT/", "http:///")
        );
    }
    insta::assert_snapshot!(format!("{js_responses}---\n{js_lines}"));
}

const STALLS: &str = r##"import Std.Http
import Std.Http.Request.{Request}
import Std.Http.Response.{Response}
import Std.Queue.{Queue, QueueClosed}

effect Wait {
  suspend fn wait() -> ()
}

## Waits for a Queue that nothing completes: the launch stalls.
handler Forgets: Wait {
  fn wait() {
    q <- Queue[()]
    q.take() escape { QueueClosed -> panic("closed") }
  }
}

@entry(Http.serve)
pub fn app(request: Request) -> Response {
  if Request.path(request) == "/stall" {
    wait <- Wait
    with Queue[()](capacity: 1), Forgets { wait.wait() }
  }
  Response.new(200, "ok")
}
"##;

/// A launch that stalls does not answer the request with the response of the app. It ends with
/// the defect of the exhaustion, which is written to standard error and answered with 500: on WASM
/// `handle` returns `error-code.internal-error`, which `wasmtime serve` answers so
/// (`[lib.http-service]`). The next request is served as usual.
#[test]
fn a_stalled_launch_is_answered_with_500() {
    let js = build_service("stall-js", STALLS);
    let (stdout, stderr) = harness(
        &js,
        &format!(
            r#"{SHOW}
console.log((await service.fetch(new Request("http://example.com/stall"))).status);
await show(new Request("http://example.com/ok"));
"#
        ),
    );
    let mut node = Command::new("node");
    node.arg("serve.mjs")
        .arg("--addr")
        .arg("127.0.0.1:0")
        .current_dir(&js);
    let served = Served::start(node, js.join("served.log"));
    let js_statuses = statuses(&served.base);
    std::thread::sleep(std::time::Duration::from_millis(100));
    let lines = served.program_lines();
    drop(served);
    let _ = std::fs::remove_dir_all(&js);
    assert_eq!(
        stdout,
        "500\n200 [[\"content-type\",\"text/plain;charset=UTF-8\"]] \"ok\"\n"
    );
    let defect = "defect: deadlock\nnote: the body waits in `take` of `Queue[()]`\n";
    assert_eq!(stderr, defect);
    assert_eq!(js_statuses, "500 200");
    assert_eq!(lines, defect);

    if !have_wasmtime() {
        return;
    }
    let sources = [("app/Pome.toml", ""), ("app/src/main.emel", STALLS)];
    let fs = MemoryFiles::new(sources.iter().copied());
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let wasm = out_dir("stall-wasm");
    let (analysis, entry) = build(
        &fs,
        &input,
        &mut Lower::default().with_target(Target::Wasm),
        &mut CoreWasm::default(),
        &wasm,
    );
    assert!(
        crate::only_deprecations(&analysis),
        "{:?}",
        analysis.diagnostics
    );
    let mut wasmtime = Command::new(wasmtime_program());
    wasmtime
        .args(["serve", "-S", "p3=y,cli=y", "--addr", "127.0.0.1:0"])
        .arg(entry.unwrap());
    let served = Served::start(wasmtime, wasm.join("served.log"));
    let wasm_statuses = statuses(&served.base);
    drop(served);
    let _ = std::fs::remove_dir_all(&wasm);
    assert_eq!(wasm_statuses, "500 200");
}

/// The statuses of `/stall` and then `/ok` at `base`.
fn statuses(base: &str) -> String {
    let script = format!(
        r#"const codes = [];
for (const path of ["/stall", "/ok"]) codes.push((await fetch({base:?} + path)).status);
console.log(codes.join(" "));
"#
    );
    let out = Command::new("node")
        .arg("--input-type=module")
        .arg("-e")
        .arg(script)
        .output()
        .expect("cannot start node");
    text(&out.stdout).trim_end().to_owned()
}

const SPAWNS: &str = r##"import Std.Http
import Std.Http.Request.{Request}
import Std.Http.Response.{Response}
import Std.Task.{Spawn}
import Std.Queue.{Queue, QueueClosed}
import Std.Clock.{Clock, SystemClock}
import Std.Console.{Console, SystemConsole}

error Broken derive Show

effect Wait {
  suspend fn wait() -> ()
}

## Waits for a Queue that nothing completes: the task stalls.
handler Forgets: Wait {
  fn wait() {
    q <- Queue[()]
    q.take() escape { QueueClosed -> panic("closed") }
  }
}

fn later(line: String) uses { Async } {
  with SystemClock, SystemConsole {
    clock <- Clock
    clock.sleep(500)
    console <- Console
    console.print_line(line)
  }
}

fn broken() -> () fails Broken { fail Broken }

fn stalls() uses { Async } {
  with Queue[()](capacity: 1), Forgets {
    wait <- Wait
    wait.wait()
  }
}

@entry(Http.serve)
pub fn app(request: Request) -> Response uses { Spawn[Broken, { Async }] } {
  spawn <- Spawn
  path = Request.path(request)
  if path == "/stall" {
    spawn.start(|| stalls())
  } else {
    spawn.start(|| later("after #{path}"))
    spawn.start(|| broken())
  }
  Response.new(200, "ok #{path}")
}
"##;

/// The app runs inside a `Task.Background` that provides Spawn. The response goes to the host when
/// the app returns, before the tasks end; the end of the launch goes to `waitUntil` of the context
/// where the host passes one; a task that fails writes its cause to standard error
/// (`[lib.http-service]`). A task that stalls gets the defect of the exhaustion, and the launch
/// then ends.
#[test]
fn spawned_tasks_run_after_the_response() {
    let dir = build_service("spawns-js", SPAWNS);
    let (stdout, stderr) = harness(
        &dir,
        r#"import service from "./main.mjs";
const waits = [];
const ctx = { waitUntil: (p) => waits.push(p) };
const show = async (res) => console.log(res.status, await res.text());
await show(await service.fetch(new Request("http://example.com/a"), {}, ctx));
console.log("waiting", waits.length);
await Promise.all(waits);
console.log("ended");
await show(await service.fetch(new Request("http://example.com/b")));
await new Promise((resolve) => setTimeout(resolve, 600));
await show(await service.fetch(new Request("http://example.com/stall"), {}, ctx));
await Promise.all(waits);
console.log("ended");
"#,
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        stdout,
        "200 ok /a\nwaiting 1\nafter /a\nended\n200 ok /b\nafter /b\n200 ok /stall\nended\n"
    );
    assert_eq!(
        stderr,
        "error: Broken\nerror: Broken\ndefect: deadlock\nnote: the body waits in `take` of `Queue[()]`\n"
    );
}

const FOLLOW_UP: &str = r##"import Std.Http
import Std.Http.Request.{Request}
import Std.Http.Response.{Response}
import Std.Task
import Std.Task.{Spawn}
import Std.Console.{Console, SystemConsole}

fn say(line: String) -> () {
  with SystemConsole {
    console <- Console
    console.print_line(line)
  }
}

@entry(Http.serve)
pub fn app(request: Request) -> Response uses { Spawn[{}, { Async }] } {
  spawn <- Spawn
  spawn.start(|| {
    say("audit runs after the response")
    with bg = Task.Background(on_failure: |_| ()) {
      bg.start(|| say("follow-up started by audit"))
    }
  })
  Response.new(200, "ok")
}
"##;

/// A task started with Spawn cannot start a further task with it, but it opens a background of its
/// own after the fn has returned, and the launch waits for the task started there too
/// (`[lib.http-service]`, `[task.background]`).
#[test]
fn a_spawned_task_starts_a_follow_up_after_the_response() {
    let dir = build_service("follow-up-js", FOLLOW_UP);
    let (stdout, stderr) = harness(
        &dir,
        r#"import service from "./main.mjs";
const waits = [];
const ctx = { waitUntil: (p) => waits.push(p) };
const res = await service.fetch(new Request("http://example.com/"), {}, ctx);
await Promise.all(waits);
console.log("ended", res.status, await res.text());
"#,
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        stdout,
        "audit runs after the response\nfollow-up started by audit\nended 200 ok\n"
    );
    assert_eq!(stderr, "");
}

/// On WASM the response is returned with `task.return`, and the tasks run after it in the same
/// `handle` (`[target.wasm.output]`): the response does not wait for them.
#[test]
fn wasm_answers_before_spawned_tasks() {
    if !have_wasmtime() {
        return;
    }
    let sources = [("app/Pome.toml", ""), ("app/src/main.emel", SPAWNS)];
    let fs = MemoryFiles::new(sources.iter().copied());
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let wasm = out_dir("spawns-wasm");
    let (analysis, entry) = build(
        &fs,
        &input,
        &mut Lower::default().with_target(Target::Wasm),
        &mut CoreWasm::default(),
        &wasm,
    );
    assert!(
        crate::only_deprecations(&analysis),
        "{:?}",
        analysis.diagnostics
    );
    let mut wasmtime = Command::new(wasmtime_program());
    wasmtime
        .args(["serve", "-S", "p3=y,cli=y", "--addr", "127.0.0.1:0"])
        .arg(entry.unwrap());
    let served = Served::start(wasmtime, wasm.join("served.log"));
    // Observe the order at the client. Starting the first request on a busy host
    // can itself take longer than the task sleeps.
    let script = format!(
        r#"import {{ readFileSync }} from "node:fs";
const res = await fetch({:?} + "/a");
const body = await res.text();
console.log(res.status, body, !readFileSync("served.log", "utf8").includes("after /a"));
"#,
        served.base
    );
    let out = Command::new("node")
        .current_dir(&wasm)
        .arg("--input-type=module")
        .arg("-e")
        .arg(script)
        .output()
        .expect("cannot start node");
    assert!(out.status.success(), "{}", text(&out.stderr));
    let started = std::time::Instant::now();
    let lines = loop {
        let lines = served.program_lines();
        if lines.contains("after /a\n") || started.elapsed().as_secs() >= 5 {
            break lines;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    drop(served);
    let _ = std::fs::remove_dir_all(&wasm);
    assert_eq!(text(&out.stdout), "200 ok /a true\n");
    assert_eq!(lines, "error: Broken\nafter /a\n");
}

const PROCESS_TASK: &str = r##"import Std.Env.{Env}
import Std.Http
import Std.Http.Request.{Request}
import Std.Http.Response.{Response}
import Std.Process.{Process, Stdout}
import Std.Task.{Spawn}

@entry(Http.serve)
pub fn app(request: Request) -> Response uses { Spawn[{}, { Async, ProcessHost }] } {
  spawn <- Spawn
  spawn.start(|| {
    with Process() {
      env <- Env
      stdout <- Stdout
      name = env.get("EMELA_TASK_NAME").or("nothing")
      stdout.print_line("task read #{name}")
    }
  })
  Response.new(200, "ok")
}
"##;

/// A task started with Spawn may have ProcessHost in its R, so it opens the handlers of the process
/// itself (`[lib.http-service]`): on JS with `serve.mjs`, and on WASM with `wasmtime serve`.
#[test]
fn a_spawned_task_uses_the_process() {
    let js = build_service("process-task-js", PROCESS_TASK);
    let mut node = Command::new("node");
    node.args(["serve.mjs", "--addr", "127.0.0.1:0"])
        .env("EMELA_TASK_NAME", "the environment")
        .current_dir(&js);
    let on_js = process_task_lines(Served::start(node, js.join("served.log")));
    let _ = std::fs::remove_dir_all(&js);
    assert_eq!(on_js, "200 ok\ntask read the environment\n");

    if !have_wasmtime() {
        return;
    }
    let sources = [("app/Pome.toml", ""), ("app/src/main.emel", PROCESS_TASK)];
    let fs = MemoryFiles::new(sources.iter().copied());
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let wasm = out_dir("process-task-wasm");
    let (analysis, entry) = build(
        &fs,
        &input,
        &mut Lower::default().with_target(Target::Wasm),
        &mut CoreWasm::default(),
        &wasm,
    );
    assert!(crate::only_deprecations(&analysis));
    let mut wasmtime = Command::new(wasmtime_program());
    wasmtime
        .args(["serve", "-S", "p3=y,cli=y", "--addr", "127.0.0.1:0"])
        .args(["--env", "EMELA_TASK_NAME=the environment"])
        .arg(entry.unwrap());
    let on_wasm = process_task_lines(Served::start(wasmtime, wasm.join("served.log")));
    let _ = std::fs::remove_dir_all(&wasm);
    assert_eq!(on_wasm, on_js);
}

/// Sends one request to the server, and waits for the line of its task: the response, then the
/// lines the program wrote.
fn process_task_lines(served: Served) -> String {
    let script = format!(
        "const res = await fetch({:?});\nconsole.log(res.status, await res.text());\n",
        served.base
    );
    let out = Command::new("node")
        .arg("--input-type=module")
        .arg("-e")
        .arg(script)
        .output()
        .expect("cannot start node");
    assert!(out.status.success(), "{}", text(&out.stderr));
    let started = std::time::Instant::now();
    while served.program_lines().is_empty() && started.elapsed().as_secs() < 5 {
        std::thread::sleep(Duration::from_millis(20));
    }
    format!("{}{}", text(&out.stdout), served.program_lines())
}
