// The host side of `Calyx.JsDom`: the DOM of the browser, or, where there is no `document`
// (Node.js, for `emela run` and the tests), a small DOM of its own that prints itself as HTML.
//
// Clicks become event codes (`slot * 1000 + index`, see `calyx.emel`) in one queue, which
// `nextEvent` hands to Emela one at a time.

class FakeNode {
  constructor(tag, text) {
    this.tag = tag; // null for a text node
    this.text = text ?? "";
    this.className = "";
    this.hidden = false;
    this.children = [];
    this.dataset = {};
  }
  appendChild(child) {
    this.children.push(child);
  }
  replaceChildren() {
    this.children = [];
  }
  set textContent(value) {
    this.text = value;
  }
  addEventListener() {}
}

const browser = typeof globalThis.document !== "undefined";
let fakeRoot = null;

const events = [];
const waiting = [];

function push(code) {
  const resolve = waiting.shift();
  if (resolve) resolve(code);
  else events.push(code);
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

export function clear(node) {
  node.replaceChildren();
}

export function listen(node, code) {
  node.dataset.click = `${Math.floor(code / 1000)}.${code % 1000}`;
  node.addEventListener("click", () => push(code));
}

export function click(code) {
  push(code);
}

export function nextEvent(signal) {
  if (events.length > 0) return events.shift();
  return new Promise((resolve) => {
    waiting.push(resolve);
    signal.addEventListener("abort", () => {
      const i = waiting.indexOf(resolve);
      if (i >= 0) waiting.splice(i, 1);
    });
  });
}

// The page as HTML. A hidden element and its children are left out, and the boxes Calyx puts
// around components and `<show>` (`calyx-slot`, `calyx-show`) show only their children.
export function html() {
  if (browser) return root().innerHTML;
  return show(root());
}

function show(node) {
  if (node.tag === null) return escape(node.text);
  if (node.hidden) return "";
  const inner = node.children.map(show).join("");
  if (node.tag === "calyx-slot" || node.tag === "calyx-show") return inner;
  const cls = node.className ? ` class="${node.className}"` : "";
  const click = node.dataset.click ? ` data-click="${node.dataset.click}"` : "";
  return `<${node.tag}${cls}${click}>${inner}</${node.tag}>`;
}

function escape(text) {
  return text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
}
