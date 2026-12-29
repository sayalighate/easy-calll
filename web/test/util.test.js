import test from 'node:test';
import assert from 'node:assert/strict';
import * as u from '../js/util.js';

test('normalizeId accepts case, spaces and dashes', () => {
  assert.equal(u.normalizeId('ABCDE-fghjk'), 'abcdefghjk');
  assert.equal(u.normalizeId(' abcde fghjk '), 'abcdefghjk');
});

test('normalizeId rejects bad input', () => {
  for (const bad of ['', 'short', 'abcdefghjkm', 'abcdefghi0', 'abcdefgh/.', null, 42]) {
    assert.equal(u.normalizeId(bad), null, String(bad));
  }
});

test('parseRoomInput accepts ids and links', () => {
  assert.equal(u.parseRoomInput('abcde-fghjk'), 'abcdefghjk');
  assert.equal(u.parseRoomInput('https://x.org/call/r/abcdefghjk'), 'abcdefghjk');
  assert.equal(u.parseRoomInput('https://x.org/r/ABCDE-FGHJK/?a=1#b'), 'abcdefghjk');
  assert.equal(u.parseRoomInput('https://x.org/call/'), null);
  assert.equal(u.parseRoomInput('https://x.org/r/nope'), null);
});

test('formatId splits in two halves', () => {
  assert.equal(u.formatId('abcdefghjk'), 'abcde-fghjk');
  assert.equal(u.formatId('abc'), 'abc');
});

test('roomLink and wsUrl respect the base path', () => {
  assert.equal(u.roomLink('https://x.org/call/', 'abcdefghjk'), 'https://x.org/call/r/abcdefghjk');
  assert.equal(u.roomLink('https://x.org/', 'abcdefghjk'), 'https://x.org/r/abcdefghjk');
  assert.equal(u.wsUrl('https://x.org/call/', 'abcdefghjk'), 'wss://x.org/call/ws/abcdefghjk');
  assert.equal(u.wsUrl('http://localhost:8080/', 'abcdefghjk'), 'ws://localhost:8080/ws/abcdefghjk');
});

test('roomIdFromPath', () => {
  assert.equal(u.roomIdFromPath('/call/r/abcdefghjk', '/call/'), 'abcdefghjk');
  assert.equal(u.roomIdFromPath('/call/r/abcdefghjk/', '/call/'), 'abcdefghjk');
  assert.equal(u.roomIdFromPath('/r/ABCDE-FGHJK', '/'), 'abcdefghjk');
  assert.equal(u.roomIdFromPath('/call/', '/call/'), null);
  assert.equal(u.roomIdFromPath('/other/r/abcdefghjk', '/call/'), null);
  assert.equal(u.roomIdFromPath('/call/r/bad', '/call/'), null);
});

test('initials', () => {
  assert.equal(u.initials('ana maria lopez'), 'AL');
  assert.equal(u.initials('bob'), 'BO');
  assert.equal(u.initials('  '), '?');
  assert.equal(u.initials('élan'), 'ÉL');
});

test('formatCountdown', () => {
  assert.equal(u.formatCountdown(5), '0:05');
  assert.equal(u.formatCountdown(723), '12:03');
  assert.equal(u.formatCountdown(3723), '1:02:03');
  assert.equal(u.formatCountdown(2 * 86400 + 3 * 3600 + 5), '2d 3h');
  assert.equal(u.formatCountdown(-10), '0:00');
});

test('datetime-local round trip', () => {
  const unix = u.localInputToUnix('2030-05-06T07:08');
  assert.equal(u.unixToLocalInput(unix), '2030-05-06T07:08');
  assert.equal(u.localInputToUnix(''), null);
  assert.equal(u.localInputToUnix('garbage'), null);
});

test('clock offset and opening time', () => {
  assert.equal(u.clockOffsetMs(1000, 999_000), 1000);
  assert.equal(u.secondsUntilOpen(null, 100), 0);
  assert.equal(u.secondsUntilOpen(1000, 100, 300), 600);
  assert.equal(u.secondsUntilOpen(1000, 900, 300), 0);
});

test('cleanName trims and caps at 32 characters', () => {
  assert.equal(u.cleanName('  Ana  '), 'Ana');
  assert.equal(u.cleanName('x'.repeat(40)).length, 32);
  assert.equal(u.cleanName(undefined), '');
});
