import test from 'node:test';
import assert from 'node:assert/strict';
import { Signaling, backoffMs } from '../js/signaling.js';
import { FakeWebSocket } from './fakes.js';

function setup(opts = {}) {
  FakeWebSocket.instances = [];
  const timers = [];
  const sig = new Signaling({
    url: 'wss://x/ws/abcdefghjk',
    name: 'Ana',
    WebSocketImpl: FakeWebSocket,
    setTimer: (fn, ms) => timers.push({ fn, ms }),
    ...opts,
  });
  sig.connect();
  return { sig, timers, ws: () => FakeWebSocket.instances.at(-1) };
}

test('sends join with name and host key on open', () => {
  const { ws } = setup({ hostKey: 'K' });
  ws().open();
  assert.deepEqual(ws().sent[0], { type: 'join', name: 'Ana', host_key: 'K' });
});

test('emits server messages by type and ignores junk', () => {
  const { sig, ws } = setup();
  const seen = [];
  sig.on('welcome', (m) => seen.push(m.you)).on('chat', (m) => seen.push(m.text));
  ws().open();
  ws().receive('not json');
  ws().receive({ type: 'welcome', you: 7, peers: [] });
  ws().receive({ type: 'chat', text: 'hi' });
  assert.deepEqual(seen, [7, 'hi']);
});

test('helper senders produce protocol messages', () => {
  const { sig, ws } = setup();
  ws().open();
  sig.signal(3, { candidate: 'c' });
  sig.media(false, true);
  sig.chat('yo');
  assert.deepEqual(ws().sent.slice(1), [
    { type: 'signal', to: 3, data: { candidate: 'c' } },
    { type: 'media', audio: false, video: true },
    { type: 'chat', text: 'yo' },
  ]);
});

test('send before open is refused', () => {
  const { sig } = setup();
  assert.equal(sig.chat('early'), false);
});

test('reconnects with backoff after a drop', () => {
  const { sig, timers, ws } = setup();
  const events = [];
  sig.on('reconnecting', (e) => events.push(e));
  ws().open();
  ws().receive({ type: 'welcome', you: 1, peers: [] });
  ws().drop();
  assert.deepEqual(events, [{ wasJoined: true }]);
  assert.equal(timers.length, 1);
  assert.equal(timers[0].ms, 500);
  timers[0].fn();
  assert.equal(FakeWebSocket.instances.length, 2);
});

test('does not reconnect after fatal errors', () => {
  for (const code of ['not_found', 'full', 'not_open']) {
    const { sig, timers, ws } = setup();
    let ended = false;
    sig.on('ended', () => (ended = true));
    ws().open();
    ws().receive({ type: 'error', code });
    ws().drop();
    assert.equal(timers.length, 0, code);
    assert.equal(ended, true, code);
  }
});

test('does not reconnect after room is closed or user leaves', () => {
  const a = setup();
  a.ws().open();
  a.ws().receive({ type: 'closed', reason: 'deleted' });
  a.ws().drop();
  assert.equal(a.timers.length, 0);

  const b = setup();
  b.ws().open();
  b.sig.close();
  assert.equal(b.ws().sent.at(-1).type, 'leave');
  assert.equal(b.timers.length, 0);
});

test('backoff doubles and caps at 10s', () => {
  assert.deepEqual([1, 2, 3, 4, 5, 6, 10].map(backoffMs), [500, 1000, 2000, 4000, 8000, 10000, 10000]);
});
