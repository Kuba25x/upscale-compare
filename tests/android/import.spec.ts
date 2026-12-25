import { readFileSync } from 'node:fs';
import { expectSelectedImageLabel } from '../shared/phone-controls';
import { test, expect, type Page } from '@playwright/test';
import { readVersion } from '../../scripts/android-release.mjs';
import { imageFile } from '../e2e/fixtures';
import { installAndroidBridge, thumbnailDataUrl } from './bridge';
const files = Array.from({ length: 11 }, (_, i) => imageFile(`Original ${i}.png`, i % 2));
async function open(page: Page) {
  await page.route('**/original-*.png', (route) => {
    const i = Number(new URL(route.request().url()).pathname.match(/original-(\d+)/)![1]);
    return route.fulfill({ contentType: 'image/png', body: files[i].buffer });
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
}
async function choose(page: Page, indices: number[]) {
  await page.evaluate((indices) => {
    (window as any).pickIndices = indices;
  }, indices);
}
async function config(page: Page) {
  return page.evaluate(() => JSON.parse(localStorage.getItem('test-session') || 'null'));
}
async function lastRequest(page: Page) {
  return page.evaluate(() => (window as any).pickerCalls.at(-1));
}

test('Manage Images previews follow all rows, tolerate failure and return after restoration', async ({
  page,
}) => {
  await open(page);
  await choose(page, [0, 1, 2]);
  await page.getByRole('button', { name: 'Upload Images', exact: true }).click();
  await expect(page.getByTestId('stage')).toBeVisible();
  expect(await page.evaluate(() => (window as any).thumbnailCalls)).toBeUndefined();
  await page.evaluate(() => {
    (window as any).failThumbnail = '00000000-0000-4000-8000-000000000003';
  });
  const manage = page.getByRole('button', { name: 'Manage Images', exact: true });
  await manage.click();
  const dialog = page.getByRole('dialog', { name: 'Your images' });
  const previews = dialog.locator('.upload-list img');
  const expectPreviews = async (indices: Array<number | null>) => {
    await expect
      .poll(() =>
        previews.evaluateAll((images: HTMLImageElement[]) =>
          images.map((image) => (image.naturalWidth > 0 ? image.getAttribute('src') : null)),
        ),
      )
      .toEqual(indices.map((index) => (index === null ? null : thumbnailDataUrl(index))));
  };

  await expectPreviews([0, 1, null]);
  const row = dialog.locator('.upload-list-item').filter({
    has: page.getByRole('textbox', { name: 'Label for Original 0.png' }),
  });
  const label = row.getByRole('textbox');
  const imageBounds = (await row.locator('img').boundingBox())!;
  const labelBounds = (await label.boundingBox())!;
  expect(imageBounds.x + imageBounds.width).toBeLessThanOrEqual(labelBounds.x);
  expect(imageBounds.y).toBeLessThan(labelBounds.y + labelBounds.height);
  expect(imageBounds.y + imageBounds.height).toBeGreaterThan(labelBounds.y);
  await dialog.getByRole('textbox', { name: 'Label for Original 2.png' }).fill('Still editable');
  await expect(page.getByRole('alert')).toHaveCount(0);

  await choose(page, [3]);
  await dialog.getByRole('button', { name: 'Add images' }).click();
  await expectPreviews([0, 1, null, 3]);
  await dialog.getByRole('button', { name: 'Remove image Original 1.png' }).click();
  await expectPreviews([0, null, 3]);
  await choose(page, [1]);
  await dialog.locator('.upload-list-item').nth(1).getByRole('button', { name: 'Replace' }).click();
  await expectPreviews([0, 1, 3]);

  await dialog.getByRole('button', { name: 'Close dialog' }).click();
  await manage.click();
  await expectPreviews([0, 1, 3]);
  await page.reload();
  await manage.click();
  await expectPreviews([0, 1, 3]);
  await dialog.getByRole('button', { name: 'Clear comparison' }).click();
  await expectPreviews([]);
});

test('Photo Picker defaults, 1-to-10 validation, single replacement and remaining slots', async ({
  page,
}) => {
  await open(page);
  await choose(page, [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
  await page.getByRole('button', { name: 'Upload Images', exact: true }).click();
  await expect(page.getByRole('alert')).toContainText('up to 10 images');
  await expect(page.getByTestId('stage')).toHaveCount(0);
  expect(await lastRequest(page)).toEqual({ source: 'photos', minimum: 1, limit: 10 });
  await choose(page, [0]);
  await page.getByRole('button', { name: 'Upload Images', exact: true }).click();
  await expect(page.getByTestId('stage')).toBeVisible();
  await expect(page.getByRole('slider')).toHaveCount(0);
  await expect.poll(async () => (await config(page))?.images.length).toBe(1);
  await choose(page, [1]);
  await page.getByRole('button', { name: 'Add image', exact: true }).click();
  expect(await lastRequest(page)).toEqual({ source: 'photos', minimum: 1, limit: 9 });
  await expect(page.getByRole('slider')).toHaveCount(1);
  await expect.poll(async () => (await config(page))?.images.length).toBe(2);
  const previous = await config(page);
  await page.getByRole('button', { name: 'Manage Images', exact: true }).click();
  await choose(page, [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
  await page.getByRole('button', { name: 'Replace all images' }).click();
  await expect(page.getByRole('alert')).toContainText('up to 10 images');
  await expect.poll(() => config(page)).toEqual(previous);
  await choose(page, [2]);
  await page.getByRole('button', { name: 'Replace', exact: true }).first().click();
  await expect(page.getByRole('dialog')).toBeVisible();
  expect(await lastRequest(page)).toEqual({ source: 'photos', minimum: 1, limit: 1 });
  await expect.poll(async () => (await config(page)).images[0].name).toBe('Original 2.png');
  await choose(page, [0, 3, 4, 5, 6, 7, 8]);
  await page.getByRole('button', { name: 'Add images' }).click();
  expect(await lastRequest(page)).toEqual({ source: 'photos', minimum: 1, limit: 8 });
  await expect.poll(async () => (await config(page)).images.length).toBe(9);
  await choose(page, [9]);
  await page.getByRole('button', { name: 'Add images' }).click();
  expect(await lastRequest(page)).toEqual({ source: 'photos', minimum: 1, limit: 1 });
  await expect.poll(async () => (await config(page)).images.length).toBe(10);
  await expect(page.getByRole('button', { name: 'Add images' })).toBeDisabled();
});
test('Files is available before import and for replacements; cancel/failure preserve the session', async ({
  page,
}) => {
  await open(page);
  await choose(page, [0, 1]);
  await page.getByRole('button', { name: 'Browse files instead' }).click();
  await expect(page.getByTestId('stage')).toBeVisible();
  expect(await lastRequest(page)).toEqual({ source: 'files', minimum: 1, limit: 10 });
  await expect.poll(async () => (await config(page))?.images.length).toBe(2);
  const previous = await config(page);
  await page.getByRole('button', { name: 'Manage Images', exact: true }).click();
  await expect(page.getByRole('button', { name: 'Image source' })).toContainText(
    'Files — document picker',
  );
  await page.evaluate(() => {
    (window as any).cancelPick = true;
  });
  await page.getByRole('button', { name: 'Replace', exact: true }).first().click();
  await expect(page.getByRole('button', { name: 'Replace all images' })).toBeEnabled();
  expect(await lastRequest(page)).toEqual({ source: 'files', minimum: 1, limit: 1 });
  await expect(page.getByRole('alert')).toHaveCount(0);
  await expect.poll(() => config(page)).toEqual(previous);
  await page.evaluate(() => {
    (window as any).cancelPick = false;
    (window as any).pickerFailure = 'Cloud image is not available offline.';
  });
  await page.getByRole('button', { name: 'Replace all images' }).click();
  await expect(page.getByRole('alert')).toContainText('not available offline');
  await expect.poll(() => config(page)).toEqual(previous);
});
test('restored picker results retain the saved comparison and ask for a fresh selection', async ({
  page,
}) => {
  await open(page);
  await choose(page, [0, 1]);
  await page.getByRole('button', { name: 'Upload Images', exact: true }).click();
  await expect.poll(async () => (await config(page))?.images.length).toBe(2);
  const previous = await config(page);
  await page.evaluate(() =>
    (window as any)['listener-appRestoredResult']({
      pluginId: 'Originals',
      methodName: 'pick',
      success: true,
      data: { images: [], interrupted: true },
    }),
  );
  await expect(page.getByRole('alert')).toContainText('Import was interrupted');
  await expect.poll(() => config(page)).toEqual(previous);
  await expect(page.getByTestId('stage')).toBeVisible();
});

test('single-image sessions persist across reload and removing the last image returns to landing', async ({
  page,
}) => {
  await open(page);
  await choose(page, [0, 1]);
  await page.getByRole('button', { name: 'Upload Images', exact: true }).click();
  await page.getByRole('button', { name: 'Manage Images', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Your images' });
  await dialog.getByRole('button', { name: 'Remove image Original 1.png' }).click();
  await expect(dialog.getByRole('button', { name: 'Remove image Original 0.png' })).toBeVisible();
  await expect(page.getByTestId('stage')).toBeVisible();
  await expect.poll(async () => (await config(page)).images.length).toBe(1);
  expect((await config(page)).config.selected).toEqual([0, 0]);

  await choose(page, [2]);
  await dialog.getByRole('button', { name: 'Replace', exact: true }).click();
  await expect(dialog.getByRole('button', { name: 'Remove image Original 2.png' })).toBeVisible();
  await dialog.getByRole('button', { name: 'Close dialog' }).click();
  await page.reload();
  await expect(page.getByTestId('stage')).toBeVisible();
  await expect(page.getByRole('slider')).toHaveCount(0);
  await expectSelectedImageLabel(page, 'A', 'Original 2');

  await choose(page, [3]);
  await page.getByRole('button', { name: 'Add image', exact: true }).click();
  await expectSelectedImageLabel(page, 'B', 'Original 3');
  expect(await lastRequest(page)).toEqual({ source: 'photos', minimum: 1, limit: 9 });
  await expect
    .poll(async () => (await config(page)).images.map((image: { name: string }) => image.name))
    .toEqual(['Original 2.png', 'Original 3.png']);
  await page.reload();
  await expect(page.getByTestId('stage')).toBeVisible();
  await expectSelectedImageLabel(page, 'A', 'Original 2');
  await expectSelectedImageLabel(page, 'B', 'Original 3');

  await page.getByRole('button', { name: 'Manage Images', exact: true }).click();
  await dialog.getByRole('button', { name: 'Clear comparison' }).click();
  await expect(dialog).toContainText('No images in this comparison.');
  expect((await config(page)).images).toEqual([]);
  await choose(page, [0]);
  await dialog.getByRole('button', { name: 'Add images' }).click();
  await expect(dialog.getByRole('button', { name: 'Remove image Original 0.png' })).toBeVisible();
  expect(await lastRequest(page)).toEqual({ source: 'photos', minimum: 1, limit: 10 });
  await dialog.getByRole('button', { name: 'Remove image Original 0.png' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Upload Images', exact: true })).toBeVisible();
  await page.reload();
  await expect(page.getByTestId('stage')).toHaveCount(0);
});

test('Android Your images modal keeps footer actions visible and shows a spaced persistent custom scrollbar in portrait and landscape', async ({
  page,
}) => {
  await page.setViewportSize({ width: 394, height: 853 });
  await open(page);
  await choose(page, [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
  await page.getByRole('button', { name: 'Upload Images', exact: true }).click();
  await expect(page.getByTestId('stage')).toBeVisible();

  await page.getByRole('button', { name: 'Manage Images', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Your images' });
  await expect(dialog).toBeVisible();

  const assertModalLayout = async (minListHeight: number) => {
    const dialogMetrics = await dialog.evaluate((el) => {
      const rect = el.getBoundingClientRect();
      return {
        top: rect.top,
        bottom: rect.bottom,
        scrollHeight: el.scrollHeight,
        clientHeight: el.clientHeight,
        scrollWidth: el.scrollWidth,
        clientWidth: el.clientWidth,
      };
    });
    expect(dialogMetrics.scrollHeight).toBeLessThanOrEqual(dialogMetrics.clientHeight + 1);
    expect(dialogMetrics.scrollWidth).toBeLessThanOrEqual(dialogMetrics.clientWidth);

    for (const name of ['Close dialog', 'Clear comparison', 'Replace all images', 'Add images']) {
      const button = dialog.getByRole('button', { name });
      await expect(button).toBeInViewport();
      const box = (await button.boundingBox())!;
      expect(box.y).toBeGreaterThanOrEqual(dialogMetrics.top - 1);
      expect(box.y + box.height).toBeLessThanOrEqual(dialogMetrics.bottom + 1);
    }

    const list = dialog.locator('.upload-list');
    const listMetrics = await list.evaluate((el) => ({
      scrollHeight: el.scrollHeight,
      clientHeight: el.clientHeight,
    }));
    expect(listMetrics.clientHeight).toBeGreaterThanOrEqual(minListHeight);
    expect(listMetrics.scrollHeight).toBeGreaterThan(listMetrics.clientHeight);

    const track = dialog.getByTestId('upload-list-scrollbar');
    const thumb = dialog.getByTestId('upload-list-scrollbar-thumb');
    await expect(track).toBeVisible();
    await expect(thumb).toBeVisible();
    const [cardBox, trackBox, thumbBefore] = await Promise.all([
      dialog.locator('.upload-list-item').first().boundingBox(),
      track.boundingBox(),
      thumb.boundingBox(),
    ]);
    expect(trackBox!.x - (cardBox!.x + cardBox!.width)).toBeGreaterThanOrEqual(6);
    expect(thumbBefore!.height).toBeGreaterThanOrEqual(28);
    expect(thumbBefore!.height).toBeLessThan(trackBox!.height);

    await list.evaluate((el) => {
      el.scrollTop = el.scrollHeight;
    });
    await expect
      .poll(async () => (await thumb.boundingBox())!.y)
      .toBeGreaterThan(thumbBefore!.y + 10);
    await list.evaluate((el) => {
      el.scrollTop = 0;
    });
  };

  // Portrait with custom Image source dropdown (no native select, no focus-visible ring on touch tap,
  // width matches trigger button and stays within modal bounds).
  const sourceTrigger = dialog.getByRole('button', { name: 'Image source' });
  await expect(sourceTrigger).toBeVisible();
  await expect(dialog.locator('select')).toHaveCount(0);
  await sourceTrigger.tap();
  const sourceMenu = page.getByRole('menu', { name: 'Image source options', exact: true });
  await expect(sourceMenu).toBeVisible();
  const [portraitDialogBox, portraitTriggerBox, sourceMenuBox] = await Promise.all([
    dialog.boundingBox(),
    sourceTrigger.boundingBox(),
    sourceMenu.boundingBox(),
  ]);
  expect(sourceMenuBox!.width).toBeCloseTo(portraitTriggerBox!.width, 0);
  expect(sourceMenuBox!.x).toBeCloseTo(portraitTriggerBox!.x, 0);
  expect(sourceMenuBox!.x).toBeGreaterThanOrEqual(portraitDialogBox!.x);
  expect(sourceMenuBox!.x + sourceMenuBox!.width).toBeLessThanOrEqual(
    portraitDialogBox!.x + portraitDialogBox!.width,
  );
  expect(sourceMenuBox!.y).toBeGreaterThanOrEqual(0);
  expect(sourceMenuBox!.y + sourceMenuBox!.height).toBeLessThanOrEqual(853);
  await sourceMenu.getByRole('menuitemradio', { name: 'Files — document picker' }).tap();
  await expect(sourceMenu).toBeHidden();
  await expect(sourceTrigger).toContainText('Files — document picker');
  expect(await sourceTrigger.evaluate((el) => el.matches(':focus-visible'))).toBe(false);
  await assertModalLayout(150);

  // Landscape uses full safe height, places intro in the header, stacks actions in a non-scrolling
  // left column, gives Image Alignment comfortable touch targets, and dedicates full right height to the list.
  const assertLandscapeLayout = async (
    width: number,
    height: number,
    minListHeight: number,
    minAlignmentHeight: number,
  ) => {
    await page.setViewportSize({ width, height });
    await page.evaluate(() => {
      (window as any).displayInsets = {
        cutoutLeft: 32,
        gestureRight: 16,
        gestureBottom: 48,
        mandatoryGestureBottom: 48,
        panelGuardBottom: 16,
      };
      (window as any).emitDisplayState();
    });
    await assertModalLayout(minListHeight);

    const dialogRect = (await dialog.boundingBox())!;
    expect(dialogRect.y).toBeLessThanOrEqual(10);
    // Uses compact bottom margin above the 16px gesture bar rather than leaving a 60px gap.
    expect(height - (dialogRect.y + dialogRect.height)).toBeLessThanOrEqual(26);

    const heading = dialog.locator('.modal-heading');
    await expect(heading.locator('.manage-intro')).toBeVisible();
    await expect(heading.getByRole('button', { name: 'Help & About' })).toBeVisible();

    const controls = dialog.locator('.manage-images-controls');
    const controlsScroll = await controls.evaluate((el) => ({
      scrollHeight: el.scrollHeight,
      clientHeight: el.clientHeight,
    }));
    expect(controlsScroll.scrollHeight).toBeLessThanOrEqual(controlsScroll.clientHeight + 1);
    const landscapeSource = controls.getByRole('button', { name: 'Image source' });
    await expect(landscapeSource).toBeVisible();

    // Custom Image source dropdown matches trigger width, stays inside left column/modal, and dismisses on Back.
    await landscapeSource.tap();
    await expect(sourceMenu).toBeVisible();
    const [triggerRect, menuRect, listShellRect] = await Promise.all([
      landscapeSource.boundingBox(),
      sourceMenu.boundingBox(),
      dialog.locator('.upload-list-shell').boundingBox(),
    ]);
    expect(menuRect!.width).toBeCloseTo(triggerRect!.width, 0);
    expect(menuRect!.x).toBeCloseTo(triggerRect!.x, 0);
    expect(menuRect!.x + menuRect!.width).toBeLessThanOrEqual(listShellRect!.x);
    expect(menuRect!.y).toBeGreaterThanOrEqual(0);
    expect(menuRect!.y + menuRect!.height).toBeLessThanOrEqual(height);
    await page.evaluate(() => (window as any)['listener-backButton']({ canGoBack: false }));
    await expect(sourceMenu).toBeHidden();
    await expect(dialog).toBeVisible();
    expect(await landscapeSource.evaluate((el) => el.matches(':focus-visible'))).toBe(false);

    // Alignment options have comfortable vertical touch height and separation between rows.
    const alignmentLabels = controls.locator('.alignment-options label');
    const [origBox, heightBox] = await Promise.all([
      alignmentLabels.nth(0).boundingBox(),
      alignmentLabels.nth(2).boundingBox(),
    ]);
    expect(origBox!.height).toBeGreaterThanOrEqual(minAlignmentHeight);
    expect(heightBox!.y - (origBox!.y + origBox!.height)).toBeGreaterThanOrEqual(4);

    const [controlsBox, listShellBox, clearBox, replaceBox, addBox] = await Promise.all([
      controls.boundingBox(),
      dialog.locator('.upload-list-shell').boundingBox(),
      controls.getByRole('button', { name: 'Clear comparison' }).boundingBox(),
      controls.getByRole('button', { name: 'Replace all images' }).boundingBox(),
      controls.getByRole('button', { name: 'Add images' }).boundingBox(),
    ]);
    expect(controlsBox!.x + controlsBox!.width).toBeLessThanOrEqual(listShellBox!.x);
    expect(clearBox!.y + clearBox!.height).toBeLessThanOrEqual(replaceBox!.y);
    expect(replaceBox!.y + replaceBox!.height).toBeLessThanOrEqual(addBox!.y);
    expect(clearBox!.width).toBeCloseTo(replaceBox!.width, 0);
    expect(replaceBox!.width).toBeCloseTo(addBox!.width, 0);
    expect(
      Math.abs(listShellBox!.y + listShellBox!.height - (addBox!.y + addBox!.height)),
    ).toBeLessThanOrEqual(6);
  };

  await assertLandscapeLayout(853, 394, 270, 32);
  await assertLandscapeLayout(800, 360, 240, 23);
});

test('Android Help & About omits shortcuts and scrollable modals pin header/footer with custom scrollbar', async ({
  page,
}) => {
  await page.setViewportSize({ width: 394, height: 853 });
  await open(page);

  // Help & About on landing (portrait then short landscape) omits keyboard shortcuts and uses custom scrollbar when overflowing.
  await page.getByRole('button', { name: 'Help & About' }).tap();
  const help = page.getByRole('dialog', { name: 'A closer look at every pixel' });
  await expect(help).toBeVisible();
  await expect(help.locator('.shortcuts')).toHaveCount(0);
  await expect(help).toContainText('Drag with one finger to pan');
  const { versionName } = readVersion(readFileSync('android/release.properties', 'utf8'));
  await expect(help).toContainText(
    new RegExp(`Build ${versionName.replaceAll('.', '\\.')}\\+[a-f0-9]{8}`),
  );
  await expect(help).not.toContainText('0.1.0');
  await expect(help).not.toContainText('Arrow keys');
  await expect(help.getByRole('button', { name: 'Close dialog' })).toBeInViewport();
  await expect(help.getByRole('button', { name: 'Got it' })).toBeInViewport();

  await page.setViewportSize({ width: 853, height: 300 });
  await page.evaluate(() => {
    (window as any).displayInsets = {
      cutoutLeft: 32,
      gestureRight: 16,
      gestureBottom: 48,
      mandatoryGestureBottom: 48,
      panelGuardBottom: 16,
    };
    (window as any).emitDisplayState();
  });
  const helpBox = (await help.boundingBox())!;
  expect(300 - (helpBox.y + helpBox.height)).toBeLessThanOrEqual(26);
  expect(await help.evaluate((el) => el.scrollHeight <= el.clientHeight + 1)).toBe(true);
  await expect(help.getByRole('button', { name: 'Got it' })).toBeInViewport();
  await expect(help.getByTestId('modal-scrollbar')).toBeVisible();
  await help.getByRole('button', { name: 'Got it' }).tap();

  // Import 6 images and verify Comparison details in portrait & landscape.
  await page.setViewportSize({ width: 394, height: 853 });
  await choose(page, [0, 1, 2, 3, 4, 5]);
  await page.getByRole('button', { name: 'Upload Images', exact: true }).click();
  await expect(page.getByTestId('stage')).toBeVisible();
  await page.getByRole('button', { name: 'Comparison details', exact: true }).tap();
  const details = page.getByRole('dialog', { name: 'Comparison details' });
  await expect(details).toBeVisible();

  const assertScrollableDetails = async (maxBottomGap?: number) => {
    const metrics = await details.evaluate((el) => {
      const rect = el.getBoundingClientRect();
      return {
        top: rect.top,
        bottom: rect.bottom,
        scrollHeight: el.scrollHeight,
        clientHeight: el.clientHeight,
        scrollWidth: el.scrollWidth,
        clientWidth: el.clientWidth,
      };
    });
    expect(metrics.scrollHeight).toBeLessThanOrEqual(metrics.clientHeight + 1);
    expect(metrics.scrollWidth).toBeLessThanOrEqual(metrics.clientWidth);
    if (maxBottomGap !== undefined) {
      expect(394 - metrics.bottom).toBeLessThanOrEqual(maxBottomGap);
    }

    for (const name of ['Close dialog', 'Cancel', 'Save details']) {
      const button = details.getByRole('button', { name });
      await expect(button).toBeInViewport();
      const box = (await button.boundingBox())!;
      expect(box.y).toBeGreaterThanOrEqual(metrics.top - 1);
      expect(box.y + box.height).toBeLessThanOrEqual(metrics.bottom + 1);
    }

    const content = details.locator('.modal-scroll-content');
    const track = details.getByTestId('modal-scrollbar');
    const thumb = details.getByTestId('modal-scrollbar-thumb');
    await expect(track).toBeVisible();
    await expect(thumb).toBeVisible();
    const [cardBox, trackBox, thumbBefore] = await Promise.all([
      details.locator('.metadata-image').first().boundingBox(),
      track.boundingBox(),
      thumb.boundingBox(),
    ]);
    expect(trackBox!.x - (cardBox!.x + cardBox!.width)).toBeGreaterThanOrEqual(6);
    expect(thumbBefore!.height).toBeGreaterThanOrEqual(28);
    expect(thumbBefore!.height).toBeLessThan(trackBox!.height);

    await content.evaluate((el) => {
      el.scrollTop = el.scrollHeight;
    });
    await expect
      .poll(async () => (await thumb.boundingBox())!.y)
      .toBeGreaterThan(thumbBefore!.y + 10);
    await content.evaluate((el) => {
      el.scrollTop = 0;
    });
  };

  await assertScrollableDetails();

  await page.setViewportSize({ width: 853, height: 394 });
  await page.evaluate(() => {
    (window as any).displayInsets = {
      cutoutLeft: 32,
      gestureRight: 16,
      gestureBottom: 48,
      mandatoryGestureBottom: 48,
      panelGuardBottom: 16,
    };
    (window as any).emitDisplayState();
  });
  await assertScrollableDetails(26);

  await details.getByLabel('Game title').fill('Android Title');
  await details.getByRole('button', { name: 'Save details', exact: true }).tap();
  await expect(details).toHaveCount(0);
  expect((await config(page)).metadata.game).toBe('Android Title');
});
