/**
 * The applet drawer, and the recipe lookup it opens, used as a player would.
 *
 * One browser. The toolbar's top tile opens the drawer; it holds the game
 * tools on the binder home and card pages (fists on the binder home only: a
 * card page keeps its fists tile), then the rules, the recipes and the
 * site's pages, each with a one-word label, and fits a phone. Each game
 * tool opens its dialog from it. The toolbar keeps only navigation, what
 * belongs to the page and the install button, and fits an iPhone 6s. The
 * old site menu, the separate tiles, the show/hide pill and the back button
 * are gone. Recipes opens the lookup in a dialog and closes the
 * drawer; ticking items shows what they make, three pictures fit one line of
 * a phone, and the picks are still there when the dialog is opened again.
 * The old address /recipes lands on the binder with the dialog open, and
 * #recipes elsewhere (Plans and Ideas, the rules) stays a section's anchor.
 * Rules goes to the rules book, which has the same drawer.
 *
 *   deno run -A browser/drawer.ts [site]
 */
import type { Page } from 'puppeteer-core';
import type { Checks } from './site.ts';
import { alone, go, launch, sleep, until } from './site.ts';
import { device } from './sync.ts';

const VIEW = '[data-engine-view="/api/recipes"]';
const SITE = 'Rules, Recipes, Data, Settings, About, Privacy';
const BINDER = `Fists, Affinity, Timers, Rogues, Multiplayer, Reset, ${SITE}`;
const CARD = `Affinity, Timers, Rogues, Multiplayer, Reset, ${SITE}`;

/** The toolbar's tiles that show, top to bottom, and how far down they reach. */
function tiles(page: Page) {
  return page.evaluate(() => {
    const shown = [
      ...document.querySelectorAll(
        '.ghost-toolbar .toolbar-tile, .ghost-toolbar .toolbar-tile-pill',
      ),
    ]
      .filter((t) => (t as HTMLElement).offsetParent !== null && !t.closest('[data-engine-view]'));
    return {
      labels: shown.map((t) => t.getAttribute('aria-label')).join(', '),
      lowest: Math.round(Math.max(...shown.map((t) => t.getBoundingClientRect().bottom))),
      height: innerHeight,
    };
  });
}

/** Whether the dialog holding `selector` shows. */
function shows(page: Page, selector: string) {
  return page.evaluate((selector) => {
    const box = document.querySelector(selector)?.closest('[role="dialog"]') as HTMLElement | null;
    return !!box && getComputedStyle(box).display !== 'none' &&
      box.getBoundingClientRect().width > 0;
  }, selector);
}

/**
 * Open a game tool from the drawer and close it again with Escape. Says
 * whether its dialog showed and the drawer closed.
 */
async function opens(page: Page, label: string, selector: string) {
  await openDrawer(page);
  await applet(page, label);
  const showed = await until(label, () => shows(page, selector), 5000).then(
    () => true,
    () => false,
  );
  await until('the drawer closed', async () => !(await drawer(page)).open, 3000).catch(() => {});
  const drawerClosed = !(await drawer(page)).open;
  await page.keyboard.press('Escape');
  await until(`${label} closed`, async () => !(await shows(page, selector)), 3000).catch(() => {});
  return showed && drawerClosed;
}

/** What the recipe dialog shows, and whether it is open. */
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

/** What the drawer holds and shows, and what is left of the old toolbar. */
function drawer(page: Page) {
  return page.evaluate(() => {
    const panel = document.getElementById('applet-drawer');
    const rect = panel?.getBoundingClientRect();
    return {
      open: !!panel && getComputedStyle(panel).display !== 'none',
      labels: [...(panel?.querySelectorAll('.drawer-item') ?? [])].map((item) =>
        item.textContent!.trim()
      ).join(', '),
      links: [...(panel?.querySelectorAll('a') ?? [])].map((a) =>
        `${a.textContent!.trim()}=${a.getAttribute('href')}`
      ),
      fits: !!rect && rect.left >= 0 && rect.right <= innerWidth && rect.top >= 0,
      top: document.querySelector('.ghost-toolbar .toolbar-tile')?.getAttribute('aria-label'),
      leftovers: [
        '#hamburger-menu',
        '[aria-label="extra nav menu"]',
        '[aria-label="Site menu"]',
        '[aria-label="Item recipes"]',
        '[aria-label="Game rules"]',
        '[aria-label="Go to last visited page"]',
      ].filter((selector) => document.querySelector(selector)),
    };
  });
}

/** Open the drawer from its tile. The toolbar is woken first, or it swallows the press. */
async function openDrawer(page: Page) {
  await page.evaluate(() => {
    const bar = document.querySelector('.ghost-toolbar');
    if (bar) bar.dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, key: 'Shift' }));
    const button = document.querySelector('[aria-label="Applets"]');
    if (!(button instanceof HTMLElement)) throw new Error('no applet drawer on this page');
    button.click();
  });
  await until('the drawer', async () => (await drawer(page)).open);
}

/** Tap an applet in the drawer by its label. */
function applet(page: Page, label: string) {
  return page.evaluate((label) => {
    const item = [...document.querySelectorAll('#applet-drawer .drawer-item')].find((i) =>
      i.textContent!.trim() === label
    );
    if (!(item instanceof HTMLElement)) throw new Error(`no "${label}" in the drawer`);
    item.click();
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

/** A page without the binder's QR tile (an article, the rules book): wait for its engine and its drawer. */
async function goPlain(page: Page, address: string) {
  await page.goto(address, { waitUntil: 'load' });
  await until(
    'the page and its drawer',
    () =>
      page.evaluate(() =>
        'kipukasViews' in globalThis && !!document.querySelector('[aria-label="Applets"]')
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

    // ── The drawer ──

    await go(page, `${site}/`);
    const closed = await drawer(page);
    checks.check(
      'drawer: it is the top tile, closed, and the old menu, tiles and back button are gone',
      closed.top === 'Applets' && !closed.open && closed.leftovers.length === 0,
      JSON.stringify(closed),
    );
    await openDrawer(page);
    const opened = await drawer(page);
    checks.check(
      'drawer: on the binder it holds the game tools, then the rules, the recipes and the pages, one word each, and fits a phone 375 wide',
      opened.labels === BINDER && opened.fits &&
        opened.links.join(', ') ===
          'Rules=/game_rules/index.html, Data=/player_data, Settings=/settings, ' +
            'About=/about_articles, Privacy=/privacy_policy',
      JSON.stringify(opened),
    );

    await page.keyboard.press('Escape');
    await until('the drawer closed', async () => !(await drawer(page)).open, 3000);

    // ── The game tools, on the binder ──

    const binderTools: [string, string][] = [
      ['Fists', '[data-engine-view="/api/type-matchup?part=result"]'],
      ['Affinity', '[data-engine-view="/api/player/affinity"]'],
      ['Timers', '#turn-tracker-panel'],
      ['Rogues', '[data-engine-view="/api/game/rogues"]'],
      ['Multiplayer', '[data-engine-view="/api/room/status"]'],
      ['Reset', '#modal-title-new-game'],
    ];
    const notOpened: string[] = [];
    for (const [label, selector] of binderTools) {
      if (!(await opens(page, label, selector))) notOpened.push(label);
    }
    checks.check(
      'drawer: on the binder Fists, Affinity, Timers, Rogues, Multiplayer and Reset each open their dialog and close the drawer (Reset is closed, not taken)',
      notOpened.length === 0,
      notOpened.join(', '),
    );
    // ── The page behind a dialog holds still ──

    await page.evaluate(() => scrollTo(0, 300));
    await sleep(300);
    await openDrawer(page);
    await applet(page, 'Affinity');
    await until(
      'the affinity dialog',
      () => shows(page, '[data-engine-view="/api/player/affinity"]'),
    );
    await sleep(400);
    const before = await page.evaluate(() => scrollY);
    await page.mouse.move(20, 740); // over the backdrop, below the dialog
    await page.mouse.wheel({ deltaY: 600 });
    await sleep(500);
    const held = await page.evaluate(() => ({
      y: scrollY,
      overflow: document.documentElement.style.overflow,
      hidden: document.getElementById('card-grid')?.getAttribute('aria-hidden'),
    }));
    await page.keyboard.press('Escape');
    await until(
      'closed',
      async () => !(await shows(page, '[data-engine-view="/api/player/affinity"]')),
    );
    await sleep(400);
    await page.mouse.wheel({ deltaY: 600 });
    await sleep(500);
    const after = await page.evaluate(() => ({
      y: scrollY,
      overflow: document.documentElement.style.overflow,
      hidden: document.getElementById('card-grid')?.getAttribute('aria-hidden'),
    }));
    checks.check(
      'drawer: an open dialog holds the page behind it still and hides it from a screen reader; closed, the page scrolls again',
      before >= 300 && held.y === before && held.overflow === 'hidden' && held.hidden === 'true' &&
        after.y > before && after.overflow === '' && after.hidden !== 'true',
      JSON.stringify({ before, held, after }),
    );
    await page.evaluate(() => scrollTo(0, 0));

    await page.setViewport({ width: 375, height: 553 });
    await sleep(300);
    const binderBar = await tiles(page);
    checks.check(
      "drawer: the binder's toolbar is the drawer, QR, search and the filter, and fits an iPhone 6s (553 high)",
      // The install tile shows where the browser offers to install.
      binderBar.labels.replace('Install app, ', '') ===
          'Applets, Toggle QR Scanner, Search cards, show filter options' &&
        binderBar.lowest <= binderBar.height,
      JSON.stringify(binderBar),
    );
    await page.setViewport({ width: 375, height: 760 });

    // ── Recipes ──

    checks.check('drawer: the recipe dialog is closed to begin with', !(await dialog(page)).open);
    await applet(page, 'Recipes');
    await until('the lookup', async () => (await dialog(page)).boxes === 5);
    // The drawer fades out as the dialog fades in.
    await until('the drawer closed', async () => !(await drawer(page)).open, 3000).catch(() => {});
    const first = await dialog(page);
    checks.check(
      'drawer: Recipes closes the drawer and opens the lookup in a dialog that fits a phone',
      first.open && first.fits && first.ticked.length === 0 && !(await drawer(page)).open,
      JSON.stringify(first),
    );

    await tick(page, 'feathers');
    await until('one tick', async () => (await dialog(page)).ticked.length === 1);
    await tick(page, 'sticks');
    await until('two ticks', async () => (await dialog(page)).ticked.length === 2);
    const two = await dialog(page);
    checks.check(
      'drawer: Feathers and Sticks show the Atlatl and their two pictures',
      two.recipe === 'Atlatl:' && two.pictures.join(',') === 'Feathers,Sticks',
      JSON.stringify(two),
    );
    await tick(page, 'string');
    await until('three ticks', async () => (await dialog(page)).ticked.length === 3);
    await sleep(800); // the pictures load
    const three = await dialog(page);
    checks.check(
      'drawer: three items show the Basic bow, their pictures on one line',
      three.recipe === 'Basic bow:' && three.pictures.length === 3 && three.oneLine && three.fits,
      JSON.stringify(three),
    );

    await page.keyboard.press('Escape');
    await until('closed', async () => !(await dialog(page)).open);
    await openDrawer(page);
    await applet(page, 'Recipes');
    await until('open again', async () => (await dialog(page)).open);
    await sleep(300);
    checks.check(
      'drawer: Escape closes the lookup, and opened again it shows the same picks',
      (await dialog(page)).recipe === 'Basic bow:',
      JSON.stringify(await dialog(page)),
    );

    // ── The old address, and #recipes elsewhere ──

    await go(page, `${site}/recipes`);
    await until('the dialog', async () => (await dialog(page)).open);
    const landed = await page.evaluate(() => location.pathname + location.hash);
    checks.check(
      'drawer: /recipes lands on the binder with the lookup open, the mark off the address',
      landed === '/',
      landed,
    );

    await goPlain(page, `${site}/plans_and_ideas#recipes`);
    const plans = await page.evaluate(() => location.hash);
    checks.check(
      "drawer: #recipes on Plans and Ideas stays its section's anchor",
      !(await dialog(page)).open && plans === '#recipes',
      plans,
    );

    // ── The rules ──

    await go(page, `${site}/brox_the_defiant/`);
    await page.setViewport({ width: 375, height: 553 });
    await sleep(300);
    const cardBar = await tiles(page);
    checks.check(
      "drawer: a card page's toolbar is the drawer, home, QR, fists and the view toggle, and fits an iPhone 6s",
      cardBar.labels ===
          'Applets, Go to home page, Toggle QR Scanner, Toggle Type Comparison, Show Background Image' &&
        cardBar.lowest <= cardBar.height,
      JSON.stringify(cardBar),
    );
    await page.setViewport({ width: 375, height: 760 });
    const cardTools: [string, string][] = [
      ['Affinity', '[data-engine-view="/api/player/affinity"]'],
      ['Timers', '#turn-tracker-panel'],
      ['Rogues', '[data-engine-view="/api/game/rogues"]'],
      ['Multiplayer', '[data-engine-view="/api/room/status"]'],
      ['Reset', '#modal-title-new-game'],
    ];
    const cardNotOpened: string[] = [];
    for (const [label, selector] of cardTools) {
      if (!(await opens(page, label, selector))) cardNotOpened.push(label);
    }
    checks.check(
      'drawer: on a card page Affinity, Timers, Rogues, Multiplayer and Reset each open their dialog (Reset is closed, not taken)',
      cardNotOpened.length === 0,
      cardNotOpened.join(', '),
    );
    await openDrawer(page);
    const card = await drawer(page);
    await applet(page, 'Rules');
    await until(
      'the rules book',
      () => page.evaluate(() => location.pathname.startsWith('/game_rules/')),
    );
    checks.check(
      'drawer: on a card page it holds the game tools but Fists, and Reset; Rules goes to the rules book',
      card.labels === CARD && card.leftovers.length === 0,
      JSON.stringify(card),
    );

    await goPlain(page, `${site}/game_rules/#recipes`);
    const inRules = await drawer(page);
    checks.check(
      'drawer: the rules book has the drawer at the top, its old menu gone, and #recipes there opens nothing',
      inRules.top === 'Applets' && inRules.leftovers.length === 0 && !(await dialog(page)).open,
      JSON.stringify(inRules),
    );
    await openDrawer(page);
    checks.check(
      'drawer: in the rules book it holds the rules, the recipes and the pages, no game tools',
      (await drawer(page)).labels === SITE && (await drawer(page)).fits,
      JSON.stringify(await drawer(page)),
    );
    const pane = () => page.evaluate(() => document.getElementById('content-scroll')!.scrollTop);
    const paneBefore = await pane();
    await applet(page, 'Recipes');
    await until('the lookup in the rules', async () => (await dialog(page)).boxes === 5);
    await sleep(400);
    await page.mouse.move(20, 740);
    await page.mouse.wheel({ deltaY: 600 });
    await sleep(500);
    const paneHeld = await pane();
    checks.check(
      'drawer: Recipes in the rules book opens the lookup',
      (await dialog(page)).open,
    );
    await page.keyboard.press('Escape');
    await until('closed in the rules', async () => !(await dialog(page)).open);
    await sleep(400);
    await page.mouse.wheel({ deltaY: 600 });
    await sleep(500);
    const paneAfter = await pane();
    checks.check(
      "drawer: in the rules book an open dialog holds the rules' pane still; closed, it scrolls again",
      paneHeld === paneBefore && paneAfter > paneBefore,
      JSON.stringify({ paneBefore, paneHeld, paneAfter }),
    );

    checks.check(
      'drawer: no script errors',
      seen.problems.length === 0,
      seen.problems.slice(0, 3).join(' | '),
    );
    await close();
  } finally {
    await browser.close();
  }
}

if (import.meta.main) await alone(run);
