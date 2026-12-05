/**
 * The binder's search, typed into as a player would. It finds as the rules
 * book's search does (`searched` in kipukas-server/src/routes/cards.rs):
 * whole words before parts of words, cards with it in their title first,
 * several words in any order, a word no card has taken as the closest by
 * spelling (as Kippa matches card names), and nothing for what nothing is
 * spelled like. Closing it gives the binder back. Then the rules book's
 * search, which takes a misspelled word the same way and says so.
 *
 *   deno run -A browser/search.ts [site]
 */
import type { Page } from 'puppeteer-core';
import type { Checks } from './site.ts';
import { alone, go, launch, sleep, until, watch } from './site.ts';

/** The cards the grid shows, in order. */
const tiles = (page: Page) =>
  page.evaluate(() =>
    [...document.querySelectorAll('#card-grid [id^="tile-"]')].map((tile) => tile.id.slice(5))
  );

/** Press the search tile, waking the toolbar first as a player's first tap would. */
const pressSearch = (page: Page) =>
  page.evaluate(() => {
    document.querySelector('.ghost-toolbar')?.dispatchEvent(
      new KeyboardEvent('keydown', { bubbles: true, key: 'Shift' }),
    );
    (document.querySelector('button[aria-label="Search cards"]') as HTMLElement).click();
  });

/** Type into the search field in place of what is there. */
async function type(page: Page, text: string) {
  await page.evaluate(() => {
    const input = document.getElementById('search-input') as HTMLInputElement;
    input.focus();
    input.select();
  });
  await page.keyboard.press('Backspace');
  await page.keyboard.type(text, { delay: 30 });
}

const same = (a: string[], b: string[]) => JSON.stringify(a) === JSON.stringify(b);

type Rules = { summary: string; results: number; none: boolean };

/** What the rules book's search shows: its summary line, how many results, "No results found". */
const rules = (page: Page): Promise<Rules> =>
  page.evaluate(() => {
    const visible = (el: Element | null) => !!el && (el as HTMLElement).offsetParent !== null;
    const summary = document.querySelector('[x-text="searchSummary"]');
    return {
      summary: visible(summary) ? (summary!.textContent || '').trim() : '',
      results: [...document.querySelectorAll('[x-text="r.title"]')].filter(visible).length,
      none: [...document.querySelectorAll('div')].some((d) =>
        visible(d) && d.textContent?.trim() === 'No results found'
      ),
    };
  });

export async function run(site: string, checks: Checks) {
  const browser = await launch();
  try {
    const page = await browser.newPage();
    const seen = watch(page);
    await page.setViewport({ width: 420, height: 860 });
    await go(page, site + '/');
    await until('the grid drawn', async () => (await tiles(page)).length > 0);
    const first = await tiles(page);

    await pressSearch(page);
    await until('the search open', () =>
      page.evaluate(() => {
        const input = document.getElementById('search-input');
        return !!input && getComputedStyle(input).display !== 'none';
      }));
    await until(
      'nothing shown while nothing is typed',
      async () => (await tiles(page)).length === 0,
    );

    const tries: [string, string, string[]][] = [
      [
        'whole words first: "ice" is a tag of three, not the inside of "Artificer"',
        'ice',
        ['arctechnic_wonderer', 'freezing_of_the_heart', 'frost_tipped_arctic_otter'],
      ],
      [
        'the cards with it in their title first',
        'dragon',
        [
          'pyrostegia_dragon',
          'hidden_portal_of_lower_dreadmont_cave',
          'oshliath_and_osileth',
          'sboi_threat_plus_plus',
          'timebattle',
          'ushered_through_sabina_emporium',
        ],
      ],
      [
        'several words in any order, each a whole word',
        'fire dragon',
        ['pyrostegia_dragon', 'sboi_threat_plus_plus'],
      ],
      ['words together as the address has them', 'sboi threat', ['sboi_threat_plus_plus']],
      ['small words left out', 'the otter', ['frost_tipped_arctic_otter']],
      [
        'where nothing is found as typed, a word taken as the closest by spelling',
        'xboi',
        ['sboi_threat_plus_plus'],
      ],
      ['a misspelled name', 'milela', ['mihela_cleanser_of_fields']],
      [
        'a misspelled word finds what the word would',
        'fire dargon',
        ['pyrostegia_dragon', 'sboi_threat_plus_plus'],
      ],
    ];
    for (const [name, typed, expected] of tries) {
      await type(page, typed);
      await until(`"${typed}"`, async () => same(await tiles(page), expected), 8000).catch(
        () => {},
      );
      const shown = await tiles(page);
      checks.check(`search: ${name}`, same(shown, expected), `"${typed}": ${shown.join(', ')}`);
    }

    // What no card has, nor anything spelled like it: nothing, and it stays nothing.
    await type(page, 'unicorn');
    await until('"unicorn"', async () => (await tiles(page)).length === 0, 8000).catch(() => {});
    await sleep(800);
    const none = await tiles(page);
    checks.check(
      'search: what nothing is spelled like finds nothing',
      none.length === 0,
      none.join(', '),
    );

    // Closed, the binder is back as it was.
    await pressSearch(page);
    await until('the binder back', async () => same(await tiles(page), first), 8000).catch(
      () => {},
    );
    const back = await tiles(page);
    checks.check(
      'search: closing it gives back the binder as it was',
      same(back, first),
      `${back.length} tiles, ${first.length} before`,
    );

    // ── The rules book's search ──

    await page.goto(`${site}/game_rules/index.html`, { waitUntil: 'load' });
    await until(
      'the rules book',
      () => page.evaluate(() => !!document.querySelector('input[placeholder="Search rules..."]')),
    );
    await sleep(500);
    const rulesTries: [string, string, (r: Rules) => boolean][] = [
      [
        'as typed, it says how many places',
        'initiative',
        (r) => /^\d+ places? with “initiative”$/.test(r.summary) && r.results > 0,
      ],
      [
        'a misspelled word: nothing for it, and the places with the word it is taken for',
        'initative',
        (r) =>
          /^Nothing for “initative”\. \d+ places? with “initiative”$/.test(r.summary) &&
          r.results > 0,
      ],
      [
        'only the words the rules do not have are taken for others',
        'brawl powr',
        (r) =>
          r.summary.startsWith('Nothing for “brawl powr”. ') &&
          r.summary.includes('“brawl power”') && r.results > 0,
      ],
      [
        'what nothing is spelled like finds nothing',
        'xboi',
        (r) => r.none && r.results === 0,
      ],
    ];
    for (const [name, typed, ok] of rulesTries) {
      await page.keyboard.down('Control');
      await page.keyboard.press('k');
      await page.keyboard.up('Control');
      await until('the rules search focused', () =>
        page.evaluate(() =>
          document.activeElement ===
            document.querySelector('input[placeholder="Search rules..."]')
        ));
      // Opening selects what is there a moment later; typing waits for it.
      await sleep(400);
      await page.evaluate(() =>
        (document.querySelector('input[placeholder="Search rules..."]') as HTMLInputElement)
          .select()
      );
      await page.keyboard.press('Backspace');
      await page.keyboard.type(typed, { delay: 30 });
      await until(`rules "${typed}"`, async () => ok(await rules(page)), 6000).catch(() => {});
      const shown = await rules(page);
      checks.check(
        `search: rules book: ${name}`,
        ok(shown),
        `"${typed}": ${JSON.stringify(shown)}`,
      );
    }

    checks.check(
      'search: no script errors',
      seen.problems.length === 0,
      seen.problems.slice(0, 3).join(' | '),
    );
  } finally {
    await browser.close();
  }
}

if (import.meta.main) await alone(run);
