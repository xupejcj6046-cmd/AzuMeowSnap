#!/usr/bin/env node
// AzuMeowSnap local fake azu-cat server, for testing uploads without touching
// the real site. Listens on 127.0.0.1 only.
//
//   node scripts/azu-fake-server.mjs [port] [saveDir]
//   then start AzuMeowSnap with AZUSNAP_UPLOAD_BASE=http://127.0.0.1:<port>
//
// It checks what the real server checks for key uploads (Bearer key format,
// key not in the URL, raw body, X-Content-SHA256, image signature) and answers
// with the same JSON fields. Every request is appended to requests.log.
import { createHash } from "node:crypto";
import { appendFileSync, mkdirSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const port = Number(process.argv[2] ?? 8787);
const saveDir = resolve(process.argv[3] ?? join(tmpdir(), "azusnap-fake"));
mkdirSync(join(saveDir, "uploads"), { recursive: true });
const HOLDS = new Set(["1h", "6h", "1d", "3d", "7d", "14d", "30d", "90d", "180d", "365d", "keep"]);
const MAX = 20 * 1024 * 1024;
let counter = 0;

function kindOf(bytes) {
  const hex = bytes.subarray(0, 12).toString("hex");
  if (hex.startsWith("89504e470d0a1a0a")) return "png";
  if (hex.startsWith("ffd8ff")) return "jpg";
  if (hex.startsWith("47494638")) return "gif";
  if (hex.startsWith("52494646") && bytes.subarray(8, 12).toString() === "WEBP") return "webp";
  return null;
}

function log(entry) {
  appendFileSync(join(saveDir, "requests.log"), JSON.stringify({ time: new Date().toISOString(), ...entry }) + "\n");
}

const server = createServer((request, response) => {
  const chunks = [];
  let size = 0;
  request.on("data", (chunk) => { size += chunk.length; if (size <= MAX + 1) chunks.push(chunk); });
  request.on("end", () => {
    const send = (status, body) => {
      response.writeHead(status, { "content-type": "application/json; charset=utf-8" });
      response.end(JSON.stringify(body));
    };
    const url = new URL(request.url, `http://127.0.0.1:${port}`);
    const auth = request.headers.authorization ?? "";
    const key = auth.startsWith("Bearer ") ? auth.slice(7) : "";
    const entry = {
      // Never log query values: a key sent in the URL by mistake must not land in requests.log.
      method: request.method, path: url.pathname, query: [...url.searchParams.keys()].join(","),
      keyPrefix: key.slice(0, 8), contentType: request.headers["content-type"],
      sha: request.headers["x-content-sha256"], origin: request.headers.origin ?? null, bytes: size,
    };
    const fail = (status, error, reason) => { log({ ...entry, status, reason }); send(status, { error, reason }); };
    if (request.method !== "POST" || url.pathname !== "/api/upload") return fail(404, "找不到", "route");
    for (const name of ["key", "token", "api_key", "apikey", "access_token"]) {
      if (url.searchParams.has(name)) return fail(400, "金鑰不能放在網址裡", "key_in_url");
    }
    if (!/^azk_[A-Za-z0-9]{40}$/.test(key)) return fail(401, "上傳金鑰錯誤、已作廢或太久沒用", "key");
    if (key.endsWith("RATELIMIT0")) return fail(429, "這把金鑰 15 分鐘內傳太多了，請稍後再傳", "key_rate");
    const hold = url.searchParams.get("hold") ?? "keep";
    if (!HOLDS.has(hold)) return fail(400, "保存時間不對", "hold");
    if (size > MAX) return fail(413, "檔案太大", "size");
    const body = Buffer.concat(chunks);
    const ext = kindOf(body);
    if (!ext) return fail(415, "只收 JPG、PNG、GIF、WebP、AVIF", "type");
    const digest = createHash("sha256").update(body).digest("hex");
    if (entry.sha && entry.sha !== digest) return fail(400, "檔案傳壞了（指紋不對）", "sha");
    const id = `fake${String(++counter).padStart(4, "0")}`;
    writeFileSync(join(saveDir, "uploads", `${id}.${ext}`), body);
    const base = `http://127.0.0.1:${port}`;
    const result = {
      id, kind: "image", ext, size: body.length,
      url: `${base}/i/${id}.${ext}`, page: `${base}/f/${id}`, bbcode: `[img=${base}/i/${id}.${ext}]`,
      deleteUrl: `${base}/d/${id}?s=fake`, expires: null, hold, created: new Date().toISOString(), extendable: true,
    };
    log({ ...entry, status: 200, id, hold, shaOk: entry.sha === digest });
    send(200, result);
  });
});

server.listen(port, "127.0.0.1", () => {
  console.log(`fake azu-cat listening on http://127.0.0.1:${port}  (files: ${saveDir})`);
});
