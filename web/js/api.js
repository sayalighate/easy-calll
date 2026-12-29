// Small client for the REST API. Paths are relative to the app base URL so
// the app works at "/" or under a prefix such as "/call/".

export const FALLBACK_ICE = [{ urls: 'stun:stun.l.google.com:19302' }];

export class ApiError extends Error {
  constructor(status, message) {
    super(message);
    this.status = status;
  }
}

export class Api {
  constructor(baseUrl, fetchImpl = globalThis.fetch.bind(globalThis)) {
    this.base = baseUrl;
    this.fetch = fetchImpl;
  }

  async request(method, path, { body, hostKey } = {}) {
    const headers = {};
    if (body !== undefined) headers['content-type'] = 'application/json';
    if (hostKey) headers['x-host-key'] = hostKey;
    let res;
    try {
      res = await this.fetch(new URL(path, this.base).href, {
        method,
        headers,
        body: body === undefined ? undefined : JSON.stringify(body),
        cache: 'no-store',
      });
    } catch {
      throw new ApiError(0, 'Network error. Check your connection.');
    }
    if (res.status === 204) return null;
    let data = null;
    try {
      data = await res.json();
    } catch {
      data = null;
    }
    if (!res.ok) throw new ApiError(res.status, (data && data.error) || `Request failed (${res.status})`);
    return data;
  }

  createRoom({ title, startsAt } = {}) {
    return this.request('POST', 'api/rooms', { body: { title: title || null, starts_at: startsAt ?? null } });
  }

  getRoom(id) {
    return this.request('GET', `api/rooms/${encodeURIComponent(id)}`);
  }

  updateRoom(id, hostKey, { title, startsAt }) {
    return this.request('PATCH', `api/rooms/${encodeURIComponent(id)}`, {
      hostKey,
      body: { title: title || null, starts_at: startsAt ?? null },
    });
  }

  deleteRoom(id, hostKey) {
    return this.request('DELETE', `api/rooms/${encodeURIComponent(id)}`, { hostKey });
  }

  /** STUN/TURN servers from the server, or a public STUN fallback. */
  async iceServers() {
    try {
      const data = await this.request('GET', 'api/ice');
      if (data && Array.isArray(data.ice_servers) && data.ice_servers.length) return data.ice_servers;
    } catch {
      // fall through
    }
    return FALLBACK_ICE;
  }
}

/** Host keys are kept on this device only, one per room. */
export class HostKeys {
  constructor(storage) {
    this.storage = storage;
  }
  key(id) {
    return `easycall:host:${id}`;
  }
  get(id) {
    try {
      return this.storage.getItem(this.key(id));
    } catch {
      return null;
    }
  }
  set(id, hostKey) {
    try {
      this.storage.setItem(this.key(id), hostKey);
    } catch {
      // private mode: host tools just won't persist
    }
  }
  remove(id) {
    try {
      this.storage.removeItem(this.key(id));
    } catch {
      // ignore
    }
  }
}
