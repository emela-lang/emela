#!/usr/bin/env python3
"""Writes `../testdata/streams.tsv`: byte streams and what `lsp-server`'s reader makes of them
(`Message::read` until the end or an error), asked of this crate (`streams-stdin`).

Each line is `<the stream in hex><TAB><the result as a JSON string>`; the result is the summary of
each message read (`request <id> <method>`, `response <id> result`, `response <id> error <code>`,
`notification <method>`), then `end` or the error's text, joined with ` | `. `framing_tests.blood`
reads every line and checks `Framer` and `Message.parse` against it. Run from anywhere:

    python3 pkg/blsp/oracle/streams_cases.py            # rewrite the file
    python3 pkg/blsp/oracle/streams_cases.py --check    # fail if it is out of date

The cases: bodies that are not JSON or not a message in every way `serde_json` reports, bodies
that are messages in an unusual shape, each framed and followed by a valid message; and streams
whose framing is broken (headers, `Content-Length`, the body's length and UTF-8).
"""
import json, os, re, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "..", "testdata", "streams.tsv")

NEXT = b'{"jsonrpc":"2.0","method":"next"}'

BODIES = [
    "", " ", "\n", "x", "{}", "[]", "5", '"s"', "null", "true", "{\"id\":1}",
    '{"id":1,"method":"m"} x', '{} x', '{"method":"m"}  \n', '{"method":"m"}\t]', '{"method":"m",}', '{"method":"m"',
    '{"method":"m","params":', '{"method":"m","params":[1,', '{"method":"m","params":[1', '{"method" "m"}', '{"method":"m" "x":1}',
    '{1:2}', '{"a":1,}', '{"a":1,2}', '{"a":1,', '{"a":tru}', '{"a":nul', '{"a":nulx}', '{"a":t', '{"a":01}', '{"a":-}', '{"a":-',
    '{"a":1.}', '{"a":1.', '{"a":1e}', '{"a":1e+}', '{"a":1e', '{"a":1.e5}', '{"a":+1}', '{"a":.5}', '{"a":1x}',
    '{"a":"\\q"}', '{"a":"\\u12g4"}', '{"a":"\\u12"}', '{"a":"\\u12', '{"a":"\\', '{"a":"\\ud800"}', '{"a":"\\ud800x"}',
    '{"a":"\\ud800\\', '{"a":"\\ud800\\u0041"}', '{"a":"\\ud800\\n"}', '{"a":"\\udc00"}', '{"a":"\t"}', '{"a":"\x01"}',
    '{"a":"\x1f"}', '{"a":"\x7f"}', '{"a":"abc', '[1,]', '[1 2]', '[1,', '[', '{', ']', '}', ':', ',', '\n\n  {"a":',
    '{"a":[}', '{"a":{]}', "{\"m\u00e9thode\":\u00e9}", '{"a":"\u00e9\\u00e9\\ud83d\\ude00"', "\u00a0{}", "\ufeff{}",
    "[" * 127 + "]" * 127, "[" * 128 + "]" * 128, '{"method":"m","params":' + "[" * 126 + "]" * 126 + "}",
    '{"method":"m","params":' + "{\"a\":" * 126 + "1" + "}" * 126 + "}",
    '{"method":"m","params":1e400}', '{"method":"m","params":-1e400}', '{"method":"m","params":1e2147483648}',
    # Messages, in unusual shapes too.
    '{"jsonrpc":"2.0","id":1,"method":"m","params":null}', '{"id":"a","method":"m"}', '{"id":-2147483648,"method":"m"}',
    '{"id":2147483648,"method":"m"}', '{"id":-2147483649,"method":"m"}', '{"id":1.0,"method":"m"}', '{"id":-0,"method":"m"}',
    '{"id":1e0,"method":"m"}', '{"id":null,"method":"m"}', '{"id":[],"method":"m"}', '{"id":1,"method":5}', '{"method":5}',
    '{"method":null}', '{"id":1,"id":2,"method":"m"}', '{"id":1,"method":"m","method":"n"}', '{"method":"m","params":1,"params":2}',
    '{"jsonrpc":"2.0","jsonrpc":"1.0","method":"m"}', '[1,"m"]', '[1,"m",{}]', '[1,"m",{},4]', '["m"]', '["m",[1]]', '["m",1,2]',
    '[1]', '[1.5,"m"]', '[null,"m"]', '{"id":1,"result":null}', '{"id":1,"result":1,"error":{}}', '{"id":1,"error":{"code":1}}',
    '{"id":1,"error":{"code":1,"message":"x"}}', '{"id":1,"error":{"code":1,"message":"x"},"result":2}',
    '{"id":1,"error":{"code":1.5,"message":"x"}}', '{"id":1,"error":{"code":1,"message":5}}', '{"id":1,"error":[1,"x"]}',
    '{"id":1,"error":[1,"x",null,4]}', '{"id":1,"error":{"code":1,"message":"x","code":2}}', '{"id":1,"error":{"code":1,"message":"x","data":null}}',
    '{"id":1,"error":5}', '{"id":1,"error":5,"result":1}', '{"id":1,"id":1,"result":1}', '{"id":2.5,"result":1}',
    '{"id":2.5,"method":"m"}', '{"id":"a","result":1,"method":"m"}', '{"result":1}', '[1,"m"] x', '{"method":"\\u00e9\\n"}',
]

FRAMINGS = [
    b"", b"\r\n", b"Content-Length: 2\r\n", b"Content-Length: 2\r\n\r\n", b"Content-Length: 2\r\n\r\n{",
    b"Content-Length: 2\r\n\r\n{}", b"Content-Length: 2", b"Content-Length: 2\n\r\n{}", b"\n", b"Content-Length: 2\r\r\n\r\n{}",
    b"Content-Type: x\r\n\r\n{}", b"\r\n{}", b"Content-Length:2\r\n\r\n{}", b"Content-Length : 2\r\n\r\n{}",
    b"content-length: 2\r\n\r\n{}", b"CONTENT-LENGTH: 2\r\n\r\n{}", b"Content-Length: \r\n\r\n{}", b"Content-Length: +\r\n\r\n{}",
    b"Content-Length: +2\r\n\r\n{}", b"Content-Length: -2\r\n\r\n{}", b"Content-Length:  2\r\n\r\n{}", b"Content-Length: 2 \r\n\r\n{}",
    b"Content-Length: 2x\r\n\r\n{}", b"Content-Length: 99999999999999999999\r\n\r\n{}", b"Content-Length: 9999999999999999999x9\r\n\r\n{}",
    b"Content-Length: x99999999999999999999\r\n\r\n{}", b"Content-Length: 2: x\r\n\r\n{}", b"Content-Length: 1\r\nContent-Length: 2\r\n\r\n{}",
    b"Content-Length: x\r\nContent-Length: 2\r\n\r\n{}", b"X-\xff: 1\r\nContent-Length: 2\r\n\r\n{}", b"Content-Length: 2\r\n\xc3",
    b"Content-Length: 2\r\n\r\n\xff}", b"Content-Length: 3\r\n\r\n\"\xe2\x82", b"Content-Length: 4\r\n\r\n\"\xe2\x82\"",
    b"Content-Length: 2\r\n\r\n\xc0\x80", b"Content-Length: 3\r\n\r\n\xe0\x80\x80", b"Content-Length: 3\r\n\r\n\xed\xa0\x80",
    b"Content-Length: 4\r\n\r\n\xf4\x90\x80\x80", b"Content-Length: 4\r\n\r\n\xf5\x80\x80\x80", b"Content-Length: 4\r\n\r\n\xf0\x9f\x98x",
    b"Content-Length: 3\r\n\r\n\xf0\x9f\x98", b"Content-Length: 5\r\n\r\n\"\xc3\xa9\"x", b"Header without colon\r\n\r\n{}",
    b"Content-Length: 2\r\nbad header\r\n\r\n{}", b"Content-Length: 2\r\n\t\r\n\r\n{}", b"Content-Length: 2\r\n\r\n{}" + b"Content-Length: 5\r\n\r\n",
    b"Content-Length: 2\r\n\r\n{}" + b"Content-Length: 5\r\n\r\n{}", b"Content-Length: 2\r\n\r\n{}" + b"Content",
]


def frame(body):
    return b"Content-Length: %d\r\n\r\n" % len(body) + body


def streams():
    out = []
    for b in BODIES:
        body = b.encode("utf-8")
        out.append(frame(NEXT) + frame(body) + frame(NEXT))
    for f in FRAMINGS:
        # The bodies `{}` stand for a message, so that what follows is read.
        f = re.sub(rb"(?i)(content-length:\s*[+-]?)2(?![0-9])", rb"\g<1>14", f).replace(b"{}", b'{"method":"m"}')
        out.append(frame(NEXT) + f)
    return out


def generate():
    ss = streams()
    res = subprocess.run(["cargo", "run", "--offline", "-q", "--", "streams-stdin"], cwd=HERE,
                         input="".join(s.hex() + "\n" for s in ss), check=True, capture_output=True, text=True).stdout.splitlines()
    assert len(res) == len(ss)
    return "".join(f"{s.hex()}\t{r}\n" for s, r in zip(ss, res))


text = generate()
if "--check" in sys.argv:
    if open(OUT, encoding="utf-8").read() != text:
        sys.exit("testdata/streams.tsv is out of date: run python3 pkg/blsp/oracle/streams_cases.py")
else:
    open(OUT, "w", encoding="utf-8").write(text)
    print(f"{text.count(chr(10))} cases, {len(text)} bytes")
