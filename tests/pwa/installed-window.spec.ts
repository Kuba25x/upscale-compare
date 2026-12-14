import { test, expect, chromium, type BrowserContext, type Page } from '@playwright/test';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { imageFile } from '../e2e/fixtures';
import { expectLocalComparisonUI } from '../shared/local-comparison';
import {
  expectCenteredBrand,
  expectCenteredDividerArrows,
  expectSplitRange,
} from '../shared/layout-alignment';
import { control, originalBytes, serve } from './helpers';
import {
  applyAlignment,
  expectAligned,
  mismatch,
  storedComparison,
} from '../shared/image-alignment';

test('installed Linux Chromium window uses the manifest launch URL and reopens offline', async ({
  request,
  baseURL,
}, testInfo) => {
  await serve(request);
  const directory = await mkdtemp(join(tmpdir(), 'upscale-installed-pwa-'));
  const options = {
    executablePath: process.env.CHROMIUM_PATH || '/usr/bin/chromium',
    headless: false,
    args: ['--no-sandbox'],
    env: {
      ...process.env,
      XDG_DATA_HOME: join(directory, 'data'),
      XDG_CONFIG_HOME: join(directory, 'config'),
      XDG_CACHE_HOME: join(directory, 'cache'),
    },
  };
  let browser: BrowserContext | undefined;
  async function launch(context: BrowserContext): Promise<Page> {
    const session = await context.newCDPSession(context.pages()[0]);
    const window = context.waitForEvent('page');
    await session.send('PWA.launch', { manifestId: baseURL! });
    const app = await window;
    await app.waitForLoadState();
    await expect
      .poll(() =>
        app.evaluate(
          () =>
            matchMedia('(display-mode: fullscreen)').matches ||
            matchMedia('(display-mode: standalone)').matches,
        ),
      )
      .toBe(true);
    expect(new URL(app.url()).searchParams.get('pwa')).toBe('fullscreen');
    expect(await app.evaluate(() => document.fullscreenElement)).toBeNull();
    const mode = await app.evaluate(() =>
      matchMedia('(display-mode: fullscreen)').matches ? 'fullscreen' : 'standalone',
    );
    testInfo.annotations.push({ type: 'installed-display-mode', description: mode });
    if (mode === 'fullscreen')
      await expect(app.locator('.app')).toHaveClass(/installed-fullscreen/);
    await session.detach();
    return app;
  }
  try {
    browser = await chromium.launchPersistentContext(join(directory, 'profile'), options);
    const tab = browser.pages()[0];
    await tab.goto(baseURL!);
    await control(tab);
    const session = await browser.newCDPSession(tab);
    expect((await session.send('Page.getInstallabilityErrors')).installabilityErrors).toEqual([]);
    await session.send('PWA.install', { manifestId: baseURL!, installUrlOrBundleUrl: baseURL! });
    // Desktop CDP exposes browser/standalone window preferences, not a native
    // fullscreen preference. Select an app window and record the browser's actual
    // manifest mode/fallback; never emulate fullscreen media or request it via JS.
    await session.send('PWA.changeAppUserSettings', {
      manifestId: baseURL!,
      displayMode: 'standalone',
    });
    const app = await launch(browser);
    await expectCenteredBrand(app);
    const installedOriginal = imageFile('Private.png');
    await app
      .getByTestId('file-input')
      .setInputFiles([installedOriginal, imageFile('B.png', 1, 320, 240)]);
    await applyAlignment(app, 'Match Height');
    await expect(app.getByTestId('stage')).toBeVisible();
    await expectCenteredBrand(app);
    for (const name of ['100%', '200%', '400%'])
      await expect(app.getByRole('button', { name, exact: true })).toBeVisible();
    await expect(app.getByLabel('Current zoom')).toBeVisible();
    await expect(app.getByLabel('Zoom preset')).toHaveCount(0);
    await expectCenteredDividerArrows(app);
    await expectSplitRange(app);
    await expectLocalComparisonUI(app);
    await expect
      .poll(async () => (await storedComparison(app, baseURL)).session?.alignmentChoices?.[0]?.mode)
      .toBe('height');
    await app.screenshot({ path: testInfo.outputPath('installed-online.png') });
    await browser.close();
    browser = await chromium.launchPersistentContext(join(directory, 'profile'), {
      ...options,
      offline: true,
    });
    const offline = await launch(browser);
    await expectAligned(offline, 2);
    await expect(mismatch(offline)).toHaveCount(0);
    expect(await originalBytes(offline)).toEqual(Array.from(installedOriginal.buffer));
    await expectCenteredBrand(offline);
    const fullLabel = 'W'.repeat(58);
    const file = imageFile(`${fullLabel}.png`);
    const other = imageFile('Fresh B.png', 1);
    await offline.getByTestId('file-input').setInputFiles([file, other]);
    await expect(offline.getByTestId('image-A')).toHaveAttribute('alt', fullLabel);
    expect(await originalBytes(offline)).toEqual(Array.from(file.buffer));
    await expectCenteredBrand(offline);
    await expectLocalComparisonUI(offline);
    const selector = offline.getByRole('button', { name: 'Select image A', exact: true });
    await selector.press('Enter');
    const choices = offline.getByRole('menu', { name: 'Image A screenshots' });
    const longest = choices.getByRole('menuitemradio', { name: fullLabel, checked: true });
    await expect(longest).toBeFocused();
    const naturalWidth = (await choices.boundingBox())!.width;
    // Two menu borders, two menu paddings and the option's inline padding.
    expect(naturalWidth - (await longest.locator('span').boundingBox())!.width).toBeCloseTo(28, 0);
    await offline.keyboard.press('ArrowDown');
    await offline.keyboard.press('Enter');
    await expect(choices).toBeHidden();
    await expect(selector).toBeFocused();
    await expect(selector).toHaveAccessibleDescription('Fresh B');
    await offline.getByRole('button', { name: 'Swap images' }).click();
    const filename = selector.locator('.choice-menu-value');
    const displayedWidth = (await filename.boundingBox())!.width;
    const pencil = offline.getByRole('button', { name: 'Edit label for image A' });
    await pencil.click();
    const editor = offline.getByRole('textbox', { name: 'Label for image A', exact: true });
    await expect(editor).toBeFocused();
    expect((await editor.boundingBox())!.width).toBeCloseTo(displayedWidth, 0);
    await editor.fill('Offline screenshot label');
    expect((await editor.boundingBox())!.width).toBeCloseTo(displayedWidth, 0);
    await editor.press('Enter');
    await expect(selector).toHaveAccessibleDescription('Offline screenshot label');
    const renamedWidth = (await filename.boundingBox())!.width;
    await pencil.click();
    expect((await editor.boundingBox())!.width).toBeCloseTo(renamedWidth, 0);
    await editor.press('Escape');
    await selector.press('Enter');
    await expect(choices.getByRole('menuitemradio', { checked: true })).toBeFocused();
    expect((await choices.boundingBox())!.width).toBeLessThan(naturalWidth);
    await offline.keyboard.press('Escape');
    expect(await originalBytes(offline)).toEqual(Array.from(file.buffer));
    await offline.getByRole('button', { name: 'Manage Images', exact: true }).click();
    const dialog = offline.getByRole('dialog', { name: 'Your images' });
    await dialog.getByRole('button', { name: 'Remove image Fresh B.png' }).click();
    await expect(offline.getByTestId('stage')).toBeVisible();
    await expect(offline.getByTestId('image-B')).toHaveCount(0);
    const chooser = offline.waitForEvent('filechooser');
    await dialog.getByRole('button', { name: 'Add images' }).click();
    await (await chooser).setFiles(other);
    await expect(dialog.getByRole('button', { name: 'Remove image Fresh B.png' })).toBeVisible();
    await dialog.getByRole('button', { name: 'Close dialog' }).click();
    expect(await originalBytes(offline)).toEqual(Array.from(file.buffer));
    await offline.getByRole('button', { name: 'Side-by-Side', exact: true }).click();
    await expect(
      offline.getByRole('button', { name: 'Side-by-Side', exact: true }),
    ).toHaveAttribute('aria-pressed', 'true');
    await offline.getByRole('button', { name: 'Keyboard shortcuts', exact: true }).click();
    await expect(offline.getByTestId('offline-readiness')).toHaveText(
      'App resources are ready offline.',
    );
    await expect(offline.getByRole('dialog')).toContainText('Commit aaaaaaa1');
    await expect(offline.getByRole('dialog')).not.toContainText('0.1.0');
    await offline.screenshot({ path: testInfo.outputPath('installed-offline-help.png') });
  } finally {
    await browser?.close();
    await rm(directory, { recursive: true, force: true });
  }
});
