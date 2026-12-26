import { test, expect, type Page } from '@playwright/test';
import { imageFile } from '../e2e/fixtures';
import { installAndroidBridge } from './bridge';
import type { AndroidDisplayState } from '../../src/lib/android-display';
import { expectLocalComparisonUI } from '../shared/local-comparison';
import {
  chooseZoomPreset,
  expectPhonePortraitHeader,
  expectPhoneImageMenuKeyboard,
  expectPhoneZoomToolbar,
  expectLandscapeImagePopover,
  expectPortraitImagePanel,
  expectZoomMenuPlacement,
  helpDialog,
  manageImages,
  phoneZoomTrigger,
  phoneImageTrigger,
  imageChoices,
  zoomPresets,
  selectImage,
} from '../shared/phone-controls';
import {
  expectCenteredBrand,
  expectCenteredDividerArrows,
  expectSplitPosition,
  expectSplitRange,
} from '../shared/layout-alignment';

const files = [imageFile('A.png', 0), imageFile('B.png', 1), imageFile('C.png', 0)];

test('Android phone selects distinguish touch and keyboard focus through rotation', async ({
  page,
}) => {
  await open(page);
  await expectPhoneImageMenuKeyboard(page);
  await page.setViewportSize({ width: 844, height: 390 });
  await page.getByRole('button', { name: 'Image controls' }).tap();
  await expectPhoneImageMenuKeyboard(page);
});

test('Android dismisses the anchored zoom menu with Back and when the toolbar is removed', async ({
  page,
}) => {
  await open(page);
  await phoneZoomTrigger(page).tap();
  await expectZoomMenuPlacement(page, { top: 32, bottom: 24, left: 8, right: 8 });
  await page.evaluate(() => (window as any)['listener-backButton']({ canGoBack: false }));
  await expect(zoomPresets(page)).toBeHidden();
  await phoneZoomTrigger(page).tap();
  await expect(zoomPresets(page)).toBeVisible();
  await page
    .getByRole('button', { name: 'Enter fullscreen' })
    .evaluate((button) => (button as HTMLButtonElement).click());
  await expect(page.locator('.app')).toHaveClass(/comparison-minimalist/);
  await expect(zoomPresets(page)).toHaveCount(0);
  await page.getByRole('button', { name: 'Exit fullscreen' }).tap();
  await expect(phoneZoomTrigger(page)).toHaveAttribute('aria-expanded', 'false');
});

async function openLanding(page: Page) {
  await page.route('**/original-*.png', (route) => {
    const index = Number(new URL(route.request().url()).pathname.match(/original-(\d+)/)![1]);
    return route.fulfill({ contentType: 'image/png', body: files[index].buffer });
  });
  await installAndroidBridge(
    page,
    files.map((f) => ({
      name: f.name,
      type: f.mimeType,
      width: 640,
      height: 480,
      size: f.buffer.length,
    })),
  );
  await page.goto('/');
  await insets(page, {
    statusTop: 32,
    navigationBottom: 24,
    cutoutTop: 30,
    gestureLeft: 8,
    gestureRight: 8,
  });
}
async function open(page: Page) {
  await openLanding(page);
  await page.getByRole('button', { name: 'Upload Images', exact: true }).click();
  await expect(page.getByTestId('image-A')).toBeVisible();
}
async function insets(
  page: Page,
  values: Record<
    string,
    number | boolean | NonNullable<AndroidDisplayState['panelRoundedCorners']>
  >,
) {
  await page.evaluate((values) => {
    (window as any).displayInsets = values;
    (window as any).emitDisplayState();
  }, values);
}

test('landing centers the complete brand within Android safe padding through rotation', async ({
  page,
}) => {
  await openLanding(page);
  await page.setViewportSize({ width: 360, height: 820 });
  await insets(page, { cutoutTop: 48, cutoutLeft: 26, gestureRight: 16, navigationBottom: 24 });
  const header = page.locator('.app-header');
  await expect(header).toHaveCSS('padding-left', '26px');
  await expect(header).toHaveCSS('padding-right', '16px');
  await expectCenteredBrand(page);

  await page.setViewportSize({ width: 844, height: 390 });
  await insets(page, { cutoutLeft: 46, gestureRight: 12 });
  await expect(page.locator('.app')).toHaveClass(/comparison-compact/);
  await expect(header).toHaveCSS('padding-left', '54px');
  await expect(header).toHaveCSS('padding-right', '20px');
  await expectCenteredBrand(page);

  await insets(page, {
    cutoutLeft: 46,
    gestureRight: 16,
    gestureBottom: 48,
    mandatoryGestureBottom: 48,
    panelGuardBottom: 16,
  });
  await expect(page.getByRole('button', { name: 'Your images stay on this device.' })).toHaveCount(
    0,
  );
  await expect(page.locator('.landing-hint')).toHaveText('Original quality · Supported formats');
  const [browseBox, hintBox, helpBox, licenseBox] = await Promise.all([
    page.getByRole('button', { name: 'Browse files instead' }).boundingBox(),
    page.locator('.landing-hint').boundingBox(),
    page.getByRole('button', { name: 'Help & About' }).boundingBox(),
    page.getByRole('link', { name: /Open source/ }).boundingBox(),
  ]);
  expect(browseBox!.y + browseBox!.height).toBeLessThan(hintBox!.y);
  expect(hintBox!.y + hintBox!.height).toBeLessThan(helpBox!.y);
  expect(hintBox!.y + hintBox!.height).toBeLessThan(licenseBox!.y);
  // License link stays near the bottom-right corner above the 16px gesture bar.
  expect(844 - (licenseBox!.x + licenseBox!.width)).toBeLessThanOrEqual(40);
  expect(390 - (licenseBox!.y + licenseBox!.height)).toBeLessThanOrEqual(44);
});

test('native measurements feed shared presentation and stale revisions cannot change it', async ({
  page,
}) => {
  await open(page);
  await expect(page.locator('.app')).toHaveClass(/comparison-edge-to-edge/);
  const state = await page.evaluate(() => {
    const app = document.querySelector<HTMLElement>('.app')!;
    return {
      style: document.documentElement.getAttribute('style'),
      top: getComputedStyle(app).getPropertyValue('--comparison-safe-top'),
      bottom: getComputedStyle(app).getPropertyValue('--comparison-safe-bottom'),
    };
  });
  expect(state.top).toBe('32px');
  expect(state.bottom).toBe('24px');
  await page.evaluate(() => {
    const win = window as any;
    win['listener-layoutChange']({
      ...win.displayState,
      revision: -1,
      landscape: true,
      minimalist: true,
      safeTop: 900,
    });
  });
  await expect(page.locator('.app')).not.toHaveClass(/comparison-(compact|minimalist)/);
  await expect(page.locator('html')).toHaveAttribute('style', state.style!);
  await expect(page.locator('.app-header')).toBeVisible();
});

test('repeated native display failures remain visible after dismissing the previous error', async ({
  page,
}) => {
  await open(page);
  await page.evaluate(() => {
    const cap = (window as any).Capacitor;
    const call = cap.nativePromise;
    cap.nativePromise = (plugin: string, method: string, args: unknown) => {
      if (plugin === 'DisplayLayout' && method === 'setMode')
        return Promise.reject(new Error('Test display failure'));
      return call(plugin, method, args);
    };
  });
  for (let attempt = 0; attempt < 2; attempt++) {
    await page.getByRole('button', { name: 'Enter fullscreen' }).click();
    await expect(page.getByRole('alert')).toHaveText('Could not change Android display mode.');
    await expect(page.locator('.app-header')).toBeVisible();
    await page.getByRole('button', { name: 'Dismiss error' }).click();
    await expect(page.getByRole('alert')).toHaveCount(0);
  }
});
async function config(page: Page) {
  return page.evaluate(() => JSON.parse(localStorage.getItem('test-session')!).config);
}
async function assertBars(page: Page, status: boolean, navigation: boolean) {
  // Protocol assertions only. Actual system bars/cutouts are checked by instrumentation.
  await expect
    .poll(() =>
      page.evaluate(() => [
        (window as any).displayState.statusVisible,
        (window as any).displayState.navigationVisible,
      ]),
    )
    .toEqual([status, navigation]);
}
async function box(page: Page, selector: string) {
  return (await page.locator(selector).boundingBox())!;
}

test('portrait phone controls respect cutouts and renamed originals survive WebView reload', async ({
  page,
}) => {
  await page.setViewportSize({ width: 360, height: 820 });
  await open(page);
  for (const width of [320, 360, 390, 430]) {
    await page.setViewportSize({ width, height: 820 });
    await insets(page, { cutoutTop: 48, cutoutLeft: 26, gestureRight: 16, navigationBottom: 24 });
    await expectPhonePortraitHeader(page, {
      icons: width === 320 ? false : width === 430 ? true : undefined,
    });
    await expectPhoneZoomToolbar(page, { left: 26, right: 16, oneRow: width !== 320 });
    await expectPortraitImagePanel(page, { left: 26, right: 16, bottom: 24, gap: 12 });
    const mode = await box(page, '.mode-controls');
    const actions = await box(page, '.header-actions');
    expect(mode.x).toBeGreaterThanOrEqual(26);
    expect(mode.y).toBeGreaterThanOrEqual(48);
    expect(actions.x + actions.width).toBeCloseTo(width - 16, 0);
  }
  await expect(page.locator('.image-selection-bar input')).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Keyboard shortcuts' })).toHaveCount(0);

  const before = await page.evaluate(() => JSON.parse(localStorage.getItem('test-session')!));
  const manage = manageImages(page);
  await page.getByRole('button', { name: 'Manage Images' }).click();
  await manage.getByRole('textbox', { name: 'Label for A.png' }).fill('Renamed A');
  await manage.getByRole('textbox', { name: 'Label for C.png' }).fill('Renamed unselected C');
  await manage.getByRole('button', { name: 'Help & About' }).click();
  await expect(helpDialog(page)).toBeVisible();
  await page.evaluate(() => (window as any)['listener-backButton']({ canGoBack: false }));
  await expect(helpDialog(page)).toHaveCount(0);
  await expect(manage.getByRole('textbox', { name: 'Label for C.png' })).toHaveValue(
    'Renamed unselected C',
  );
  await manage.getByRole('button', { name: 'Close dialog' }).click();
  await expect(page.getByTestId('image-A')).toHaveAttribute('alt', 'Renamed A');
  await expect
    .poll(() => page.evaluate(() => JSON.parse(localStorage.getItem('test-session')!)))
    .toEqual({
      ...before,
      images: [
        { ...before.images[0], label: 'Renamed A' },
        before.images[1],
        { ...before.images[2], label: 'Renamed unselected C' },
      ],
    });
  await page.reload();
  await expect(page.getByTestId('image-A')).toHaveAttribute('alt', 'Renamed A');
  await selectImage(page, 'A', 2);
  await expect(page.getByTestId('image-A')).toHaveAttribute('alt', 'Renamed unselected C');
});

test('large side insets allow complete button labels to wrap within the same row', async ({
  page,
}) => {
  await page.setViewportSize({ width: 320, height: 820 });
  await open(page);
  await insets(page, { cutoutLeft: 56, gestureRight: 48 });
  await expectPhonePortraitHeader(page, { icons: false, allowWrappedLabels: true });
  await expectPhoneZoomToolbar(page, { left: 56, right: 48, oneRow: false });
  await page.getByRole('button', { name: 'Manage Images' }).tap();
  await expect(manageImages(page).getByRole('textbox', { name: 'Label for A.png' })).toBeVisible();
});

test('portrait controls clear both navigation modes, rounded edges and the keyboard', async ({
  page,
}) => {
  await open(page);
  for (const navigationVisible of [false, true, false]) {
    await insets(page, {
      navigationBottom: 24,
      visibleNavigationBottom: navigationVisible ? 24 : 0,
      gestureBottom: navigationVisible ? 60 : 24,
      mandatoryGestureBottom: 32,
      panelGuardBottom: 24,
      panelClearanceBottom: 0,
      navigationVisible,
    });
    await expectPortraitImagePanel(page, { bottom: 24, gap: 0 });
  }

  for (const navigationVisible of [true, false, true]) {
    await insets(page, { navigationBottom: 48, navigationVisible });
    await expectPortraitImagePanel(page, { bottom: 48, gap: 12 });
  }

  await insets(page, { navigationBottom: 30, mandatoryGestureBottom: 20, panelClearanceBottom: 0 });
  await expectPortraitImagePanel(page, { bottom: 30, gap: 0 });
  await insets(page, { navigationBottom: 30, mandatoryGestureBottom: 20, imeBottom: 250 });
  await expectPortraitImagePanel(page, { bottom: 250, gap: 12 });
  await insets(page, { navigationBottom: 30, mandatoryGestureBottom: 20, panelClearanceBottom: 0 });
  await expectPortraitImagePanel(page, { bottom: 30, gap: 0 });

  await page.setViewportSize({ width: 320, height: 640 });
  // Simulate WebView rounding 100dvh above the measured native window height.
  await insets(page, {
    navigationBottom: 24,
    mandatoryGestureBottom: 32,
    panelGuardBottom: 24,
    panelClearanceBottom: 0,
    windowHeight: 639,
  });
  await expectPortraitImagePanel(page, { bottom: 25, gap: 0 });
  await insets(page, { navigationBottom: 24, roundedBottom: 48, cutoutBottom: 30 });
  await expectPortraitImagePanel(page, { bottom: 48, gap: 12 });
  await page.getByRole('button', { name: 'Enter fullscreen', exact: true }).tap();
  await expect(page.locator('.phone-image-controls')).toHaveCount(0);
  await page.getByRole('button', { name: 'Exit fullscreen', exact: true }).tap();
  await expectPortraitImagePanel(page, { bottom: 48, gap: 12 });
});

test.describe('portrait device with rounded corners and a full-width gesture area', () => {
  test.use({ viewport: { width: 394, height: 853 }, deviceScaleFactor: 3.25 });

  test('the reported device keeps tappable controls inside the gesture region and above the navigation bar', async ({
    page,
  }) => {
    await open(page);
    const dpr = 3.25;
    const windowWidth = 1280 / dpr;
    const windowHeight = 2772 / dpr;
    // Playwright viewports use integer CSS widths. Reproduce the WebView's fractional width.
    await page.addStyleTag({ content: `.app { width: ${windowWidth}px; }` });
    const fixture = {
      windowWidth,
      windowHeight,
      navigationBottom: 52 / dpr,
      mandatoryGestureBottom: (2772 - 2616) / dpr,
      gestureBottom: (2772 - 2616) / dpr,
      roundedBottom: 156 / dpr,
    };
    const panel = page.locator('.phone-image-controls');
    const buttons = () =>
      panel
        .locator('.phone-image-trigger, .swap-button')
        .evaluateAll((nodes) =>
          nodes
            .map((node) => node.getBoundingClientRect().toJSON())
            .sort((a, b) => a.left - b.left),
        );
    const setback = async () =>
      windowHeight - Math.max(...(await buttons()).map((box) => box.bottom));

    const measured = {
      ...fixture,
      panelRoundedCorners: {
        left: { x: 156, y: 2616, radius: 156 },
        right: { x: 1124, y: 2616, radius: 156 },
      },
    };
    // PR #55 used the full mandatory gesture inset as its guard, even with measured corners.
    await insets(page, measured);
    await expect.poll(setback).toBeCloseTo(48, 1);
    const baseline = await buttons();

    const gestureNavigation = { ...measured, panelGuardBottom: fixture.navigationBottom };
    await insets(page, gestureNavigation);
    const expectedSetback = (156 - Math.sqrt(156 ** 2 - (156 - 42.25) ** 2)) / dpr + 12;
    await expect.poll(setback).toBeCloseTo(expectedSetback, 1);
    const roundedBottom = await panel.evaluate((node) =>
      parseFloat(getComputedStyle(node).getPropertyValue('--phone-panel-rounded-bottom')),
    );
    expect(roundedBottom * dpr).toBeCloseTo(49.24, 1);
    const after = await buttons();
    expect(after).toHaveLength(3);
    for (const [index, [left, right]] of [
      [13, 170.92308139801025],
      [174.92308044433594, 218.92308044433594],
      [222.92308044433594, 380.8461608886719],
    ].entries()) {
      expect(after[index].left).toBeCloseTo(left, 1);
      expect(after[index].right).toBeCloseTo(right, 1);
      expect(after[index].height).toBeCloseTo(44, 1);
      expect((after[index].bottom - baseline[index].bottom) * dpr).toBeCloseTo(67.76, 0);
      expect(after[index].bottom * dpr).toBeGreaterThan(2616);
      expect(after[index].bottom * dpr).toBeLessThan(2720);
    }

    for (const [slot, index] of [
      ['A', 2],
      ['B', 0],
    ] as const) {
      const trigger = phoneImageTrigger(page, slot);
      const bounds = (await trigger.boundingBox())!;
      expect((bounds.y + bounds.height - 4) * dpr).toBeGreaterThan(2616);
      await trigger.tap({ position: { x: bounds.width / 2, y: bounds.height - 4 } });
      await imageChoices(page, slot).nth(index).tap();
      await expect(trigger).toHaveAttribute('aria-expanded', 'false');
      await expect(page.getByTestId(`image-${slot}`)).toHaveAttribute(
        'alt',
        index === 2 ? /C/ : /A/,
      );
    }
    const swap = panel.getByRole('button', { name: 'Swap images' });
    const swapBounds = (await swap.boundingBox())!;
    expect((swapBounds.y + swapBounds.height - 4) * dpr).toBeGreaterThan(2616);
    await swap.tap({ position: { x: swapBounds.width / 2, y: swapBounds.height - 4 } });
    await expect(page.getByTestId('image-B')).toHaveAttribute('alt', /C/);

    await insets(page, { ...measured, navigationBottom: 48, panelObstructionBottom: 48 });
    await expect.poll(setback).toBeCloseTo(60, 1);
    await insets(page, gestureNavigation);
    await expect.poll(setback).toBeCloseTo(expectedSetback, 1);
    await insets(page, { ...gestureNavigation, cutoutBottom: 64, panelObstructionBottom: 64 });
    await expect.poll(setback).toBeCloseTo(76, 1);
    await insets(page, { ...gestureNavigation, imeBottom: 250, panelObstructionBottom: 250 });
    await expect.poll(setback).toBeCloseTo(262, 1);
    await insets(page, gestureNavigation);
    await expect.poll(setback).toBeCloseTo(expectedSetback, 1);

    await insets(page, {
      ...gestureNavigation,
      panelRoundedCorners: {
        left: { x: 64, y: 2708, radius: 64 },
        right: { x: 1216, y: 2708, radius: 64 },
      },
    });
    await expect.poll(setback).toBeCloseTo(16, 1);
    // With layout measurement unavailable, retain the conservative corner estimate.
    await insets(page, { ...fixture, panelGuardBottom: fixture.navigationBottom });
    await expect.poll(setback).toBeCloseTo(60, 1);
  });

  test('reducing to 1 image and adding a second preserves the rounded-corner bottom bar setback without native re-layout', async ({
    page,
  }) => {
    await open(page);
    const dpr = 3.25;
    const windowWidth = 1280 / dpr;
    const windowHeight = 2772 / dpr;
    await page.addStyleTag({ content: `.app { width: ${windowWidth}px; }` });
    const navigationBottom = 52 / dpr;
    const gestureNavigation = {
      windowWidth,
      windowHeight,
      navigationBottom,
      panelGuardBottom: navigationBottom,
      mandatoryGestureBottom: (2772 - 2616) / dpr,
      gestureBottom: (2772 - 2616) / dpr,
      roundedBottom: 156 / dpr,
      panelRoundedCorners: {
        left: { x: 156, y: 2616, radius: 156 },
        right: { x: 1124, y: 2616, radius: 156 },
      },
    };
    const panel = page.locator('.phone-image-controls');
    const setback = async () => {
      const boxes = await panel
        .locator('.phone-image-trigger, .swap-button')
        .evaluateAll((nodes) => nodes.map((node) => node.getBoundingClientRect().toJSON()));
      expect(boxes).toHaveLength(3);
      return windowHeight - Math.max(...boxes.map((b) => b.bottom));
    };
    const roundedBottomPx = () =>
      panel.evaluate((node) =>
        parseFloat(getComputedStyle(node).getPropertyValue('--phone-panel-rounded-bottom')),
      );

    await insets(page, gestureNavigation);
    const expectedSetback = (156 - Math.sqrt(156 ** 2 - (156 - 42.25) ** 2)) / dpr + 12;
    await expect.poll(setback).toBeCloseTo(expectedSetback, 1);
    const initialRoundedBottom = await roundedBottomPx();
    expect(initialRoundedBottom * dpr).toBeCloseTo(49.24, 1);

    // Delete images down to 1 inside Manage Images and close without emitting any native layout event.
    await page.getByRole('button', { name: 'Manage Images', exact: true }).tap();
    const dialog = manageImages(page);
    await dialog.getByRole('button', { name: 'Remove image C.png' }).tap();
    await dialog.getByRole('button', { name: 'Remove image B.png' }).tap();
    await dialog.getByRole('button', { name: 'Close dialog' }).tap();

    const quickAdd = panel.getByRole('button', { name: 'Add image', exact: true });
    await expect(quickAdd).toBeVisible();
    await expect.poll(roundedBottomPx).toBeCloseTo(initialRoundedBottom, 2);
    await expect.poll(setback).toBeCloseTo(expectedSetback, 1);

    // Transition 1 -> 2 via Slot B quick-add and verify bottom bar stays in place.
    await page.evaluate(() => {
      (window as any).pickIndices = [1];
    });
    await quickAdd.tap();
    await expect(page.getByTestId('image-B')).toBeVisible();
    await expect.poll(roundedBottomPx).toBeCloseTo(initialRoundedBottom, 2);
    await expect.poll(setback).toBeCloseTo(expectedSetback, 1);
  });
});

test('Android tablet keeps the inline labels and keyboard button in both orientations', async ({
  page,
}) => {
  await page.addInitScript(() => {
    Object.defineProperty(screen, 'width', { value: 800 });
    Object.defineProperty(screen, 'height', { value: 1280 });
  });
  await page.setViewportSize({ width: 800, height: 1280 });
  await open(page);
  await expect(page.getByLabel('Label for image A')).toBeVisible();
  await expect(page.getByRole('button', { name: '100%', exact: true })).toBeVisible();
  await expect(page.getByRole('combobox', { name: 'Zoom preset' })).toHaveCount(0);
  await expect(phoneZoomTrigger(page)).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Keyboard shortcuts' })).toBeVisible();
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.getByRole('button', { name: 'Image controls' }).click();
  await expect(page.getByLabel('Label for image A')).toBeVisible();
  await expect(page.getByRole('combobox', { name: 'Zoom preset' })).toBeVisible();
  await expect(phoneZoomTrigger(page)).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Keyboard shortcuts' })).toBeVisible();
});

test('all four display modes use inset-aware controls and an edge-to-edge image surface', async ({
  page,
}) => {
  await open(page);
  await assertBars(page, true, true);
  expect((await box(page, '.app-header h1')).y).toBeGreaterThanOrEqual(32);
  await expect(page.getByRole('button', { name: 'Image controls' })).toBeHidden();
  await page.getByRole('button', { name: 'Enter fullscreen' }).click();
  await assertBars(page, false, true);
  expect((await box(page, '.stage')).y).toBe(0);
  expect((await box(page, '.stage')).height).toBe(876);
  expect((await box(page, '.minimalist-exit')).y + 48).toBe(864);
  await page.setViewportSize({ width: 900, height: 412 });
  for (const side of ['cutoutLeft', 'cutoutRight']) {
    await insets(page, { [side]: 46, gestureLeft: 12, gestureRight: 12, gestureBottom: 18 });
    await assertBars(page, false, false);
    expect(await box(page, '.stage')).toMatchObject({ x: 0, y: 0, width: 900, height: 412 });
    const exit = await box(page, '.minimalist-exit');
    expect(exit.x + exit.width).toBe(900 - 12 - (side === 'cutoutRight' ? 46 : 12));
    expect(exit.y + exit.height).toBe(412 - 18 - 12);
    await expect(page.locator('button:visible')).toHaveCount(1);
    await expectSplitRange(page);
  }
  await page.getByRole('button', { name: 'Exit fullscreen', exact: true }).click();
  await assertBars(page, false, false);
  await expect(page.locator('.comparison-minimalist')).toHaveCount(0);
  expect((await box(page, '.app-header')).height).toBe(52);
  await expect(page.locator('.app-header .segmented button svg')).toHaveCount(2);
  await expect(page.getByRole('button', { name: 'Keyboard shortcuts' })).toHaveCount(0);
  expect((await box(page, '.stage')).height).toBeGreaterThan(412 * 0.8);
  expect((await box(page, '.stage')).x).toBe(0);
  expect((await box(page, '.stage')).width).toBe(900);
  const header = await box(page, '.app-header');
  for (const selector of ['.app-header h1', '.mode-controls', '.header-actions']) {
    const control = await box(page, selector);
    expect(control.y).toBeGreaterThanOrEqual(header.y);
    expect(control.y + control.height).toBeLessThanOrEqual(header.y + header.height);
    expect(control.x + control.width).toBeLessThanOrEqual(900 - 46);
    expect(control.x).toBeGreaterThanOrEqual(12);
  }
  const toolbar = await box(page, '.inspection-toolbar');
  const stage = await box(page, '.stage');
  expect(toolbar.height).toBeLessThanOrEqual(50);
  expect(stage.y + stage.height - toolbar.y - toolbar.height).toBe(26);
  await expect(page.locator('.image-selection-bar')).toBeHidden();
  await page.getByRole('slider').focus();
  await page.keyboard.press('Home');
  await expectCenteredDividerArrows(page);
  const clippedHandle = await box(page, '.divider-handle');
  const grip = stage.x + 6;
  const y = clippedHandle.y + clippedHandle.height / 2;
  await page.mouse.move(grip, y);
  await page.mouse.down();
  await expectSplitPosition(page, 0);
  await page.mouse.move(grip + 30, y);
  await page.mouse.up();
  await expectSplitPosition(page, (30 / (stage.width - 6)) * 100);
  await page.screenshot({ path: 'test-results/android/compact-landscape-right-cutout.png' });
  await page.setViewportSize({ width: 500, height: 240 });
  await insets(page, { cutoutLeft: 46, cutoutRight: 46, gestureBottom: 12 });
  await expectSplitRange(page);
  const logo = await box(page, '.app-header .brand-mark');
  expect(logo.x).toBeGreaterThanOrEqual(46);
  expect(
    (await box(page, '.header-actions')).x + (await box(page, '.header-actions')).width,
  ).toBeLessThanOrEqual(500 - 46);
  expect(
    await page.evaluate(() => [
      document.documentElement.scrollWidth,
      document.documentElement.scrollHeight,
    ]),
  ).toEqual([500, 240]);
  await page.setViewportSize({ width: 412, height: 900 });
  await insets(page, { statusTop: 32, navigationBottom: 24, cutoutTop: 30 });
  await assertBars(page, true, true);
  await expect(page.locator('.image-selection-bar')).toBeVisible();
});

test('compact image controls keep selection and swapping with labels in Manage Images', async ({
  page,
}) => {
  await open(page);
  await page.setViewportSize({ width: 900, height: 412 });
  await insets(page, { cutoutLeft: 46, gestureRight: 12, gestureBottom: 18 });
  const trigger = page.getByRole('button', { name: 'Image controls' });
  await trigger.click();
  await expect(trigger).toHaveAttribute('aria-expanded', 'true');
  await expectLandscapeImagePopover(page, { left: 46, right: 12, bottom: 18 });
  await expectLocalComparisonUI(page);
  await expect(page.locator('.image-selection-bar input')).toHaveCount(0);
  await selectImage(page, 'A', 2);
  await expect.poll(async () => (await config(page)).selected).toEqual([2, 1]);
  await page.getByRole('button', { name: 'Swap images' }).click();
  await expect.poll(async () => (await config(page)).selected).toEqual([1, 2]);
  await phoneImageTrigger(page, 'B').tap();
  await expect(imageChoices(page, 'B')).toHaveCount(3);
  await page.evaluate(() => (window as any)['listener-backButton']({ canGoBack: false }));
  await expect(imageChoices(page, 'B')).toHaveCount(0);
  await expect(trigger).toHaveAttribute('aria-expanded', 'true');
  await page.evaluate(() => (window as any)['listener-backButton']({ canGoBack: false }));
  await expect(page.locator('.image-selection-bar')).toBeHidden();
  await page.getByRole('button', { name: 'Comparison details', exact: true }).click();
  const dialog = await box(page, '.modal');
  expect(dialog.x).toBeGreaterThanOrEqual(46);
  expect(dialog.x + dialog.width).toBeLessThanOrEqual(900 - 12);
  await page.evaluate(() => (window as any)['listener-backButton']({ canGoBack: false }));
  await expect(page.getByRole('dialog')).toHaveCount(0);
  await page.getByRole('button', { name: 'Manage Images', exact: true }).click();
  const manage = manageImages(page);
  await expect(manage.getByRole('textbox')).toHaveCount(3);
  await expect(manage.locator('.upload-list img[src^="data:image/png;base64,"]')).toHaveCount(3);
  await manage.getByLabel('Label for C.png', { exact: true }).fill('Alternative C');
  await expect(page.getByTestId('image-B')).toHaveAttribute('alt', 'Alternative C');
  await expect
    .poll(
      async () =>
        (await page.evaluate(() => JSON.parse(localStorage.getItem('test-session')!))).images[2]
          .label,
    )
    .toBe('Alternative C');
  await page.evaluate(() => {
    (window as any).cancelPick = true;
  });
  await page.getByRole('button', { name: 'Replace all images' }).click();
  await expect.poll(async () => (await config(page)).selected).toEqual([1, 2]);
  await page.setViewportSize({ width: 500, height: 240 });
  const bounds = (await manage.boundingBox())!;
  expect(bounds.x).toBeGreaterThanOrEqual(46);
  expect(bounds.x + bounds.width).toBeLessThanOrEqual(500 - 12);
  expect(bounds.y + bounds.height).toBeLessThanOrEqual(240 - 18);
  await manage
    .getByRole('button', { name: /^Remove image / })
    .first()
    .tap();
  await expect(manage.getByRole('button', { name: /^Remove image / })).toHaveCount(2);
  await page.evaluate(() => (window as any)['listener-backButton']({ canGoBack: false }));
  await expect(manage).toHaveCount(0);
  await expect(page.getByTestId('stage')).toBeVisible();
  await assertBars(page, false, false);
});

for (const mode of ['Split Screen', 'Side-by-Side']) {
  test(`${mode}: rotation and zoom presets preserve source state and image nodes`, async ({
    page,
  }) => {
    await open(page);
    await page.getByRole('button', { name: mode, exact: true }).click();
    await page.setViewportSize({ width: 900, height: 412 });
    await insets(page, { cutoutLeft: 46, gestureRight: 12, gestureBottom: 18 });
    expect(
      await page.getByLabel('Zoom preset', { exact: true }).evaluate((select) => {
        const event = new PointerEvent('pointerdown', {
          bubbles: true,
          cancelable: true,
          pointerId: 7,
          pointerType: 'touch',
          button: 0,
        });
        select.dispatchEvent(event);
        return event.defaultPrevented;
      }),
    ).toBe(false);
    await page.evaluate(() => {
      (window as any).initialLayers = [...document.querySelectorAll('.comparison-image')];
      (window as any).loads = 0;
      (window as any).initialLayers.forEach((i: HTMLImageElement) =>
        i.addEventListener('load', () => (window as any).loads++),
      );
    });
    for (const zoom of [1, 2, 4, 6]) {
      await chooseZoomPreset(page, zoom);
      await expect(page.getByTestId('stage')).toHaveAttribute('data-zoom', String(zoom));
      await expect.poll(async () => (await config(page)).view.zoom).toBe(zoom);
      const centerBeforePan = (await config(page)).view.center;
      const stage = await box(page, '.stage');
      await page.mouse.move(stage.x + 150, stage.y + 100);
      await page.mouse.down();
      await page.mouse.move(stage.x + 170, stage.y + 120);
      await page.mouse.up();
      await expect.poll(async () => (await config(page)).view.center).not.toEqual(centerBeforePan);
      const before = await config(page);
      await page.getByRole('button', { name: 'Enter fullscreen' }).click();
      await page.setViewportSize({ width: 412, height: 900 });
      await insets(page, { statusTop: 32, navigationBottom: 24, cutoutTop: 30 });
      await assertBars(page, false, true);
      await expect.poll(() => config(page)).toEqual(before);
      const image = await box(page, '[data-testid="image-A"]');
      expect(image.width * 3).toBeCloseTo(640 * zoom, 1);
      await page.setViewportSize({ width: 900, height: 412 });
      await insets(page, { cutoutRight: 46, gestureLeft: 12, gestureBottom: 18 });
      await page.getByRole('button', { name: 'Exit fullscreen', exact: true }).click();
      await expect.poll(() => config(page)).toEqual(before);
    }
    await page.getByRole('button', { name: 'Fit', exact: true }).click();
    await expect.poll(async () => (await config(page)).view.zoom).toBeNull();
    const before = await config(page);
    await page.getByRole('button', { name: 'Enter fullscreen' }).click();
    await expect
      .poll(async () => Number(await page.getByTestId('stage').getAttribute('data-scale')))
      .toBeCloseTo(Math.min((mode === 'Split Screen' ? 900 : 449.5) / 640, 412 / 480), 4);
    await expect.poll(() => config(page)).toEqual(before);
    expect(
      await page.evaluate(
        () =>
          [...document.querySelectorAll('.comparison-image')].every(
            (i, n) => i === (window as any).initialLayers[n],
          ) && (window as any).loads === 0,
      ),
    ).toBe(true);
  });
}

test('Android landscape supports compact multi-pane Side-by-Side while portrait stays 2-pane without altering safe insets', async ({
  page,
}) => {
  await open(page);
  // Portrait: strictly 2-pane, no PANES control even in Side-by-Side with 3 images.
  await page.setViewportSize({ width: 412, height: 900 });
  await insets(page, { statusTop: 32, navigationBottom: 24, cutoutTop: 30 });
  await page.getByRole('button', { name: 'Side-by-Side', exact: true }).click();
  await expect(page.getByTestId('panes-control')).toHaveCount(0);
  await expect(page.locator('.side-layer')).toHaveCount(2);

  // Landscape with cutouts: compact PANES control appears between brand and mode toggle inside safe insets.
  await page.setViewportSize({ width: 900, height: 412 });
  await insets(page, { cutoutLeft: 46, gestureRight: 12, gestureBottom: 18 });
  const panesControl = page.getByTestId('panes-control');
  await expect(panesControl).toBeVisible();
  const brand = await box(page, '.app-header h1');
  const panesBox = await box(page, '[data-testid="panes-control"]');
  const modeGroup = (await page.getByRole('group', { name: 'Comparison mode' }).boundingBox())!;
  const actions = await box(page, '.header-actions');
  expect(brand.x).toBeGreaterThanOrEqual(46);
  expect(brand.x + brand.width).toBeLessThanOrEqual(panesBox.x + 1);
  expect(panesBox.x + panesBox.width).toBeLessThanOrEqual(modeGroup.x + 1);
  expect(actions.x + actions.width).toBeLessThanOrEqual(900 - 12);

  // Opening PANES dropdown and dismissing via Android hardware Back works cleanly.
  const trigger = page.getByRole('button', { name: 'Side-by-side panes', exact: true });
  await trigger.click();
  const menu = page.getByRole('menu', { name: 'Side-by-side pane count', exact: true });
  await expect(menu).toBeVisible();
  await page.evaluate(() => (window as any)['listener-backButton']({ canGoBack: false }));
  await expect(menu).toBeHidden();

  // Select 3 panes -> 3 single-row panes, Images popover lists A–C without Swap, slot-swap prevents duplicates.
  await trigger.click();
  await menu.getByRole('menuitemradio', { name: '3 panes', exact: true }).click();
  await expect(page.locator('.side-layer')).toHaveCount(3);
  await expect(page.locator('.multi-pane-badge')).toHaveCount(3);

  await page.getByRole('button', { name: 'Image controls', exact: true }).click();
  const panel = page.getByRole('group', { name: 'Image controls', exact: true });
  await expect(panel).toBeVisible();
  await expect(panel.locator('.phone-image-slot')).toHaveCount(3);
  await expect(panel.getByRole('button', { name: 'Swap images' })).toHaveCount(0);
  const firstOpenPanelBox = (await panel.boundingBox())!;
  const slotABox = (await panel
    .getByRole('button', { name: 'Select image A', exact: true })
    .boundingBox())!;
  expect(slotABox.width).toBeGreaterThanOrEqual(firstOpenPanelBox.width - 20);
  await panel.getByRole('button', { name: 'Select image C', exact: true }).click();
  await page
    .getByRole('menu', { name: 'Image C screenshots', exact: true })
    .getByRole('menuitemradio')
    .nth(0)
    .click();
  await expect.poll(async () => (await config(page)).selected).toEqual([2, 1]);
  await expect.poll(async () => (await config(page)).extraSelected).toEqual([0]);
  await page.evaluate(() => (window as any)['listener-backButton']({ canGoBack: false }));
  await expect(panel).toBeHidden();

  // Reopening Images must preserve full height and full-width inner controls.
  await page.getByRole('button', { name: 'Image controls', exact: true }).click();
  await expect(panel).toBeVisible();
  const reopenPanelBox = (await panel.boundingBox())!;
  expect(Math.abs(reopenPanelBox.height - firstOpenPanelBox.height)).toBeLessThanOrEqual(2);
  const reopenSlotABox = (await panel
    .getByRole('button', { name: 'Select image A', exact: true })
    .boundingBox())!;
  expect(reopenSlotABox.width).toBeGreaterThanOrEqual(reopenPanelBox.width - 20);
  await page.evaluate(() => (window as any)['listener-backButton']({ canGoBack: false }));
  await expect(panel).toBeHidden();

  // Narrow landscape with symmetrical cutouts fits with zero horizontal overflow.
  await page.setViewportSize({ width: 500, height: 240 });
  await insets(page, { cutoutLeft: 46, cutoutRight: 46, gestureBottom: 18 });
  await expect(panesControl).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(500);

  // Minimalist mode preserves all 3 panes; rotating to portrait falls back cleanly to 2 panes and back to 3 in landscape.
  await page.setViewportSize({ width: 900, height: 412 });
  await insets(page, { cutoutLeft: 46, gestureRight: 12, gestureBottom: 18 });
  await page.getByRole('button', { name: 'Enter fullscreen', exact: true }).click();
  await expect(page.locator('.side-layer')).toHaveCount(3);
  await page.getByRole('button', { name: 'Exit fullscreen', exact: true }).click();

  await page.setViewportSize({ width: 412, height: 900 });
  await insets(page, { statusTop: 32, navigationBottom: 24, cutoutTop: 30 });
  await expect(panesControl).toHaveCount(0);
  await expect(page.locator('.side-layer')).toHaveCount(2);
  await expect(page.getByRole('button', { name: 'Swap images' })).toBeVisible();

  await page.setViewportSize({ width: 900, height: 412 });
  await insets(page, { cutoutLeft: 46, gestureRight: 12, gestureBottom: 18 });
  await expect(panesControl).toBeVisible();
  await expect(page.locator('.side-layer')).toHaveCount(3);
});
