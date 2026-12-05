/**
 * rules-book.js — Alpine.js component for the Kipukas Rules Book.
 *
 * Replaces: app.js, sidebar.js, search.js, chat.js, markdown.js
 * Pattern 11: Self-contained Alpine component with Tailwind utilities.
 *
 * Markdown rendering is handled at build time (build.ts pre-renders into HTML).
 * This component handles: TOC modal, scroll-spy, search, print. Kippa's chat
 * was here until 2026-12-04; it is a component of its own now
 * (assets/js/kippa-chat.js, _includes/kippa_chat.html), on the binder's
 * pages too, and the build puts it into this page.
 */

// ── Words matched by their spelling ───────────────────────────
//
// As Kippa matches card names (llmvp tools/card_lookup.py, "A name
// misspelled") and the binder's search matches words (kipukas-server/src/
// spelling.rs, which says more): each word is cut into three-letter pieces,
// each piece weighing -log2 of the share of words that hold it; two words are
// as alike as the weight of the pieces they share over the weight of all of
// theirs, and for words of four letters or more, a slip of a letter or two is
// credited as well. A word is taken for another at SPELLING_CLOSE or over.

const SPELLING_CLOSE = 0.7;

/**
 * The words of a text as the search reads them: lower case, anything but a
 * letter, a digit or "_" a break (an apostrophe too: Kippa drops it, but a
 * word joined across one is not in the text to be found).
 */
function spellingWords(text) {
  return text.toLowerCase().split(/[^\p{L}\p{N}_]+/u).filter(Boolean);
}

/** The three-letter pieces of a word, with a space either side; by letter, not code unit. */
function spellingPieces(word) {
  const padded = Array.from(` ${word} `);
  const out = [];
  for (let i = 0; i + 3 <= padded.length; i++) out.push(padded.slice(i, i + 3).join(''));
  return out;
}

/** The edit distance between two words, two letters swapped counting as one. */
function spellingEdits(a, b) {
  a = Array.from(a);
  b = Array.from(b);
  const rows = [Array.from({ length: b.length + 1 }, (_, j) => j)];
  for (let i = 1; i <= a.length; i++) {
    const last = rows[i - 1];
    const row = [i];
    for (let j = 1; j <= b.length; j++) {
      row[j] = Math.min(last[j] + 1, row[j - 1] + 1, last[j - 1] + (a[i - 1] !== b[j - 1] ? 1 : 0));
      if (i > 1 && j > 1 && a[i - 1] === b[j - 2] && a[i - 2] === b[j - 1]) {
        row[j] = Math.min(row[j], rows[i - 2][j - 2] + 1);
      }
    }
    rows.push(row);
  }
  return rows[a.length][b.length];
}

/** The words a search can find, and how to put a word it does not know as the closest of them. */
function spellingIndex(allWords) {
  const words = [...new Set(allWords)].sort();
  const held = new Map();
  for (const word of words) {
    for (const piece of new Set(spellingPieces(word))) held.set(piece, (held.get(piece) || 0) + 1);
  }
  const weight = new Map();
  for (const [piece, n] of held) weight.set(piece, Math.log2(words.length / n));
  const unseen = words.length > 1 ? Math.log2(words.length) : 1;
  const weigh = (piece) => (weight.has(piece) ? weight.get(piece) : unseen);
  const counts = (word) => {
    const out = new Map();
    for (const piece of spellingPieces(word)) out.set(piece, (out.get(piece) || 0) + 1);
    return out;
  };
  const alike = (a, b) => {
    const ca = counts(a);
    const cb = counts(b);
    let shared = 0;
    let whole = 0;
    for (const [p, n] of ca) {
      shared += weigh(p) * Math.min(n, cb.get(p) || 0);
      whole += weigh(p) * n;
    }
    for (const [p, n] of cb) whole += weigh(p) * n;
    let score = whole ? (2 * shared) / whole : 0;
    const la = Array.from(a).length;
    const lb = Array.from(b).length;
    if (Math.min(la, lb) >= 4) score = Math.max(score, 1 - spellingEdits(a, b) / Math.max(la, lb));
    return score;
  };
  // A word the search finds as it is: one that is it or starts with it.
  const knows = (word) => {
    let lo = 0;
    let hi = words.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (words[mid] < word) lo = mid + 1;
      else hi = mid;
    }
    return lo < words.length && words[lo].startsWith(word);
  };
  const closest = (word) => {
    let best = null;
    for (const known of words) {
      const score = alike(word, known);
      if (!best || score > best.score) best = { word: known, score };
    }
    return best;
  };
  return {
    alike,
    knows,
    closest,
    // What is typed, each word the search does not know put as the closest
    // word where one is close enough; null when no word was changed.
    respell(typed) {
      let changed = false;
      const out = spellingWords(typed).map((word) => {
        if (knows(word)) return word;
        const best = closest(word);
        if (!best || best.score < SPELLING_CLOSE) return word;
        changed = true;
        return best.word;
      });
      return changed ? out.join(' ') : null;
    },
  };
}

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
        // The applet drawer and Kippa's chat keep whether they are open to
        // themselves (_includes/applet_drawer.html, kippa_chat.html); their
        // buttons say so.
        const drawerOpen = !!document.querySelector('[aria-controls="applet-drawer"][aria-expanded="true"]');
        const chatOpen = !!document.querySelector('.kippa-button[aria-expanded="true"]');
        if (this.showSearchBar || this.tocOpen || drawerOpen || chatOpen) {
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
    // The words of the rules, for matching by spelling. Built at the first
    // search that finds nothing as typed.
    _spellingIndex: null,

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

    // The places in the rules with `phrase` (lower case, its spaces single):
    // the results of the first two steps of the search, and how many places
    // have it as typed.
    _find(phrase) {
      const { lower } = this._text;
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

      return { results, exact: exact.length };
    },

    performSearch() {
      const q = this.searchQuery.trim();
      if (q.length < 2) {
        this.searchResults = [];
        this.showSearchResults = false;
        return;
      }
      if (!this._text) this._text = this._buildText();
      const phrase = q.replace(/^"(.*)"$/, '$1').toLowerCase().replace(/\s+/g, ' ').trim();
      const places = (n, what) => `${n} ${n === 1 ? 'place' : 'places'} with “${what}”`;
      let { results, exact } = this._find(phrase);
      let summary = exact ? places(exact, phrase) : '';

      // 3. Where neither finds anything, the same with each word the rules
      // do not have put as the closest word by spelling that they do, as
      // Kippa matches card names: "initative" finds "initiative".
      if (!results.length) {
        if (!this._spellingIndex) {
          this._spellingIndex = spellingIndex(spellingWords(this._text.text));
        }
        const respelled = this._spellingIndex.respell(phrase);
        if (respelled) {
          ({ results, exact } = this._find(respelled));
          const found = exact ? places(exact, respelled) : `Sections with all of “${respelled}”`;
          if (results.length) summary = `Nothing for “${phrase}”. ${found}`;
        }
      }

      this.searchSummary = summary;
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
