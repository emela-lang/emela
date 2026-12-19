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
  kept.clear();
  mailboxes.get(slot)?.put(event);
}

// A page can come with HTML drawn by `Calyx.render`: its root (`#app`) is marked
// `data-calyx-ssr`. Calyx in the browser then starts over that HTML in one of two ways.
//
// - Hydration (the mark has no value): the app is drawn as always, but the nodes it asks for
//   are the ones already on the page. While it hydrates, `element` and `textNode` return a
//   `Pending` instead of a node, which records what is done to it. When a `Pending` is put into
//   a parent on the page, it takes the next child of that parent not taken yet, if that child is
//   of the same kind (the same tag, or text), and what was recorded is done to it; otherwise a
//   new node is made and put before that child. Once the app is drawn (`drawn`), the nodes of
//   the HTML nobody took are removed. Components start in tasks of their own after their parent
//   is drawn, so the nodes are not asked for in the order of the page: they are matched per
//   parent, when they are put in, not in one pass over the page.
// - Replacement (`data-calyx-ssr="replace"`): the app is drawn into a root aside, off the page,
//   which takes the place of the HTML in one step once it is drawn.
//
// Either way the page never shows a half-drawn app.
let aside = null;
let hydrated = false; // whether a `Pending` may be among the nodes Calyx holds
let hydrating = null; // { root, ssr: Set of the nodes of the HTML, taken: Set }
// The next child not taken yet, by parent, while hydrating.
const cursors = new Map();

class Pending {
  constructor(tag, text) {
    this.tag = tag; // null for text
    this.text = text;
    this.node = null;
    this.ops = []; // [op, ...arguments], done to the node once there is one
  }
}

// What `fragment` returns while hydrating: the nodes put in it, until `place` finds them theirs.
class PendingFragment {
  constructor() {
    this.children = [];
  }
}

// The node of `x`: itself, or what a `Pending` became (`null` while it is pending).
function real(x) {
  return x instanceof Pending ? x.node : x;
}

// Does `op` to the node of `x` now, or when it gets one.
function on(x, op, a, b) {
  if (!(x instanceof Pending)) op(x, a, b);
  else if (x.node !== null) op(x.node, a, b);
  else x.ops.push([op, a, b]);
}

// Does what was recorded. Only once the node is in its place: `place` needs the parent.
function replay(p) {
  const ops = p.ops;
  p.ops = [];
  for (const [op, a, b] of ops) op(p.node, a, b);
}

export function root() {
  if (browser) {
    const page = document.getElementById("app") ?? document.body;
    if (hydrating) return hydrating.root;
    if (!page.hasAttribute("data-calyx-ssr")) return page;
    if (page.getAttribute("data-calyx-ssr") === "replace") {
      if (aside === null) {
        aside = document.createElement(page.tagName);
        aside.id = page.id;
      }
      return aside;
    }
    const ssr = new Set();
    const walker = document.createTreeWalker(page);
    while (walker.nextNode()) ssr.add(walker.currentNode);
    hydrated = true;
    hydrating = { root: page, ssr, taken: new Set(), cleared: false };
    return page;
  }
  fakeRoot ??= new FakeNode("div");
  return fakeRoot;
}

export function drawn() {
  if (hydrating) {
    // How it went, for whoever looks (`globalThis.__calyxHydration` in the console).
    globalThis.__calyxHydration = { html: hydrating.ssr.size, taken: hydrating.taken.size };
    for (const node of hydrating.ssr) {
      if (!hydrating.taken.has(node)) node.remove();
    }
    hydrating.root.removeAttribute("data-calyx-ssr");
    hydrating = null;
    cursors.clear();
  }
  if (aside === null) return;
  document.getElementById("app").replaceWith(aside);
  aside = null;
}

// Gives `p` a node in `parent`: the first child after the ones taken so far that is of the same
// kind (the same tag, or text), or a new one put before the next child. The children skipped
// stay until `drawn` removes them. Then does to the node what was recorded.
function settle(parent, p) {
  const at = cursors.get(parent) ?? 0;
  let node = parent.childNodes[at] ?? null;
  const next = node;
  while (node !== null && !fits(node, p)) node = node.nextSibling;
  if (node !== null) {
    hydrating.taken.add(node);
    p.node = node;
    if (p.tag === null) {
      if (node.data !== p.text) node.data = p.text;
    } else {
      // Calyx sets what it wants; what the HTML had besides goes.
      for (const name of node.getAttributeNames()) node.removeAttribute(name);
    }
    let skipped = 0;
    for (let n = next; n !== node; n = n.nextSibling) skipped++;
    cursors.set(parent, at + skipped + 1);
  } else {
    make(p);
    parent.insertBefore(p.node, next);
    cursors.set(parent, at + 1);
  }
  replay(p);
}

// Whether `node`, a node of the HTML not taken yet, can be the node of `p`.
function fits(node, p) {
  if (!hydrating.ssr.has(node) || hydrating.taken.has(node)) return false;
  // HTML has no empty text (the end of a list is one): it is always made.
  if (p.tag === null) return p.text !== "" && node.nodeType === Node.TEXT_NODE;
  return node.nodeType === Node.ELEMENT_NODE && node.localName === p.tag;
}

// Puts `child` at the end of `parent`, or, for a `Pending`, where `settle` finds its node.
function put(parent, child) {
  if (child instanceof Pending && child.node === null) {
    if (hydrating) settle(parent, child);
    else {
      make(child);
      parent.appendChild(child.node);
      replay(child);
    }
  } else parent.appendChild(real(child));
}

// Gives `p` a new node.
function make(p) {
  counts.made++;
  p.node = p.tag === null ? document.createTextNode(p.text) : document.createElement(p.tag);
}

// Work on the page, for `untilSettled`.
let activity = 0;

// Resolves once three turns of the event loop in a row did no work on the page. The runtime
// gives the event loop back now and then while it works (`[target.js.event-loop]`), so one quiet
// turn is not enough.
export function untilSettled(signal) {
  return new Promise((resolve) => {
    let seen = activity;
    let quiet = 0;
    const later = globalThis.setImmediate ?? ((f) => setTimeout(f, 0));
    const tick = () => {
      if (signal.aborted) return;
      if (activity === seen) quiet++;
      else {
        seen = activity;
        quiet = 0;
      }
      if (quiet >= 3) resolve();
      else later(tick);
    };
    later(tick);
  });
}

export function element(tag) {
  activity++;
  if (hydrating) return new Pending(tag, "");
  counts.made++;
  return browser ? document.createElement(tag) : new FakeNode(tag);
}

export function textNode(value) {
  activity++;
  if (hydrating) return new Pending(null, value);
  counts.made++;
  return browser ? document.createTextNode(value) : new FakeNode(null, value);
}

export function setText(node, value) {
  activity++;
  counts.written++;
  on(node, writeText, value);
}

function writeText(node, value) {
  if (browser) node.data = value;
  else node.text = value;
}

// `value` is the property (what a text field shows), set only when it differs so that the
// caret of a field being typed in does not move.
export function setProp(node, name, value) {
  activity++;
  counts.written++;
  on(node, writeProp, name, value);
}

function writeProp(node, name, value) {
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
  activity++;
  counts.written++;
  on(node, writeHidden, hidden);
}

function writeHidden(node, hidden) {
  node.hidden = hidden;
}

export function append(parent, child) {
  activity++;
  counts.placed++;
  if (parent instanceof PendingFragment) parent.children.push(child);
  else on(parent, put, child);
}

export function replace(old, node) {
  activity++;
  counts.replaced++;
  on(old, swap, node);
}

function swap(old, node) {
  const fresh = node instanceof Pending && node.node === null;
  if (fresh) make(node);
  old.replaceWith(real(node));
  if (fresh) replay(node);
}

export function clear(node) {
  activity++;
  // The HTML of the page is not cleared away when the app starts on it: it is hydrated.
  if (hydrating && node === hydrating.root && !hydrating.cleared) {
    hydrating.cleared = true;
    return;
  }
  on(node, empty);
}

function empty(node) {
  node.replaceChildren();
}

export function fragment() {
  if (hydrating) return new PendingFragment();
  return browser ? document.createDocumentFragment() : new FakeNode("#fragment");
}

export function nodes(node) {
  if (node instanceof PendingFragment) return node.children;
  return browser ? Array.from(node.childNodes) : [...node.children];
}

// Puts `now` before `end` with as few moves as it can: the nodes of `old` that keep their order
// (a longest increasing run of their old places) stay where they are.
export function place(end, old, now) {
  activity++;
  on(end, placeBefore, old, now);
}

function placeBefore(end, old, now) {
  const fresh = now.filter((n) => n instanceof Pending && n.node === null);
  if (fresh.length > 0 && old.length === 0 && hydrate(end, now)) return;
  for (const p of fresh) make(p);
  arrange(end, hydrated ? old.map(real) : old, hydrated ? now.map(real) : now);
  for (const p of fresh) replay(p);
}

// The first rows of a list while hydrating. Its end was just put in (`settle`), before the rows
// the HTML has: the rows take their nodes from there on, and the end moves behind them. `false`
// when the end is not where the parent was last drawn, so this is not the first drawing.
function hydrate(end, now) {
  const parent = end.parentNode;
  const at = cursors.get(parent);
  if (!hydrating || at === undefined || parent.childNodes[at - 1] !== end) return false;
  end.remove();
  cursors.set(parent, at - 1);
  for (const p of now) settle(parent, p);
  const after = cursors.get(parent);
  parent.insertBefore(end, parent.childNodes[after] ?? null);
  cursors.set(parent, after + 1);
  return true;
}

function arrange(end, old, now) {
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
  activity++;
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
  on(node, hear, slot, id);
}

function hear(node, slot, id) {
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
  on(node, hearInput, slot, id);
}

function hearInput(node, slot, id) {
  node.dataset.input = `${slot}.${id}`;
  node.addEventListener("input", () => post(slot, { kind: INPUT, id, text: node.value }));
}

export function typeText(slot, id, value) {
  const node = real(fields.get(`${slot}.${id}`));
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

// The `run` waiting to be unmounted (`untilUnmounted`), and whether `unmount` came first.
let unmounted = null;
let unmountEarly = false;

export function untilUnmounted(signal) {
  unmounting = false;
  if (unmountEarly) {
    unmountEarly = false;
    return undefined;
  }
  return new Promise((resolve) => {
    unmounted = resolve;
    signal.addEventListener("abort", () => {
      if (unmounted === resolve) unmounted = null;
    });
  });
}

// Carrying the state of components over to a new build of the program (`Calyx.Watched`).
// While `unmount` runs, each component's state is kept under the place of its box on the page
// (`place`). The next program takes back each value when it mounts a component at the same place
// with a state of the same shape. What is not taken back is dropped at the first event of the
// new program: a component that comes onto the page later starts from its own state, as always.
// The kept values are on the global object, so that they reach the new program also when this
// file changed and the new program has a new instance of it.
let unmounting = false;
const kept = (globalThis.__calyxKept ??= new Map());
// The box of each mounted component, by the name of its state. Its place is worked out only when
// a value is kept or looked for: that walks over its siblings.
const places = new Map();

export function restore(name, at, init) {
  places.set(name, at);
  if (kept.size === 0) return init;
  const place = placeOf(at);
  if (!kept.has(place)) return init;
  const value = kept.get(place);
  kept.delete(place);
  return sameShape(value, init) ? value : init;
}

export function keep(name, value) {
  const at = places.get(name);
  places.delete(name);
  if (unmounting && at !== undefined) kept.set(placeOf(at), value);
}

// The indices of the box and its ancestors among their parents' children, up to the root.
function placeOf(node) {
  const top = root();
  const path = [];
  for (let n = real(node); n && n !== real(top); n = n.parentNode ?? n.parent) {
    const parent = n.parentNode ?? n.parent;
    if (!parent) break;
    const children = parent.childNodes ?? parent.children;
    path.push(Array.prototype.indexOf.call(children, n));
  }
  return path.reverse().join(".");
}

// Whether a kept value can stand for `init`: the same fields, each with values of the same JS
// type, looked into while both sides are records of the same variant. The representation of
// Emela values is not specified (`[target.js.value]`); this reads the one of this compiler,
// where a record is an object with `$tag` and its fields. Lists, and variants that differ, are
// not looked into, so a change of the type of what is inside them is not seen.
function sameShape(a, b) {
  if (typeof a !== typeof b) return false;
  if (typeof a !== "object" || a === null || b === null) return a === null ? b === null : true;
  if (Array.isArray(a) || Array.isArray(b)) return Array.isArray(a) && Array.isArray(b);
  if (!("$tag" in a) || !("$tag" in b) || a.$tag !== b.$tag) return true;
  const ka = Object.keys(a);
  const kb = Object.keys(b);
  if (ka.length !== kb.length || ka.some((k, i) => k !== kb[i])) return false;
  return ka.every((k) => sameShape(a[k], b[k]));
}

export function unmount() {
  unmounting = true;
  kept.clear();
  const resolve = unmounted;
  unmounted = null;
  if (resolve) resolve();
  else unmountEarly = true;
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

// The page as HTML for a browser to start from: unlike `html`, every node, with the boxes of
// Calyx, hidden elements (`hidden`) and the attributes as they are.
export function markup() {
  if (browser) return root().innerHTML;
  return root().children.map(full).join("");
}

function full(node) {
  if (node.tag === null) return escape(node.text);
  const attrs = [];
  if (node.className) attrs.push(` class="${escape(node.className)}"`);
  for (const [k, v] of Object.entries(node.attrs)) attrs.push(` ${k}="${escape(v)}"`);
  if (node.tag === "input" && node.value) attrs.push(` value="${escape(node.value)}"`);
  if (node.hidden) attrs.push(" hidden");
  const open = `<${node.tag}${attrs.join("")}>`;
  if (node.tag === "input") return open;
  return `${open}${node.children.map(full).join("")}</${node.tag}>`;
}

function escape(text) {
  return text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}
