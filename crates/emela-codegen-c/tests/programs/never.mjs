// A host function that never completes (`@external(js, "./never.mjs", "never")`): the Promise never settles.
export function never(_signal) {
  return new Promise(() => {});
}
