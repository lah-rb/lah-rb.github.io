#!/usr/bin/env -S deno run -A
/**
 * offline-pages.ts — list the built site's pages for the service worker.
 *
 * The precache holds only the binder's shell (workbox-config.cjs), so that a
 * first visit's service worker takes over in seconds and the card art, which
 * only it can decode, is shown. The other pages are fetched in the background
 * once a page has settled (sw-src.js warmPages), from this list:
 * _site/offline-pages.json, {"pages": [{"url", "rev"}]}, rev a short hash of
 * the page so a changed page is fetched again and an unchanged one is not.
 *
 * Run by `deno task build:sw`, after Jekyll and before workbox-cli.
 */

import { walk } from 'jsr:@std/fs@1/walk';

const SITE = new URL('../_site/', import.meta.url).pathname;
// Not pages of the site (as workbox-config.cjs leaves them out), or the shell.
const SKIP = [
  /^assets\//,
  /^kipukas_rules_book\//,
  /^windows11\//,
  /^ios\//,
  /^android\//,
  /^YOLO_rqrr\//,
  /^runs\//,
  /^llmvp\//,
  /^index\.html$/,
  /^404\.html$/,
];

const pages: { url: string; rev: string }[] = [];
for await (const entry of walk(SITE, { exts: ['.html'], includeDirs: false })) {
  const rel = entry.path.slice(SITE.length);
  if (SKIP.some((re) => re.test(rel))) continue;
  const digest = await crypto.subtle.digest('SHA-256', await Deno.readFile(entry.path));
  const rev = Array.from(new Uint8Array(digest).slice(0, 6))
    .map((b) => b.toString(16).padStart(2, '0'))
    .join('');
  pages.push({ url: '/' + rel, rev });
}
pages.sort((a, b) => a.url.localeCompare(b.url));
await Deno.writeTextFile(SITE + 'offline-pages.json', JSON.stringify({ pages }));
console.log(`offline-pages.json: ${pages.length} pages`);
