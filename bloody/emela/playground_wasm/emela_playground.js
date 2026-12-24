// The JS side of the playground's Wasm module (`abi.blood`), with the API that wasm-bindgen
// generates for `crates/emela-playground`: `initSync({ module })`, the default `init`, `check`,
// `format`, `compile` and the class `LspSession` (`send`, `free`). `build.sh` puts this file next
// to the module as `emela_playground_bg.wasm`, the names the docs site and `smoke.mjs` load.

let wasm;
const encoder = new TextEncoder();
const decoder = new TextDecoder('utf-8', { fatal: false });

// What the module imports: `std` objects that the playground links but never calls (Blood 0.0.21
// links `std.os.fchmod` along with the handle registry of `LspSession`).
const imports = {
  env: {
    fchmod() {
      throw new Error('emela_playground: fchmod is not available in the browser');
    },
  },
};

function instantiated(instance) {
  wasm = instance.exports;
  if (wasm.__wasm_call_ctors) wasm.__wasm_call_ctors();
  return wasm;
}

/// Instantiates the module from its bytes or a compiled `WebAssembly.Module`.
export function initSync(options) {
  const module = options && options.module !== undefined ? options.module : options;
  const compiled = module instanceof WebAssembly.Module ? module : new WebAssembly.Module(module);
  return instantiated(new WebAssembly.Instance(compiled, imports));
}

/// Fetches and instantiates the module (`module_or_path` defaults to the file next to this one).
export default async function init(options) {
  let source = options && options.module_or_path !== undefined ? options.module_or_path : options;
  if (source === undefined) source = new URL('emela_playground_bg.wasm', import.meta.url);
  if (typeof source === 'string' || source instanceof URL) source = fetch(source);
  source = await source;
  if (typeof Response !== 'undefined' && source instanceof Response) {
    source = await source.arrayBuffer();
  }
  if (source instanceof WebAssembly.Module) {
    return instantiated(await WebAssembly.instantiate(source, imports));
  }
  const { instance } = await WebAssembly.instantiate(source, imports);
  return instantiated(instance);
}

/// Copies `text` into the module's memory as UTF-8; returns `[ptr, len, size]`.
function passText(text) {
  const bytes = encoder.encode(text);
  const size = Math.max(bytes.length, 1);
  const ptr = wasm.blood_alloc(size, 1) >>> 0;
  if (ptr === 0) throw new Error('emela_playground: out of memory');
  new Uint8Array(wasm.memory.buffer, ptr, bytes.length).set(bytes);
  return [ptr, bytes.length, size];
}

/// Calls an export that writes text into `(out, cap)` and returns its whole length, growing the
/// buffer and calling again when it was too short.
function answer(call, args) {
  const inputs = args.map(passText);
  let cap = 1 << 16;
  try {
    for (;;) {
      const size = cap;
      const out = wasm.blood_alloc(size, 1) >>> 0;
      if (out === 0) throw new Error('emela_playground: out of memory');
      let n;
      try {
        const flat = inputs.flatMap(([ptr, len]) => [ptr, len]);
        n = Number(call(...flat, out, size));
        if (n < 0) throw new Error('emela_playground: the session has ended');
        if (n <= size) return decoder.decode(new Uint8Array(wasm.memory.buffer, out, n).slice());
      } finally {
        wasm.blood_free(out, size);
      }
      cap = n;
    }
  } finally {
    for (const [ptr, , size] of inputs) wasm.blood_free(ptr, size);
  }
}

export function check(source) {
  return answer(wasm.emela_playground_check, [source]);
}

export function format(source) {
  return answer(wasm.emela_playground_format, [source]);
}

export function compile(source) {
  return answer(wasm.emela_playground_compile, [source]);
}

export class LspSession {
  constructor() {
    this.handle = wasm.emela_playground_lsp_new();
    if (this.handle === 0n) throw new Error('emela_playground: cannot start a session');
  }

  send(message) {
    const handle = this.handle;
    return answer((ptr, len, out, cap) => wasm.emela_playground_lsp_send(handle, ptr, len, out, cap), [message]);
  }

  free() {
    wasm.emela_playground_lsp_free(this.handle);
    this.handle = 0n;
  }
}
