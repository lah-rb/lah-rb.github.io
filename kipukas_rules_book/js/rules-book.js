/**
 * rules-book.js — Alpine.js component for the Kipukas Rules Book.
 *
 * Replaces: app.js, sidebar.js, search.js, chat.js, markdown.js
 * Pattern 11: Self-contained Alpine component with Tailwind utilities.
 *
 * Markdown rendering is handled at build time (build.ts pre-renders into HTML).
 * This component handles: TOC modal, scroll-spy, search, chat (Kippa), print.
 */

document.addEventListener('alpine:init', () => {
  Alpine.data('rulesBook', () => ({
    // ── TOC (modal) ───────────────────────────────────────────
    tocOpen: false,
    headers: [],
    activeId: '',
    _observer: null,

    // ── Toolbar (idle ghost on mobile) ────────────────────────
    toolbarIdle: false,
    showHamburger: false,
    // Collapsible tools group (search/QR/PDF/TOC). Persisted so a collapse sticks
    // across reloads; global $persist needs an explicit key inside Alpine.data().
    showTools: Alpine.$persist(true).as('rulesShowTools'),
    _idleTimer: null,

    // ── Search ────────────────────────────────────────────────
    searchQuery: '',
    searchResults: [],
    searchIndex: [],
    showSearchResults: false,
    showSearchBar: false,
    _searchDebounce: null,

    // ── Chat (Kippa) ──────────────────────────────────────────
    chatOpen: false,
    messages: [],
    chatInput: '',
    chatConnected: false,
    chatStreaming: false,
    // What the server says beside an answer (it is taking longer). Never part
    // of the answer's text, and gone as soon as the answer starts or ends.
    chatNotice: '',
    // True once the server has refused the `notice` field: a server from
    // before it. The stream is then asked for as it always was.
    _noNotice: false,
    _ws: null,
    _subscriptionId: 0,
    _wsReconnectAttempts: 0,
    _maxReconnectAttempts: 5,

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

      // Load search index (generated at build time)
      this.loadSearchIndex();

      // Probe for pre-built PDF
      fetch('kipukas_rules.pdf', { method: 'HEAD' })
        .then((r) => {
          this.pdfAvailable = r.ok;
        })
        .catch(() => {
          this.pdfAvailable = false;
        });

      // Handle initial hash
      if (globalThis.location.hash) {
        const id = globalThis.location.hash.slice(1);
        setTimeout(() => this.scrollTo(id), 150);
      }

      // Prevent outer page scroll — only #content-scroll should scroll
      globalThis.addEventListener(
        'scroll',
        () => {
          if (globalThis.scrollY !== 0) globalThis.scrollTo(0, 0);
        },
        { passive: false },
      );

      // Watch chat messages for auto-scroll
      this.$watch('messages', () => {
        this.$nextTick(() => {
          const el = this.$refs.chatMessages;
          if (el) el.scrollTop = el.scrollHeight;
        });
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
          rootMargin: '-10% 0px -80% 0px',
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
        if (this.showSearchBar || this.tocOpen || this.showHamburger) {
          this.pokeToolbar();
        } else {
          this.toolbarIdle = true;
        }
      }, 4000);
    },

    scrollTo(targetId) {
      const target = document.getElementById(targetId);
      if (!target) return;
      const scrollContainer = document.getElementById('content-scroll');
      const containerRect = scrollContainer.getBoundingClientRect();
      const targetRect = target.getBoundingClientRect();
      const offset = targetRect.top - containerRect.top + scrollContainer.scrollTop;
      scrollContainer.scrollTo({ top: offset, behavior: 'smooth' });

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

    loadSearchIndex() {
      fetch('js/search-index.json')
        .then((r) => r.json())
        .then((data) => {
          this.searchIndex = data;
        })
        .catch(() => {
          // Fallback: build index from DOM (dev mode without build)
          this.buildIndexFromDOM();
        });
    },

    buildIndexFromDOM() {
      const content = document.getElementById('rules-content');
      if (!content) return;
      const allHeaders = content.querySelectorAll('h2, h3');
      this.searchIndex = [];
      allHeaders.forEach((header) => {
        const id = header.id || '';
        const title = header.textContent.replace('#', '').trim();
        if (!title) return;
        let text = '';
        let sibling = header.nextElementSibling;
        while (sibling && !sibling.matches('h2, h3')) {
          text += ' ' + sibling.textContent;
          sibling = sibling.nextElementSibling;
        }
        this.searchIndex.push({ id, title, text: text.trim() });
      });
    },

    onSearchInput() {
      clearTimeout(this._searchDebounce);
      this._searchDebounce = setTimeout(() => this.performSearch(), 200);
    },

    performSearch() {
      const q = this.searchQuery.trim();
      if (q.length < 2) {
        this.searchResults = [];
        this.showSearchResults = false;
        return;
      }

      const terms = q.toLowerCase().split(/\s+/).filter((t) => t.length > 1);
      const results = [];

      this.searchIndex.forEach((section) => {
        const haystack = (section.title + ' ' + section.text).toLowerCase();
        const allMatch = terms.every((term) => haystack.includes(term));
        if (!allMatch) return;

        // Build snippet around first match
        const fullText = section.title + ' ' + section.text;
        const lowerFull = fullText.toLowerCase();
        const firstIdx = lowerFull.indexOf(terms[0]);
        const snippetStart = Math.max(0, firstIdx - 40);
        const snippetEnd = Math.min(fullText.length, firstIdx + terms[0].length + 80);
        let snippet = (snippetStart > 0 ? '...' : '') +
          fullText.slice(snippetStart, snippetEnd) +
          (snippetEnd < fullText.length ? '...' : '');

        // Highlight terms
        terms.forEach((term) => {
          const regex = new RegExp(`(${term.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')})`, 'gi');
          snippet = snippet.replace(regex, '<mark class="search-highlight">$1</mark>');
        });

        results.push({ id: section.id, title: section.title, snippet });
      });

      this.searchResults = results.slice(0, 15);
      this.showSearchResults = true;
    },

    selectSearchResult(id) {
      this.scrollTo(id);
      history.replaceState(null, '', `#${id}`);
      this.searchQuery = '';
      this.searchResults = [];
      this.showSearchResults = false;
    },

    clearSearch() {
      this.searchQuery = '';
      this.searchResults = [];
      this.showSearchResults = false;
    },

    // ══════════════════════════════════════════════════════════
    // Chat (Kippa)
    // ══════════════════════════════════════════════════════════

    toggleChat() {
      this.chatOpen = !this.chatOpen;
      if (this.chatOpen && !this._ws) {
        this.initWebSocket();
      }
    },

    initWebSocket() {
      if (!navigator.onLine) {
        this.messages.push({
          text:
            'Kippa is unavailable offline. Search the rules or browse the table of contents instead!',
          isUser: false,
          streaming: false,
        });
        return;
      }

      const wsUrl = 'wss://kippa.kipukas.us/graphql';
      if (
        this._ws?.readyState === WebSocket.OPEN || this._ws?.readyState === WebSocket.CONNECTING
      ) {
        return;
      }

      this._ws = new WebSocket(wsUrl, 'graphql-transport-ws');

      this._ws.onopen = () => {
        this._ws.send(JSON.stringify({ type: 'connection_init' }));
      };

      this._ws.onmessage = (event) => {
        const msg = JSON.parse(event.data);
        if (msg.type === 'connection_ack') {
          this.chatConnected = true;
          this._wsReconnectAttempts = 0;
          // Clear stale context (bfcache / soft-nav) and start fresh
          this.messages = [];
          this.messages.push({
            text: "Hi! I'm Kippa. Ask me anything about the Kipukas rules.",
            isUser: false,
            streaming: false,
            isGreeting: true,
          });
        } else if (msg.type === 'connection_error') {
          this.chatConnected = false;
        }
      };

      this._ws.onerror = () => {
        this.chatConnected = false;
      };

      this._ws.onclose = () => {
        this.chatConnected = false;
        if (this._wsReconnectAttempts < this._maxReconnectAttempts) {
          this._wsReconnectAttempts++;
          const delay = Math.min(1000 * Math.pow(2, this._wsReconnectAttempts - 1), 30000);
          setTimeout(() => this.initWebSocket(), delay);
        }
      };
    },

    async sendMessage() {
      const prompt = this.chatInput.trim();
      if (!prompt || this.chatStreaming) return;

      this.messages.push({ text: prompt, isUser: true, streaming: false });
      this.chatInput = '';
      this.chatStreaming = true;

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
        });
      } catch {
        this.messages.push({
          text: 'Sorry, something went wrong. Please try again.',
          isUser: false,
          streaming: false,
        });
      } finally {
        this.chatStreaming = false;
        this.chatNotice = '';
      }
    },

    /** One try at an answer: the stream, or HTTP if the stream fails. Resolves
     * to the answer's text ('' when none came). */
    _ask(prompt) {
      return this._streamCompletion(prompt)
        .catch(() => this._sendHTTP(prompt))
        .then((result) => result?.text ?? '');
    },

    /**
     * Build a prompt that includes recent conversation history.
     * Packs the last N exchanges into a single text block so the
     * stateless server gets enough context for follow-up questions
     * and accurate tool calls.
     */
    _buildContextPrompt(currentPrompt) {
      const MAX_HISTORY = 3; // last 3 exchanges ≈ 6 messages
      // Filter out greeting, streaming, and the message we just pushed
      const finished = this.messages.filter((m) => !m.streaming && !m.isGreeting);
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

    _streamCompletion(prompt) {
      return new Promise((resolve, reject) => {
        if (!this.chatConnected || this._ws?.readyState !== WebSocket.OPEN) {
          reject(new Error('WebSocket not connected'));
          return;
        }

        const currentSubId = (++this._subscriptionId).toString();
        let accumulatedText = '';
        let msgIndex = -1;
        let settled = false;
        let timer = null;
        const originalOnMessage = this._ws.onmessage;

        // Every way out goes through here: the timer stopped, the socket's
        // own handler back in place, the notice gone.
        const settle = (fn, value) => {
          if (settled) return;
          settled = true;
          clearTimeout(timer);
          this._ws.onmessage = originalOnMessage;
          this.chatNotice = '';
          if (msgIndex >= 0) this.messages[msgIndex].streaming = false;
          fn(value);
        };

        // Stop listening two minutes after asking, with whatever has come.
        const listen = () => {
          clearTimeout(timer);
          timer = setTimeout(() => {
            if (settled) return;
            this._ws.send(JSON.stringify({ id: currentSubId, type: 'complete' }));
            settle(resolve, { text: accumulatedText });
          }, 120000);
        };

        const refused = (message) => {
          if (!this._noNotice && /notice/.test(message)) {
            // A server from before the notice: ask as it always was asked.
            this._noNotice = true;
            settled = true;
            clearTimeout(timer);
            this._ws.onmessage = originalOnMessage;
            this._streamCompletion(prompt).then(resolve, reject);
            return;
          }
          settle(reject, new Error(message || 'Subscription error'));
        };

        this._ws.onmessage = (event) => {
          const msg = JSON.parse(event.data);
          if (msg.id !== currentSubId) {
            originalOnMessage(event);
            return;
          }
          switch (msg.type) {
            case 'next': {
              if (msg.payload?.errors?.length) {
                refused(msg.payload.errors[0]?.message);
                break;
              }
              const chunk = msg.payload?.data?.streamCompletion;
              if (!chunk) break;
              if (chunk.notice) {
                // The first try came back with nothing and the server is
                // asking again: say so, and give that try its two minutes.
                this.chatNotice = chunk.notice;
                listen();
              }
              accumulatedText += chunk.text ?? '';
              // No bubble until there is text to show: an answer that
              // comes back empty is asked again, not shown empty.
              if (msgIndex === -1 && accumulatedText.trim()) {
                this.chatNotice = '';
                this.messages.push({
                  text: accumulatedText,
                  isUser: false,
                  streaming: true,
                });
                msgIndex = this.messages.length - 1;
              } else if (msgIndex >= 0) {
                this.messages[msgIndex].text = accumulatedText;
              }
              if (chunk.isComplete) {
                this._ws.send(JSON.stringify({ id: currentSubId, type: 'complete' }));
                settle(resolve, { text: accumulatedText });
              }
              break;
            }
            case 'error': {
              const first = Array.isArray(msg.payload) ? msg.payload[0] : msg.payload;
              refused(first?.message);
              break;
            }
            case 'complete':
              // The server ended the stream without a last chunk.
              settle(resolve, { text: accumulatedText });
              break;
          }
        };

        this._ws.send(JSON.stringify({
          id: currentSubId,
          type: 'subscribe',
          payload: {
            query: `subscription { streamCompletion(request: { prompt: ${
              JSON.stringify(prompt)
            } }, useTools: true) { text isComplete${this._noNotice ? '' : ' notice'} } }`,
          },
        }));
        listen();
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
