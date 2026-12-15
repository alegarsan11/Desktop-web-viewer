// Visor remoto: vídeo WebRTC + entrada (multitouch, ratón, teclado) por DataChannel.
//
// Parámetros de URL:  ?debug=1  ?ui=0 (sin barra)  ?compat=0|1 (fuerza el modo táctil)  ?pan=0|1|2
// Modo táctil: lo decide el servidor (/api/client-config: touch_mode = touch | mouse) según la aplicación.
// Token (auth jwt):   #token=<JWT>  (en el fragmento: no viaja al servidor en la petición ni queda en logs)
// API postMessage (iframe), ver docs/integracion-iframe.md:
//   padre -> visor: {type:'dv:set-token', token}   renueva el token sin reconectar (también sube/baja de modo)
//                   {type:'dv:set-input', enabled} {type:'dv:set-compat', enabled} {type:'dv:reconnect', token?}
//   visor -> padre: {type:'dv:ready'} {type:'dv:state', state, input} {type:'dv:stats', rtt, fps, ...}
//                   {type:'dv:token-expiring', exp}  (60 s antes de caducar)  {type:'dv:token-expired'}
'use strict';

const $ = id => document.getElementById(id);
const q = new URLSearchParams(location.search);
const DEBUG = q.get('debug') === '1';
const stage = $('stage'), video = $('video'), statusEl = $('status'), hud = $('hud');
if (q.get('ui') === '0') $('toolbar').hidden = true;
hud.hidden = !DEBUG;

// ---------- Token ----------
let token = '', expTimer = null;
{
  const h = new URLSearchParams(location.hash.slice(1));
  if (h.get('token')) {
    token = h.get('token');
    history.replaceState(null, '', location.pathname + location.search); // fuera de la barra de direcciones
  }
}
// Caducidad del token (solo informativa: quien la hace cumplir es el servidor)
function tokenExp(t) {
  try {
    const p = t.split('.')[1].replace(/-/g, '+').replace(/_/g, '/');
    return JSON.parse(atob(p + '='.repeat((4 - p.length % 4) % 4))).exp || null;
  } catch (_) { return null; }
}
function scheduleExpiryWarning() {
  clearTimeout(expTimer);
  const exp = token && tokenExp(token);
  if (!exp) return;
  const ms = Math.max(0, (exp - 60) * 1000 - Date.now());
  expTimer = setTimeout(() => toParent({ type: 'dv:token-expiring', exp }), ms);
}
async function setToken(t) {
  token = t;
  scheduleExpiryWarning();
  if (!sessionId || state !== 'connected') return reconnect(0);
  try {
    const r = await api(`/api/session/${sessionId}/token`, { method: 'POST', body: '{}' });
    serverInput = r.input;
    setStatus(state);
  } catch (e) {
    if (e.status === 401 || e.status === 403) onConnectError(e); else reconnect(0);
  }
}

// ---------- Estado ----------
let cfg = { auth: 'none', allowed_origins: [], input: false };
let pc = null, dc = null, sessionId = null;
let serverInput = false;        // el servidor acepta nuestra entrada (token "control")
let parentInput = true;         // la app que incrusta el visor la permite
// null = lo decide el servidor; ?compat=0|1 o dv:set-compat lo fuerzan
const compatForced = q.has('compat') ? q.get('compat') === '1' : null;
let compat = compatForced === true;
let state = 'idle', retry = 0, retryTimer = null;
const stats = { rtt: null, fps: 0, sent: 0, dropped: 0, bytes: 0, lastBytes: 0, lastFrames: 0 };

const inputActive = () => serverInput && parentInput && dc && dc.readyState === 'open';

function setStatus(s, text) {
  state = s;
  statusEl.hidden = s === 'connected';
  if (text !== undefined) statusEl.textContent = text;
  toParent({ type: 'dv:state', state: s, input: inputActive() });
}

// ---------- postMessage con la app que incrusta el visor ----------
let parentOrigin = null;
const embedded = window.parent !== window;
const originAllowed = o => o === location.origin || cfg.allowed_origins.includes(o);

function toParent(msg) {
  if (!embedded) return;
  if (parentOrigin) return window.parent.postMessage(msg, parentOrigin);
  // Aún no sabemos el origen del padre: postMessage descarta los envíos a orígenes que no coinciden
  for (const o of [location.origin, ...cfg.allowed_origins]) window.parent.postMessage(msg, o);
}

window.addEventListener('message', e => {
  if (e.source !== window.parent || !originAllowed(e.origin)) return;
  const m = e.data;
  if (!m || typeof m.type !== 'string' || !m.type.startsWith('dv:')) return;
  parentOrigin = e.origin;
  switch (m.type) {
    case 'dv:set-input':
      parentInput = !!m.enabled;
      if (!parentInput) send({ t: 'ra' });
      setStatus(state);
      break;
    case 'dv:set-compat':
      setCompat(!!m.enabled);
      break;
    case 'dv:set-token':
      if (typeof m.token === 'string') setToken(m.token);
      break;
    case 'dv:reconnect':
      if (typeof m.token === 'string') { token = m.token; scheduleExpiryWarning(); }
      reconnect(0);
      break;
  }
});

// ---------- Conexión WebRTC ----------
async function api(path, opts = {}) {
  const headers = { 'Content-Type': 'application/json', ...(opts.headers || {}) };
  if (token) headers.Authorization = 'Bearer ' + token;
  const r = await fetch(path, { ...opts, headers });
  if (!r.ok) {
    let msg = r.status + ' ' + r.statusText;
    try { msg = (await r.json()).error || msg; } catch (_) {}
    const err = new Error(msg); err.status = r.status; throw err;
  }
  return r.status === 204 ? null : r.json();
}

function waitIce(pc, ms) {
  if (pc.iceGatheringState === 'complete') return Promise.resolve();
  return new Promise(res => {
    const t = setTimeout(res, ms);
    pc.addEventListener('icegatheringstatechange', () => {
      if (pc.iceGatheringState === 'complete') { clearTimeout(t); res(); }
    });
  });
}

async function connect() {
  closePeer();
  setStatus('connecting', 'Conectando…');
  const offer = await api('/api/session', { method: 'POST', body: '{}' });
  sessionId = offer.id;
  serverInput = offer.input;
  pc = new RTCPeerConnection({ bundlePolicy: 'max-bundle' });
  pc.ontrack = e => { video.srcObject = e.streams[0] || new MediaStream([e.track]); };
  pc.ondatachannel = e => {
    dc = e.channel;
    dc.onopen = () => setStatus(state);
    dc.onclose = () => setStatus(state);
    dc.onmessage = ev => {
      try {
        const m = JSON.parse(ev.data);
        if (m.t === 'pong') stats.rtt = Math.round(performance.now() - m.ts);
      } catch (_) {}
    };
  };
  pc.onconnectionstatechange = () => {
    const s = pc.connectionState;
    if (s === 'connected') { retry = 0; setStatus('connected'); stage.focus(); }
    else if (s === 'failed' || s === 'closed') reconnect();
    else if (s === 'disconnected') setStatus('reconnecting', 'Conexión interrumpida…');
  };
  await pc.setRemoteDescription({ type: 'offer', sdp: offer.sdp });
  await pc.setLocalDescription(await pc.createAnswer());
  await waitIce(pc, 2000);
  await api(`/api/session/${sessionId}/answer`, { method: 'POST', body: JSON.stringify({ sdp: pc.localDescription.sdp }) });
}

function closePeer() {
  if (sessionId) {
    fetch(`/api/session/${sessionId}`, { method: 'DELETE', keepalive: true }).catch(() => {});
    sessionId = null;
  }
  if (dc) { dc.onclose = null; dc = null; }
  if (pc) { pc.onconnectionstatechange = null; pc.close(); pc = null; }
}

function reconnect(delay) {
  clearTimeout(retryTimer);
  closePeer();
  const d = delay ?? Math.min(10000, 500 * 2 ** retry++);
  setStatus('reconnecting', 'Reconectando…');
  retryTimer = setTimeout(() => connect().catch(onConnectError), d);
}

function onConnectError(e) {
  console.warn('conexión:', e);
  if (e.status === 401 || e.status === 403) {
    // Token caducado o inválido: la app padre debe enviar uno nuevo (dv:reconnect)
    setStatus('unauthorized', 'Sin autorización.\nEl token falta o ha caducado.');
    toParent({ type: 'dv:token-expired' });
    return;
  }
  setStatus('error', 'No se pudo conectar: ' + e.message);
  reconnect();
}

window.addEventListener('pagehide', closePeer);

// ---------- Envío de entrada ----------
const DROPPABLE = new Set(['tm', 'm', 'w', 'ping']);
function send(o) {
  if (!dc || dc.readyState !== 'open') return false;
  if (o.t !== 'ping' && !inputActive()) return false;
  // Red lenta: se descartan movimientos para no acumular latencia; nunca pulsar o soltar, que dejaría dedos pegados
  if (dc.bufferedAmount > 64 * 1024 && DROPPABLE.has(o.t)) { stats.dropped++; return false; }
  dc.send(JSON.stringify(o));
  stats.sent++;
  return true;
}

// Coordenadas 0..1 dentro de la imagen real (descuenta las bandas de object-fit: contain)
function norm(cx, cy) {
  const r = video.getBoundingClientRect(), vw = video.videoWidth, vh = video.videoHeight;
  if (!vw || !vh) return null;
  const s = Math.min(r.width / vw, r.height / vh), w = vw * s, h = vh * s;
  const ox = r.left + (r.width - w) / 2, oy = r.top + (r.height - h) / 2;
  const c = v => Math.min(1, Math.max(0, Math.round(v * 10000) / 10000));
  return { x: c((cx - ox) / w), y: c((cy - oy) / h) };
}

// Movimiento: como mucho un mensaje por fotograma de animación y por puntero
const pendingMoves = new Map();   // clave -> mensaje
function queueMove(key, msg) { pendingMoves.set(key, msg); }
function flushMoves() {
  for (const m of pendingMoves.values()) send(m);
  pendingMoves.clear();
  requestAnimationFrame(flushMoves);
}
requestAnimationFrame(flushMoves);
function flushKey(key) { const m = pendingMoves.get(key); if (m) { send(m); pendingMoves.delete(key); } }

// ---------- Táctil directo: cada dedo es un contacto real (multitouch) ----------
const direct = new Set();
function directDown(e) {
  const p = norm(e.clientX, e.clientY); if (!p) return;
  direct.add(e.pointerId);
  send({ t: 'td', id: e.pointerId, x: p.x, y: p.y });
}
function directMove(e) {
  if (!direct.has(e.pointerId)) return;
  const p = norm(e.clientX, e.clientY); if (!p) return;
  queueMove('t' + e.pointerId, { t: 'tm', id: e.pointerId, x: p.x, y: p.y });
}
function directUp(e, cancelled) {
  if (!direct.delete(e.pointerId)) return;
  flushKey('t' + e.pointerId);
  send({ t: cancelled ? 'tc' : 'tu', id: e.pointerId });
}

// ---------- Modo compatibilidad: gestos -> ratón + rueda (apps X11/Java sin táctil) ----------
//  1 dedo: toque = clic · arrastrar = arrastre con botón izq. · pulsación larga = clic derecho
//  2 dedos: pellizco = rueda (zoom) · mover juntos = arrastre con el botón ?pan= (0 izq, 1 central, 2 der)
const TAP_SLOP = 10, PAN_SLOP = 20, WHEEL_STEP = 40, LONG_MS = 500, PAN_BTN = Number(q.get('pan') || 0);
const touches = new Map();
let tState = 'idle', tStart = null, tTimer = null, tLast = null;
let lastDist = 0, startDist = 0, accum = 0, panning = false, panStart = null, lastCenter = null;
const pts2 = () => [...touches.values()];
const centerOf = p => ({ x: (p[0].x + p[1].x) / 2, y: (p[0].y + p[1].y) / 2 });
const distOf = p => Math.hypot(p[0].x - p[1].x, p[0].y - p[1].y);
function mouseAt(t, c, b) { const p = norm(c.x, c.y); if (p) send(b === undefined ? { t, x: p.x, y: p.y } : { t, x: p.x, y: p.y, b }); }

function compatDown(e) {
  touches.set(e.pointerId, { x: e.clientX, y: e.clientY });
  if (touches.size === 1) {
    tState = 'pending'; tStart = tLast = { x: e.clientX, y: e.clientY };
    clearTimeout(tTimer);
    tTimer = setTimeout(() => {
      if (tState !== 'pending') return;
      mouseAt('m', tStart); mouseAt('d', tStart, 2); mouseAt('u', tStart, 2);
      tState = 'long';
    }, LONG_MS);
  } else if (touches.size === 2) {
    clearTimeout(tTimer);
    if (tState === 'drag') mouseAt('u', tLast, 0);
    const p = pts2();
    tState = 'two'; lastDist = startDist = distOf(p); accum = 0; panning = false;
    panStart = lastCenter = centerOf(p);
  }
}
function compatMove(e) {
  const t = touches.get(e.pointerId); if (!t) return;
  t.x = e.clientX; t.y = e.clientY;
  if (tState === 'pending' && Math.hypot(t.x - tStart.x, t.y - tStart.y) > TAP_SLOP) {
    clearTimeout(tTimer);
    mouseAt('m', tStart); mouseAt('d', tStart, 0);
    tState = 'drag';
  }
  if (tState === 'drag') {
    tLast = { x: t.x, y: t.y };
    const p = norm(t.x, t.y); if (p) queueMove('m', { t: 'm', ...p });
  } else if (tState === 'two' && touches.size === 2) {
    const p = pts2(), c = centerOf(p), d = distOf(p);
    lastCenter = c;
    accum += d - lastDist; lastDist = d;
    const steps = Math.trunc(accum / WHEEL_STEP);
    if (steps) {
      accum -= steps * WHEEL_STEP;
      mouseAt('m', c);
      send({ t: 'w', dx: 0, dy: -steps * 100 });   // separar dedos = rueda arriba = acercar
    }
    // Arrastre solo si los dedos se mueven juntos (traslación), no al separarse/juntarse (pellizco)
    const shift = Math.hypot(c.x - panStart.x, c.y - panStart.y);
    if (!panning && shift > PAN_SLOP && Math.abs(d - startDist) < shift * 0.5) {
      panning = true; mouseAt('m', c); mouseAt('d', c, PAN_BTN);
    }
    if (panning) { const q2 = norm(c.x, c.y); if (q2) queueMove('m', { t: 'm', ...q2 }); }
  }
}
function compatUp(e, cancelled) {
  if (!touches.delete(e.pointerId)) return;
  flushKey('m');
  if (tState === 'pending' && touches.size === 0) {
    clearTimeout(tTimer);
    if (!cancelled) { mouseAt('m', tStart); mouseAt('d', tStart, 0); mouseAt('u', tStart, 0); }
    tState = 'idle';
  } else if (tState === 'drag' && touches.size === 0) {
    mouseAt('u', { x: e.clientX, y: e.clientY }, 0); tState = 'idle';
  } else if (tState === 'long') {
    if (touches.size === 0) tState = 'idle';
  } else if (tState === 'two') {
    if (panning) mouseAt('u', lastCenter, PAN_BTN);
    panning = false;
    tState = touches.size === 0 ? 'idle' : 'ignore';
  } else if (tState === 'ignore' && touches.size === 0) {
    tState = 'idle';
  }
}

function setCompat(on) {
  // Soltar lo que haya en curso antes de cambiar de modo
  for (const id of [...direct]) directUp({ pointerId: id }, true);
  touches.clear(); tState = 'idle';
  compat = on;
}
setCompat(compat);

// ---------- Eventos de puntero ----------
const isTouch = e => e.pointerType === 'touch' || e.pointerType === 'pen';
stage.addEventListener('pointerdown', e => {
  e.preventDefault();
  stage.focus();
  stage.setPointerCapture(e.pointerId);
  if (isTouch(e)) return compat ? compatDown(e) : directDown(e);
  const p = norm(e.clientX, e.clientY); if (!p) return;
  if (e.button <= 2) send({ t: 'd', x: p.x, y: p.y, b: e.button });
});
stage.addEventListener('pointermove', e => {
  if (isTouch(e)) return compat ? compatMove(e) : directMove(e);
  const p = norm(e.clientX, e.clientY); if (p) queueMove('m', { t: 'm', ...p });
});
const up = cancelled => e => {
  if (isTouch(e)) return compat ? compatUp(e, cancelled) : directUp(e, cancelled);
  flushKey('m');
  const p = norm(e.clientX, e.clientY); if (!p) return;
  if (e.button <= 2) send({ t: 'u', x: p.x, y: p.y, b: e.button });
};
stage.addEventListener('pointerup', up(false));
stage.addEventListener('pointercancel', up(true));
stage.addEventListener('wheel', e => {
  e.preventDefault();
  const k = e.deltaMode === 1 ? 33 : e.deltaMode === 2 ? 600 : 1;   // líneas/páginas -> píxeles
  send({ t: 'w', dx: e.deltaX * k, dy: e.deltaY * k });
}, { passive: false });
stage.addEventListener('contextmenu', e => e.preventDefault());

// ---------- Teclado ----------
stage.addEventListener('keydown', e => {
  if (!inputActive() || !e.code) return;
  e.preventDefault();
  if (!e.repeat) send({ t: 'kd', c: e.code });     // la autorrepetición la hace el host
});
stage.addEventListener('keyup', e => {
  if (!inputActive() || !e.code) return;
  e.preventDefault();
  send({ t: 'ku', c: e.code });
});
// Al perder el foco no llegan los keyup: soltar todo en el host
window.addEventListener('blur', () => send({ t: 'ra' }));
document.addEventListener('visibilitychange', () => { if (document.hidden) send({ t: 'ra' }); });

// ---------- Barra ----------
$('btn-full').addEventListener('click', () => {
  if (document.fullscreenElement) document.exitFullscreen();
  else document.documentElement.requestFullscreen?.().catch(() => {});
});

// ---------- Estadísticas ----------
setInterval(async () => {
  send({ t: 'ping', ts: performance.now() });
  if (!pc) return;
  const r = await pc.getStats();
  r.forEach(s => {
    if (s.type === 'inbound-rtp' && s.kind === 'video') {
      stats.fps = s.framesPerSecond || (s.framesDecoded - stats.lastFrames) / 2;
      stats.lastFrames = s.framesDecoded;
      stats.kbps = Math.round((s.bytesReceived - stats.lastBytes) * 8 / 2000);
      stats.lastBytes = s.bytesReceived;
      stats.jitterMs = Math.round((s.jitterBufferDelay / Math.max(1, s.jitterBufferEmittedCount)) * 1000);
    }
  });
  const out = { type: 'dv:stats', rtt: stats.rtt, fps: Math.round(stats.fps || 0), kbps: stats.kbps, jitterMs: stats.jitterMs,
                width: video.videoWidth, height: video.videoHeight, input: inputActive(), compat };
  toParent(out);
  if (DEBUG) {
    hud.textContent = `estado ${state} · ${out.width}x${out.height} · ${out.fps} fps · ${out.kbps} kbit/s\n` +
      `RTT entrada ${out.rtt ?? '-'} ms · jitter buffer ${out.jitterMs ?? '-'} ms\n` +
      `entrada ${out.input ? 'sí' : 'no'} · compat ${compat ? 'sí' : 'no'} · enviados ${stats.sent} · descartados ${stats.dropped}`;
  }
}, 2000);

// ---------- Arranque ----------
(async () => {
  try { cfg = await (await fetch('/api/client-config')).json(); } catch (_) {}
  setCompat(compatForced ?? cfg.touch_mode === 'mouse');
  toParent({ type: 'dv:ready' });
  scheduleExpiryWarning();
  if (cfg.auth === 'jwt' && !token) {
    setStatus('unauthorized', 'Esperando token…');   // la app padre lo enviará con dv:reconnect
    toParent({ type: 'dv:token-expired' });
    return;
  }
  connect().catch(onConnectError);
})();
