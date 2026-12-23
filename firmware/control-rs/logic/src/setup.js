const $ = id => document.getElementById(id);
const post = async (path, body) => {
  const r = await fetch(path, { method: 'POST', body });
  const text = await r.text();
  if (!r.ok) throw new Error(text);
  return text;
};
const hex = bytes => [...bytes].map(b => b.toString(16).padStart(2, '0')).join('');
const bytes = text => new Uint8Array((text.match(/../g) || []).map(b => parseInt(b, 16)));
let door;

// Runs one of the module's functions on these bytes: its result.
function run(name, input) {
  const at = door.buffer();
  new Uint8Array(door.memory.buffer, at, 1024).set(input);
  const n = door[name](input.length);
  if (n < 0) throw new Error('The encryption failed (' + name + '). Reload the page and try again.');
  return new Uint8Array(door.memory.buffer, at, 1024).slice(0, n);
}

async function send(name, password) {
  const hello = run('start', crypto.getRandomValues(new Uint8Array(32)));
  const answer = await post('/setup/hello', hex(hello));
  const id = answer.slice(0, 8);
  run('finish', bytes(answer.slice(8)));
  const text = new TextEncoder().encode(name + '\0' + password);
  if (text.length > 100) throw new Error('This name or password is too long.');
  const reply = await post('/setup/join', id + hex(run('seal', text)));
  return new TextDecoder().decode(run('open', bytes(reply)));
}

async function begin() {
  const start = Date.now();
  try {
    const r = await fetch('/setup/noise.wasm');
    if (!r.ok) throw new Error('the module: ' + r.status);
    door = (await WebAssembly.instantiate(await r.arrayBuffer(), {})).instance.exports;
    run('start', crypto.getRandomValues(new Uint8Array(32)));
    $('go').disabled = false;
    $('state').textContent = '🔒 Your Wi-Fi password will be sent to the door encrypted.';
    post('/setup/says', 'ready in ' + (Date.now() - start) + ' ms; ' + navigator.userAgent).catch(() => {});
  } catch (e) {
    $('state').innerHTML = "<b>This window can't encrypt your password, so it won't send it.</b> Stay on this Wi-Fi, " +
      'open Safari or Chrome yourself, and go to <b>http://192.168.4.1</b>.';
    post('/setup/says', "can't encrypt: " + e + '; ' + navigator.userAgent).catch(() => {});
  }
}

$('form').onsubmit = async event => {
  event.preventDefault();
  const name = $('other').value || $('ssid').value;
  $('go').disabled = true;
  $('state').textContent = 'Sending…';
  try {
    const said = await send(name, $('psk').value);
    if (said !== 'ok') throw new Error(said);
    $('form').hidden = $('again').hidden = true;
    $('state').textContent = '🔒 Sent encrypted. The door is joining ' + name +
      ' now. This network goes away once it is on it.';
  } catch (e) {
    $('go').disabled = false;
    $('state').textContent = e.message;
  }
};
begin();
