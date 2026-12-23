const $ = id => document.getElementById(id);
const post = async (path, body) => {
  let r;
  for (let left = 4; !r; left--) {
    try {
      r = await fetch(path, { method: 'POST', body });
    } catch (e) { // no connection: the door only has a few
      if (!left) throw new Error("The door didn't answer. Is this phone still on its Wi-Fi?");
      await new Promise(done => setTimeout(done, 300));
    }
  }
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
    // In the page, not a file of its own: the window that phones open by themselves doesn't load one.
    const module = Uint8Array.from(atob(MODULE), c => c.charCodeAt(0));
    door = (await WebAssembly.instantiate(module, {})).instance.exports;
    run('start', crypto.getRandomValues(new Uint8Array(32)));
    $('ask').hidden = false;
    $('state').textContent = '🔒 Your Wi-Fi password will be sent to the door encrypted.';
    post('/setup/says', 'ready in ' + (Date.now() - start) + ' ms; ' + navigator.userAgent).catch(() => {});
  } catch (e) {
    $('state').innerHTML = "<b>One more step.</b> This window can't encrypt your Wi-Fi password, so finish in your " +
      'normal browser:<ol><li>Close this window. On an iPhone, tap the <b>X</b> (or <b>Cancel</b>), then the red button to continue ' +
      '<b>without internet</b>. That keeps you on the door\u2019s Wi-Fi.</li>' +
      '<li>Open Safari or Chrome.</li><li>Go to <b>http://192.168.4.1</b></li></ol>';
    post('/setup/says', "can't encrypt: " + e + '; ' + typeof WebAssembly + '; ' + navigator.userAgent).catch(() => {});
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
    $('ask').hidden = true;
    $('state').textContent = '🔒 Sent encrypted. The door is joining ' + name +
      ' now, and this network goes away. If the password was wrong, it comes back within about a minute.' +
      ' Next, on your home Wi-Fi: add the door in Home Assistant.';
  } catch (e) {
    $('go').disabled = false;
    $('state').textContent = e.message;
  }
};
begin();
