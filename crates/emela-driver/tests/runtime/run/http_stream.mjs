// Gates for the binary client tests. Neither side can finish if the client buffers
// a whole request or response. Each test starts a fresh server.
const firstBytes = Promise.withResolvers();
const downloadClosed = Promise.withResolvers();
const copyStarted = Promise.withResolvers();
const uploadStarted = Promise.withResolvers();
const uploadClosed = Promise.withResolvers();
const waiting = Promise.withResolvers();
const waitClosed = Promise.withResolvers();
let finishDownload;
let cutDownload;

function streamRequest(req, res) {
  switch (req.url) {
    case "/copy":
    case "/upload": {
      const started = req.url === "/copy" ? copyStarted : firstBytes;
      const input = [];
      req.on("data", chunk => {
        input.push(chunk);
        started.resolve();
      });
      req.on("end", () => {
        res.writeHead(201, {
          "x-type": req.headers["content-type"],
          "x-sent": req.headers["x-sent"] ?? "",
          "x-length": req.headers["content-length"] ?? "",
          "set-cookie": ["a=1", "b=2"],
        });
        res.end(Buffer.concat(input));
      });
      return true;
    }
    case "/seen":
      firstBytes.promise.then(() => res.end("yes"));
      return true;
    case "/source":
      res.writeHead(200, { "content-length": "7" });
      res.write(Buffer.from([0xef, 0xbb, 0xbf, 0x00]));
      copyStarted.promise.then(() => res.end(Buffer.from([0xff, 0x80, 0x01])));
      return true;
    case "/download":
      res.writeHead(404, { "content-type": "application/octet-stream" });
      finishDownload = () => res.end(Buffer.from([0xef, 0xbb, 0xbf, 0x80]));
      res.write(Buffer.from([0x00, 0xff]));
      return true;
    case "/continue":
      finishDownload();
      res.end();
      return true;
    case "/partial":
      res.on("close", () => downloadClosed.resolve());
      res.write(Buffer.from([0x01]));
      return true;
    case "/closed":
      downloadClosed.promise.then(() => res.end("closed"));
      return true;
    case "/truncated":
      res.writeHead(200, { "content-length": "100" });
      cutDownload = () => res.destroy();
      res.write(Buffer.from([0x40]));
      return true;
    case "/cut":
      cutDownload();
      res.end();
      return true;
    case "/cancel-upload":
      req.once("data", () => uploadStarted.resolve());
      res.on("close", () => uploadClosed.resolve());
      return true;
    case "/upload-started":
      uploadStarted.promise.then(() => res.end());
      return true;
    case "/upload-closed":
      uploadClosed.promise.then(() => res.end("upload closed"));
      return true;
    case "/wait":
      res.on("close", () => waitClosed.resolve());
      waiting.resolve();
      return true;
    case "/wait-started":
      waiting.promise.then(() => res.end());
      return true;
    case "/wait-closed":
      waitClosed.promise.then(() => res.end("wait closed"));
      return true;
    case "/empty":
      res.writeHead(204);
      res.end();
      return true;
    default:
      return false;
  }
}
