// The host side of `Calyx.JsDom`: the DOM of the browser, or, where there is no `document`
// (Node.js, for `emela run` and the tests), a small DOM of its own that prints itself as HTML.
//
// The host keeps a mailbox for each component on the page, by slot. A click goes to the mailbox
// of the component that drew the button; a write to a state goes to the mailboxes of the
// components that read it (`subscribe`). `nextEvent`
// hands a component its events one at a time.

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

// What the host did since the last `stats()`, for `Calyx.bench`: components woken by a write,
// bindings run again (counted by Calyx), nodes made, writes to nodes, nodes put in a parent,
// nodes replaced.
const counts = { woken: 0, rerun: 0, made: 0, written: 0, placed: 0, replaced: 0, removed: 0 };
// CPU time of this process where the host tells it (Node.js): unlike the time on the wall, it
// does not grow when other processes take the CPU. Otherwise the time on the wall.
function clock() {
  const cpu = globalThis.process?.cpuUsage?.();
  if (cpu) return (cpu.user + cpu.system) / 1000;
  return globalThis.performance?.now() ?? Date.now();
}
let since = clock();

export function count(kind) {
  counts[kind] = (counts[kind] ?? 0) + 1;
}

export function stats() {
  const now = clock();
  const line = Object.entries(counts).map(([k, v]) => `${k}=${v}`).join(" ");
  const ms = (now - since).toFixed(1);
  for (const k of Object.keys(counts)) counts[k] = 0;
  // The heap in use, after a collection when the host allows one (`node --expose-gc`).
  globalThis.gc?.();
  const used = globalThis.process?.memoryUsage?.().heapUsed;
  const heap = used === undefined ? "" : ` heap=${(used / 1048576).toFixed(1)}MB`;
  since = clock();
  return `${line} ms=${ms}${heap}`;
}
let fakeRoot = null;

// The mailboxes of the components on the page, by slot. A mailbox keeps the events nobody waits
// for yet, and the one waiter (the component's task) if there is one.
class Mailbox {
  constructor(slot) {
    this.slot = slot;
    this.events = [];
    this.waiter = null;
    // The names of the states this component read (`subscribe`).
    this.names = new Set();
  }
  put(event) {
    const resolve = this.waiter;
    this.waiter = null;
    if (resolve) resolve(event);
    else this.events.push(event);
  }
}

const mailboxes = new Map();

// The mailboxes of the components that read each state, by its name. A write goes only to them.
const readers = new Map();

export function subscribe(mail, name) {
  if (mail.names.has(name)) return;
  mail.names.add(name);
  let set = readers.get(name);
  if (!set) {
    set = new Set();
    readers.set(name, set);
  }
  set.add(mail);
}

function unsubscribe(mail) {
  for (const name of mail.names) {
    const set = readers.get(name);
    set?.delete(mail);
    if (set?.size === 0) readers.delete(name);
  }
  mail.names.clear();
}

const CLICKED = 0;
const WROTE = 1;
const INPUT = 2;
const STOPPED = 3;

// The text fields listened to, by `slot.id`, for `typeText`.
const fields = new Map();

function post(slot, event) {
  mailboxes.get(slot)?.put(event);
}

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

export function open(slot) {
  const old = mailboxes.get(slot);
  if (old) unsubscribe(old);
  const mail = new Mailbox(slot);
  mailboxes.set(slot, mail);
  return mail;
}

export function close(mail) {
  unsubscribe(mail);
  if (mailboxes.get(mail.slot) === mail) mailboxes.delete(mail.slot);
}

// Clicks are listened to once, on the document: a click goes to every element it passes on its
// way up that was listened to, innermost first, as if each had a listener of its own.
let delegated = false;

export function listen(node, slot, id) {
  if (!browser) {
    node.dataset.click = `${slot}.${id}`;
    return;
  }
  node.$click = { slot, id };
  if (delegated) return;
  delegated = true;
  document.addEventListener("click", (e) => {
    for (let n = e.target; n !== null; n = n.parentNode) {
      const at = n.$click;
      if (at !== undefined) post(at.slot, { kind: CLICKED, id: at.id });
    }
  });
}

export function listenInput(node, slot, id) {
  fields.set(`${slot}.${id}`, node);
  node.dataset.input = `${slot}.${id}`;
  node.addEventListener("input", () => post(slot, { kind: INPUT, id, text: node.value }));
}

export function typeText(slot, id, value) {
  const node = fields.get(`${slot}.${id}`);
  if (node) node.value = value;
  post(slot, { kind: INPUT, id, text: value });
}

export function click(slot, id) {
  post(slot, { kind: CLICKED, id });
}

export function wrote(name) {
  for (const mail of readers.get(name) ?? []) {
    counts.woken++;
    mail.put({ kind: WROTE, text: name });
  }
}

export function nextEvent(mail, signal) {
  if (mail.events.length > 0) return mail.events.shift();
  return new Promise((resolve) => {
    mail.waiter = resolve;
    signal.addEventListener("abort", () => {
      if (mail.waiter === resolve) mail.waiter = null;
    });
  });
}

export function eventKind(event) {
  return event.kind;
}

export function eventId(event) {
  return event.id ?? 0;
}

export function eventText(event) {
  return event.text ?? "";
}

export function stop(slot) {
  post(slot, { kind: STOPPED });
}

// The page as HTML. A hidden element and its children are left out, and the boxes Calyx puts
// around components and regions (`calyx-slot`, `calyx-show`, `calyx-swap`, `calyx-row`) show
// only their children.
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
