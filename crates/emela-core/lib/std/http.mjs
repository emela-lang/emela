// Host functions for SystemHttp (http.emel) on JS. Sends requests with `fetch`.
//
// `send` never rejects: a failure becomes an outcome object that the handler turns into an error.
// Lists cannot cross the boundary, so the request is built by `newRequest` and `withHeader`, and
// the response headers are read one by one by index.
//
// A request with a body and no content-type gets `text/plain;charset=UTF-8` here: Node's fetch adds
// it for a string body, Bun's (as of 1.4.4) does not. The body of a response is decoded with the
// default `ignoreBOM: false`, so a leading BOM is dropped.

const RESPONSE = 0;
const INVALID_URL = 1;
const CONNECTION_FAILED = 2;
const RESPONSE_NOT_TEXT = 3;

/** A request with no headers. */
export const newRequest = (method, url, body) => ({ method, url, body, headers: [] });

/** A copy of `req` with the header added after the others. */
export const withHeader = (req, name, value) => ({ ...req, headers: [...req.headers, [name, value]] });

/**
 * Sends `req` and reads the whole body as UTF-8. `signal` is the AbortSignal the runtime appends
 * to the arguments of a suspending external function (`[ext.call]`); it may be undefined. Aborting
 * gives a ConnectionFailed outcome ("This operation was aborted"), which the interrupted fiber
 * drops.
 */
export async function send(req, signal) {
  let url;
  try {
    url = new URL(req.url);
  } catch {
    return failure(INVALID_URL, "");
  }
  if (url.protocol !== "http:" && url.protocol !== "https:") {
    return failure(INVALID_URL, "");
  }
  // GET and HEAD cannot have a body in fetch; an empty body is sent as no body.
  const body = req.body === "" && (req.method === "GET" || req.method === "HEAD") ? undefined : req.body;
  const headers = body === undefined || req.headers.some(([name]) => name.toLowerCase() === "content-type")
    ? req.headers
    : [...req.headers, ["content-type", "text/plain;charset=UTF-8"]];
  let res;
  let bytes;
  try {
    res = await fetch(url, { method: req.method, headers, body, redirect: "follow", signal });
    bytes = await res.arrayBuffer();
  } catch (e) {
    return failure(CONNECTION_FAILED, describe(e));
  }
  let text;
  try {
    text = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  } catch {
    return failure(RESPONSE_NOT_TEXT, "");
  }
  return { outcome: RESPONSE, message: "", status: res.status, headers: responseHeaders(res.headers), body: text };
}

const failure = (outcome, message) => ({ outcome, message, status: 0, headers: [], body: "" });

/** The error message, followed by the cause's code and message on Node (`fetch failed: ECONNREFUSED ...`). */
function describe(e) {
  const message = e instanceof Error ? e.message : String(e);
  const cause = e instanceof Error ? e.cause : undefined;
  if (cause == null) return message;
  const detail = [cause.code, cause.message].filter((s) => typeof s === "string" && s !== "").join(" ");
  return detail === "" ? message : `${message}: ${detail}`;
}

/**
 * The headers as `[name, value]` pairs: lower-case names in name order, values of the same name
 * joined with ", ", and each set-cookie as its own pair.
 */
function responseHeaders(headers) {
  const pairs = [];
  for (const [name, value] of headers) {
    if (name !== "set-cookie") pairs.push([name, value]);
  }
  const cookies = typeof headers.getSetCookie === "function"
    ? headers.getSetCookie()
    : headers.get("set-cookie") === null ? [] : [headers.get("set-cookie")];
  for (const cookie of cookies) pairs.push(["set-cookie", cookie]);
  // A stable sort keeps the set-cookie values in the received order.
  return pairs.sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
}

export const outcome = (res) => res.outcome;
export const message = (res) => res.message;
export const status = (res) => res.status;
export const body = (res) => res.body;
export const headerCount = (res) => res.headers.length;
export const headerName = (res, index) => res.headers[index][0];
export const headerValue = (res, index) => res.headers[index][1];

// Host functions for `serve` (http.emel), the entry of an HTTP service (`[lib.http-service]`).
// The incoming request is a Fetch API Request and the outgoing response a Fetch API Response.

/**
 * Reads the whole of `request`: its method, URL, headers (in the form of `responseHeaders`) and
 * body. A body that is not UTF-8 is kept as `text: false` with an empty body; a leading BOM is
 * dropped, as `TextDecoder` does by default.
 */
export async function readRequest(request, signal) {
  const bytes = await request.arrayBuffer();
  let body = "";
  let text = true;
  try {
    body = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  } catch {
    text = false;
  }
  return { method: request.method, url: request.url, headers: responseHeaders(request.headers), body, text };
}

export const receivedText = (received) => received.text;
export const receivedMethod = (received) => received.method;
export const receivedUrl = (received) => received.url;

/** A response with no headers; `withHeader` adds them. */
export const newDraft = (status, body) => ({ status, body, headers: [] });

/**
 * The Fetch API Response for `draft`. `http.emel` has checked the status, the body and the headers,
 * so the constructor does not throw. The Headers of the Response keep no order between names
 * (`[lib.http-service]`).
 */
export function finishDraft(draft) {
  const headers = new Headers();
  for (const [name, value] of draft.headers) headers.append(name, value);
  return new Response(draft.body === "" ? null : draft.body, { status: draft.status, headers });
}

/**
 * Hands `outgoing` to the host as the response to `request` before the launch ends: `$serve` of the runtime put the
 * function that resolves the Promise of `fetch` on the request. Only the first call has an effect. A request that did
 * not come through `$serve` (an export written by hand) has none, and gets the value `serve` returns.
 */
export function respond(request, outgoing) {
  const answer = request[Symbol.for("emela.respond")];
  if (answer === undefined) return;
  delete request[Symbol.for("emela.respond")];
  answer(outgoing);
}
