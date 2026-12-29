// Chat state for one room session. Messages live only in memory.

export const MAX_MESSAGES = 200;
export const MAX_CHARS = 1000;

export class ChatLog {
  constructor(max = MAX_MESSAGES) {
    this.max = max;
    this.messages = [];
    this.unread = 0;
    this.open = false;
  }

  /** Add a server `chat` message. Returns the stored entry. */
  add(msg, selfId) {
    const entry = {
      from: msg.from,
      name: msg.name,
      text: msg.text,
      ts: msg.ts,
      mine: msg.from === selfId,
    };
    this.messages.push(entry);
    if (this.messages.length > this.max) this.messages.shift();
    if (!this.open && !entry.mine) this.unread += 1;
    return entry;
  }

  setOpen(open) {
    this.open = open;
    if (open) this.unread = 0;
  }

  clear() {
    this.messages = [];
    this.unread = 0;
  }
}

/** Check text before sending. Returns trimmed text or null. */
export function prepareChat(text) {
  const trimmed = String(text || '').trim();
  if (!trimmed || [...trimmed].length > MAX_CHARS) return null;
  return trimmed;
}

/**
 * Build a message element. Text is set with textContent, never innerHTML,
 * so messages cannot inject markup.
 */
export function renderMessage(doc, entry, timeText, groupWithPrevious = false) {
  const item = doc.createElement('li');
  item.className = `msg${entry.mine ? ' mine' : ''}${groupWithPrevious ? ' grouped' : ''}`;
  if (!groupWithPrevious) {
    const meta = doc.createElement('div');
    meta.className = 'msg-meta';
    const who = doc.createElement('span');
    who.className = 'msg-name';
    who.textContent = entry.mine ? 'You' : entry.name;
    const when = doc.createElement('time');
    when.textContent = timeText;
    meta.append(who, when);
    item.append(meta);
  }
  const body = doc.createElement('div');
  body.className = 'msg-text';
  body.textContent = entry.text;
  item.append(body);
  return item;
}
