// UI controller: routing, lobby, call screen and chat.

import { Api, HostKeys } from './api.js';
import { Signaling } from './signaling.js';
import { Call } from './call.js';
import { ChatLog, prepareChat, renderMessage } from './chat.js';
import {
  cleanName, clockOffsetMs, formatCountdown, formatDateTime, formatId, formatTime,
  initials, localInputToUnix, parseRoomInput, roomIdFromPath, roomLink,
  secondsUntilOpen, unixToLocalInput, wsUrl,
} from './util.js';

const BASE = document.baseURI;
const BASE_PATH = new URL(BASE).pathname;
const api = new Api(BASE);
const hostKeys = new HostKeys(window.localStorage);
const NAME_KEY = 'easycall:name';

const $ = (id) => document.getElementById(id);
const views = ['view-home', 'view-lobby', 'view-missing', 'view-call'];

function show(viewId) {
  for (const v of views) $(v).hidden = v !== viewId;
  window.scrollTo(0, 0);
}

let toastTimer = null;
function toast(text, ms = 2600) {
  const el = $('toast');
  el.textContent = text;
  el.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (el.hidden = true), ms);
}

function savedName() {
  try {
    return localStorage.getItem(NAME_KEY) || '';
  } catch {
    return '';
  }
}

function saveName(name) {
  try {
    localStorage.setItem(NAME_KEY, name);
  } catch {
    // ignore
  }
}

async function copyText(text) {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
}

async function shareLink(link, title) {
  if (navigator.share) {
    try {
      await navigator.share({ title: title || 'easy-call room', text: 'Join my call', url: link });
      return;
    } catch (err) {
      if (err && err.name === 'AbortError') return;
    }
  }
  toast((await copyText(link)) ? 'Link copied' : link, 4000);
}

function navigate(path, replace = false) {
  const url = new URL(path, BASE).href;
  if (replace) history.replaceState(null, '', url);
  else history.pushState(null, '', url);
  route();
}

// ---------------------------------------------------------------- routing

let lobbyTimer = null;
let session = null;

function route() {
  clearInterval(lobbyTimer);
  if (session) return; // stay in the call; leaving is explicit
  const id = roomIdFromPath(location.pathname, BASE_PATH);
  if (id) openLobby(id);
  else showHome();
}

document.addEventListener('click', (e) => {
  const a = e.target.closest('a[data-nav]');
  if (!a || e.metaKey || e.ctrlKey) return;
  e.preventDefault();
  navigate(a.getAttribute('href'));
});
window.addEventListener('popstate', route);

// ---------------------------------------------------------------- home

function showHome() {
  document.title = 'easy-call';
  show('view-home');
}

$('create-schedule-toggle').addEventListener('change', (e) => {
  const on = e.target.checked;
  $('create-when-field').hidden = !on;
  if (on && !$('create-when').value) {
    const inOneHour = Math.ceil(Date.now() / 1000 / 900) * 900 + 3600;
    $('create-when').value = unixToLocalInput(inOneHour);
  }
  $('create-when').min = unixToLocalInput(Math.floor(Date.now() / 1000));
});

$('create-form').addEventListener('submit', async (e) => {
  e.preventDefault();
  const btn = $('create-btn');
  const scheduled = $('create-schedule-toggle').checked;
  const startsAt = scheduled ? localInputToUnix($('create-when').value) : null;
  if (scheduled && !startsAt) return toast('Pick a start time');
  btn.disabled = true;
  try {
    const room = await api.createRoom({ title: $('create-title').value.trim(), startsAt });
    hostKeys.set(room.id, room.host_key);
    $('create-form').reset();
    $('create-when-field').hidden = true;
    navigate(`r/${room.id}`);
    toast('Room created. Share the link to invite people.');
  } catch (err) {
    toast(err.message);
  } finally {
    btn.disabled = false;
  }
});

$('join-form').addEventListener('submit', (e) => {
  e.preventDefault();
  const id = parseRoomInput($('join-input').value);
  if (!id) return toast('Enter a valid room ID or link');
  $('join-input').value = '';
  navigate(`r/${id}`);
});

// ---------------------------------------------------------------- lobby

let lobby = null; // { id, room, offsetMs, hostKey }

async function openLobby(id) {
  show('view-lobby');
  $('lobby-id').textContent = formatId(id);
  $('lobby-title').textContent = 'Loading…';
  $('enter-btn').disabled = true;
  $('lobby-wait').hidden = true;
  $('name-input').value = savedName();
  const link = roomLink(BASE, id);
  $('lobby-link').value = link;
  $('share-link').hidden = !navigator.share;

  let room;
  try {
    room = await api.getRoom(id);
  } catch (err) {
    $('missing-text').textContent = err.status === 404
      ? 'This room does not exist, was deleted, or has expired.'
      : err.message;
    show('view-missing');
    return;
  }
  const hostKey = hostKeys.get(id);
  lobby = { id, room, offsetMs: clockOffsetMs(room.server_time, Date.now()), hostKey };
  renderLobby();
  lobbyTimer = setInterval(tickLobby, 1000);
}

function serverNow() {
  return Math.floor((Date.now() + (lobby ? lobby.offsetMs : 0)) / 1000);
}

function renderLobby() {
  const { id, room, hostKey } = lobby;
  const title = room.title || `Room ${formatId(id)}`;
  document.title = `${title} · easy-call`;
  $('lobby-title').textContent = title;
  $('lobby-host-badge').hidden = !hostKey;
  $('host-tools').hidden = !hostKey;
  if (hostKey) {
    $('re-title').value = room.title || '';
    $('re-when').value = room.starts_at ? unixToLocalInput(room.starts_at) : '';
  }
  $('lobby-schedule').hidden = !room.starts_at;
  if (room.starts_at) $('lobby-schedule-text').textContent = `Starts ${formatDateTime(room.starts_at)}`;
  tickLobby();
}

function tickLobby() {
  if (!lobby) return;
  const wait = secondsUntilOpen(lobby.room.starts_at, serverNow());
  const isHost = Boolean(lobby.hostKey);
  const blocked = wait > 0 && !isHost;
  $('enter-btn').disabled = blocked;
  $('lobby-wait').hidden = wait === 0;
  if (wait > 0) {
    $('lobby-wait').textContent = isHost
      ? `Guests can join in ${formatCountdown(wait)}. You can enter now as host.`
      : `Opens in ${formatCountdown(wait)}`;
  }
}

$('copy-link').addEventListener('click', async () => {
  toast((await copyText($('lobby-link').value)) ? 'Link copied' : 'Copy failed. Select the link and copy it.');
});
$('share-link').addEventListener('click', () => shareLink($('lobby-link').value, lobby && lobby.room.title));

$('reschedule-form').addEventListener('submit', async (e) => {
  e.preventDefault();
  if (!lobby) return;
  try {
    const room = await api.updateRoom(lobby.id, lobby.hostKey, {
      title: $('re-title').value.trim(),
      startsAt: localInputToUnix($('re-when').value),
    });
    lobby.room = room;
    lobby.offsetMs = clockOffsetMs(room.server_time, Date.now());
    renderLobby();
    toast('Saved');
  } catch (err) {
    toast(err.message);
  }
});

$('delete-room').addEventListener('click', async () => {
  if (!lobby || !confirm('Delete this room? Anyone in it will be disconnected.')) return;
  try {
    await api.deleteRoom(lobby.id, lobby.hostKey);
  } catch (err) {
    if (err.status !== 404) return toast(err.message);
  }
  hostKeys.remove(lobby.id);
  lobby = null;
  navigate('./', true);
  toast('Room deleted');
});

$('name-form').addEventListener('submit', (e) => {
  e.preventDefault();
  if (!lobby || $('enter-btn').disabled) return;
  const name = cleanName($('name-input').value);
  saveName(name);
  enterCall(name || 'Guest');
});

// ---------------------------------------------------------------- call

const AUDIO_CONSTRAINTS = { echoCancellation: true, noiseSuppression: true, autoGainControl: true };

async function enterCall(name) {
  const btn = $('enter-btn');
  btn.disabled = true;
  let localStream;
  try {
    localStream = await navigator.mediaDevices.getUserMedia({ audio: AUDIO_CONSTRAINTS, video: false });
  } catch (err) {
    btn.disabled = false;
    const denied = err && (err.name === 'NotAllowedError' || err.name === 'SecurityError');
    toast(denied ? 'Microphone access is needed. Allow it in your browser settings.' : 'No microphone found.', 5000);
    return;
  }
  const iceServers = await api.iceServers();
  clearInterval(lobbyTimer);

  const { id, room, hostKey } = lobby;
  const signaling = new Signaling({ url: wsUrl(BASE, id), name, hostKey });
  const chat = new ChatLog();
  const call = new Call({ signaling, iceServers, localStream, onChange: renderGrid });
  session = {
    id, room, name, signaling, call, chat,
    startedAt: Date.now(), timer: null, wakeLock: null,
    facing: 'user', camBusy: false,
  };

  $('call-title').textContent = room.title || formatId(id);
  $('chat-list').replaceChildren();
  $('chat-empty').hidden = false;
  setChatOpen(false);
  setMicButton(true);
  setCamButton(false);
  $('ctl-cam').hidden = !navigator.mediaDevices;
  $('ctl-flip').hidden = true;
  show('view-call');
  setBanner('Connecting…');
  renderGrid(call.peers);

  signaling
    .on('welcome', () => {
      setBanner(null);
      renderGrid(call.peers);
    })
    .on('reconnecting', () => setBanner('Connection lost. Reconnecting…'))
    .on('chat', (m) => addChat(m))
    .on('error', (m) => onServerError(m))
    .on('closed', () => endCall('The host ended this room.'))
    .on('ended', () => {
      if (session) endCall(null);
    });
  signaling.connect();

  session.timer = setInterval(updateTimer, 1000);
  requestWakeLock();
}

function onServerError({ code, message }) {
  const messages = {
    not_found: 'This room no longer exists.',
    not_open: 'This room has not started yet.',
    full: 'This room is full.',
    rate_limited: 'You are sending messages too fast.',
    bad_chat: 'Message is empty or too long.',
  };
  const text = messages[code] || message || 'Something went wrong.';
  if (code === 'not_found' || code === 'not_open' || code === 'full') endCall(text);
  else toast(text);
}

function endCall(reason) {
  if (!session) return;
  const s = session;
  session = null;
  clearInterval(s.timer);
  s.signaling.close();
  s.call.hangUp();
  releaseWakeLock(s);
  setChatOpen(false);
  $('grid').replaceChildren();
  tiles.clear();
  if (reason) toast(reason, 4000);
  route();
}

$('ctl-leave').addEventListener('click', () => endCall('You left the call.'));
window.addEventListener('pagehide', () => {
  if (session) session.signaling.close();
});

function setBanner(text) {
  $('banner').hidden = !text;
  $('banner').textContent = text || '';
}

function updateTimer() {
  if (!session) return;
  $('call-timer').textContent = formatCountdown((Date.now() - session.startedAt) / 1000);
}

$('ctl-mic').addEventListener('click', () => {
  if (!session) return;
  const on = !session.call.micOn;
  session.call.setMic(on);
  setMicButton(on);
});

function setMicButton(on) {
  const btn = $('ctl-mic');
  btn.setAttribute('aria-pressed', String(on));
  btn.setAttribute('aria-label', on ? 'Mute microphone' : 'Unmute microphone');
  btn.querySelector('use').setAttribute('href', on ? '#i-mic' : '#i-mic-off');
}

// ---------------------------------------------------------------- camera

const VIDEO_CONSTRAINTS = {
  width: { ideal: 640 },
  height: { ideal: 480 },
  frameRate: { ideal: 24, max: 30 },
};

async function openCamera(facing) {
  const stream = await navigator.mediaDevices.getUserMedia({
    video: { ...VIDEO_CONSTRAINTS, facingMode: { ideal: facing } },
    audio: false,
  });
  return stream.getVideoTracks()[0];
}

async function hasMultipleCameras() {
  try {
    const devices = await navigator.mediaDevices.enumerateDevices();
    return devices.filter((d) => d.kind === 'videoinput').length > 1;
  } catch {
    return false;
  }
}

$('ctl-cam').addEventListener('click', async () => {
  if (!session || session.camBusy) return;
  const s = session;
  s.camBusy = true;
  try {
    if (s.call.videoTrack) {
      await s.call.setVideoTrack(null);
      setCamButton(false);
      $('ctl-flip').hidden = true;
    } else {
      const track = await openCamera(s.facing);
      if (session !== s) {
        track.stop();
        return;
      }
      track.addEventListener('ended', () => {
        if (session === s && s.call.videoTrack === track) {
          s.call.setVideoTrack(null);
          setCamButton(false);
        }
      });
      await s.call.setVideoTrack(track);
      setCamButton(true);
      $('ctl-flip').hidden = !(await hasMultipleCameras());
    }
  } catch (err) {
    const denied = err && (err.name === 'NotAllowedError' || err.name === 'SecurityError');
    toast(denied ? 'Camera access is blocked. Allow it in your browser settings.' : 'Camera not available.', 4000);
  } finally {
    s.camBusy = false;
    renderGrid(s.call.peers);
  }
});

$('ctl-flip').addEventListener('click', async () => {
  if (!session || session.camBusy || !session.call.videoTrack) return;
  const s = session;
  s.camBusy = true;
  const next = s.facing === 'user' ? 'environment' : 'user';
  try {
    // Some phones cannot open two cameras at once: stop the current one first.
    s.call.videoTrack.stop();
    const track = await openCamera(next);
    s.facing = next;
    await s.call.setVideoTrack(track);
  } catch {
    toast('Could not switch camera');
    try {
      await s.call.setVideoTrack(await openCamera(s.facing));
    } catch {
      await s.call.setVideoTrack(null);
      setCamButton(false);
    }
  } finally {
    s.camBusy = false;
    renderGrid(s.call.peers);
  }
});

function setCamButton(on) {
  const btn = $('ctl-cam');
  btn.setAttribute('aria-pressed', String(on));
  btn.setAttribute('aria-label', on ? 'Turn camera off' : 'Turn camera on');
  btn.querySelector('use').setAttribute('href', on ? '#i-cam' : '#i-cam-off');
}

$('call-share').addEventListener('click', () => {
  if (session) shareLink(roomLink(BASE, session.id), session.room.title);
});

async function requestWakeLock() {
  try {
    if (navigator.wakeLock && session) session.wakeLock = await navigator.wakeLock.request('screen');
  } catch {
    // not supported or denied
  }
}

function releaseWakeLock(s) {
  try {
    if (s.wakeLock) s.wakeLock.release();
  } catch {
    // ignore
  }
}

document.addEventListener('visibilitychange', () => {
  if (document.visibilityState === 'visible' && session) requestWakeLock();
});

// ---------------------------------------------------------------- tiles

const tiles = new Map(); // key -> element

function makeTile(key) {
  const el = $('tile-template').content.firstElementChild.cloneNode(true);
  tiles.set(key, el);
  return el;
}

function renderGrid(peers) {
  if (!session) return;
  const grid = $('grid');
  const wanted = ['self', ...peers.keys()];

  for (const [key, el] of tiles) {
    if (!wanted.includes(key)) {
      el.remove();
      tiles.delete(key);
    }
  }

  const self = tiles.get('self') || makeTile('self');
  self.classList.add('self');
  self.classList.toggle('rear', session.facing === 'environment');
  const camTrack = session.call.videoTrack;
  if (!session.selfStream || session.selfStream.getVideoTracks()[0] !== camTrack) {
    session.selfStream = camTrack ? new MediaStream([camTrack]) : null;
  }
  fillTile(self, {
    name: `${session.name} (you)`,
    audio: session.call.micOn,
    video: Boolean(camTrack),
    stream: session.selfStream,
    connecting: false,
  });
  const ordered = [self];
  for (const [id, p] of peers) {
    const el = tiles.get(id) || makeTile(id);
    fillTile(el, {
      name: p.info.name,
      audio: p.info.audio,
      video: p.info.video,
      stream: p.stream,
      connecting: p.state !== 'connected',
    });
    ordered.push(el);
  }
  // Put remote people first so they get the large tile.
  if (ordered.length > 1) ordered.push(ordered.shift());
  ordered.forEach((el, i) => {
    if (grid.children[i] !== el) grid.insertBefore(el, grid.children[i] || null);
  });
  grid.dataset.count = String(ordered.length);
  $('call-count').textContent = String(ordered.length);
}

function fillTile(el, { name, audio, video, stream, connecting }) {
  el.querySelector('.name').textContent = name;
  el.querySelector('.avatar span').textContent = initials(name);
  el.querySelector('.muted-icon').hidden = audio;
  el.classList.toggle('connecting', connecting);
  const hasVideo = Boolean(video && stream && stream.getVideoTracks().length);
  el.classList.toggle('has-video', hasVideo);
  const v = el.querySelector('video');
  if (el.classList.contains('self')) v.muted = true;
  if ((stream || null) !== (v.srcObject || null)) {
    v.srcObject = stream || null;
    if (stream) v.play().catch(() => {});
  }
}

// ---------------------------------------------------------------- chat

function setChatOpen(open) {
  $('chat').hidden = !open;
  $('ctl-chat').setAttribute('aria-pressed', String(!open));
  if (session) {
    session.chat.setOpen(open);
    $('chat-unread').hidden = session.chat.unread === 0;
  } else {
    $('chat-unread').hidden = true;
  }
  if (open) {
    const list = $('chat-list');
    list.scrollTop = list.scrollHeight;
    setTimeout(() => $('chat-input').focus(), 50);
  }
}

$('ctl-chat').addEventListener('click', () => setChatOpen($('chat').hidden));
$('chat-close').addEventListener('click', () => setChatOpen(false));

$('chat-form').addEventListener('submit', (e) => {
  e.preventDefault();
  if (!session) return;
  const text = prepareChat($('chat-input').value);
  if (!text) return;
  if (session.signaling.chat(text)) $('chat-input').value = '';
  else toast('Not connected');
});

function addChat(msg) {
  if (!session) return;
  const list = $('chat-list');
  const prev = session.chat.messages.at(-1);
  const entry = session.chat.add(msg, session.call.selfId);
  const grouped = Boolean(prev && prev.from === entry.from && entry.ts - prev.ts < 120);
  const nearBottom = list.scrollHeight - list.scrollTop - list.clientHeight < 80;
  list.append(renderMessage(document, entry, formatTime(entry.ts), grouped));
  if (list.children.length > session.chat.max) list.firstElementChild.remove();
  $('chat-empty').hidden = true;
  if (nearBottom || entry.mine) list.scrollTop = list.scrollHeight;
  $('chat-unread').hidden = session.chat.unread === 0;
}

// ---------------------------------------------------------------- start

route();
