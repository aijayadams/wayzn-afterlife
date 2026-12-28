// The door page's own encryption code against a door: node tools/door-app/test.mjs <host> <file with the key>
// Only reads its status; asks for the key of a claimed door, which it refuses.
// With an update file after that, it also sends that as the page does, and THE DOOR RESTARTS WITH IT: for a door on the bench.
import { readFileSync } from "node:fs";
import { dirname } from "node:path";
import { fileURLToPath } from "node:url";
const [host, keyFile, firmware] = process.argv.slice(2);
const html = readFileSync(dirname(fileURLToPath(import.meta.url)) + "/index.html", "utf8");
const part = html.slice(html.indexOf("// ---", html.indexOf("let dirty = {}")), html.indexOf("// ------------------------------------------------------------------ a simulated door"));
const sending = html.slice(html.indexOf("const wait = ms"), html.indexOf('$("btnUpdate").onclick'));
const make = new Function("cfg", "save", "fetch", `let extraFetchOpts = null; ${part}
  ${sending}
  return { call, sendFirmware, slow: () => { patience = 15000; }, forget, state: () => ({ secure, talk }), lose: () => { talk.id = "00000000"; } };`);
const key = readFileSync(keyFile, "utf8").trim(), sent = [];
const page = (cfg, change = r => r) => make(cfg, () => {}, async (url, init) => { sent.push(url + JSON.stringify(init.headers) + init.body); return change(await fetch(url, init), url); });
let bad = 0;
const check = (ok, what) => { bad += !ok; console.log(ok ? "ok  " : "FAIL", what); };

const cfg = { host, token: key }, p = page(cfg);
p.forget();
let r = await p.call("/api/status");
check(r.status === 200 && r.json.state, "status, encrypted " + p.state().secure);
check(cfg.secure === true, "remembered");
const start = Date.now();
for (let i = 0; i < 520; i++) if ((await p.call("/api/status")).status !== 200) check(false, "status " + i);
check(true, "520 more, with a new module in between: " + ((Date.now() - start) / 520).toFixed(0) + " ms each");
check((await Promise.all([1, 2, 3].map(() => p.call("/api/status")))).every(r => r.status === 200), "three at once");
p.lose();
check((await p.call("/api/status")).status === 200, "a conversation the door forgot");
check((await p.call("/api/claim", "POST")).status === 403, "a claimed door gives no key");
check(!sent.some(s => s.includes(key) || s.includes("Bearer") || s.includes("/api/")), "nothing readable was sent");
const other = page({ host, token: "b".repeat(52) }); other.forget();
r = await other.call("/api/status");
check(r.status === 401 && r.json.noise === 1, "another key is refused, and not tried in plain");
const old = async (r, url) => url.includes("/noise/") ? new Response("{}", { status: 404 }) : r;
const fooled = page({ host, token: key, secure: true }, old); fooled.forget(); sent.length = 0;
let threw = false; try { await fooled.call("/api/status"); } catch { threw = true; }
check(threw && !sent.some(s => s.includes("Bearer")), "a door that was encrypted once gets nothing in plain");

if (firmware) {
  const { createHash } = await import("node:crypto");
  const image = new Uint8Array(readFileSync(firmware)), md5 = createHash("md5").update(image).digest("hex"), wait = ms => new Promise(r => setTimeout(r, ms));
  const send = (path, body) => p.call(path, "POST", body), text = (at, bytes) => Buffer.concat([Buffer.from(at + "\n"), bytes]);
  const part = (at, bytes) => send("/api/update/part", new Uint8Array(text(at, bytes)));
  p.slow();
  const before = (await p.call("/api/status")).json;
  check((await part(0, image.subarray(0, 2048))).status === 409, "a part of nothing");
  for (const body of [{}, { size: 0, md5 }, { size: 5, md5: "x" }, { size: 99999999, md5 }]) check((await send("/api/update", body)).json.ok === false, "refused: " + JSON.stringify(body));
  const plain = await fetch(`http://${host}/api/update`, { method: "POST", body: "{}" });
  check(plain.status === 403, "refused in plain");
  const other = image.slice(0, 2048); other[12] ^= 1;
  await send("/api/update", { size: image.length, md5 });
  r = await part(0, other); check(r.status === 409 && /board/.test(r.json.reason), "another chip's: " + r.json.reason);
  await send("/api/update", { size: 4096, md5 });
  await part(0, image.subarray(0, 2048));
  r = await part(0, image.subarray(0, 2048)); check(r.status === 409 && r.json.at === 2048, "a part twice: go on at 2048");
  check((await send("/api/update", { size: 4096, md5 })).json.at === 2048, "the same again goes on");
  r = await part(2048, image.subarray(2048, 4096)); check(r.status === 409 && !("at" in r.json), "a broken one isn't taken: " + r.json.reason);
  await send("/api/update", { size: image.length, md5 }); await part(0, image.subarray(0, 2048)); await wait(22500);
  check((await part(2048, image.subarray(2048, 4096))).status === 409, "forgotten after 20 s");
  check((await p.call("/api/status")).json.uptime_s > before.uptime_s, "still the same firmware running");
  const from = Date.now(); let losing = 0;
  await p.sendFirmware({ md5 }, image, done => { if (++losing % 200 === 0) p.lose(); });
  console.log(`     ${image.length} bytes in ${((Date.now() - from) / 1000).toFixed(0)} s, with conversations lost on the way`);
  let now; for (let i = 0; i < 30 && !now; i++) { await wait(2000); try { const r = await p.call("/api/status"); if (r.status === 200 && r.json.uptime_s < 60) now = r.json; } catch {} }
  check(now, "restarted: " + JSON.stringify([before.version, before.uptime_s]) + " -> " + JSON.stringify(now && [now.version, now.uptime_s]));
}
process.exit(bad ? 1 : 0);
