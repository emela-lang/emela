// A host function that rejects only when its signal aborts (`@external(js, "./refuse.mjs", "refuse")`).
export function refuse(signal) {
  console.log("started");
  return new Promise((_, reject) => {
    signal.addEventListener(
      "abort",
      () => {
        console.log("canceled");
        reject(new Error("refused"));
      },
      { once: true },
    );
  });
}
