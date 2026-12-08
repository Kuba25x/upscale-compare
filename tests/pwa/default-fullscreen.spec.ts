import { expect, test, type Page } from '@playwright/test';
import { PNG } from 'pngjs';
import { imageFile } from '../e2e/fixtures';
import { open as openComparison, snapshot, unchanged } from '../shared/mobile-minimalist';
import { installWebDisplay } from '../shared/web-display';
import { expectLocalComparisonUI } from '../shared/local-comparison';
import { installFullscreen, type FullscreenOutcome } from '../shared/web-fullscreen';
import {
  applyAlignment,
  expectAligned,
  mismatch,
  storedComparison,
} from '../shared/image-alignment';
import { cacheSnapshot, control, serve } from './helpers';
import {
  expectPhonePortraitHeader,
  expectPhoneImageMenuKeyboard,
  expectPhoneZoomToolbar,
  expectLandscapeImagePopover,
  expectPortraitImagePanel,
  expectZoomMenuPlacement,
  helpDialog,
  phoneZoomTrigger,
  zoomPresets,
} from '../shared/phone-controls';
import {
  expectCenteredBrand,
  expectCenteredDividerArrows,
  expectSplitRange,
} from '../shared/layout-alignment';

test.beforeEach(async ({ request }) => {
  // Other PWA suites deliberately leave the shared server on a faulty B release.
  await serve(request);
});

// Explicit browser-window model: no assertion here claims Android OS cutout policy.
async function windowMode(
  page: Page,
  initial: 'fullscreen' | 'browser',
  fine = false,
  outcome: FullscreenOutcome = 'success',
  mockVisualViewport = true,
) {
  await installWebDisplay(page, 'screen', fine, true, mockVisualViewport);
  await page.addInitScript((initial) => {
    const win = window as any;
    win.nativeWindowMode = initial;
    const queries: MediaQueryList[] = [];
    const match = window.matchMedia.bind(window);
    window.matchMedia = (query: string) => {
      const result = match(query);
      if (query.startsWith('(display-mode:')) {
        Object.defineProperty(result, 'matches', {
          get: () =>
            query ===
            `(display-mode: ${document.fullscreenElement ? 'fullscreen' : win.nativeWindowMode})`,
        });
        queries.push(result);
      }
      return result;
    };
    win.changeWindowMode = (mode: string) => {
      win.nativeWindowMode = mode;
      queries.forEach((query) => query.dispatchEvent(new Event('change')));
    };
  }, initial);
  await installFullscreen(page, outcome);
}

async function insets(page: Page, top: number, right: number, bottom: number, left: number) {
  await page.addStyleTag({
    content: `.web-app.installed-fullscreen {
    --comparison-safe-top:${top}px; --comparison-safe-right:${right}px;
    --comparison-safe-bottom:${bottom}px; --comparison-safe-left:${left}px;
  }`,
  });
}

async function safe(
  page: Page,
  selector: ReturnType<Page['locator']>,
  bounds: { top: number; right: number; bottom: number; left: number },
) {
  await selector.scrollIntoViewIfNeeded();
  await expect(selector).toBeInViewport();
  const box = (await selector.boundingBox())!;
  const viewport = await page.evaluate(() => ({ width: innerWidth, height: innerHeight }));
  expect(box.x).toBeGreaterThanOrEqual(bounds.left);
  expect(box.y).toBeGreaterThanOrEqual(bounds.top);
  expect(box.x + box.width).toBeLessThanOrEqual(viewport.width - bounds.right);
  expect(box.y + box.height).toBeLessThanOrEqual(viewport.height - bounds.bottom);
}

for (const sample of [
  { name: 'portrait top cutout', width: 412, height: 900, top: 56, right: 0, bottom: 28, left: 0 },
  {
    name: 'portrait asymmetric sides',
    width: 390,
    height: 844,
    top: 48,
    right: 0,
    bottom: 24,
    left: 18,
  },
  {
    name: 'landscape left cutout',
    width: 900,
    height: 412,
    top: 12,
    right: 0,
    bottom: 24,
    left: 56,
  },
  {
    name: 'landscape right cutout',
    width: 900,
    height: 412,
    top: 12,
    right: 56,
    bottom: 24,
    left: 0,
  },
])
  test(`${sample.name}: default fullscreen retains safe title, import, controls and dialogs`, async ({
    page,
  }) => {
    await windowMode(page, 'fullscreen');
    await page.setViewportSize({ width: sample.width, height: sample.height });
    await page.goto('./?pwa=fullscreen');
    await expect(page.locator('.app')).toHaveClass(/installed-fullscreen/);
    await insets(page, sample.top, sample.right, sample.bottom, sample.left);
    await expectLocalComparisonUI(page);
    await expectCenteredBrand(page);
    await safe(page, page.getByRole('heading', { name: 'Upscale Compare', exact: true }), sample);
    await safe(page, page.locator('.brand-mark'), sample);
    await safe(page, page.getByRole('button', { name: 'Upload Images', exact: true }), sample);
    const landingHelp = page.getByRole('button', { name: 'Help & About' });
    await safe(page, landingHelp, sample);
    await expect(
      page.locator('.landing-footer').getByRole('button', { name: /stay in/ }),
    ).toHaveCount(0);
    await expect(page.locator('.landing-hint')).toContainText('Images stay in this browser');
    await safe(page, page.locator('.landing-footer a'), sample);
    expect(await page.evaluate(() => (window as any).fullscreenCalls)).toEqual([]);
    await page.getByTestId('file-input').setInputFiles([imageFile('A.png'), imageFile('B.png', 1)]);
    await expect(page.getByTestId('stage')).toBeVisible();
    await expect(page.locator('.app')).not.toHaveClass(/comparison-minimalist/);
    await expect(page.getByRole('button', { name: 'Enter fullscreen', exact: true })).toHaveCount(
      0,
    );
    await expect(page.getByRole('button', { name: 'Fullscreen options', exact: true })).toHaveCount(
      0,
    );
    await safe(page, page.getByRole('heading', { name: 'Upscale Compare', exact: true }), sample);
    for (const name of [
      'Split Screen',
      'Side-by-Side',
      'Manage Images',
      'Fit',
      'Zoom out',
      'Zoom in',
      'Comparison details',
      'Minimalist mode',
    ])
      await safe(page, page.getByRole('button', { name, exact: true }), sample);
    await expect(page.getByRole('button', { name: 'Keyboard shortcuts' })).toHaveCount(0);
    if (sample.width > sample.height) {
      expect((await page.getByTestId('stage').boundingBox())!.x).toBe(0);
      expect((await page.getByTestId('stage').boundingBox())!.width).toBe(sample.width);
    } else {
      const header = page.locator('.app-header');
      await expectPhonePortraitHeader(page);
      await expectPortraitImagePanel(page, { ...sample, gap: 12 });
      await safe(page, header.getByRole('group', { name: 'Comparison mode', exact: true }), sample);
    }
    await expect(page.locator('.image-selection-bar input')).toHaveCount(0);
    await expectPhoneZoomToolbar(page, sample);
    await phoneZoomTrigger(page).click();
    await expectZoomMenuPlacement(page, sample);
    await page.keyboard.press('Escape');
    await expect(zoomPresets(page)).toBeHidden();
    await expect(page.locator('.app')).toHaveClass(/installed-fullscreen/);
    await expectLocalComparisonUI(page);
    if (sample.width > sample.height) {
      await page.getByRole('button', { name: 'Image controls', exact: true }).click();
      await expectLandscapeImagePopover(page, sample);
      await safe(page, page.getByRole('button', { name: 'Swap images' }), sample);
    }
    for (const name of ['Select image A', 'Select image B'])
      await safe(page, page.getByLabel(name, { exact: true }), sample);
    await expectPhoneImageMenuKeyboard(page);
    if (sample.width > sample.height)
      await page.getByRole('button', { name: 'Image controls', exact: true }).click();
    await expectSplitRange(page);
    await expectCenteredDividerArrows(page);
    await page.getByRole('button', { name: 'Comparison details', exact: true }).click();
    await safe(page, page.getByRole('dialog'), sample);
    await page.getByLabel('Game title').fill('Safe installed fullscreen');
    await page.getByRole('button', { name: 'Save details', exact: true }).click();
    await page.getByRole('button', { name: 'Manage Images', exact: true }).click();
    const dialog = page.getByRole('dialog', { name: 'Your images' });
    await safe(page, dialog, sample);
    const label = dialog.getByRole('textbox', { name: 'Label for A.png' });
    await safe(page, label, sample);
    await label.fill('Fullscreen original');
    await expect(page.getByTestId('image-A')).toHaveAttribute('alt', 'Fullscreen original');
    await dialog.getByRole('button', { name: 'Help & About' }).click();
    const help = helpDialog(page);
    await safe(page, help, sample);
    await expect(help.getByRole('heading', { name: 'Installation and offline' })).toBeVisible();
    await help.getByRole('button', { name: 'Close dialog' }).click();
    await safe(page, dialog.getByRole('button', { name: 'Remove image B.png' }), sample);
    await dialog.getByRole('button', { name: 'Clear comparison' }).click();
    await expect(dialog).toContainText('No images in this comparison.');
    await expect(page.getByTestId('stage')).toHaveCount(0);
    const chooser = page.waitForEvent('filechooser');
    await safe(page, dialog.getByRole('button', { name: 'Add images' }), sample);
    await dialog.getByRole('button', { name: 'Add images' }).click();
    await (await chooser).setFiles([imageFile('C.png'), imageFile('D.png', 1)]);
    await expect(dialog.getByRole('button', { name: 'Remove image D.png' })).toBeVisible();
    await dialog.getByRole('button', { name: 'Close dialog', exact: true }).click();
    await expect(page.getByTestId('stage')).toBeVisible();
    await page.screenshot({ path: test.info().outputPath(`${sample.name}.png`) });
  });

test('installed phone portrait fills the safe width and updates icons when insets change', async ({
  page,
}) => {
  await windowMode(page, 'fullscreen');
  await page.setViewportSize({ width: 320, height: 820 });
  await page.goto('./?pwa=fullscreen');
  await expect(page.locator('.app')).toHaveClass(/installed-fullscreen/);
  await page.getByTestId('file-input').setInputFiles([imageFile('A.png'), imageFile('B.png', 1)]);
  for (const width of [320, 360, 390, 430]) {
    await page.setViewportSize({ width, height: 820 });
    await insets(page, 48, 12, 24, 22);
    await expectPhonePortraitHeader(page, {
      icons: width === 320 ? false : width === 430 ? true : undefined,
    });
    await expectPhoneZoomToolbar(page, { left: 22, right: 12, oneRow: width >= 390 });
    await expectPortraitImagePanel(page, { left: 22, right: 12, bottom: 24, gap: 12 });
  }
  await insets(page, 48, 62, 24, 72);
  await expectPhonePortraitHeader(page, { icons: false });
  await expectPhoneZoomToolbar(page, { left: 72, right: 62, oneRow: false });
  await expectPortraitImagePanel(page, { left: 72, right: 62, bottom: 24, gap: 12 });
  await insets(page, 48, 12, 24, 22);
  await expectPhonePortraitHeader(page, { icons: true });
  await insets(page, 48, 22, 24, 22);
  await expectSplitRange(page);
});

test('installed phone restores scaled geometry with safe alignment controls after rotation', async ({
  page,
  context,
  baseURL,
}) => {
  await windowMode(page, 'fullscreen');
  await page.setViewportSize({ width: 320, height: 820 });
  const launch = new URL('?pwa=fullscreen', baseURL).href;
  await page.goto(launch);
  await control(page);
  await insets(page, 48, 0, 28, 0);
  await page
    .getByTestId('file-input')
    .setInputFiles([imageFile('A.png'), imageFile('B.png', 1, 320, 300)]);
  await safe(page, mismatch(page), { top: 48, right: 0, bottom: 28, left: 0 });
  await applyAlignment(page, 'Match Width');
  await expectAligned(page, 2);
  await expect
    .poll(async () => (await storedComparison(page, baseURL)).session?.alignmentChoices?.[0]?.mode)
    .toBe('width');
  await context.setOffline(true);
  await page.setViewportSize({ width: 820, height: 320 });
  await page.reload();
  await insets(page, 0, 56, 24, 0);
  await expectAligned(page, 2);
  await expect(mismatch(page)).toHaveCount(0);
  await page.getByRole('button', { name: 'Manage Images', exact: true }).click();
  await safe(page, page.getByRole('radio', { name: 'Match Width' }), {
    top: 0,
    right: 56,
    bottom: 24,
    left: 0,
  });
  await expect(page.getByRole('radio', { name: 'Match Width' })).toBeChecked();
});

test('installed portrait panel uses the usable bottom without adding overlapping insets', async ({
  page,
}) => {
  await windowMode(page, 'fullscreen');
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto('./?pwa=fullscreen');
  await expect(page.locator('.app')).toHaveClass(/installed-fullscreen/);
  await page.getByTestId('file-input').setInputFiles([imageFile(), imageFile('B.png', 1)]);
  for (const [safeBottom, visualBottom, boundary] of [
    [24, 0, 24],
    [24, 24, 24],
    [24, 44, 44],
    [0, 48, 48],
    [0, 0, 24],
  ]) {
    await insets(page, 0, 0, safeBottom, 0);
    await page.evaluate((visualBottom) => {
      (window as any).testVisualViewport = { height: innerHeight - visualBottom };
      visualViewport!.dispatchEvent(new Event('resize'));
    }, visualBottom);
    await expectPortraitImagePanel(page, { bottom: boundary, gap: 12 });
  }
  await page.setViewportSize({ width: 844, height: 390 });
  await expect(page.locator('.phone-image-controls')).toHaveCount(0);
  await page.getByRole('button', { name: 'Image controls', exact: true }).click();
  await expectLandscapeImagePopover(page);
  await page.setViewportSize({ width: 390, height: 844 });
  await expectPortraitImagePanel(page, { bottom: 24, gap: 12 });
});

test('mobile PWA portrait fills the top safe area on first load and after rotation', async ({
  page,
}) => {
  await windowMode(page, 'fullscreen');
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto('./?pwa=fullscreen');
  const app = page.locator('.app');
  await expect(app).toHaveClass(/comparison-phone-portrait/);
  await insets(page, 56, 0, 24, 0);
  await expect(app).toHaveCSS('padding-top', '56px');

  const edgeColors = async () => {
    const frame = PNG.sync.read(await page.screenshot({ scale: 'css' }));
    return [2, 54, 60].map((y) => {
      const offset = (y * frame.width + 1) * 4;
      return [...frame.data.subarray(offset, offset + 4)];
    });
  };
  const panelColor = [20, 21, 25, 255];
  expect(await edgeColors()).toEqual(Array(3).fill(panelColor));

  await page.setViewportSize({ width: 844, height: 390 });
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(app).toHaveClass(/comparison-phone-portrait/);
  expect(await edgeColors()).toEqual(Array(3).fill(panelColor));
});

test('installed portrait controls use a stable guard both with and without a reported maximum inset', async ({
  page,
  browserName,
}) => {
  test.skip(
    browserName !== 'chromium',
    'Chromium DevTools provides real CSS environment overrides.',
  );
  await page.addInitScript(() => {
    Object.defineProperty(navigator, 'userAgent', { value: 'Mozilla/5.0 (Linux; Android 10; K)' });
  });
  await windowMode(page, 'fullscreen', false, 'success', false);
  await page.setViewportSize({ width: 390, height: 844 });
  const cdp = await page.context().newCDPSession(page);
  await cdp.send('Emulation.setSafeAreaInsetsOverride', {
    insets: { top: 48, bottom: 24, bottomMax: 0 },
  });
  await page.goto('./?pwa=fullscreen');
  const app = page.locator('.app');
  const canvas = page.locator('html');
  const theme = page.locator('meta[name="theme-color"]');
  const edgeColors = async (...rows: number[]) => {
    const frame = PNG.sync.read(await page.screenshot({ scale: 'css' }));
    return rows.map((y) => {
      const offset = ((y < 0 ? frame.height + y : y) * frame.width + 1) * 4;
      return [...frame.data.subarray(offset, offset + 4)];
    });
  };
  const panelColor = [20, 21, 25, 255];
  const landingColor = [16, 17, 20, 255];
  const expectLandingColors = async () => {
    await expect(page.locator('.landing')).toBeVisible();
    await expect(theme).toHaveAttribute('content', '#141519');
    await expect(canvas).toHaveCSS('background-color', 'rgb(16, 17, 20)');
    await expect(app).toHaveCSS('padding-top', '48px');
    await expect(app).toHaveCSS('padding-bottom', '24px');
    expect(await edgeColors(2, 50, -25, -2)).toEqual([
      panelColor,
      panelColor,
      landingColor,
      landingColor,
    ]);
  };
  await expect(app).toHaveClass(/installed-fullscreen/);
  await expectLandingColors();
  await cdp.send('Emulation.setSafeAreaInsetsOverride', {
    insets: { top: 48, bottom: 0, bottomMax: 0 },
  });
  await page.getByTestId('file-input').setInputFiles([imageFile(), imageFile('B.png', 1)]);
  await expect(theme).toHaveAttribute('content', '#141519');
  await expect(canvas).toHaveCSS('background-color', 'rgb(20, 21, 25)');
  await expect(app).toHaveCSS('padding-top', '48px');
  await expect(app).toHaveCSS('padding-bottom', '0px');
  expect(
    await app.evaluate(() => innerHeight - visualViewport!.height - visualViewport!.offsetTop),
  ).toBeCloseTo(0, 0);
  expect(
    await app.evaluate(
      (node) =>
        node.getBoundingClientRect().bottom - visualViewport!.height - visualViewport!.offsetTop,
    ),
  ).toBeCloseTo(0, 0);
  await expectPortraitImagePanel(page, { bottom: 24, gap: 12 });

  // Revealing an overlay of the same size should not move the buttons.
  await cdp.send('Emulation.setSafeAreaInsetsOverride', {
    insets: { top: 56, bottom: 24, bottomMax: 0 },
  });
  await expect(app).toHaveCSS('padding-top', '56px');
  await expect(app).toHaveCSS('padding-bottom', '24px');
  await expectPortraitImagePanel(page, { bottom: 24, gap: 12 });

  // The current inset can already reserve some or all of the same area.
  for (const bottom of [12, 24]) {
    await cdp.send('Emulation.setSafeAreaInsetsOverride', {
      insets: { top: 56, bottom, bottomMax: 24 },
    });
    await expect(app).toHaveCSS('padding-bottom', `${bottom}px`);
    await expectPortraitImagePanel(page, { bottom: 24, gap: 12 });
  }

  // Sample both safe areas and their neighboring surfaces at the viewport edge.
  expect(await edgeColors(2, 58, -25, -2)).toEqual(Array(4).fill(panelColor));

  await page.getByRole('button', { name: 'Minimalist mode' }).click();
  await expect(theme).toHaveAttribute('content', '#101114');
  await expect(canvas).toHaveCSS('background-color', 'rgb(16, 17, 20)');
  await page.getByRole('button', { name: 'Show controls' }).click();
  await expect(theme).toHaveAttribute('content', '#141519');
  await page.setViewportSize({ width: 844, height: 390 });
  await expect(theme).toHaveAttribute('content', '#101114');
  await expect(canvas).toHaveCSS('background-color', 'rgb(16, 17, 20)');
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(theme).toHaveAttribute('content', '#141519');

  await cdp.send('Emulation.setSafeAreaInsetsOverride', { insets: { bottom: 0, bottomMax: 44 } });
  await expectPortraitImagePanel(page, { bottom: 44, gap: 12 });
  await page.setViewportSize({ width: 390, height: 790 });
  await expectPortraitImagePanel(page, { bottom: 44, gap: 12 });

  await cdp.send('Emulation.setSafeAreaInsetsOverride', { insets: { bottom: 0, bottomMax: 24 } });
  await page.evaluate(() => (window as any).changeWindowMode('browser'));
  await expect(app).not.toHaveClass(/installed-fullscreen/);
  await expect(theme).toHaveAttribute('content', '#101114');
  await expect(canvas).toHaveCSS('background-color', 'rgb(16, 17, 20)');
  await expectPortraitImagePanel(page);

  await page.evaluate(() => (window as any).changeWindowMode('fullscreen'));
  await cdp.send('Emulation.setSafeAreaInsetsOverride', {
    insets: { top: 48, bottom: 24, bottomMax: 0 },
  });
  await page.getByRole('button', { name: 'Manage Images' }).click();
  const dialog = page.getByRole('dialog', { name: 'Your images' });
  await dialog.getByRole('button', { name: 'Clear comparison' }).click();
  await dialog.getByRole('button', { name: 'Close dialog' }).click();
  await expectLandingColors();
  await cdp.detach();
});

for (const mode of ['Split Screen', 'Side-by-Side'])
  test(`${mode}: minimalist is independent of manifest fullscreen across rotations and system Back`, async ({
    page,
  }) => {
    await windowMode(page, 'fullscreen');
    await page.setViewportSize({ width: 412, height: 900 });
    await openComparison(page, mode, './?pwa=fullscreen');
    const before = await snapshot(page);
    await insets(page, 56, 0, 28, 0);
    await page.getByRole('button', { name: 'Minimalist mode', exact: true }).click();
    await expect(page.locator('.app')).toHaveClass(/comparison-minimalist/);
    await unchanged(page, before);
    await safe(page, page.getByRole('button', { name: 'Show controls', exact: true }), {
      top: 56,
      right: 0,
      bottom: 28,
      left: 0,
    });
    await page.setViewportSize({ width: 900, height: 412 });
    await insets(page, 12, 0, 24, 56);
    await unchanged(page, before);
    await safe(page, page.getByRole('button', { name: 'Show controls', exact: true }), {
      top: 12,
      right: 0,
      bottom: 24,
      left: 56,
    });
    await page.getByRole('button', { name: 'Show controls', exact: true }).click();
    await expect(page.locator('.app')).not.toHaveClass(/comparison-minimalist/);
    expect(await page.evaluate(() => document.fullscreenElement)).toBeNull();
    expect(await page.evaluate(() => matchMedia('(display-mode: fullscreen)').matches)).toBe(true);
    await unchanged(page, before);
    await page.getByRole('button', { name: 'Minimalist mode', exact: true }).click();
    await page.evaluate(() => (window as any).systemFullscreenExit());
    await expect(page.locator('.app')).not.toHaveClass(/comparison-minimalist/);
    await expect(page.getByRole('button', { name: 'Minimalist mode', exact: true })).toBeVisible();
    await unchanged(page, before);
  });

test('manifest fullscreen works with CSS minimalist fallback when the Fullscreen API is unavailable', async ({
  page,
}) => {
  await windowMode(page, 'fullscreen', false, 'missing');
  await page.setViewportSize({ width: 412, height: 900 });
  await page.goto('./?pwa=fullscreen');
  await page.getByTestId('file-input').setInputFiles([imageFile(), imageFile('B.png', 1)]);
  await page.getByRole('button', { name: 'Minimalist mode', exact: true }).click();
  await expect(page.locator('.app')).toHaveClass(/comparison-minimalist/);
  await page.getByRole('button', { name: 'Show controls', exact: true }).click();
  await expect(page.locator('.app')).not.toHaveClass(/comparison-minimalist/);
  expect(await page.evaluate(() => (window as any).fullscreenCalls)).toEqual([]);
});

test('the portrait label editor stays within the reported visual and safe viewport', async ({
  page,
}) => {
  await windowMode(page, 'fullscreen');
  await page.setViewportSize({ width: 412, height: 900 });
  await page.goto('./?pwa=fullscreen');
  await insets(page, 56, 0, 28, 0);
  await page.getByTestId('file-input').setInputFiles([imageFile(), imageFile('B.png', 1)]);
  await page.getByRole('button', { name: 'Manage Images', exact: true }).click();
  const label = page.getByRole('textbox', { name: 'Label for B.png', exact: true });
  await label.focus();
  await page.evaluate(() => {
    (window as any).testVisualViewport = { height: 300, width: 412, offsetTop: 0 };
    visualViewport!.dispatchEvent(new Event('resize'));
  });
  await expect
    .poll(async () => (await page.getByRole('dialog').boundingBox())!.y)
    .toBeGreaterThanOrEqual(56);
  // visualViewport changes are batched through requestAnimationFrame. The old
  // dialog already satisfies the top bound; wait for the bottom bound as well.
  await expect
    .poll(async () => {
      const box = (await page.getByRole('dialog').boundingBox())!;
      return box.y + box.height;
    })
    .toBeLessThanOrEqual(300 - 28);
  const box = (await page.getByRole('dialog').boundingBox())!;
  expect(box.y).toBeGreaterThanOrEqual(56);
  await expect(page.locator('.app')).toHaveClass(/installed-fullscreen/);
  await expect(page.locator('.app')).not.toHaveClass(/comparison-compact/);
  await expect(page.locator('.app')).toHaveClass(/comparison-phone-portrait/);
  await expect(label).toBeFocused();
});

test('the marked launch URL restores private images and metadata outside Cache Storage', async ({
  page,
  context,
  baseURL,
}) => {
  await windowMode(page, 'fullscreen');
  await page.setViewportSize({ width: 412, height: 900 });
  await page.goto('./?pwa=fullscreen');
  await control(page);
  await page
    .getByTestId('file-input')
    .setInputFiles([imageFile('Private.png'), imageFile('B.png', 1)]);
  await page.getByRole('button', { name: 'Comparison details', exact: true }).click();
  await page.getByLabel('Game title').fill('Private metadata');
  await page.getByRole('button', { name: 'Save details', exact: true }).click();
  await expect
    .poll(async () => (await storedComparison(page, baseURL)).session?.metadata.game)
    .toBe('Private metadata');
  await context.setOffline(true);
  await page.reload();
  await expect(page.locator('.app')).toHaveClass(/installed-fullscreen/);
  await expect(page.getByTestId('image-A')).toHaveAttribute('alt', 'Private');
  await page.getByRole('button', { name: 'Comparison details', exact: true }).click();
  await expect(page.getByLabel('Game title')).toHaveValue('Private metadata');
  expect(JSON.stringify(await cacheSnapshot(page))).not.toMatch(
    /Private\.png|Private metadata|blob:|pwa=fullscreen/,
  );
});

for (const marked of [false, true])
  test(`a normal browser tab ${marked ? 'with' : 'without'} the launch hint never becomes installed through API fullscreen or F11`, async ({
    page,
  }) => {
    await windowMode(page, 'browser');
    await page.setViewportSize({ width: 412, height: 900 });
    await page.goto(marked ? './?pwa=fullscreen' : './');
    await page.getByTestId('file-input').setInputFiles([imageFile(), imageFile('B.png', 1)]);
    await expect(page.locator('.app')).not.toHaveClass(/installed-fullscreen/);
    await page.getByRole('button', { name: 'Enter fullscreen', exact: true }).click();
    await expect(page.locator('.app')).toHaveClass(/comparison-minimalist/);
    await expect(page.locator('.app')).not.toHaveClass(/installed-fullscreen/);
    await page.getByRole('button', { name: 'Exit fullscreen', exact: true }).click();
    await page.evaluate(() => (window as any).changeWindowMode('fullscreen'));
    await expect(page.locator('.app')).not.toHaveClass(/installed-fullscreen/);
    await expect(page.getByRole('button', { name: 'Enter fullscreen', exact: true })).toBeVisible();
  });

test('a desktop installed window that honors manifest fullscreen keeps full controls and independent minimalist mode', async ({
  page,
}) => {
  await windowMode(page, 'fullscreen', true);
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto('./?pwa=fullscreen');
  await page.getByTestId('file-input').setInputFiles([imageFile(), imageFile('B.png', 1)]);
  await expect(page.locator('.app')).toHaveClass(/installed-fullscreen/);
  await expect(page.locator('.app')).not.toHaveClass(/comparison-compact/);
  await expect(page.getByRole('button', { name: 'Manage Images', exact: true })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Keyboard shortcuts', exact: true })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Edit label for image A' })).toBeVisible();
  await page.getByRole('button', { name: 'Minimalist mode', exact: true }).click();
  await expect(page.locator('.app')).toHaveClass(/comparison-minimalist/);
  await page.getByRole('button', { name: 'Show controls', exact: true }).click();
  await expect(page.locator('.app')).not.toHaveClass(/comparison-minimalist/);
  expect(await page.evaluate(() => document.fullscreenElement)).toBeNull();
  expect(await page.evaluate(() => matchMedia('(display-mode: fullscreen)').matches)).toBe(true);
});

test('a canonical website opened while F11 fullscreen is already active keeps the tab UI', async ({
  page,
}) => {
  await windowMode(page, 'fullscreen', true);
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto('./');
  await page.getByTestId('file-input').setInputFiles([imageFile(), imageFile('B.png', 1)]);
  await expect(page.locator('.app')).not.toHaveClass(/installed-fullscreen/);
  await expect(page.getByRole('button', { name: 'Enter fullscreen', exact: true })).toBeVisible();
});
