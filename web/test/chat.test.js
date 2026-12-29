import test from 'node:test';
import assert from 'node:assert/strict';
import { ChatLog, prepareChat, renderMessage, MAX_CHARS } from '../js/chat.js';

const msg = (from, text, ts = 1) => ({ type: 'chat', from, name: `P${from}`, text, ts });

test('marks own messages and counts unread from others', () => {
  const log = new ChatLog();
  assert.equal(log.add(msg(1, 'mine'), 1).mine, true);
  log.add(msg(2, 'theirs'), 1);
  assert.equal(log.unread, 1);
  log.setOpen(true);
  assert.equal(log.unread, 0);
  log.add(msg(2, 'seen'), 1);
  assert.equal(log.unread, 0);
});

test('keeps only the newest messages', () => {
  const log = new ChatLog(3);
  for (let i = 0; i < 5; i++) log.add(msg(2, `m${i}`), 1);
  assert.deepEqual(log.messages.map((m) => m.text), ['m2', 'm3', 'm4']);
});

test('prepareChat trims and enforces limits', () => {
  assert.equal(prepareChat('  hi '), 'hi');
  assert.equal(prepareChat('   '), null);
  assert.equal(prepareChat('a'.repeat(MAX_CHARS)), 'a'.repeat(MAX_CHARS));
  assert.equal(prepareChat('a'.repeat(MAX_CHARS + 1)), null);
});

// Minimal DOM stand-in: enough to check that text is never parsed as HTML.
class El {
  constructor(tag) {
    this.tag = tag;
    this.children = [];
    this.className = '';
    this.textContent = '';
  }
  append(...c) {
    this.children.push(...c);
  }
  set innerHTML(_) {
    throw new Error('innerHTML must not be used');
  }
}
const doc = { createElement: (t) => new El(t) };

test('renderMessage uses textContent, so markup stays text', () => {
  const entry = { mine: false, name: '<b>x</b>', text: '<img src=x onerror=alert(1)>' };
  const li = renderMessage(doc, entry, '10:00');
  const [meta, body] = li.children;
  assert.equal(body.textContent, entry.text);
  assert.equal(meta.children[0].textContent, '<b>x</b>');
  assert.equal(li.className, 'msg');
});

test('renderMessage labels own messages and supports grouping', () => {
  const li = renderMessage(doc, { mine: true, name: 'Me', text: 'hey' }, '10:00');
  assert.equal(li.className, 'msg mine');
  assert.equal(li.children[0].children[0].textContent, 'You');
  const grouped = renderMessage(doc, { mine: true, name: 'Me', text: 'again' }, '10:00', true);
  assert.equal(grouped.children.length, 1);
  assert.match(grouped.className, /grouped/);
});
