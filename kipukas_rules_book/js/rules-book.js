/**
 * rules-book.js — Alpine.js component for the Kipukas Rules Book.
 *
 * Replaces: app.js, sidebar.js, search.js, chat.js, markdown.js
 * Pattern 11: Self-contained Alpine component with Tailwind utilities.
 *
 * Markdown rendering is handled at build time (build.ts pre-renders into HTML).
 * This component handles: TOC modal, scroll-spy, search, chat (Kippa), print.
 */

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
  Alpine.data('rulesBook', () => ({
    // ── TOC (modal) ───────────────────────────────────────────
    tocOpen: false,
    headers: [],
    activeId: '',
    _observer: null,

    // ── Toolbar (idle ghost on mobile) ────────────────────────
    toolbarIdle: false,
    // Collapsible tools group (search/QR/PDF/TOC). Persisted so a collapse sticks
    // across reloads; global $persist needs an explicit key inside Alpine.data().
    showTools: Alpine.$persist(true).as('rulesShowTools'),
    _idleTimer: null,

    // ── Search ────────────────────────────────────────────────
    searchQuery: '',
    searchResults: [],
    showSearchResults: false,
    showSearchBar: false,
    searchSummary: '',
    _searchDebounce: null,
    _flashTimer: null,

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

    // ── Print ─────────────────────────────────────────────────
    pdfAvailable: false,

    // ══════════════════════════════════════════════════════════
    // Init
    // ══════════════════════════════════════════════════════════

    init() {
      // Collect headers from pre-rendered content
      this.collectHeaders();

      // Set up scroll-spy via IntersectionObserver
      this.initScrollSpy();

      // Start the toolbar idle-ghost timer (mobile only)
      this.pokeToolbar();

      // Probe for pre-built PDF
      fetch('kipukas_rules.pdf', { method: 'HEAD' })
        .then((r) => {
          this.pdfAvailable = r.ok;
        })
        .catch(() => {
          this.pdfAvailable = false;
        });

      // Handle initial hash (no fade: the page is only just shown)
      if (globalThis.location.hash) {
        const id = globalThis.location.hash.slice(1);
        setTimeout(() => this.scrollTo(id, { fade: false }), 150);
      }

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

      // Prevent outer page scroll — only #content-scroll should scroll. Not
      // while a text field has focus: iOS Safari scrolls the page to keep the
      // field above the keyboard, and that scroll undone under it left the
      // caret where the field had been (Kippa's input, 2026-12-02). The page
      // is put back once no field has focus.
      const typing = () => {
        const el = document.activeElement;
        return !!el && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || el.isContentEditable);
      };
      globalThis.addEventListener(
        'scroll',
        () => {
          if (globalThis.scrollY !== 0 && !typing()) globalThis.scrollTo(0, 0);
        },
        { passive: false },
      );
      document.addEventListener('focusout', () => {
        // A moment later: focus may be passing to another field.
        setTimeout(() => {
          if (globalThis.scrollY !== 0 && !typing()) globalThis.scrollTo(0, 0);
        }, 100);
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

    // ══════════════════════════════════════════════════════════
    // TOC (modal)
    // ══════════════════════════════════════════════════════════

    collectHeaders() {
      const content = document.getElementById('rules-content');
      if (!content) return;
      const els = content.querySelectorAll('h2, h3');
      this.headers = [];
      els.forEach((el) => {
        if (el.id && el.textContent.replace('#', '').trim()) {
          this.headers.push({
            id: el.id,
            text: el.textContent.replace('#', '').trim(),
            level: el.tagName === 'H2' ? 2 : 3,
          });
        }
      });
    },

    initScrollSpy() {
      if (this._observer) this._observer.disconnect();

      const scrollContainer = document.getElementById('content-scroll');
      if (!scrollContainer) return;

      this._observer = new IntersectionObserver(
        (entries) => {
          entries.forEach((entry) => {
            if (entry.isIntersecting) {
              this.activeId = entry.target.id;
            }
          });
        },
        {
          root: scrollContainer,
          // The top fifth of the pane: a heading landed 40px down counts.
          rootMargin: '0px 0px -80% 0px',
          threshold: 0,
        },
      );

      // Observe all header elements
      const content = document.getElementById('rules-content');
      if (content) {
        content.querySelectorAll('h2, h3').forEach((el) => {
          if (el.id) this._observer.observe(el);
        });
      }
    },

    toggleToc() {
      this.tocOpen = !this.tocOpen;
    },

    closeToc() {
      this.tocOpen = false;
    },

    // ══════════════════════════════════════════════════════════
    // Toolbar idle-ghost (mobile only) — the floating tiles overlap content
    // below `lg`, so after a few idle seconds they fade to translucent gray;
    // a tap re-colors them (the markup's capture handler swallows that tap).
    // ══════════════════════════════════════════════════════════

    _ghostEnabled() {
      return globalThis.matchMedia('(max-width: 1023px)').matches;
    },

    pokeToolbar() {
      this.toolbarIdle = false;
      clearTimeout(this._idleTimer);
      if (!this._ghostEnabled()) return;
      this._idleTimer = setTimeout(() => {
        // Don't ghost while a panel is open — re-arm instead.
        // The applet drawer keeps whether it is open to itself
        // (_includes/applet_drawer.html); its button says so.
        const drawerOpen = !!document.querySelector('[aria-controls="applet-drawer"][aria-expanded="true"]');
        if (this.showSearchBar || this.tocOpen || drawerOpen) {
          this.pokeToolbar();
        } else {
          this.toolbarIdle = true;
        }
      }, 4000);
    },

    // Going to a place in the rules: the text fades out, the pane jumps there,
    // and the text fades back in. The rules' pictures load lazily and carry no
    // size, so the page grows as they arrive: a smooth scroll aimed where a
    // heading was when it was tapped stopped short of it. After the jump the
    // place is held while the page's height still changes (the pictures
    // around it loading), until the reader scrolls or a few seconds pass.
    // `top` gives the place's offset from the pane's top as the page now is.
    _hold: null,

    _jumpTo(top, { fade = true } = {}) {
      const pane = document.getElementById('content-scroll');
      const content = document.getElementById('rules-content');
      if (!pane || !content) return;
      if (this._hold) this._hold();
      const still = globalThis.matchMedia('(prefers-reduced-motion: reduce)').matches;
      const place = () => {
        pane.scrollTop = Math.max(0, top(pane) + pane.scrollTop);
      };
      const land = () => {
        place();
        content.style.opacity = '';
        const watcher = new ResizeObserver(place);
        watcher.observe(content);
        const stop = () => {
          watcher.disconnect();
          clearTimeout(timer);
          for (const kind of ['wheel', 'touchstart', 'pointerdown', 'keydown']) {
            pane.removeEventListener(kind, stop);
          }
          if (this._hold === stop) this._hold = null;
        };
        const timer = setTimeout(stop, 4000);
        for (const kind of ['wheel', 'touchstart', 'pointerdown', 'keydown']) {
          pane.addEventListener(kind, stop, { passive: true });
        }
        this._hold = stop;
      };
      if (!fade || still) {
        land();
        return;
      }
      content.style.transition = 'opacity 150ms ease';
      content.style.opacity = '0';
      setTimeout(land, 160);
    },

    // How far below the pane's top a heading lands: clear of a phone's
    // rounded corners and, where the page runs under it, the notch.
    _landing() {
      if (this._landingPx === undefined) {
        const probe = document.createElement('div');
        probe.style.cssText =
          'position:fixed;top:0;visibility:hidden;height:env(safe-area-inset-top, 0px)';
        document.body.appendChild(probe);
        const safe = probe.getBoundingClientRect().height || 0;
        probe.remove();
        this._landingPx = 40 + safe;
      }
      return this._landingPx;
    },

    scrollTo(targetId, options = {}) {
      const target = document.getElementById(targetId);
      if (!target) return;
      this._jumpTo(
        (pane) =>
          target.getBoundingClientRect().top - pane.getBoundingClientRect().top - this._landing(),
        options,
      );

      // Brief highlight
      target.style.background = '#fef3c7';
      target.style.transition = 'background 0.3s';
      setTimeout(() => {
        target.style.background = '';
      }, 2000);
    },

    tocClick(id) {
      this.scrollTo(id);
      history.replaceState(null, '', `#${id}`);
      // Close the TOC modal after navigating
      this.closeToc();
    },

    // ══════════════════════════════════════════════════════════
    // Search
    // ══════════════════════════════════════════════════════════

    onSearchInput() {
      clearTimeout(this._searchDebounce);
      this._searchDebounce = setTimeout(() => this.performSearch(), 200);
    },

    // The search reads the page itself: the rules' text as one string, its
    // runs of white space made one space, with the text node and offset each
    // character came from, so a hit can be found again in the page and
    // shown where it is. Built at the first search.
    _text: null,

    _buildText() {
      const content = document.getElementById('rules-content');
      const nodes = [];
      const nodeOf = [];
      const offsetOf = [];
      const sections = []; // { at, id, title }: where each h2/h3 begins
      let text = '';
      let lastBlock = null;
      const block = (el) => el.closest('p, li, h1, h2, h3, h4, td, th, blockquote, pre, div');
      // Text, and the line breaks between it; never what is in a script or a
      // drawing, nor a heading's "#" link.
      const walker = document.createTreeWalker(
        content,
        NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT,
        {
          acceptNode: (n) =>
            n.nodeType === 1 &&
              (n.matches('script, style, svg, template') || n.matches('a.header-anchor'))
              ? NodeFilter.FILTER_REJECT
              : NodeFilter.FILTER_ACCEPT,
        },
      );
      for (let node = walker.nextNode(); node; node = walker.nextNode()) {
        if (node.nodeType === 1) {
          if (node.tagName === 'BR' && text && text[text.length - 1] !== ' ') {
            text += ' ';
            nodeOf.push(nodeOf[nodeOf.length - 1]);
            offsetOf.push(offsetOf[offsetOf.length - 1]);
          }
          continue;
        }
        const raw = node.nodeValue;
        if (!raw) continue;
        const here = block(node.parentElement);
        const heading = node.parentElement.closest('h2[id], h3[id]');
        const last = sections[sections.length - 1];
        if (last && last.end === undefined && (!heading || heading.id !== last.id)) {
          last.end = text.length; // the heading's own text ends here
        }
        if (heading && (!last || last.id !== heading.id)) {
          sections.push({
            at: text.length,
            id: heading.id,
            title: heading.textContent.replace('#', '').trim(),
          });
        }
        // A new block of text is a new word: no hit runs from one into the next.
        if (here !== lastBlock && text && text[text.length - 1] !== ' ') {
          text += ' ';
          nodeOf.push(nodeOf[nodeOf.length - 1]);
          offsetOf.push(offsetOf[offsetOf.length - 1]);
        }
        lastBlock = here;
        const n = nodes.push(node) - 1;
        for (let i = 0; i < raw.length; i++) {
          const white = /\s/.test(raw[i]);
          if (white && (text === '' || text[text.length - 1] === ' ')) continue;
          text += white ? ' ' : raw[i];
          nodeOf.push(n);
          offsetOf.push(i);
        }
      }
      const last = sections[sections.length - 1];
      if (last && last.end === undefined) last.end = text.length;
      return { text, lower: text.toLowerCase(), nodes, nodeOf, offsetOf, sections };
    },

    _sectionAt(at) {
      const { sections } = this._text;
      let found = sections[0] || { id: '', title: '' };
      for (const s of sections) {
        if (s.at > at) break;
        found = s;
      }
      return found;
    },

    _snippet(start, end, marks) {
      const { text } = this._text;
      const from = Math.max(0, start - 50);
      const to = Math.min(text.length, end + 90);
      const escape = (s) =>
        s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
      let out = '';
      let at = from;
      for (const [a, b] of marks.filter(([a, b]) => a >= from && b <= to)) {
        if (a < at) continue;
        out += escape(text.slice(at, a)) + '<mark class="search-highlight">' +
          escape(text.slice(a, b)) + '</mark>';
        at = b;
      }
      out += escape(text.slice(at, to));
      return (from > 0 ? '…' : '') + out + (to < text.length ? '…' : '');
    },

    performSearch() {
      const q = this.searchQuery.trim();
      if (q.length < 2) {
        this.searchResults = [];
        this.showSearchResults = false;
        return;
      }
      if (!this._text) this._text = this._buildText();
      const { lower } = this._text;
      const phrase = q.replace(/^"(.*)"$/, '$1').toLowerCase().replace(/\s+/g, ' ').trim();
      const wordChar = (c) => c !== undefined && /[\p{L}\p{N}_]/u.test(c);
      const results = [];

      // 1. Every place the words appear as typed, in the order of the rules:
      // as whole words if they appear so anywhere ("is" is not "this"), else
      // as the start of a word (a word still being typed), else anywhere.
      const found = { whole: [], start: [], any: [] };
      for (let at = lower.indexOf(phrase); at !== -1; at = lower.indexOf(phrase, at + 1)) {
        const end = at + phrase.length;
        const startsWord = !wordChar(phrase[0]) || !wordChar(lower[at - 1]);
        const endsWord = !wordChar(phrase[phrase.length - 1]) || !wordChar(lower[end]);
        found[startsWord && endsWord ? 'whole' : startsWord ? 'start' : 'any'].push([at, end]);
      }
      const exact = found.whole.length ? found.whole : found.start.length ? found.start : found.any;
      // A hit in a heading comes before the hits in the text.
      const inHeading = (at) => this._text.sections.some((s) => at >= s.at && at < s.end);
      const ordered = [...exact.filter(([at]) => inHeading(at)), ...exact.filter(([at]) => !inHeading(at))];
      for (const [at, end] of ordered) {
        const section = this._sectionAt(at);
        results.push({
          key: `x${at}`,
          id: section.id,
          title: section.title,
          snippet: this._snippet(at, end, [[at, end]]),
          start: at,
          end,
          heading: inHeading(at),
        });
      }
      this.searchSummary = exact.length
        ? `${exact.length} ${exact.length === 1 ? 'place' : 'places'} with “${phrase}”`
        : '';

      // 2. For a query of several words, the sections with all of its words
      // (small words such as "is" and "the" left out), whole words, where
      // the words do not also stand together as typed.
      const small = new Set(
        ('a an and are as at be by can do does for from has have i if in into is it its my ' +
          'no not of on or so that the their them then there they this to was what when where ' +
          'which who will with you your').split(' '),
      );
      const words = phrase.split(' ').filter((w) => w.length > 1 && !small.has(w));
      if (words.length > 1 || (words.length === 1 && phrase.includes(' '))) {
        const { sections } = this._text;
        const withPhrase = new Set(exact.map(([at]) => this._sectionAt(at).id));
        sections.forEach((s, i) => {
          if (withPhrase.has(s.id)) return;
          const body = lower.slice(s.at, i + 1 < sections.length ? sections[i + 1].at : lower.length);
          const marks = [];
          for (const w of words) {
            const hits = [];
            for (let i = body.indexOf(w); i !== -1; i = body.indexOf(w, i + 1)) {
              if (!wordChar(body[i - 1]) && !wordChar(body[i + w.length])) hits.push(i);
            }
            if (!hits.length) return;
            for (const i of hits) marks.push([s.at + i, s.at + i + w.length]);
          }
          marks.sort((a, b) => a[0] - b[0]);
          const [at, end] = marks[0];
          results.push({
            key: `w${s.at}`,
            id: s.id,
            title: s.title,
            snippet: this._snippet(at, end, marks),
            start: at,
            end,
            words: true,
          });
        });
      }

      this.searchResults = results;
      this.showSearchResults = true;
      this._remember(q);
    },

    // The last search, offered again when the search is opened: filled in
    // and selected, so typing replaces it and Enter or a tap keeps it. Kept
    // in this browser only.
    _remember(q) {
      try {
        localStorage.setItem('rulesLastSearch', q);
      } catch (_) { /* storage blocked */ }
    },

    openSearch() {
      this.showSearchBar = true;
      if (!this.searchQuery) {
        let last = '';
        try {
          last = localStorage.getItem('rulesLastSearch') || '';
        } catch (_) { /* storage blocked */ }
        if (last) {
          this.searchQuery = last;
          this.performSearch();
        }
      }
      this.$nextTick(() => {
        this.$refs.searchInput.focus();
        this.$refs.searchInput.select();
      });
    },

    selectSearchResult(r) {
      if (r.heading) {
        this.scrollTo(r.id);
        history.replaceState(null, '', `#${r.id}`);
        this.searchQuery = '';
        this.searchResults = [];
        this.showSearchResults = false;
        return;
      }
      const { nodes, nodeOf, offsetOf } = this._text;
      const range = document.createRange();
      range.setStart(nodes[nodeOf[r.start]], offsetOf[r.start]);
      range.setEnd(nodes[nodeOf[r.end - 1]], offsetOf[r.end - 1] + 1);
      // The hit a third of the way down the pane, held there as the page settles.
      this._jumpTo((pane) =>
        range.getBoundingClientRect().top - pane.getBoundingClientRect().top -
        pane.clientHeight / 3
      );
      this._flash(range);
      if (r.id) history.replaceState(null, '', `#${r.id}`);
      this.searchQuery = '';
      this.searchResults = [];
      this.showSearchResults = false;
    },

    // Mark the hit in the page for a few seconds: a highlight of the range
    // where the browser has them, else the paragraph it is in.
    _flash(range) {
      if (globalThis.CSS && CSS.highlights && globalThis.Highlight) {
        CSS.highlights.set('rules-hit', new Highlight(range));
        clearTimeout(this._flashTimer);
        this._flashTimer = setTimeout(() => CSS.highlights.delete('rules-hit'), 4000);
        return;
      }
      const el = range.startContainer.parentElement.closest('p, li, td, th, blockquote, h2, h3, h4') ||
        range.startContainer.parentElement;
      el.style.transition = 'background 0.3s';
      el.style.background = '#fde68a';
      setTimeout(() => {
        el.style.background = '';
      }, 3000);
    },

    clearSearch() {
      this.searchQuery = '';
      this.searchResults = [];
      this.searchSummary = '';
      this.showSearchResults = false;
    },

    // ══════════════════════════════════════════════════════════
    // Chat (Kippa)
    // ══════════════════════════════════════════════════════════

    toggleChat() {
      this.chatOpen = !this.chatOpen;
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
      this.messages = chat.messages.map((m) => ({ text: m.text, isUser: m.isUser, streaming: false }));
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
        .map((m) => ({ text: m.text, isUser: m.isUser }));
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

      this.messages.push({ text: prompt, isUser: true, streaming: false });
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
     * Build a prompt that includes recent conversation history.
     * Packs the last N exchanges into a single text block so the
     * stateless server gets enough context for follow-up questions
     * and accurate tool calls.
     */
    _buildContextPrompt(currentPrompt) {
      const MAX_HISTORY = 3; // last 3 exchanges ≈ 6 messages
      // Filter out greeting, notes, streaming, and the message we just pushed
      const finished = this.messages.filter((m) => !m.streaming && !m.isGreeting && !m.isNote);
      // Take the last N*2 messages (pairs of user+assistant), excluding
      // the current user message we just appended
      const history = finished.slice(0, -1).slice(-(MAX_HISTORY * 2));

      if (history.length === 0) return currentPrompt;

      let context = 'Previous conversation:\n';
      for (const m of history) {
        const role = m.isUser ? 'User' : 'Kippa';
        context += `${role}: ${m.text}\n`;
      }
      context += `\nCurrent question: ${currentPrompt}`;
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
     * Parse markdown in chat bubble text for display.
     * Uses marked + DOMPurify which are loaded as vendor scripts.
     */
    renderChatMarkdown(text) {
      if (!text) return '';
      if (typeof marked !== 'undefined' && typeof DOMPurify !== 'undefined') {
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

    // Print / PDF: the toolbar's "Export to PDF" tile is a real <a> linking to the
    // pre-built kipukas_rules.pdf (see index.html). `pdfAvailable` (probed in init)
    // lets that anchor fall back to window.print() when the PDF isn't present.

    isStandalone() {
      return globalThis.matchMedia('(display-mode: standalone)').matches ||
        globalThis.matchMedia('(display-mode: fullscreen)').matches ||
        navigator.standalone === true;
    },

    openPdf(e) {
      // No pre-built PDF → print the HTML rules.
      if (!this.pdfAvailable) {
        e.preventDefault();
        globalThis.print();
        return;
      }
      // Installed PWA (esp. Firefox for Android): an <a target="_blank" download>
      // opens about:blank. Navigate the SAME top-level window instead so the
      // browser's built-in pdf.js renders the PDF in-app; the back gesture
      // returns to the rules book. Browser mode keeps the native download/_blank.
      if (this.isStandalone()) {
        e.preventDefault();
        globalThis.location.href = 'kipukas_rules.pdf';
      }
    },

    // ══════════════════════════════════════════════════════════
    // Hash navigation
    // ══════════════════════════════════════════════════════════

    handleHash() {
      const hash = globalThis.location.hash.slice(1);
      if (hash) this.scrollTo(hash);
    },

    handleContentClick(e) {
      const link = e.target.closest('a[href^="#"]');
      if (link) {
        e.preventDefault();
        const targetId = link.getAttribute('href').slice(1);
        this.scrollTo(targetId);
        history.replaceState(null, '', `#${targetId}`);
      }
    },
  }));
});
