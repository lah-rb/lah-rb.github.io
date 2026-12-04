/**
 * kippa-chat.js — Kippa, the rules assistant, as a chat in a corner of the
 * page: the binder home, every card page and the rules book. Kippa's button
 * sits at the bottom right, inside the toolbar's element, so it fades and
 * wakes with the toolbar's tiles (owner, 2026-12-04).
 *
 * An Alpine component, `kippaChat`, for the markup in
 * _includes/kippa_chat.html (which loads this file, and which the rules
 * book's build puts into its page too). Until 2026-12-04 the chat was part
 * of the rules book's own component (kipukas_rules_book/js/rules-book.js).
 *
 * Nothing reaches Kippa's server until a question is sent: each question
 * opens its own connection (see _streamCompletion). The Markdown of the
 * answers is drawn with marked and DOMPurify, fetched the first time the
 * chat is opened (ensureMarkdown), so a page that never opens it does not
 * load them.
 */

/** Where marked and DOMPurify are: the rules book's copies of them. */
const MARKDOWN_SCRIPTS = ['/game_rules/js/vendor/marked.umd.js', '/game_rules/js/vendor/purify.min.js'];

/** The storage key of the settings page's "Kippa's speed", `true` while it is
 * on (kipukas-server/src/settings.rs, KIPPA_SPEED). */
const PACE_KEY = 'kipukas-kippa-speed';

/** How long a piece of an answer takes to fade in: the length of the
 * .chat-fade animation (assets/css/input.css). */
const FADE_MS = 350;

/** What paintAnswer knows of each answer it has drawn, by the element drawn
 * into: the message, how much text the drawing held, the stretches of it
 * still fading in. */
const fading = new WeakMap();

/**
 * Wrap the text of `el` that lies in `stretches` (ranges of its text, each
 * with the time it came) in spans that fade it in, each started as far into
 * its fade as it is by `now`. Text that is only white space is left alone:
 * there is nothing to see, and a span between a table's rows is no place
 * for one.
 */
function fadeIn(el, stretches, now) {
  const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
  const nodes = [];
  for (let node = walker.nextNode(); node; node = walker.nextNode()) nodes.push(node);
  let offset = 0;
  for (const node of nodes) {
    const start = offset;
    offset += node.data.length;
    const cuts = [];
    for (const s of stretches) {
      const from = Math.max(s.from, start);
      const to = Math.min(s.to, offset);
      if (from < to) cuts.push({ from: from - start, to: to - start, at: s.at });
    }
    // From the end back: splitting a text node keeps its first part, so
    // what is still to be cut stays where it was.
    cuts.sort((a, b) => b.from - a.from);
    for (const cut of cuts) {
      if (!node.data.slice(cut.from, cut.to).trim()) continue;
      if (cut.to < node.data.length) node.splitText(cut.to);
      const piece = cut.from > 0 ? node.splitText(cut.from) : node;
      const span = document.createElement('span');
      span.className = 'chat-fade';
      span.style.animationDelay = `-${Math.round(now - cut.at)}ms`;
      piece.parentNode.insertBefore(span, piece);
      span.appendChild(piece);
    }
  }
}

/**
 * Kippa's chat history: this browser's conversations, in IndexedDB (database
 * "kippa", store "chats"). A chat is { id, title, created, updated, messages:
 * [{ text, isUser }] }: the questions and Kippa's answers, nothing else. It
 * never leaves the browser. The newest KEEP chats are kept. Where IndexedDB
 * cannot be opened (some private windows) every call rejects, and the chat
 * works as before, without a history.
 */
const kippaChats = (() => {
  const KEEP = 50;
  let opened = null;
  const open = () =>
    opened ||
    (opened = new Promise((resolve, reject) => {
      if (!globalThis.indexedDB) {
        reject(new Error('no IndexedDB'));
        return;
      }
      const req = indexedDB.open('kippa', 1);
      req.onupgradeneeded = () => {
        const store = req.result.createObjectStore('chats', { keyPath: 'id' });
        store.createIndex('updated', 'updated');
      };
      req.onsuccess = () => resolve(req.result);
      req.onerror = () => reject(req.error);
    }).catch((err) => {
      opened = null; // a later call may try again
      throw err;
    }));
  // One request in one transaction; resolves to the request's result once the
  // transaction has completed (so a write is on disk when it resolves).
  const run = async (mode, ask) => {
    const db = await open();
    return new Promise((resolve, reject) => {
      const t = db.transaction('chats', mode);
      const req = ask(t.objectStore('chats'));
      t.oncomplete = () => resolve(req ? req.result : undefined);
      t.onerror = () => reject(t.error);
      t.onabort = () => reject(t.error);
    });
  };
  const list = async () =>
    ((await run('readonly', (s) => s.getAll())) || []).sort((a, b) => b.updated - a.updated);
  return {
    get: (id) => run('readonly', (s) => s.get(id)),
    remove: (id) => run('readwrite', (s) => s.delete(id)),
    clear: () => run('readwrite', (s) => s.clear()),
    list,
    async put(chat) {
      await run('readwrite', (s) => s.put(chat));
      const all = await list();
      for (const old of all.slice(KEEP)) await run('readwrite', (s) => s.delete(old.id));
    },
  };
})();

document.addEventListener('alpine:init', () => {
  Alpine.data('kippaChat', () => ({
    // ── Chat (Kippa) ──────────────────────────────────────────
    chatOpen: false,
    messages: [],
    chatInput: '',
    // Whether the browser is online: a question opens its own connection to
    // Kippa when it is sent (see _streamCompletion), so there is none to watch.
    chatOnline: typeof navigator === 'undefined' ? true : navigator.onLine,
    chatStreaming: false,
    // Where the answer has got to while no text comes: connecting here, then
    // what the server says (waiting for a seat, warming up, thinking, looking
    // up a card, taking longer). Never part of the answer's text; gone when
    // text comes, and when the answer ends.
    chatNotice: '',
    // True once the server has refused the `notice` field: a server from
    // before it. The stream is then asked for as it always was.
    _noNotice: false,
    // The settings page's "Kippa's speed" (kipukas-server/src/settings.rs):
    // each answer's pace is asked for and shown under it. Read from storage,
    // where the engine writes it, when the page loads, comes back into view
    // or another tab turns it.
    paceShown: false,
    // True once the server has refused the pace fields: a server from before
    // them. The pace is then not asked for.
    _noPace: false,
    // The connection of the question being answered (none between questions).
    _ws: null,
    _subscriptionId: 0,
    // The conversation shown, as kept in the history (null: not saved yet).
    chatId: null,
    _chatCreated: 0,
    showHistory: false,
    historyList: [],
    _clearArmed: false,

    // Whether marked and DOMPurify are loaded (ensureMarkdown).
    mdReady: typeof globalThis.marked !== 'undefined' && typeof globalThis.DOMPurify !== 'undefined',
    _mdLoading: null,

    init() {
      // "Kippa's speed", as stored now (see paceShown)
      const readPace = () => {
        try {
          this.paceShown = localStorage.getItem(PACE_KEY) === 'true';
        } catch (_) {
          this.paceShown = false; // storage unavailable
        }
      };
      readPace();
      globalThis.addEventListener('storage', (event) => {
        if (event.key === PACE_KEY) readPace();
      });
      globalThis.addEventListener('pageshow', readPace);
      document.addEventListener('visibilitychange', () => {
        if (document.visibilityState === 'visible') readPace();
      });

      globalThis.addEventListener('online', () => {
        this.chatOnline = true;
      });
      globalThis.addEventListener('offline', () => {
        this.chatOnline = false;
      });

      // Watch chat messages for auto-scroll, and the notice under them
      const toEnd = () => {
        this.$nextTick(() => {
          const el = this.$refs.chatMessages;
          if (el) el.scrollTop = el.scrollHeight;
        });
      };
      this.$watch('messages', toEnd);
      this.$watch('chatNotice', (notice) => {
        if (notice) toEnd();
      });
    },

    /** Load marked and DOMPurify, once, the first time the chat opens. An
     * answer is shown plain until they have come, and plain for good if
     * they cannot (offline before they were ever fetched). */
    ensureMarkdown() {
      if (this.mdReady || this._mdLoading) return this._mdLoading;
      const load = (src) =>
        new Promise((resolve, reject) => {
          const script = document.createElement('script');
          script.src = src;
          script.onload = resolve;
          script.onerror = reject;
          document.head.appendChild(script);
        });
      this._mdLoading = Promise.all(MARKDOWN_SCRIPTS.map(load))
        .then(() => {
          this.mdReady = true;
        })
        .catch(() => {
          this._mdLoading = null; // a later opening may try again
        });
      return this._mdLoading;
    },

    // ══════════════════════════════════════════════════════════
    // Chat (Kippa)
    // ══════════════════════════════════════════════════════════

    toggleChat() {
      this.chatOpen = !this.chatOpen;
      if (this.chatOpen) this.ensureMarkdown();
      if (this.chatOpen && this.messages.length === 0) this._loadCurrentChat();
      if (this.chatOpen && !navigator.onLine) this._offlineNote();
    },

    // ── Chat history ──────────────────────────────────────────

    _greet() {
      this.messages = [{
        text: "Hi! I'm Kippa. Ask me anything about the Kipukas rules.",
        isUser: false,
        streaming: false,
        isGreeting: true,
      }];
    },

    // Which conversation is the current one: kept beside the history, in this
    // browser only.
    _pointer(id) {
      try {
        if (id === undefined) return localStorage.getItem('kippaCurrentChat');
        if (id === null) localStorage.removeItem('kippaCurrentChat');
        else localStorage.setItem('kippaCurrentChat', id);
      } catch (_) { /* storage blocked */ }
      return null;
    },

    _show(chat) {
      this.chatId = chat.id;
      this._chatCreated = chat.created;
      this.messages = chat.messages.map((m) => ({
        text: m.text,
        isUser: m.isUser,
        streaming: false,
        ...(m.page ? { page: m.page } : {}),
      }));
      this.$nextTick(() => {
        const el = this.$refs.chatMessages;
        if (el) el.scrollTop = el.scrollHeight;
      });
    },

    async _loadCurrentChat() {
      const id = this._pointer();
      if (id) {
        try {
          const chat = await kippaChats.get(id);
          if (chat && chat.messages.length) {
            this._show(chat);
            return;
          }
        } catch (_) { /* no history in this browser */ }
      }
      if (this.messages.length === 0) this._greet();
    },

    // Keep the conversation as it now stands: the questions and the answers
    // that have finished, not the greeting, a note or an answer still coming.
    async _saveChat() {
      const kept = this.messages
        .filter((m) => !m.isGreeting && !m.isNote && !m.streaming && m.text.trim())
        .map((m) => ({ text: m.text, isUser: m.isUser, ...(m.page ? { page: m.page } : {}) }));
      if (!kept.length) return;
      const now = Date.now();
      if (!this.chatId) {
        this.chatId = `${now.toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
        this._chatCreated = now;
        this._pointer(this.chatId);
      }
      const first = kept.find((m) => m.isUser);
      const title = first ? first.text.replace(/\s+/g, ' ').slice(0, 80) : 'Chat with Kippa';
      try {
        await kippaChats.put({
          id: this.chatId,
          title,
          created: this._chatCreated || now,
          updated: now,
          messages: kept,
        });
      } catch (_) { /* no history in this browser */ }
    },

    newChat() {
      if (this.chatStreaming) return;
      this.chatId = null;
      this._chatCreated = 0;
      this._pointer(null);
      this._greet();
      this.showHistory = false;
    },

    async openHistory() {
      try {
        this.historyList = (await kippaChats.list()).map((c) => ({
          id: c.id,
          title: c.title,
          updated: c.updated,
          count: c.messages.length,
        }));
      } catch (_) {
        this.historyList = [];
      }
      this._clearArmed = false;
      this.showHistory = true;
    },

    async openChat(id) {
      if (this.chatStreaming) return;
      try {
        const chat = await kippaChats.get(id);
        if (!chat) return;
        this._show(chat);
        this._pointer(chat.id);
        this.showHistory = false;
      } catch (_) { /* no history in this browser */ }
    },

    async deleteChat(id) {
      try {
        await kippaChats.remove(id);
      } catch (_) { /* no history in this browser */ }
      if (id === this.chatId) {
        this.chatId = null;
        this._pointer(null);
        if (!this.chatStreaming) this._greet();
      }
      this.historyList = this.historyList.filter((c) => c.id !== id);
    },

    // Two taps: the first arms it for a few seconds.
    async clearHistory() {
      if (!this._clearArmed) {
        this._clearArmed = true;
        setTimeout(() => {
          this._clearArmed = false;
        }, 4000);
        return;
      }
      this._clearArmed = false;
      try {
        await kippaChats.clear();
      } catch (_) { /* no history in this browser */ }
      this.historyList = [];
      this.chatId = null;
      this._pointer(null);
      if (!this.chatStreaming) this._greet();
    },

    chatWhen(ts) {
      const d = new Date(ts);
      const today = new Date().toDateString() === d.toDateString();
      return today
        ? d.toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' })
        : d.toLocaleDateString([], { month: 'short', day: 'numeric', year: 'numeric' });
    },

    /** An answer's pace, as the line under it says it: the tokens a second
     * the server measured from the first token, and how many it wrote. */
    paceText(pace) {
      if (!pace || pace.perSecond == null) return '';
      const rate = `${Number(pace.perSecond).toFixed(1)} tokens/s`;
      return pace.tokens == null
        ? rate
        : `${rate} · ${Number(pace.tokens).toLocaleString()} tokens`;
    },

    escapeHtml(text) {
      return String(text).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
    },

    _offlineNote() {
      const last = this.messages[this.messages.length - 1];
      if (last && last.isNote && last.offline) return;
      this.messages.push({
        text:
          'Kippa is unavailable offline. Search the rules or browse the table of contents instead!',
        isUser: false,
        streaming: false,
        isNote: true,
        offline: true,
      });
    },

    async sendMessage() {
      const prompt = this.chatInput.trim();
      if (!prompt || this.chatStreaming) return;

      this.messages.push({ text: prompt, isUser: true, streaming: false, page: this._pageNow() });
      this.chatInput = '';
      this.chatStreaming = true;
      this._saveChat();

      const contextPrompt = this._buildContextPrompt(prompt);

      try {
        // An answer with no text is asked for once more. A model can spend its
        // whole answer budget thinking and write nothing, and the two-minute
        // wait in _streamCompletion can run out before any text comes.
        // The server now asks again itself and says so with a notice, so this
        // second ask is only reached on a server from before that, or when
        // the wait ran out.
        for (let attempt = 0; attempt < 2; attempt++) {
          const text = await this._ask(contextPrompt);
          if (text.trim()) return;
        }
        this.messages.push({
          text: "Sorry, I couldn't come up with an answer that time. Please try asking again.",
          isUser: false,
          streaming: false,
          isNote: true,
        });
      } catch (err) {
        this.messages.push({
          text: err && err.dropped
            ? 'The connection was lost before Kippa finished. Please ask again.'
            : 'Sorry, something went wrong. Please try again.',
          isUser: false,
          streaming: false,
          isNote: true,
        });
      } finally {
        this.chatStreaming = false;
        this.chatNotice = '';
        this._saveChat();
      }
    },

    /** One try at an answer. Streamed on a connection of its own; if that
     * connection is lost before the answer is complete, the partial answer is
     * taken away and the question asked once more on a fresh connection; if
     * streaming fails again, it is asked over HTTP. Resolves to the answer's
     * text ('' when none came); rejects (err.dropped) when every way failed
     * after a lost connection. */
    async _ask(prompt) {
      let dropped = null;
      for (let attempt = 0; attempt < 2; attempt++) {
        try {
          return (await this._streamCompletion(prompt)).text;
        } catch (err) {
          if (err && (err.notice || err.pace)) {
            // a server from before the notice or the pace: asked again without
            attempt--;
            continue;
          }
          if (err && err.dropped) {
            dropped = err;
            if (attempt === 0) this.chatNotice = 'The connection dropped. Asking again…';
            continue;
          }
          break;
        }
      }
      try {
        return (await this._sendHTTP(prompt)).text ?? '';
      } catch (err) {
        throw dropped || err;
      }
    },

    /**
     * The page the player has open, as the line before a question says it
     * (the owner, 2026-12-04: "tag each message with the page the user is
     * on"). Kippa's instructions read it (llmvp knowledge/kippa/tools.md,
     * "The Page a Question Is Asked From"), and the gold runs send it in the
     * same words (llmvp dev/kippa/gold/expanded_runs.py, page_line), so
     * change the three together.
     */
    _pageNow() {
      const site = 'https://www.kipukas.cards';
      const path = location.pathname;
      if (path === '/' || path === '/index.html') return `the binder's home page, ${site}/`;
      // A card's page: its copies are a view of the card it shows.
      const copies = document.querySelector('[data-engine-view^="/api/card/copies?card="]');
      const slug = copies
        ? new URLSearchParams(copies.getAttribute('data-engine-view').split('?')[1]).get('card')
        : null;
      if (slug) {
        const name = document.querySelector('main h1')?.textContent.replace(/\s+/g, ' ').trim() || slug;
        return `the page of the card ${name}, ${site}/${slug}/`;
      }
      if (path.startsWith('/game_rules/')) {
        // The section in view: the table of contents marks it.
        const active = document.querySelector('a.toc-link.active');
        const id = active?.getAttribute('href')?.slice(1);
        const heading = active?.textContent.replace(/\s+/g, ' ').trim();
        return heading && id
          ? `the rules book, at the section "${heading}", ${site}/game_rules/index.html#${id}`
          : `the rules book, ${site}/game_rules/index.html`;
      }
      const title = document.title.replace(/\s*\|\s*Kipukas\s*$/, '').trim();
      return `${title || 'a page of the site'}, ${site}${path}`;
    },

    /**
     * Build a prompt that includes recent conversation history.
     * Packs the last N exchanges into a single text block so the
     * stateless server gets enough context for follow-up questions
     * and accurate tool calls. The question comes after a line saying the
     * page it is asked from, and each earlier question says where it was
     * asked (_pageNow).
     */
    _buildContextPrompt(currentPrompt) {
      const MAX_HISTORY = 3; // last 3 exchanges ≈ 6 messages
      // Filter out greeting, notes, streaming, and the message we just pushed
      const finished = this.messages.filter((m) => !m.streaming && !m.isGreeting && !m.isNote);
      // Take the last N*2 messages (pairs of user+assistant), excluding
      // the current user message we just appended
      const history = finished.slice(0, -1).slice(-(MAX_HISTORY * 2));
      const page = `Page: ${this._pageNow()}`;

      if (history.length === 0) return `${page}\n\n${currentPrompt}`;

      let context = 'Previous conversation:\n';
      for (const m of history) {
        const role = m.isUser ? (m.page ? `User (page: ${m.page})` : 'User') : 'Kippa';
        context += `${role}: ${m.text}\n`;
      }
      context += `\n${page}\nCurrent question: ${currentPrompt}`;
      return context;
    },

    /** Stream one answer on a connection opened for it and closed when it is
     * done, so no connection is held between questions. While the answer is
     * coming the connection is kept alive and watched: a ping every 15 s, and
     * a connection that does not answer one within 10 s, or closes, is lost
     * (err.dropped). Resolves to { text }. */
    _streamCompletion(prompt) {
      return new Promise((resolve, reject) => {
        let ws;
        try {
          ws = new WebSocket('wss://kippa.kipukas.us/graphql', 'graphql-transport-ws');
        } catch (err) {
          reject(err);
          return;
        }
        this._ws = ws;
        // Until the server answers the connection. Not over a word already
        // standing (the connection dropped and the question is asked again).
        const CONNECTING = 'Connecting...';
        if (!this.chatNotice) this.chatNotice = CONNECTING;
        // The answer's pace, asked for while "Kippa's speed" is on (paceShown).
        const pace = this.paceShown && !this._noPace;
        const id = (++this._subscriptionId).toString();
        let text = '';
        let msgIndex = -1;
        let settled = false;
        let subscribed = false;
        let capTimer = null;
        let pingTimer = null;
        let pongTimer = null;

        const lost = () => Object.assign(new Error('The connection was lost'), { dropped: true });

        // Every way out goes through here: the timers stopped, the connection
        // closed, the notice gone. A partial answer from a lost connection is
        // taken away (the question is asked again, or the asker told).
        const finish = (fn, value) => {
          if (settled) return;
          settled = true;
          clearTimeout(capTimer);
          clearInterval(pingTimer);
          clearTimeout(pongTimer);
          this.chatNotice = '';
          if (msgIndex >= 0) {
            if (fn === reject) this.messages.splice(msgIndex, 1);
            else this.messages[msgIndex].streaming = false;
          }
          try {
            if (ws.readyState === WebSocket.OPEN && subscribed) {
              ws.send(JSON.stringify({ id, type: 'complete' }));
            }
            if (ws.readyState === WebSocket.OPEN || ws.readyState === WebSocket.CONNECTING) {
              ws.close(1000);
            }
          } catch (_) { /* closing anyway */ }
          if (this._ws === ws) this._ws = null;
          fn(value);
        };

        // The longest wait for an answer: the server gives one up after ten
        // minutes. Started again when the server says it is asking again.
        const cap = () => {
          clearTimeout(capTimer);
          capTimer = setTimeout(() => {
            if (text.trim()) finish(resolve, { text });
            else finish(reject, lost());
          }, 660000);
        };

        const refused = (message) => {
          if (!this._noNotice && /notice/.test(message)) {
            this._noNotice = true; // a server from before the notice
            finish(reject, Object.assign(new Error(message), { notice: true }));
            return;
          }
          if (pace && /tokens/.test(message)) {
            this._noPace = true; // a server from before the pace
            finish(reject, Object.assign(new Error(message), { pace: true }));
            return;
          }
          finish(reject, new Error(message || 'Subscription error'));
        };

        ws.onopen = () => ws.send(JSON.stringify({ type: 'connection_init' }));

        ws.onmessage = (event) => {
          let msg;
          try {
            msg = JSON.parse(event.data);
          } catch (_) {
            return;
          }
          switch (msg.type) {
            case 'connection_ack':
              subscribed = true;
              // The server says where the answer has got to from here on.
              if (this.chatNotice === CONNECTING) this.chatNotice = '';
              ws.send(JSON.stringify({
                id,
                type: 'subscribe',
                payload: {
                  query: `subscription { streamCompletion(request: { prompt: ${
                    JSON.stringify(prompt)
                  } }, useTools: true) { text isComplete${this._noNotice ? '' : ' notice'}${
                    pace ? ' tokens tokensPerSecond' : ''
                  } } }`,
                },
              }));
              cap();
              pingTimer = setInterval(() => {
                try {
                  ws.send(JSON.stringify({ type: 'ping' }));
                } catch (_) {
                  finish(reject, lost());
                  return;
                }
                clearTimeout(pongTimer);
                pongTimer = setTimeout(() => finish(reject, lost()), 10000);
              }, 15000);
              return;
            case 'pong':
              clearTimeout(pongTimer);
              return;
            case 'ping':
              ws.send(JSON.stringify({ type: 'pong' }));
              return;
            case 'connection_error':
              finish(reject, new Error('Kippa refused the connection'));
              return;
          }
          if (msg.id !== id) return;
          switch (msg.type) {
            case 'next': {
              if (msg.payload?.errors?.length) {
                refused(msg.payload.errors[0]?.message);
                break;
              }
              const chunk = msg.payload?.data?.streamCompletion;
              if (!chunk) break;
              if (chunk.notice) {
                // Where the answer has got to (a seat awaited, thinking, a
                // card looked up), or the server is asking again. Shown until
                // text comes; and the server is at work, so the wait starts
                // over.
                this.chatNotice = chunk.notice;
                cap();
              }
              text += chunk.text ?? '';
              if (chunk.text && chunk.text.trim()) this.chatNotice = '';
              // No bubble until there is text to show: an answer that
              // comes back empty is asked again, not shown empty.
              if (msgIndex === -1 && text.trim()) {
                this.messages.push({ text, isUser: false, streaming: true });
                msgIndex = this.messages.length - 1;
              } else if (msgIndex >= 0) {
                this.messages[msgIndex].text = text;
              }
              // The last chunk carries how the answer was written, when asked
              if (chunk.isComplete && msgIndex >= 0 && chunk.tokensPerSecond != null) {
                this.messages[msgIndex].pace = {
                  tokens: chunk.tokens,
                  perSecond: chunk.tokensPerSecond,
                };
              }
              if (chunk.isComplete) finish(resolve, { text });
              break;
            }
            case 'error': {
              const first = Array.isArray(msg.payload) ? msg.payload[0] : msg.payload;
              refused(first?.message);
              break;
            }
            case 'complete':
              // The server ended the stream without a last chunk.
              finish(resolve, { text });
              break;
          }
        };

        ws.onerror = () => { /* onclose follows */ };
        ws.onclose = () => finish(reject, lost());
      });
    },

    _sendHTTP(prompt) {
      return fetch('https://kippa.kipukas.us/graphql', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          query: `query { completion(request: { prompt: ${
            JSON.stringify(prompt)
          } }, useTools: true) { text tokensGenerated } }`,
        }),
      })
        .then((r) => r.json())
        .then((data) => {
          const text = data.data?.completion?.text ?? '';
          if (text.trim()) {
            this.messages.push({ text, isUser: false, streaming: false });
          }
          return { text };
        });
    },

    /**
     * Parse markdown in chat bubble text for display, with marked and
     * DOMPurify (see ensureMarkdown). Until they have loaded the text is
     * shown plain; reading mdReady here draws it again once they have.
     */
    renderChatMarkdown(text) {
      if (!text) return '';
      if (this.mdReady && typeof marked !== 'undefined' && typeof DOMPurify !== 'undefined') {
        const raw = marked.parse(text, { breaks: true });
        return DOMPurify.sanitize(raw);
      }
      // Fallback: escape HTML and convert newlines
      return text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/\n/g, '<br>');
    },

    /**
     * Draw a message into `el`: a question as typed, an answer as Markdown.
     * While an answer comes in, the text each piece of it adds fades in.
     *
     * The answer is drawn whole again for every piece (its Markdown may
     * change what came before, a table taking shape), so the new text is
     * found by its place in what is drawn: how much text the drawing held
     * the last time, and when each stretch beyond that came. A stretch still
     * fading is wrapped in a span that fades it in, started as far into the
     * fade as it already is, so drawing again does not start it over.
     * Replaced the blinking cursor, 2026-12-02 (the owner: "the cursor
     * blinking at the bottom is fairly bothersome").
     */
    paintAnswer(el, msg) {
      const text = msg.text;
      const streaming = msg.streaming;
      el.innerHTML = msg.isUser ? this.escapeHtml(text) : this.renderChatMarkdown(text);
      if (msg.isUser) return;
      const now = performance.now();
      const raw = globalThis.Alpine?.raw ? globalThis.Alpine.raw(msg) : msg;
      let seen = fading.get(el);
      if (!seen || seen.msg !== raw) {
        // An answer drawn here for the first time: all of it is new if it
        // is still coming, none of it if it came before (a saved chat).
        seen = { msg: raw, length: streaming ? 0 : el.textContent.length, stretches: [] };
        fading.set(el, seen);
      }
      const length = el.textContent.length;
      if (length > seen.length) {
        seen.stretches.push({ from: seen.length, to: length, at: now });
      }
      seen.length = length;
      seen.stretches = seen.stretches.filter((s) => now - s.at < FADE_MS && s.from < length);
      if (seen.stretches.length) fadeIn(el, seen.stretches, now);
    },
  }));
});
