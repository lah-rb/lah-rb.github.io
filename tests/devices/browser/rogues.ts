/**
 * Rogue souls: the rogue box (Rogues in the applet drawer), used as a player would.
 *
 * One browser. "(+) Add Rogue" opens the form; a name and a starting base
 * camp put a rogue down; "Move 1 stand" takes it along one path of the map
 * at a time (checked against the map file the engine is compiled from); the
 * rogues are there on the next page; X takes one off; New Game takes them
 * all. The box fits a phone's width.
 *
 *   deno run -A browser/rogues.ts [site]
 */
import type { Page } from 'puppeteer-core';
import type { Checks } from './site.ts';
import { alone, go, launch, until } from './site.ts';
import { device, post } from './sync.ts';

const VIEW = '[data-engine-view="/api/game/rogues"]';

/** The map's paths, read from the file the engine reads. */
function readMap(): Map<string, string[]> {
  const text = Deno.readTextFileSync(
    new URL('../../../kipukas-server/maps/main_play_map.txt', import.meta.url),
  );
  const map = new Map<string, string[]>();
  for (const line of text.split('\n').map((l) => l.trim())) {
    const found = line.match(/^(\w+)\((.*)\)$/);
    if (found) map.set(found[1], found[2].split(',').map((s) => s.trim()));
  }
  return map;
}

/** What the box shows: whether its form is open, and each rogue's line. */
function box(page: Page) {
  return page.evaluate((VIEW) => {
    const view = document.querySelector(VIEW);
    const form = view?.querySelector('form');
    return {
      drawn: !!view?.textContent?.includes('(+) Add Rogue'),
      formOpen: !!form && form.offsetParent !== null,
      refused: view?.querySelector('[role="alert"]')?.textContent ?? '',
      rogues: [...(view?.querySelectorAll('li') ?? [])].map((li) => ({
        name: li.querySelector('strong')?.textContent ?? '',
        spot: (li.querySelector('strong + span')?.textContent ?? '').replace(/^at /, ''),
      })),
    };
  }, VIEW);
}

/**
 * Open the box from Rogues in the applet drawer. The toolbar is woken first,
 * or it swallows the press on the drawer's tile.
 */
async function openBox(page: Page) {
  await page.evaluate(() => {
    const bar = document.querySelector('.ghost-toolbar');
    if (bar) bar.dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, key: 'Shift' }));
    const drawer = document.querySelector('button[aria-label="Applets"]');
    if (!(drawer instanceof HTMLElement)) throw new Error('no applet drawer on this page');
    drawer.click();
    const item = [...document.querySelectorAll('#applet-drawer .drawer-item')].find((i) =>
      i.textContent!.trim() === 'Rogues'
    );
    if (!(item instanceof HTMLElement)) throw new Error('no Rogues in the drawer');
    item.click();
  });
  await until('the rogue box', async () => (await box(page)).drawn);
}

/** Press a button in the box by its words, or by its label. */
function press(page: Page, words: string) {
  return page.evaluate(
    (VIEW, words) => {
      const button = [...document.querySelectorAll(`${VIEW} button`)].find((b) =>
        b.textContent?.trim() === words || b.getAttribute('aria-label') === words
      );
      if (!(button instanceof HTMLElement)) throw new Error(`no "${words}" in the rogue box`);
      button.click();
    },
    VIEW,
    words,
  );
}

/** Fill the form and press Enter. */
async function putDown(page: Page, name: string, camp: string) {
  await press(page, '(+) Add Rogue');
  await until('the form', async () => (await box(page)).formOpen);
  await page.type(`${VIEW} input[name="name"]`, name);
  await page.type(`${VIEW} input[name="camp"]`, camp);
  const before = (await box(page)).rogues.length;
  await press(page, 'Enter');
  await until('the new line', async () => (await box(page)).rogues.length === before + 1);
}

/** Where the box sits against the page's width. */
function fits(page: Page) {
  return page.evaluate((VIEW) => {
    const rect = document.querySelector(VIEW)!.getBoundingClientRect();
    return {
      left: rect.left,
      right: rect.right,
      width: innerWidth,
      ok: rect.left >= 0 && rect.right <= innerWidth,
    };
  }, VIEW);
}

export async function run(site: string, checks: Checks) {
  const paths = readMap();
  const browser = await launch();
  try {
    const { page, seen, close } = await device(browser, null);
    await page.setViewport({ width: 360, height: 760 });

    await go(page, `${site}/`);
    await openBox(page);
    const empty = await box(page);
    checks.check(
      'rogues: the box starts with "(+) Add Rogue" and nothing else',
      empty.rogues.length === 0 && !empty.formOpen,
      JSON.stringify(empty),
    );
    const width = await fits(page);
    checks.check('rogues: the box fits a phone 360 wide', width.ok, JSON.stringify(width));

    await putDown(page, 'Sboi: Threat++', '4');
    const one = await box(page);
    checks.check(
      'rogues: a name and a starting base camp put a rogue down, and the form closes',
      one.rogues.length === 1 && one.rogues[0].name === 'Sboi: Threat++' &&
        one.rogues[0].spot === '4' && !one.formOpen,
      JSON.stringify(one),
    );

    // ── Moving, one stand a tap ──

    let spot = '4';
    const walk = [spot];
    let offPath = '';
    for (let i = 0; i < 25; i++) {
      await press(page, 'Move Sboi: Threat++ 1 stand');
      await until('a move', async () => (await box(page)).rogues[0].spot !== spot);
      const next = (await box(page)).rogues[0].spot;
      if (!paths.get(spot)?.includes(next)) offPath ||= `${spot} -> ${next}`;
      spot = next;
      walk.push(spot);
    }
    checks.check(
      'rogues: each "Move 1 stand" takes one path of the map from where it stood',
      !offPath && walk.length === 26,
      offPath || walk.join(' '),
    );

    await putDown(page, 'Gray Wolf', '9');
    const two = await box(page);
    checks.check(
      'rogues: a second rogue gets a line of its own, after the first',
      two.rogues.map((r) => `${r.name}@${r.spot}`).join(', ') ===
        `Sboi: Threat++@${spot}, Gray Wolf@9`,
      JSON.stringify(two.rogues),
    );

    // ── The next page ──

    await go(page, `${site}/brox_the_defiant/`);
    await openBox(page);
    const there = await box(page);
    checks.check(
      'rogues: the rogues are where they were on the next page (a card page)',
      JSON.stringify(there.rogues) === JSON.stringify(two.rogues),
      JSON.stringify(there.rogues),
    );
    const cardWidth = await fits(page);
    checks.check(
      'rogues: the box fits a phone 360 wide on a card page',
      cardWidth.ok,
      JSON.stringify(cardWidth),
    );

    await press(page, 'Remove Sboi: Threat++');
    await until('one line', async () => (await box(page)).rogues.length === 1);
    checks.check(
      'rogues: X takes that rogue off and leaves the other',
      (await box(page)).rogues[0]?.name === 'Gray Wolf',
      JSON.stringify((await box(page)).rogues),
    );

    // ── New Game ──

    await post(page, '/api/game/damage', 'action=new_game');
    await go(page, `${site}/`);
    await openBox(page);
    checks.check(
      'rogues: New Game takes every rogue off',
      (await box(page)).rogues.length === 0,
      JSON.stringify((await box(page)).rogues),
    );

    checks.check(
      'rogues: no script errors',
      seen.problems.length === 0,
      seen.problems.slice(0, 3).join(' | '),
    );
    await close();
  } finally {
    await browser.close();
  }
}

if (import.meta.main) await alone(run);
