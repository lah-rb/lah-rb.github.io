#!/usr/bin/env -S deno run -A

/**
 * build.ts — Produces a fully self-contained static dist/ folder.
 *
 * Steps:
 *   1. Clean dist/
 *   2. (Rules book links the shared, precached /assets/css/output.css directly —
 *      no private CSS copy, so the SW versions one CSS file site-wide.)
 *   3. Copy vendor JS (marked, DOMPurify) → dist/js/vendor/
 *   4. Copy app JS (rules-book.js) → dist/js/
 *   5. Copy print CSS → dist/css/
 *   6. Pre-render rules.md → HTML and inject into index.html
 *   7. (No search index since 2026-11-30: the search reads the page itself)
 *   8. Copy images/ → dist/images/ (if exists)
 *   9. Process index.html → dist/index.html (rewrite refs, inject content)
 *  10. Copy rules.html → dist/rules.html (the forward from the rules' old address)
 *
 * Ported from build.js (Node/CJS) → Deno-native TypeScript.
 * Phase 6: Unified Tailwind build — no more internal Tailwind compilation.
 */

import { Marked } from 'marked';
import { JSDOM } from 'jsdom';
import createDOMPurify from 'dompurify';
import { dirname, fromFileUrl, join, relative } from 'jsr:@std/path@1';
import { copySync, ensureDirSync, walkSync } from 'jsr:@std/fs@1';
import { existsSync } from 'jsr:@std/fs@1/exists';

const ROOT = dirname(dirname(fromFileUrl(import.meta.url)));
const DIST = join(ROOT, 'dist');

// ── Helpers ──────────────────────────────────────────────────

function clean(dir: string): void {
  try {
    Deno.removeSync(dir, { recursive: true });
  } catch {
    // directory may not exist
  }
  ensureDirSync(dir);
}

function copyFileSync(src: string, dest: string): void {
  ensureDirSync(dirname(dest));
  Deno.copyFileSync(src, dest);
}

function copyDirSync(src: string, dest: string): boolean {
  if (!existsSync(src)) return false;
  copySync(src, dest, { overwrite: true });
  return true;
}

// ── 1. Clean dist/ ──────────────────────────────────────────

console.log('🧹  Cleaning dist/...');
clean(DIST);

// ── 2. CSS: link the shared, precached site CSS directly ────
// No private copy — index.html's dev `../assets/css/output.css` link is rewritten
// to the absolute `/assets/css/output.css` (step 9a) so the Service Worker versions
// one CSS file for the whole site (precached via `assets/css/**`). This avoids the
// stale-CSS-on-update bug a separate game_rules/css/styles.css produced.

// ── 3. Copy vendor JS ───────────────────────────────────────

console.log('📦  Copying vendor JS...');

const vendors = [
  {
    src: join(ROOT, 'node_modules', 'marked', 'lib', 'marked.umd.js'),
    dest: join(DIST, 'js', 'vendor', 'marked.umd.js'),
  },
  {
    src: join(ROOT, 'node_modules', 'dompurify', 'dist', 'purify.min.js'),
    dest: join(DIST, 'js', 'vendor', 'purify.min.js'),
  },
];

for (const v of vendors) {
  copyFileSync(v.src, v.dest);
  console.log(`   → ${relative(ROOT, v.dest)}`);
}

// ── 4. Copy app JS ──────────────────────────────────────────

console.log('📄  Copying app JS...');

const jsFiles = ['rules-book.js'];
for (const file of jsFiles) {
  copyFileSync(join(ROOT, 'js', file), join(DIST, 'js', file));
  console.log(`   → dist/js/${file}`);
}

// ── 5. Copy print CSS ───────────────────────────────────────

console.log('🖨️   Copying print CSS...');
copyFileSync(join(ROOT, 'css', 'print.css'), join(DIST, 'css', 'print.css'));
console.log('   → dist/css/print.css');

// ── 6. Pre-render rules.md → HTML ───────────────────────────

console.log('📖  Pre-rendering rules.md → HTML...');

let mdText = Deno.readTextFileSync(join(ROOT, 'rules.md'));

// Convert manual page break markers to HTML divs
mdText = mdText.replace(/<!--\s*pagebreak\s*-->/gi, '<div class="page-break"></div>');

// ── Image classification (mirrors js/markdown.js) ────────────
const IMAGE_CLASSES: { test: RegExp; classes: string }[] = [
  { test: /_qr\./i, classes: 'w-20 h-20 object-cover rounded shadow-sm inline-block' },
  {
    test: /\/(capital|basecamp|soul_token|d6|diel_die|d20)\./i,
    classes: 'w-64 h-auto rounded-lg shadow-md mx-auto block',
  },
  {
    test: /\/(A_frame|log_cabin|plain_house|modern_home|boat|tunnel|dock)\./i,
    classes: 'w-36 h-auto rounded-lg shadow-md mx-auto block',
  },
  { test: /\/initials\./i, classes: 'w-16 h-auto !shadow-none' },
  { test: /\/front_cover/i, classes: 'w-96 h-auto rounded-xl shadow-lg mx-auto block' },
  {
    test: /\/(hilbert_king_of_avian_frogs|myrthvither_raven)(_back)?\./i,
    classes: 'w-96 h-auto rounded-xl shadow-lg',
  },
  { test: /\/keal_means_/i, classes: 'max-w-sm h-auto rounded-lg shadow-md' },
  { test: /\/(QR_modal|QR_scanner)\./i, classes: 'max-w-sm h-auto rounded-lg shadow-md' },
  { test: /\/fists_/i, classes: 'max-w-sm h-auto rounded-lg shadow-md' },
  { test: /\/recipe_lookup/i, classes: 'max-w-sm h-auto rounded-lg shadow-md' },
  {
    test: /\/(motives|placement_courtesy|12_slot_rec_mat)/i,
    classes: 'max-w-md h-auto rounded-lg shadow mx-auto block',
  },
  { test: /\/map_top_example/i, classes: 'max-w-sm h-auto rounded-xl shadow-lg' },
  {
    test: /\/(map_perspective|map_top)\./i,
    classes: 'max-w-lg h-auto rounded-xl shadow-lg mx-auto block',
  },
];
const DEFAULT_IMG_CLASSES = 'max-w-md h-auto rounded-lg shadow-md';

function classifyImage(src: string): string {
  for (const rule of IMAGE_CLASSES) {
    if (rule.test.test(src)) return rule.classes;
  }
  return DEFAULT_IMG_CLASSES;
}

// Longest-side pixel cap for the in-browser JXL decode, bucketed by display size
// (the SW/WASM decode + BMP stay small). Only applied to .jxl raster images.
function previewSize(classes: string): number {
  if (/\bw-(16|20|36)\b/.test(classes)) return 384; // tokens, QR thumbs, geo markers
  if (/\bmax-w-lg\b/.test(classes)) return 1152; // big maps
  return 768; // w-64/w-96/max-w-sm/max-w-md/covers/default
}

// Same custom renderer as before — handles {#id} header anchors + image classes
const headerRegex = /\{#([^}]+)\}\s*$/;

interface HeadingToken {
  text: string;
  depth: number;
}

interface ImageToken {
  href: string;
  title: string | null;
  text: string;
}

const customRenderer = {
  heading({ text, depth }: HeadingToken): string {
    const match = text.match(headerRegex);
    let id: string, cleanText: string;
    if (match) {
      id = match[1];
      cleanText = text.replace(headerRegex, '').trim();
    } else {
      id = text
        .toLowerCase()
        .replace(/<[^>]*>/g, '')
        .replace(/[^\w\s-]/g, '')
        .replace(/\s+/g, '_')
        .replace(/-+/g, '_')
        .trim();
      cleanText = text;
    }
    if (!cleanText) return '';
    const anchor = `<a class="header-anchor" href="#${id}" title="Link to this section">#</a>`;
    return `<h${depth} id="${id}">${cleanText}${anchor}</h${depth}>\n`;
  },
  image({ href, title, text }: ImageToken): string {
    const classes = classifyImage(href || '');
    const alt = (text || '').replace(/"/g, '&quot;');
    const titleAttr = title ? ` title="${title.replace(/"/g, '&quot;')}"` : '';
    // .jxl images decode in-browser via the SW/WASM pool — size the decode to the
    // display box with ?d so it stays cheap. (Vectors/SVG keep their src as-is.)
    const src = (href || '').endsWith('.jxl')
      ? `${href}?d=${previewSize(classes)}`
      : href;
    return `<img src="${src}" alt="${alt}" class="${classes}"${titleAttr} loading="lazy">`;
  },
};

const markedInstance = new Marked({ renderer: customRenderer, breaks: true, gfm: true });
const rawHtml = markedInstance.parse(mdText) as string;

// Sanitize with DOMPurify via jsdom (allow class + loading attrs for Tailwind image styling)
const dom = new JSDOM('');
const DOMPurify = createDOMPurify(dom.window as unknown as Window);
const sanitizedHtml = DOMPurify.sanitize(rawHtml, {
  ADD_ATTR: ['id', 'target', 'class', 'loading'],
});

// Post-process: group multi-image paragraphs into flex rows (via JSDOM)
const contentDom = new JSDOM(`<div id="rules-content">${sanitizedHtml}</div>`);
const contentEl = contentDom.window.document.getElementById('rules-content')!;
contentEl.querySelectorAll('p').forEach((p) => {
  const imgs = p.querySelectorAll('img');
  if (imgs.length < 2) return;
  const textOnly = p.cloneNode(true) as HTMLElement;
  textOnly.querySelectorAll('img, a').forEach((el) => el.remove());
  if (textOnly.textContent!.trim().length > 10) return;
  // Add flex classes
  ['flex', 'flex-wrap', 'gap-4', 'items-start', 'justify-center', 'my-6', 'not-prose'].forEach(
    (c) => p.classList.add(c),
  );
  imgs.forEach((img) => {
    img.classList.remove('mx-auto', 'block');
    img.classList.add('flex-shrink-0');
    img.classList.add(imgs.length === 2 ? 'max-w-[48%]' : 'max-w-[30%]');
  });
});
const preRenderedContent = contentEl.innerHTML;

// Count headers for verification
const headerMatches = preRenderedContent.match(/<h[23]\s/g) || [];
console.log(
  `   → Rendered ${headerMatches.length} sections (${
    (preRenderedContent.length / 1024).toFixed(1)
  } KB)`,
);

// ── 7. (No search index: the page's search reads the page itself,
//        js/rules-book.js performSearch.)

// ── 8. Copy images/ (if exists) ─────────────────────────────

const imagesDir = join(ROOT, 'images');
if (copyDirSync(imagesDir, join(DIST, 'images'))) {
  let count = 0;
  for (const _entry of walkSync(imagesDir)) {
    count++;
  }
  console.log(`🖼️   Copied images/ (${count} files)`);
} else {
  console.log('⚠️   No images/ directory found — skipping');
}

// ── 9. Process index.html ────────────────────────────────────

console.log('🏗️   Processing index.html...');

let html = Deno.readTextFileSync(join(ROOT, 'index.html'));

// 9a. Point the rules book at the shared, precached site CSS (absolute path)
html = html.replace(
  'href="../assets/css/output.css"',
  'href="/assets/css/output.css"',
);

// 9b. Inject pre-rendered rules content into #rules-content div
html = html.replace(
  /(<div id="rules-content"[^>]*>)[\s\S]*?(<\/div>\s*<\/main>)/,
  `$1\n${preRenderedContent}\n            $2`,
);

// The page loads no Markdown scripts of its own: Kippa's chat fetches the
// copies in js/vendor/ the first time it is opened (assets/js/kippa-chat.js).

// 9c. The applet drawer: the binder's own markup for it, and the dialogs it
// opens, in place of the marker in the toolbar, so the two cannot drift
// apart. The drawer's one piece of Liquid is where the binder's pages put
// their game tools (the Play group); the rules book has none, so it goes.
// Any other Liquid, a missing marker or a missing file stops the build.
const DRAWER_MARKER = '<!-- applet-drawer -->';
if (!html.includes(DRAWER_MARKER)) throw new Error(`index.html has no ${DRAWER_MARKER} marker`);
const drawer = ['applet_drawer.html', 'recipe_tool.html']
  .map((name) => Deno.readTextFileSync(join(ROOT, '..', '_includes', name)))
  .join('\n')
  .replace('{{ include.play }}', '');
if (/\{[%{]/.test(drawer)) throw new Error('the applet drawer files hold Liquid');
html = html.replace(DRAWER_MARKER, () => drawer);

// 9d. Kippa's chat: the binder's own markup for it (it loads its script
// itself), at the bottom right inside the toolbar, in place of its marker.
const KIPPA_MARKER = '<!-- kippa-chat -->';
if (!html.includes(KIPPA_MARKER)) throw new Error(`index.html has no ${KIPPA_MARKER} marker`);
const kippa = Deno.readTextFileSync(join(ROOT, '..', '_includes', 'kippa_chat.html'));
if (/\{[%{]/.test(kippa)) throw new Error('kippa_chat.html holds Liquid');
html = html.replace(KIPPA_MARKER, () => kippa);

Deno.writeTextFileSync(join(DIST, 'index.html'), html);
console.log('   → dist/index.html (with the applet drawer)');

// ── 10. The forward from the old address ─────────────────────
// The rules were at game_rules/rules.html until they moved to index.html.
// rules.html sends old links and bookmarks on; it is copied as it is.

copyFileSync(join(ROOT, 'rules.html'), join(DIST, 'rules.html'));
console.log('↪️   Copied rules.html (forward to index.html)');

// ── Done ─────────────────────────────────────────────────────

interface DistFile {
  name: string;
  size: number;
}

const distFiles: DistFile[] = [];
for (const entry of walkSync(DIST, { includeDirs: false })) {
  const stat = Deno.statSync(entry.path);
  distFiles.push({ name: relative(DIST, entry.path), size: stat.size });
}

console.log('\n✅  Build complete! dist/ contents:\n');
let totalSize = 0;
for (const f of distFiles) {
  const sizeKB = (f.size / 1024).toFixed(1);
  totalSize += f.size;
  console.log(`   ${f.name.padEnd(40)} ${sizeKB.padStart(8)} KB`);
}
console.log(`${''.padEnd(52, '─')}`);
console.log(`   ${'Total'.padEnd(40)} ${(totalSize / 1024).toFixed(1).padStart(8)} KB`);
console.log(`\n🚀  Deploy the dist/ folder to any static host.\n`);
