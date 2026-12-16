// The host side of `Calyx.JsDom`: the DOM of the browser, or, where there is no `document`
// (Node.js, for `emela run` and the tests), a small DOM of its own that prints itself as HTML.
//
// The host keeps a mailbox for each component on the page, by slot. A click goes to the mailbox
// of the component that drew the button; a write to a state goes to every mailbox. `nextEvent`
// hands a component its events one at a time.

class FakeNode {
  constructor(tag, text) {
    this.tag = tag; // null for a text node
    this.text = text ?? "";
    this.className = "";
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
let fakeRoot = null;

// The mailboxes of the components on the page, by slot. A mailbox keeps the events nobody waits
// for yet, and the one waiter (the component's task) if there is one.
class Mailbox {
  constructor(slot) {
    this.slot = slot;
    this.events = [];
    this.waiter = null;
  }
  put(event) {
    const resolve = this.waiter;
    this.waiter = null;
    if (resolve) resolve(event);
    else this.events.push(event);
  }
}

const mailboxes = new Map();

// The tasks that keep child components (`keep` in `calyx.emel`), by slot, and the slots told to
// stop before their task waited.
const keepers = new Map();
const stopped = new Set();

const CLICKED = 0;
const WROTE = 1;

function post(slot, event) {
  mailboxes.get(slot)?.put(event);
}

export function root() {
  if (browser) return document.getElementById("app") ?? document.body;
  fakeRoot ??= new FakeNode("div");
  return fakeRoot;
}

export function element(tag) {
  return browser ? document.createElement(tag) : new FakeNode(tag);
}

export function textNode(value) {
  return browser ? document.createTextNode(value) : new FakeNode(null, value);
}

export function setText(node, value) {
  if (browser) node.data = value;
  else node.text = value;
}

export function setClass(node, value) {
  node.className = value;
}

export function setHidden(node, hidden) {
  node.hidden = hidden;
}

export function append(parent, child) {
  parent.appendChild(child);
}

export function replace(old, node) {
  old.replaceWith(node);
}

export function clear(node) {
  node.replaceChildren();
}

export function open(slot) {
  const mail = new Mailbox(slot);
  mailboxes.set(slot, mail);
  return mail;
}

export function close(mail) {
  if (mailboxes.get(mail.slot) === mail) mailboxes.delete(mail.slot);
}

export function listen(node, slot, id) {
  node.dataset.click = `${slot}.${id}`;
  node.addEventListener("click", () => post(slot, { kind: CLICKED, id }));
}

export function click(slot, id) {
  post(slot, { kind: CLICKED, id });
}

export function wrote(name) {
  for (const mail of mailboxes.values()) mail.put({ kind: WROTE, text: name });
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
  const resolve = keepers.get(slot);
  keepers.delete(slot);
  if (resolve) resolve();
  else stopped.add(slot);
}

export function untilStopped(slot, signal) {
  if (stopped.delete(slot)) return undefined;
  return new Promise((resolve) => {
    keepers.set(slot, resolve);
    signal.addEventListener("abort", () => {
      if (keepers.get(slot) === resolve) keepers.delete(slot);
    });
  });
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
  return `<${node.tag}${cls}${click}>${inner}</${node.tag}>`;
}

function escape(text) {
  return text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
}
