// Host functions for SystemClock and TestClock (clock.emel). Int64 is a BigInt in JS.

// Not `Date.now` itself as the external function: it returns a Number, and Int64 needs a BigInt.
export function nowMilliseconds() {
  return BigInt(Date.now());
}

/**
 * Resolves after `ms` milliseconds. A negative `ms` is 0 (`[effect.state]`); it is clamped here since Node 24 warns about a
 * negative timeout. Aborting `signal` clears the timer (`[ext.call]`).
 */
export function sleep(ms, signal) {
  return new Promise((resolve) => {
    const timer = setTimeout(resolve, Math.max(0, ms));
    signal?.addEventListener("abort", () => clearTimeout(timer), { once: true });
  });
}
