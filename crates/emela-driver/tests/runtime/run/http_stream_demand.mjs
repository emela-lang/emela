// This runs at the end of the bundled std/http.mjs. Control exactly when the
// transport demands data, independently of socket buffers and network timing.
import assert from "node:assert/strict";

const turn = () => new Promise(resolve => setImmediate(resolve));
async function assertPending(promise) {
  let settled = false;
  promise.then(() => { settled = true; });
  await turn();
  assert.equal(settled, false);
}

const open = () => stream(openStream(newRequest("PUT", "https://example.invalid/", "")));
const part = Uint8Array.of(0, 255, 1).subarray(1);

for (const cancelFirst of [false, true]) {
  const reply = Promise.withResolvers();
  let reader;
  globalThis.fetch = (_, { body }) => {
    reader = body.getReader();
    return reply.promise;
  };
  const exchange = open();
  const first = writeStream(exchange, part);
  await assertPending(first);
  assert.deepEqual((await reader.read()).value, part);
  assert.equal(outcome(await first), RESPONSE);

  // An early response wakes a writer even if the server will never read again.
  const second = writeStream(exchange, part);
  await assertPending(second);
  // A host can cancel its upload reader before it delivers the response headers.
  if (cancelFirst) {
    await reader.cancel();
    await assertPending(second);
  }
  reply.resolve(new Response(part, { status: 413 }));
  assert.equal(outcome(await second), STREAM_END);
  assert.equal(status(await finishStream(exchange)), 413);
  assert.deepEqual(chunk(await readStream(exchange)), part);
  assert.equal(outcome(await readStream(exchange)), STREAM_END);
  assert.equal(outcome(await readStream(exchange)), STREAM_END);
  closeStream(exchange);
}

{
  const reply = Promise.withResolvers();
  let reader;
  globalThis.fetch = (_, { body }) => {
    reader = body.getReader();
    return reply.promise;
  };
  const exchange = open();
  const first = writeStream(exchange, part);
  await reader.read();
  assert.equal(outcome(await first), RESPONSE);
  await reader.cancel();
  const pending = finishStream(exchange);
  await assertPending(pending);
  reply.resolve(new Response(null, { status: 409 }));
  assert.equal(status(await pending), 409);
  closeStream(exchange);
}

{
  const reply = Promise.withResolvers();
  globalThis.fetch = (_, { signal }) => {
    signal.addEventListener("abort", () => reply.reject(signal.reason));
    return reply.promise;
  };
  const exchange = open();
  const controller = new AbortController();
  const pending = writeStream(exchange, part, controller.signal);
  await assertPending(pending);
  controller.abort();
  assert.equal(outcome(await pending), CONNECTION_FAILED);
  closeStream(exchange);
}

{
  let pulls = 0;
  let canceled = false;
  globalThis.fetch = async () => ({
    status: 200,
    headers: new Headers(),
    body: new ReadableStream({
      pull(controller) {
        pulls++;
        if (pulls === 1) controller.enqueue(new Uint8Array());
        if (pulls === 2) controller.enqueue(part);
      },
      cancel() { canceled = true; },
    }, { highWaterMark: 0 }),
  });
  const exchange = open();
  assert.equal(status(await finishStream(exchange)), 200);
  await turn();
  assert.equal(pulls, 0);
  assert.deepEqual(chunk(await readStream(exchange)), part);
  await turn();
  assert.equal(pulls, 2);
  const controller = new AbortController();
  const pending = readStream(exchange, controller.signal);
  await assertPending(pending);
  controller.abort();
  await pending;
  assert.equal(canceled, true);
  closeStream(exchange);
}
await turn();
console.log("ok");
