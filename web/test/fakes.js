// Test doubles for browser APIs used by the client.

export class FakeTrack {
  constructor(kind) {
    this.kind = kind;
    this.enabled = true;
    this.stopped = false;
  }
  stop() {
    this.stopped = true;
  }
}

export class FakeStream {
  constructor(tracks = []) {
    this.tracks = [...tracks];
  }
  getTracks() {
    return [...this.tracks];
  }
  getAudioTracks() {
    return this.tracks.filter((t) => t.kind === 'audio');
  }
  getVideoTracks() {
    return this.tracks.filter((t) => t.kind === 'video');
  }
  addTrack(t) {
    this.tracks.push(t);
  }
  removeTrack(t) {
    this.tracks = this.tracks.filter((x) => x !== t);
  }
}

class FakeSender {
  constructor(track) {
    this.track = track;
  }
  async replaceTrack(track) {
    this.track = track;
  }
  setStreams() {}
}

class FakeTransceiver {
  constructor(kind, track, direction) {
    this.kind = kind;
    this.direction = direction;
    this.sender = new FakeSender(track);
    this.receiver = { track: new FakeTrack(kind) };
  }
}

export class FakePC {
  static instances = [];
  constructor(config) {
    this.config = config;
    this.transceivers = [];
    this.localDescription = null;
    this.remoteDescription = null;
    this.candidates = [];
    this.closed = false;
    this.connectionState = 'new';
    this.restarted = 0;
    FakePC.instances.push(this);
  }
  addTransceiver(trackOrKind, init = {}) {
    const kind = typeof trackOrKind === 'string' ? trackOrKind : trackOrKind.kind;
    const track = typeof trackOrKind === 'string' ? null : trackOrKind;
    const t = new FakeTransceiver(kind, track, init.direction || 'sendrecv');
    this.transceivers.push(t);
    return t;
  }
  getTransceivers() {
    return this.transceivers;
  }
  async createOffer(options) {
    return { type: 'offer', sdp: `offer:${this.transceivers.length}`, options };
  }
  async createAnswer() {
    return { type: 'answer', sdp: 'answer' };
  }
  async setLocalDescription(d) {
    this.localDescription = d;
  }
  async setRemoteDescription(d) {
    this.remoteDescription = d;
    if (d.type === 'offer' && this.transceivers.length === 0) {
      this.addTransceiver('audio', { direction: 'recvonly' });
      this.addTransceiver('video', { direction: 'recvonly' });
    }
  }
  async addIceCandidate(c) {
    this.candidates.push(c);
  }
  restartIce() {
    this.restarted += 1;
  }
  close() {
    this.closed = true;
  }
}

/** Records what the call layer sends; lets tests emit server messages. */
export class FakeSignaling {
  constructor() {
    this.handlers = new Map();
    this.sent = [];
  }
  on(type, fn) {
    if (!this.handlers.has(type)) this.handlers.set(type, []);
    this.handlers.get(type).push(fn);
    return this;
  }
  emit(type, msg) {
    for (const fn of this.handlers.get(type) || []) fn(msg);
  }
  signal(to, data) {
    this.sent.push({ type: 'signal', to, data });
    return true;
  }
  media(audio, video) {
    this.sent.push({ type: 'media', audio, video });
    return true;
  }
  chat(text) {
    this.sent.push({ type: 'chat', text });
    return true;
  }
}

export class FakeWebSocket {
  static instances = [];
  constructor(url) {
    this.url = url;
    this.readyState = 0;
    this.sent = [];
    this.closed = false;
    FakeWebSocket.instances.push(this);
  }
  open() {
    this.readyState = 1;
    this.onopen && this.onopen();
  }
  receive(obj) {
    this.onmessage && this.onmessage({ data: typeof obj === 'string' ? obj : JSON.stringify(obj) });
  }
  send(data) {
    this.sent.push(JSON.parse(data));
  }
  close() {
    this.closed = true;
    this.readyState = 3;
    this.onclose && this.onclose({ code: 1000 });
  }
  /** Simulate the server or network dropping the connection. */
  drop() {
    this.readyState = 3;
    this.onclose && this.onclose({ code: 1006 });
  }
}

/** Let pending promise callbacks run. */
export const flush = () => new Promise((r) => setTimeout(r, 0));
