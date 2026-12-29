// Pure helpers shared by the UI. No DOM access, so they run under Node tests.

export const ID_LEN = 10;
const ID_ALPHABET = 'abcdefghjkmnpqrstuvwxyz23456789';

/** Canonical room id from user input (any case, spaces or dashes), or null. */
export function normalizeId(input) {
  if (typeof input !== 'string') return null;
  const id = input.replace(/[\s-]/g, '').toLowerCase();
  if (id.length !== ID_LEN) return null;
  for (const ch of id) if (!ID_ALPHABET.includes(ch)) return null;
  return id;
}

/** Accept a bare id, a formatted id, or a full room link. */
export function parseRoomInput(input) {
  if (typeof input !== 'string') return null;
  const text = input.trim();
  const match = text.match(/\/r\/([A-Za-z0-9-]+)\/?(?:[?#].*)?$/);
  return normalizeId(match ? match[1] : text);
}

/** "abcdefghjk" -> "abcde-fghjk" for easier reading aloud. */
export function formatId(id) {
  return id && id.length === ID_LEN ? `${id.slice(0, 5)}-${id.slice(5)}` : id;
}

/** Absolute link to a room, relative to the app base URL. */
export function roomLink(baseUrl, id) {
  return new URL(`r/${id}`, baseUrl).href;
}

/** WebSocket URL for a room, relative to the app base URL. */
export function wsUrl(baseUrl, id) {
  const url = new URL(`ws/${id}`, baseUrl);
  url.protocol = url.protocol === 'https:' ? 'wss:' : 'ws:';
  return url.href;
}

/** Room id from the current path, given the base path ("/call/" or "/"). */
export function roomIdFromPath(pathname, basePath) {
  if (!pathname.startsWith(basePath)) return null;
  const rest = pathname.slice(basePath.length);
  const match = rest.match(/^r\/([^/]+)\/?$/);
  return match ? normalizeId(decodeURIComponent(match[1])) : null;
}

/** Up to two initials for an avatar. */
export function initials(name) {
  const parts = String(name || '').trim().split(/\s+/).filter(Boolean);
  if (parts.length === 0) return '?';
  const chars = parts.length === 1 ? [...parts[0]].slice(0, 2) : [[...parts[0]][0], [...parts[parts.length - 1]][0]];
  return chars.join('').toUpperCase();
}

/** Human countdown: "2d 3h", "1:02:03", "12:03", "0:05". */
export function formatCountdown(totalSeconds) {
  const s = Math.max(0, Math.floor(totalSeconds));
  const days = Math.floor(s / 86400);
  const hours = Math.floor((s % 86400) / 3600);
  const minutes = Math.floor((s % 3600) / 60);
  const seconds = s % 60;
  const pad = (n) => String(n).padStart(2, '0');
  if (days > 0) return `${days}d ${hours}h`;
  if (hours > 0) return `${hours}:${pad(minutes)}:${pad(seconds)}`;
  return `${minutes}:${pad(seconds)}`;
}

/** Value of <input type="datetime-local"> to unix seconds, or null if empty/invalid. */
export function localInputToUnix(value) {
  if (!value) return null;
  const ms = new Date(value).getTime();
  return Number.isFinite(ms) ? Math.floor(ms / 1000) : null;
}

/** Unix seconds to a value for <input type="datetime-local"> in local time. */
export function unixToLocalInput(unix) {
  const d = new Date(unix * 1000);
  const pad = (n) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

/** Milliseconds to add to Date.now() to get server time. */
export function clockOffsetMs(serverTimeSec, localNowMs) {
  return serverTimeSec * 1000 - localNowMs;
}

/** Seconds until a room opens for guests (0 if open). */
export function secondsUntilOpen(startsAt, serverNowSec, earlyJoinSec = 300) {
  if (startsAt == null) return 0;
  return Math.max(0, startsAt - earlyJoinSec - serverNowSec);
}

/** Display name: trimmed, max 32 characters. */
export function cleanName(name) {
  return [...String(name || '').trim()].slice(0, 32).join('');
}

/** Short local time like "14:05". */
export function formatTime(unixSec, locale) {
  return new Date(unixSec * 1000).toLocaleTimeString(locale, { hour: '2-digit', minute: '2-digit' });
}

/** Date and time like "Tue, 30 Dec, 14:05". */
export function formatDateTime(unixSec, locale) {
  return new Date(unixSec * 1000).toLocaleString(locale, {
    weekday: 'short', day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit',
  });
}
