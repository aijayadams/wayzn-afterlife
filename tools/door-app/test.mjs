// The door page's own encryption code against a door: node tools/door-app/test.mjs <host> <file with the key>
// Only reads its status; asks for the key of a claimed door, which it refuses.
import { readFileSync } from "node:fs";
import { dirname } from "node:path";
import { fileURLToPath } from "node:url";
const [host, keyFile] = process.argv.slice(2);
const html = readFileSync(dirname(fileURLToPath(import.meta.url)) + "/index.html", "utf8");
const part = html.slice(html.indexOf("// ---", html.indexOf("let dirty = {}")), html.indexOf("// ------------------------------------------------------------------ a simulated door"));
const make = new Function("cfg", "save", "fetch", `let extraFetchOpts = null; ${part}
  return { call, forget, state: () => ({ secure, talk }), lose: () => { talk.id = "00000000"; } };`);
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
process.exit(bad ? 1 : 0);
