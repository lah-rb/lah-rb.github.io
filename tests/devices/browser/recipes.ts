/**
 * The rules and item recipes tiles, used as a player would.
 *
 * One browser. The site menu no longer lists the rules or the recipes. The
 * book opens the recipe lookup in a dialog; ticking items shows what they
 * make, three pictures fit one line of a phone, and the picks are still
 * there when the dialog is opened again. The old address /recipes lands on
 * the binder with the dialog open, and #recipes elsewhere (Plans and Ideas,
 * the rules) stays a section's anchor. The graduation cap goes to the rules,
 * and the rules book has the book too.
 *
 *   deno run -A browser/recipes.ts [site]
 */
import type { Page } from 'puppeteer-core';
import type { Checks } from './site.ts';
import { alone, go, launch, sleep, until } from './site.ts';
import { device } from './sync.ts';

const VIEW = '[data-engine-view="/api/recipes"]';

/** What the dialog shows, and whether it is open. */
function dialog(page: Page) {
  return page.evaluate((VIEW) => {
    const view = document.querySelector(VIEW);
    const box = view?.closest('[role="dialog"]') as HTMLElement | null;
    const shown = [...(view?.querySelectorAll('img') ?? [])].filter((i) =>
      !i.hasAttribute('hidden')
    );
    const tops = new Set(shown.map((i) => Math.round(i.getBoundingClientRect().top)));
    const card = box?.querySelector('.bg-amber-50')?.getBoundingClientRect();
    return {
      open: !!box && getComputedStyle(box).display !== 'none',
      boxes: view?.querySelectorAll('input[type="checkbox"]').length ?? 0,
      ticked: [...(view?.querySelectorAll('input:checked') ?? [])].map((i) =>
        i.getAttribute('data-engine-body')
      ),
      recipe: view?.querySelector('strong')?.textContent ?? '',
      pictures: shown.map((i) => i.getAttribute('alt')),
      oneLine: tops.size <= 1,
      fits: !!card && card.left >= 0 && card.right <= innerWidth,
    };
  }, VIEW);
}

/** Press a toolbar tile by its label. The toolbar is woken first, or it swallows the press. */
function tile(page: Page, label: string) {
  return page.evaluate((label) => {
    const bar = document.querySelector('.ghost-toolbar');
    if (bar) bar.dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, key: 'Shift' }));
    const button = document.querySelector(`[aria-label="${label}"]`);
    if (!(button instanceof HTMLElement)) throw new Error(`no "${label}" tile on this page`);
    button.click();
  }, label);
}

/** Tick or untick an item in the lookup. */
function tick(page: Page, item: string) {
  return page.evaluate(
    (VIEW, item) => {
      const box = document.querySelector(`${VIEW} input[data-engine-body="pick=${item}"]`);
      if (!(box instanceof HTMLElement)) throw new Error(`no box for ${item}`);
      box.click();
    },
    VIEW,
    item,
  );
}

/** The site menu's entries. */
function menu(page: Page) {
  return page.evaluate(() =>
    [...document.querySelectorAll('#hamburger-menu a')].map((a) => a.textContent!.trim())
  );
}

/** A page without the binder's QR tile (an article, the rules book): wait for its engine and its book. */
async function goPlain(page: Page, address: string) {
  await page.goto(address, { waitUntil: 'load' });
  await until(
    'the page and its book',
    () =>
      page.evaluate(() =>
        'kipukasViews' in globalThis && !!document.querySelector('[aria-label="Item recipes"]')
      ),
    40000,
  );
  await sleep(500);
}

export async function run(site: string, checks: Checks) {
  const browser = await launch();
  try {
    const { page, seen, close } = await device(browser, null);
    await page.setViewport({ width: 375, height: 760 });

    await go(page, `${site}/`);
    const entries = await menu(page);
    checks.check(
      'recipes: the site menu lists neither the rules nor the recipes',
      entries.length > 0 && !entries.some((e) => /rules|recipe/i.test(e)),
      entries.join(', '),
    );

    checks.check('recipes: the dialog is closed to begin with', !(await dialog(page)).open);
    await tile(page, 'Item recipes');
    await until('the lookup', async () => (await dialog(page)).boxes === 5);
    const first = await dialog(page);
    checks.check(
      'recipes: the book opens the lookup in a dialog that fits a phone 375 wide',
      first.open && first.fits && first.ticked.length === 0,
      JSON.stringify(first),
    );

    await tick(page, 'feathers');
    await until('one tick', async () => (await dialog(page)).ticked.length === 1);
    await tick(page, 'sticks');
    await until('two ticks', async () => (await dialog(page)).ticked.length === 2);
    const two = await dialog(page);
    checks.check(
      'recipes: Feathers and Sticks show the Atlatl and their two pictures',
      two.recipe === 'Atlatl:' && two.pictures.join(',') === 'Feathers,Sticks',
      JSON.stringify(two),
    );
    await tick(page, 'string');
    await until('three ticks', async () => (await dialog(page)).ticked.length === 3);
    await sleep(800); // the pictures load
    const three = await dialog(page);
    checks.check(
      'recipes: three items show the Basic bow, their pictures on one line',
      three.recipe === 'Basic bow:' && three.pictures.length === 3 && three.oneLine && three.fits,
      JSON.stringify(three),
    );

    await page.keyboard.press('Escape');
    await until('closed', async () => !(await dialog(page)).open);
    await tile(page, 'Item recipes');
    await until('open again', async () => (await dialog(page)).open);
    await sleep(300);
    checks.check(
      'recipes: Escape closes it, and opened again it shows the same picks',
      (await dialog(page)).recipe === 'Basic bow:',
      JSON.stringify(await dialog(page)),
    );

    // ── The old address, and #recipes elsewhere ──

    await go(page, `${site}/recipes`);
    await until('the dialog', async () => (await dialog(page)).open);
    const landed = await page.evaluate(() => location.pathname + location.hash);
    checks.check(
      'recipes: /recipes lands on the binder with the dialog open, the mark off the address',
      landed === '/',
      landed,
    );

    await goPlain(page, `${site}/plans_and_ideas#recipes`);
    const plans = await page.evaluate(() => location.hash);
    checks.check(
      "recipes: #recipes on Plans and Ideas stays its section's anchor",
      !(await dialog(page)).open && plans === '#recipes',
      plans,
    );

    // ── The rules ──

    await go(page, `${site}/brox_the_defiant/`);
    const href = await page.evaluate(() =>
      document.querySelector('a[aria-label="Game rules"]')?.getAttribute('href')
    );
    await tile(page, 'Game rules');
    await until(
      'the rules book',
      () => page.evaluate(() => location.pathname.startsWith('/game_rules/')),
    );
    checks.check(
      'recipes: the graduation cap on a card page goes to the rules',
      href === '/game_rules/index.html',
      String(href),
    );

    await goPlain(page, `${site}/game_rules/#recipes`);
    const rulesMenu = await page.evaluate(() =>
      [...document.querySelectorAll('a')].filter((a) =>
        /See the Rules|View Item Recipes/.test(a.textContent!)
      ).length
    );
    checks.check(
      "recipes: the rules book's menu lists neither, and #recipes there does not open the dialog",
      rulesMenu === 0 && !(await dialog(page)).open,
    );
    await tile(page, 'Item recipes');
    await until('the lookup in the rules', async () => (await dialog(page)).boxes === 5);
    checks.check('recipes: the book in the rules book opens the lookup', (await dialog(page)).open);

    checks.check(
      'recipes: no script errors',
      seen.problems.length === 0,
      seen.problems.slice(0, 3).join(' | '),
    );
    await close();
  } finally {
    await browser.close();
  }
}

if (import.meta.main) await alone(run);
