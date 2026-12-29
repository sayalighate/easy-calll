// WebSocket client for the signaling server, with automatic reconnect.

/** Errors after which reconnecting cannot help. */
const FATAL = new Set(['not_found', 'not_open', 'full', 'closed']);

export class Signaling {
  /**
   * @param {object} opts
   * @param {string} opts.url       ws(s):// URL of /ws/{id}
   * @param {string} opts.name      display name
   * @param {string} [opts.hostKey] host key, lets the host enter early
   * @param {Function} [opts.WebSocketImpl]
   * @param {Function} [opts.setTimer] for tests
   */
  constructor({ url, name, hostKey, WebSocketImpl = globalThis.WebSocket, setTimer = setTimeout }) {
    this.url = url;
    this.name = name;
    this.hostKey = hostKey || undefined;
    this.WebSocketImpl = WebSocketImpl;
    this.setTimer = setTimer;
    this.handlers = new Map();
    this.ws = null;
    this.stopped = false;
    this.attempt = 0;
    this.joined = false;
  }

  on(type, fn) {
    if (!this.handlers.has(type)) this.handlers.set(type, []);
    this.handlers.get(type).push(fn);
    return this;
  }

  emit(type, payload) {
    for (const fn of this.handlers.get(type) || []) fn(payload);
  }

  connect() {
    this.stopped = false;
    const ws = new this.WebSocketImpl(this.url);
    this.ws = ws;
    ws.onopen = () => {
      this.send({ type: 'join', name: this.name, host_key: this.hostKey });
    };
    ws.onmessage = (event) => {
      let msg;
      try {
        msg = JSON.parse(event.data);
      } catch {
        return;
      }
      if (msg.type === 'welcome') {
        this.attempt = 0;
        this.joined = true;
      }
      if (msg.type === 'error' && FATAL.has(msg.code)) this.stopped = true;
      if (msg.type === 'closed') this.stopped = true;
      this.emit(msg.type, msg);
    };
    ws.onclose = () => {
      if (this.ws !== ws) return;
      this.ws = null;
      const wasJoined = this.joined;
      this.joined = false;
      if (this.stopped) {
        this.emit('ended', {});
        return;
      }
      this.emit('reconnecting', { wasJoined });
      this.attempt += 1;
      this.setTimer(() => {
        if (!this.stopped) this.connect();
      }, backoffMs(this.attempt));
    };
  }

  send(msg) {
    if (this.ws && this.ws.readyState === 1) {
      this.ws.send(JSON.stringify(msg));
      return true;
    }
    return false;
  }

  signal(to, data) {
    return this.send({ type: 'signal', to, data });
  }

  media(audio, video) {
    return this.send({ type: 'media', audio, video });
  }

  chat(text) {
    return this.send({ type: 'chat', text });
  }

  /** Leave on purpose: no reconnect. */
  close() {
    this.stopped = true;
    if (this.ws) {
      this.send({ type: 'leave' });
      this.ws.close();
    }
  }
}

/** 0.5s, 1s, 2s, 4s ... capped at 10s. */
export function backoffMs(attempt) {
  return Math.min(10000, 500 * 2 ** Math.max(0, attempt - 1));
}
