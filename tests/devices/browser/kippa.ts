/**
 * Kippa's chat in a corner of the page, used as a player would, without
 * asking it anything.
 *
 * One browser, a phone's size. On the binder home, a card page and the rules
 * book, Kippa's button is at the bottom right, inside the toolbar but fixed on
 * its own, not inside the tiles' fixed column (nor is a card's copies
 * control), so that it moves with a phone's address bar. Left
 * alone, it fades with the toolbar's tiles, and a first tap then only wakes
 * the toolbar; the next opens the chat, on Kippa's greeting, and fetches the
 * Markdown scripts it draws answers with (not before). While the chat is open
 * the button does not fade. The line the chat would send before a question
 * names the page (the binder's home page, the card with its address, the
 * rules book). Nothing goes to Kippa's server: a question is what opens a
 * connection, and none is asked here.
 *
 *   deno run -A browser/kippa.ts [site]
 */
import type { Page } from 'puppeteer-core';
import type { Checks } from './site.ts';
import { alone, go, launch, sleep, until } from './site.ts';
import { device } from './sync.ts';

/** Where Kippa's button is and how it looks, and whether the chat is open. */
function kippa(page: Page) {
  return page.evaluate(() => {
    const button = document.querySelector('.kippa-button') as HTMLElement | null;
    const panel = document.getElementById('chat-panel');
    const rect = button?.getBoundingClientRect();
    // A fixed element at the bottom with a fixed element around it snaps into
    // place after a phone's address bar slides away, instead of moving with
    // it: Kippa and the copies' control must be fixed on their own.
    const fixedAround = (el: Element | null) => {
      for (let up = el?.parentElement; up; up = up.parentElement) {
        if (getComputedStyle(up).position === 'fixed') return true;
      }
      return false;
    };
    const holder = document.querySelector('[x-data="kippaChat"]');
    const copies = document.querySelector('[data-engine-view^="/api/card/copies"]');
    return {
      there: !!button,
      inToolbar: !!button?.closest('.ghost-toolbar'),
      alone: !!holder && getComputedStyle(holder).position === 'fixed' && !fixedAround(holder) &&
        (!copies || !fixedAround(copies)),
      corner: !!rect && innerWidth - rect.right < 32 && innerHeight - rect.bottom < 32,
      opacity: button ? Number(getComputedStyle(button).opacity) : -1,
      open: !!panel && getComputedStyle(panel).display !== 'none',
      greeting: panel?.textContent?.includes("Hi! I'm Kippa.") ?? false,
      markdown: 'marked' in globalThis && 'DOMPurify' in globalThis,
    };
  });
}

/** Tap Kippa's button as a finger would: where it is on the screen. */
async function tapKippa(page: Page) {
  const at = await page.evaluate(() => {
    const r = document.querySelector('.kippa-button')!.getBoundingClientRect();
    return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
  });
  await page.mouse.click(at.x, at.y);
}

/** Wait for a page with its engine and Kippa's button (the rules book has no binder QR tile). */
async function goKippa(page: Page, address: string) {
  await page.goto(address, { waitUntil: 'load' });
  await until(
    'the page and Kippa',
    () =>
      page.evaluate(() =>
        'kipukasViews' in globalThis && !!document.querySelector('.kippa-button')
      ),
    40000,
  );
  await sleep(500);
}

export async function run(site: string, checks: Checks) {
  const browser = await launch();
  try {
    const { page, seen, close } = await device(browser, null);
    await page.setViewport({ width: 375, height: 700 });
    const toKippa: string[] = [];
    page.on('request', (request) => {
      if (/kippa\.kipukas\.us/.test(request.url())) toKippa.push(request.url());
    });

    const pages: [string, string, RegExp][] = [
      ['the binder home', `${site}/`, /^the binder's home page, https:\/\/www\.kipukas\.cards\/$/],
      [
        'a card page',
        `${site}/brox_the_defiant/`,
        /^the page of the card Brox The Defiant, https:\/\/www\.kipukas\.cards\/brox_the_defiant\/$/,
      ],
      [
        'the rules book',
        `${site}/game_rules/#rogue`,
        /^the rules book, at the section "Rogue Species", https:\/\/www\.kipukas\.cards\/game_rules\/index\.html#rogue$/,
      ],
    ];
    for (const [name, address, expected] of pages) {
      if (name === 'the binder home') await go(page, address);
      else await goKippa(page, address);
      const first = await kippa(page);
      checks.check(
        `kippa: on ${name} its button is at the bottom right, in the toolbar but fixed on its own (as the copies' control is), the chat closed and no Markdown scripts yet`,
        first.there && first.inToolbar && first.alone && first.corner && !first.open &&
          !first.markdown,
        JSON.stringify(first),
      );

      // Left alone, it fades with the tiles; a first tap only wakes them.
      await sleep(4800);
      const faded = await kippa(page);
      await tapKippa(page);
      await sleep(400);
      const woken = await kippa(page);
      checks.check(
        `kippa: on ${name} it fades when left alone, and a first tap only wakes the toolbar`,
        faded.opacity < 0.6 && !woken.open && woken.opacity > 0.9,
        JSON.stringify({ faded: faded.opacity, woken }),
      );

      await tapKippa(page);
      await until('the chat', async () => (await kippa(page)).open);
      await until('the Markdown scripts', async () => (await kippa(page)).markdown, 10000).catch(
        () => {},
      );
      const opened = await kippa(page);
      await sleep(4800);
      const stays = await kippa(page);
      checks.check(
        `kippa: on ${name} the next tap opens the chat on its greeting, fetches the Markdown scripts, and the button stays clear while it is open`,
        opened.open && opened.greeting && opened.markdown && stays.open && stays.opacity > 0.9,
        JSON.stringify({ opened, stays: stays.opacity }),
      );
      // The page the chat would send with a question asked now.
      const line = await page.evaluate(() => {
        const el = document.querySelector('[x-data="kippaChat"]') as HTMLElement;
        // deno-lint-ignore no-explicit-any
        return (globalThis as any).Alpine.$data(el)._pageNow() as string;
      });
      checks.check(
        `kippa: on ${name} the line sent before a question names the page`,
        expected.test(line),
        line,
      );
      await tapKippa(page);
      await until('closed', async () => !(await kippa(page)).open);
    }

    checks.check(
      "kippa: nothing went to Kippa's server (no question was asked)",
      toKippa.length === 0,
      toKippa.slice(0, 3).join(' '),
    );
    checks.check(
      'kippa: no script errors',
      seen.problems.length === 0,
      seen.problems.slice(0, 3).join(' | '),
    );
    await close();
  } finally {
    await browser.close();
  }
}

if (import.meta.main) await alone(run);
