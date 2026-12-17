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
  appendChild(child) {
    child.remove();
    this.children.push(child);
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
const counts = { woken: 0, rerun: 0, made: 0, written: 0, placed: 0, replaced: 0 };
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

// A page that came with HTML drawn by `Calyx.render` marks its root `data-calyx-ssr`. Then the
// app is drawn into a root aside, off the page, which takes the place of that HTML once it is
// drawn (`drawn`): the page never shows a half-drawn app.
let aside = null;

export function root() {
  if (browser) {
    const page = document.getElementById("app") ?? document.body;
    if (!page.hasAttribute("data-calyx-ssr")) return page;
    if (aside === null) {
      aside = document.createElement(page.tagName);
      aside.id = page.id;
    }
    return aside;
  }
  fakeRoot ??= new FakeNode("div");
  return fakeRoot;
}

export function drawn() {
  if (aside === null) return;
  document.getElementById("app").replaceWith(aside);
  aside = null;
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
  counts.made++;
  return browser ? document.createElement(tag) : new FakeNode(tag);
}

export function textNode(value) {
  activity++;
  counts.made++;
  return browser ? document.createTextNode(value) : new FakeNode(null, value);
}

export function setText(node, value) {
  activity++;
  counts.written++;
  if (browser) node.data = value;
  else node.text = value;
}

// `value` is the property (what a text field shows), set only when it differs so that the
// caret of a field being typed in does not move.
export function setProp(node, name, value) {
  activity++;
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
  activity++;
  counts.written++;
  node.hidden = hidden;
}

export function append(parent, child) {
  activity++;
  counts.placed++;
  parent.appendChild(child);
}

export function replace(old, node) {
  activity++;
  counts.replaced++;
  old.replaceWith(node);
}

export function clear(node) {
  activity++;
  node.replaceChildren();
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

export function listen(node, slot, id) {
  node.dataset.click = `${slot}.${id}`;
  node.addEventListener("click", () => post(slot, { kind: CLICKED, id }));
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
// The place of each mounted component's box, by the name of its state.
const places = new Map();

export function restore(name, at, init) {
  const place = placeOf(at);
  places.set(name, place);
  if (!kept.has(place)) return init;
  const value = kept.get(place);
  kept.delete(place);
  return sameShape(value, init) ? value : init;
}

export function keep(name, value) {
  const place = places.get(name);
  places.delete(name);
  if (unmounting && place !== undefined) kept.set(place, value);
}

// The indices of the box and its ancestors among their parents' children, up to the root.
function placeOf(node) {
  const top = root();
  const path = [];
  for (let n = node; n && n !== top; n = n.parentNode ?? n.parent) {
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
// around components and regions (`calyx-slot`, `calyx-show`, `calyx-swap`, `calyx-each`,
// `calyx-row`) show only their children.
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
