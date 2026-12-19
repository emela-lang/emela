// The host side of `Loop.JsDom`: the DOM of the browser, or, where there is no `document`
// (Node.js), a small DOM of its own that prints itself as HTML.
//
// The whole app has one queue of events and one task that waits for it. Nothing is kept here for
// a component: a listened element knows its listener's id and the region (a row, a part) it was
// drawn in, and an event carries the ids of the regions from the root down to it.

class FakeNode {
  constructor(tag, text) {
    this.tag = tag; // null for a text node
    this.text = text ?? "";
    this.className = "";
    this.value = "";
    this.attrs = {};
    this.hidden = false;
    this.children = [];
    this.dataset = {};
    this.parent = null;
  }
  get parentNode() {
    return this.parent;
  }
  appendChild(child) {
    child.remove();
    this.children.push(child);
    child.parent = this;
  }
  insertBefore(child, next) {
    if (child.tag === "#fragment") {
      for (const c of [...child.children]) this.insertBefore(c, next);
      return;
    }
    child.remove();
    this.children.splice(this.children.indexOf(next), 0, child);
    child.parent = this;
  }
  remove() {
    if (this.parent === null) return;
    this.parent.children = this.parent.children.filter((c) => c !== this);
    this.parent = null;
  }
  replaceWith(node) {
    const parent = this.parent;
    if (parent === null) return;
    node.remove();
    parent.children[parent.children.indexOf(this)] = node;
    node.parent = parent;
    this.parent = null;
  }
  replaceChildren() {
    for (const c of this.children) c.parent = null;
    this.children = [];
  }
  set textContent(value) {
    this.text = value;
  }
  addEventListener() {}
}

const browser = typeof globalThis.document !== "undefined";

// What the host did since the last `stats()`.
const counts = { rerun: 0, made: 0, written: 0, placed: 0, replaced: 0, removed: 0 };

export function count(kind) {
  counts[kind]++;
}

export function stats() {
  const line = Object.entries(counts).map(([k, v]) => `${k}=${v}`).join(" ");
  for (const k of Object.keys(counts)) counts[k] = 0;
  globalThis.gc?.();
  const used = globalThis.process?.memoryUsage?.().heapUsed;
  return used === undefined ? line : `${line} heap=${(used / 1048576).toFixed(1)}MB`;
}

let fakeRoot = null;

export function root() {
  if (browser) return document.getElementById("app") ?? document.body;
  fakeRoot ??= new FakeNode("div");
  return fakeRoot;
}

export function element(tag) {
  counts.made++;
  return browser ? document.createElement(tag) : new FakeNode(tag);
}

export function textNode(value) {
  counts.made++;
  return browser ? document.createTextNode(value) : new FakeNode(null, value);
}

export function setText(node, value) {
  counts.written++;
  if (browser) node.data = value;
  else node.text = value;
}

// `value` is the property (what a text field shows), set only when it differs so that the
// caret of a field being typed in does not move.
export function setProp(node, name, value) {
  counts.written++;
  if (name === "class") node.className = value;
  else if (name === "value") {
    if (node.value !== value) node.value = value;
  } else if (value === "") {
    if (browser) node.removeAttribute(name);
    else delete node.attrs[name];
  } else if (browser) node.setAttribute(name, value);
  else node.attrs[name] = value;
}

export function setHidden(node, hidden) {
  counts.written++;
  node.hidden = hidden;
}

export function append(parent, child) {
  counts.placed++;
  parent.appendChild(child);
}

export function replace(old, node) {
  counts.replaced++;
  old.replaceWith(node);
}

export function clear(node) {
  node.replaceChildren();
}

export function fragment() {
  return browser ? document.createDocumentFragment() : new FakeNode("#fragment");
}

export function nodes(node) {
  return browser ? Array.from(node.childNodes) : [...node.children];
}

// Puts `now` before `end` with as few moves as it can: the nodes of `old` that keep their order
// (a longest increasing run of their old places) stay where they are.
export function place(end, old, now) {
  const parent = end.parentNode;
  const keep = new Set(now);
  const at = new Map();
  for (const node of old) if (keep.has(node)) at.set(node, at.size);
  // The nodes that go: when they are all the parent has besides `end`, the parent is emptied at
  // once instead of one node at a time.
  const going = old.length - at.size;
  if (going > 0 && at.size === 0 && childCount(parent) === old.length + 1) {
    counts.removed += going;
    if (browser) parent.textContent = "";
    else parent.replaceChildren();
    parent.appendChild(end);
  } else if (going > 0) {
    for (const node of old) {
      if (!at.has(node)) {
        counts.removed++;
        node.remove();
      }
    }
  }
  const stay = at.size === 0 ? new Set() : stayers(now, at);
  // The nodes that come: a run of them before the same node goes in with one insertion.
  let next = end;
  let run = [];
  const flush = () => {
    if (run.length === 0) return;
    counts.placed += run.length;
    if (run.length === 1) parent.insertBefore(run[0], next);
    else {
      const frag = fragment();
      for (let i = run.length - 1; i >= 0; i--) frag.appendChild(run[i]);
      parent.insertBefore(frag, next);
    }
    run = [];
  };
  for (let i = now.length - 1; i >= 0; i--) {
    const node = now[i];
    if (stay.has(node)) {
      flush();
      next = node;
    } else run.push(node);
  }
  flush();
}

function childCount(node) {
  return browser ? node.childNodes.length : node.children.length;
}

// The nodes of `now` in a longest run whose old places (`at`) increase.
function stayers(now, at) {
  // tails[k]: the index in `now` of the last node of the best run of length k + 1 found so far.
  const tails = [];
  const before = new Array(now.length).fill(-1);
  for (let i = 0; i < now.length; i++) {
    const place = at.get(now[i]);
    if (place === undefined) continue;
    let lo = 0;
    let hi = tails.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (at.get(now[tails[mid]]) < place) lo = mid + 1;
      else hi = mid;
    }
    if (lo > 0) before[i] = tails[lo - 1];
    tails[lo] = i;
  }
  const stay = new Set();
  for (let i = tails.length > 0 ? tails[tails.length - 1] : -1; i !== -1; i = before[i]) {
    stay.add(now[i]);
  }
  return stay;
}

// Reads of state. A window (`Window`, `Focus`, `Item`) has a level, 0 for the state of the app.
// While a binding runs, the lowest level read is kept: the binding depends on no window outside it.
const NONE = 1000000;
let lowest = NONE;

export function begin() {
  lowest = NONE;
}

export function read(level) {
  if (level < lowest) lowest = level;
}

export function lowestRead() {
  return lowest;
}

// A window reads the one outside it to make its value. That read is its own business, so it puts
// back what was read before.
export function restore(mark) {
  lowest = mark;
}

// Events.

const FLUSH = 0;
const CLICKED = 1;
const INPUT = 2;

const queue = [];
let waiter = null;
let flushing = false;

function post(event) {
  const resolve = waiter;
  waiter = null;
  if (resolve) resolve(event);
  else queue.push(event);
}

// The state was written. Writes before the loop gets to it are drawn together.
export function wrote() {
  if (flushing) return;
  flushing = true;
  post({ kind: FLUSH });
}

export function nextEvent(signal) {
  if (queue.length > 0) return queue.shift();
  return new Promise((resolve) => {
    waiter = resolve;
    signal.addEventListener("abort", () => {
      if (waiter === resolve) waiter = null;
    });
  });
}

// The loop is about to draw: a write from now on asks for another drawing.
export function flushed() {
  flushing = false;
}

let regions = 0;

export function region(parent) {
  return { id: ++regions, parent };
}

export function rootRegion() {
  return { id: 0, parent: null };
}

export function regionId(region) {
  return region.id;
}

let listeners = 0;
// For `click` and `type` of a script on Node.js.
const listened = new Map();
let delegated = false;

function fired(kind, at, text) {
  const path = [];
  for (let r = at.region; r.parent !== null; r = r.parent) path.unshift(r.id);
  return { kind, id: at.id, path, text };
}

function delegate() {
  if (delegated) return;
  delegated = true;
  document.addEventListener("click", (e) => {
    for (let n = e.target; n !== null; n = n.parentNode) {
      if (n.$click !== undefined) post(fired(CLICKED, n.$click, ""));
    }
  });
  document.addEventListener("input", (e) => {
    if (e.target.$input !== undefined) post(fired(INPUT, e.target.$input, e.target.value));
  });
}

export function listen(node, region, kind) {
  const at = { region, id: ++listeners };
  if (browser) {
    delegate();
    node[`$${kind}`] = at;
  } else {
    node.dataset[kind] = String(at.id);
    listened.set(at.id, { node, at });
  }
  return at.id;
}

export function click(id) {
  const l = listened.get(id);
  if (l) post(fired(CLICKED, l.at, ""));
}

export function typeText(id, value) {
  const l = listened.get(id);
  if (!l) return;
  l.node.value = value;
  post(fired(INPUT, l.at, value));
}

export function eventKind(event) {
  return event.kind;
}

export function eventId(event) {
  return event.id ?? 0;
}

export function eventPath(event) {
  return event.path ?? [];
}

export function eventText(event) {
  return event.text ?? "";
}

// The page as HTML. The boxes of regions (`calyx-swap`, `calyx-show`, `calyx-row`) show only
// their children.
export function html() {
  if (browser) return root().innerHTML;
  return show(root());
}

function show(node) {
  if (node.tag === null) return escape(node.text);
  if (node.hidden) return "";
  const inner = node.children.map(show).join("");
  if (node.tag.startsWith("calyx-")) return inner;
  const cls = node.className ? ` class="${node.className}"` : "";
  const click = node.dataset.click ? ` data-click="${node.dataset.click}"` : "";
  if (node.tag === "input") {
    const extra = Object.entries(node.attrs).map(([k, v]) => ` ${k}="${escape(v)}"`).join("");
    const input = ` data-input="${node.dataset.input}" value="${escape(node.value)}"`;
    return `<input${cls}${extra}${input}>`;
  }
  return `<${node.tag}${cls}${click}>${inner}</${node.tag}>`;
}

function escape(text) {
  return text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}
