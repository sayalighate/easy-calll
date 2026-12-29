import test from 'node:test';
import assert from 'node:assert/strict';
import { Api, ApiError, HostKeys, FALLBACK_ICE } from '../js/api.js';

function fakeFetch(responses) {
  const calls = [];
  const fn = async (url, init) => {
    calls.push({ url, ...init });
    const r = responses.shift();
    if (r instanceof Error) throw r;
    return {
      status: r.status,
      ok: r.status >= 200 && r.status < 300,
      json: async () => {
        if (r.body === undefined) throw new Error('no body');
        return r.body;
      },
    };
  };
  fn.calls = calls;
  return fn;
}

const BASE = 'https://x.org/call/';

test('createRoom posts JSON under the base path', async () => {
  const f = fakeFetch([{ status: 201, body: { id: 'abcdefghjk', host_key: 'k' } }]);
  const api = new Api(BASE, f);
  const room = await api.createRoom({ title: 'T', startsAt: 123 });
  assert.equal(room.id, 'abcdefghjk');
  assert.equal(f.calls[0].url, 'https://x.org/call/api/rooms');
  assert.equal(f.calls[0].method, 'POST');
  assert.deepEqual(JSON.parse(f.calls[0].body), { title: 'T', starts_at: 123 });
});

test('host key goes in the X-Host-Key header', async () => {
  const f = fakeFetch([{ status: 200, body: {} }, { status: 204 }]);
  const api = new Api(BASE, f);
  await api.updateRoom('abcdefghjk', 'secret', { title: '', startsAt: null });
  assert.equal(f.calls[0].headers['x-host-key'], 'secret');
  assert.deepEqual(JSON.parse(f.calls[0].body), { title: null, starts_at: null });
  assert.equal(await api.deleteRoom('abcdefghjk', 'secret'), null);
  assert.equal(f.calls[1].method, 'DELETE');
  assert.equal(f.calls[1].body, undefined);
});

test('server errors become ApiError with message and status', async () => {
  const api = new Api(BASE, fakeFetch([{ status: 404, body: { error: 'room not found' } }]));
  await assert.rejects(api.getRoom('abcdefghjk'), (e) => e instanceof ApiError && e.status === 404 && e.message === 'room not found');
});

test('network failure becomes ApiError status 0', async () => {
  const api = new Api(BASE, fakeFetch([new TypeError('offline')]));
  await assert.rejects(api.getRoom('abcdefghjk'), (e) => e.status === 0);
});

test('iceServers uses server config or falls back to STUN', async () => {
  const servers = [{ urls: ['turn:t'], username: 'u', credential: 'c' }];
  assert.deepEqual(await new Api(BASE, fakeFetch([{ status: 200, body: { ice_servers: servers } }])).iceServers(), servers);
  assert.deepEqual(await new Api(BASE, fakeFetch([{ status: 404, body: {} }])).iceServers(), FALLBACK_ICE);
  assert.deepEqual(await new Api(BASE, fakeFetch([{ status: 200, body: { ice_servers: [] } }])).iceServers(), FALLBACK_ICE);
});

test('HostKeys stores per room and survives storage errors', () => {
  const map = new Map();
  const storage = {
    getItem: (k) => (map.has(k) ? map.get(k) : null),
    setItem: (k, v) => map.set(k, v),
    removeItem: (k) => map.delete(k),
  };
  const keys = new HostKeys(storage);
  keys.set('a', 'k1');
  assert.equal(keys.get('a'), 'k1');
  assert.equal(keys.get('b'), null);
  keys.remove('a');
  assert.equal(keys.get('a'), null);

  const broken = new HostKeys({
    getItem() { throw new Error('denied'); },
    setItem() { throw new Error('denied'); },
    removeItem() { throw new Error('denied'); },
  });
  broken.set('a', 'k');
  assert.equal(broken.get('a'), null);
  broken.remove('a');
});
