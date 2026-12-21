import { expect, test, type Locator, type Page } from '@playwright/test';
import { PNG } from 'pngjs';
import { imageFile } from './fixtures';
import { applyAlignment, mismatch, storedComparison } from '../shared/image-alignment';
import { expectSelectedImageLabel, renameSelectedImage } from '../shared/phone-controls';

const tenImages = Array.from({ length: 10 }, (_, i) =>
  imageFile(`Variant ${String(i + 1).padStart(2, '0')}.png`, i % 2),
);

async function choose(page: Page, button: Locator, files: (typeof tenImages)[number][]) {
  const chooser = page.waitForEvent('filechooser');
  await button.click();
  await (await chooser).setFiles(files);
}

async function dropFiles(page: Page, selector: string, files: (typeof tenImages)[number][]) {
  const payload = files.map((file) => ({ name: file.name, bytes: [...file.buffer] }));
  await page.locator(selector).evaluate((element, values) => {
    const transfer = new DataTransfer();
    values.forEach((value) =>
      transfer.items.add(
        new File([new Uint8Array(value.bytes)], value.name, { type: 'image/png' }),
      ),
    );
    element.dispatchEvent(
      new DragEvent('drop', { bubbles: true, cancelable: true, dataTransfer: transfer }),
    );
  }, payload);
}

test('single-image session renders cleanly at 1:1 and Fit, disables comparison-only controls, persists across reload, and transitions 1 -> 2 via Slot B quick-add', async ({
  page,
}) => {
  await page.goto('/');
  await expect(page.locator('.upload-center')).toContainText('Drop up to 10 screenshots');
  await dropFiles(page, '.landing', [tenImages[0]]);

  const stage = page.getByTestId('stage');
  await expect(stage).toBeVisible();
  await expect(page.getByTestId('image-A')).toBeVisible();
  await expect(page.getByTestId('image-B')).toHaveCount(0);
  await expect(page.getByRole('slider', { name: 'Comparison divider' })).toHaveCount(0);
  await expect(page.locator('.side-panels')).toHaveCount(0);
  await expect(page.locator('.badge-a')).toContainText('Variant 01');
  await expect(page.locator('.badge-b')).toHaveCount(0);

  // Two-image controls stay in their usual positions but are disabled.
  const split = page.getByRole('button', { name: 'Split Screen', exact: true });
  const side = page.getByRole('button', { name: 'Side-by-Side', exact: true });
  const swap = page.getByRole('button', { name: 'Swap images', exact: true });
  const quickAdd = page.getByRole('button', { name: 'Add image', exact: true });
  await expect(split).toBeVisible();
  await expect(split).toBeDisabled();
  await expect(side).toBeVisible();
  await expect(side).toBeDisabled();
  await expect(swap).toBeVisible();
  await expect(swap).toBeDisabled();
  await expect(quickAdd).toBeVisible();
  await expect(quickAdd).toBeEnabled();

  const headerBefore = (await page.locator('.app-header').boundingBox())!;
  const barBefore = (await page.locator('.image-selection-bar').boundingBox())!;

  // Keyboard shortcuts requiring two images do nothing in single-image mode.
  await stage.focus();
  await page.keyboard.press('v');
  await expect(split).toHaveAttribute('aria-pressed', 'true');
  await page.keyboard.press('x');
  await expect(page.getByTestId('image-A')).toHaveAttribute('alt', 'Variant 01');

  // Verify Fit preserves original 4:3 aspect ratio and 100% zoom is exact 1:1 pixels.
  const fitBox = (await page.getByTestId('image-A').boundingBox())!;
  expect(fitBox.width / fitBox.height).toBeCloseTo(640 / 480, 3);
  await page.getByRole('button', { name: '100%', exact: true }).click();
  const ratio = await page.evaluate(() => devicePixelRatio);
  const oneToOne = (await page.getByTestId('image-A').boundingBox())!;
  expect(oneToOne.width * ratio).toBeCloseTo(640, 4);
  expect(oneToOne.height * ratio).toBeCloseTo(480, 4);
  const shot = PNG.sync.read(await page.screenshot());
  const pxIndex =
    ((Math.round(oneToOne.y * ratio) + 132) * shot.width + Math.round(oneToOne.x * ratio) + 70) * 4;
  expect([...shot.data.subarray(pxIndex, pxIndex + 4)]).toEqual([70, 132, 80, 255]);

  // Panning works cleanly in single-image mode.
  await stage.focus();
  await page.keyboard.press('ArrowRight');
  const panned = (await page.getByTestId('image-A').boundingBox())!;
  expect(panned.x - oneToOne.x).toBeCloseTo(-50, 0);

  // Slot A supports in-place renaming, and Manage Images shows alignment selector disabled.
  await renameSelectedImage(page, 'A', 'Variant 01.png', 'Solo Custom');
  await expect(page.locator('.badge-a')).toContainText('Solo Custom');
  await page.getByRole('button', { name: 'Manage Images', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Your images' });
  await expect(dialog.getByRole('radio', { name: 'Original Size' })).toBeVisible();
  await expect(dialog.getByRole('radio', { name: 'Original Size' })).toBeDisabled();
  await dialog.getByRole('button', { name: 'Close dialog' }).click();

  // Persist and restore the 1-image session across page reload.
  await expect.poll(async () => (await storedComparison(page)).session?.images.length).toBe(1);
  await page.reload();
  await expect(stage).toBeVisible();
  await expect(stage).toHaveAttribute('data-zoom', '1');
  await expect(page.getByTestId('image-B')).toHaveCount(0);
  await expect(page.getByRole('slider')).toHaveCount(0);
  await expectSelectedImageLabel(page, 'A', 'Solo Custom');
  await expect(quickAdd).toBeVisible();

  // Transition 1 -> 2 via Slot B quick-add button; newly added image becomes Slot B.
  await choose(page, quickAdd, [imageFile('Second.png', 1, 320, 240)]);
  await expect(mismatch(page)).toBeVisible();
  await applyAlignment(page, 'Original Size');
  await expect(page.getByTestId('image-A')).toHaveAttribute('alt', 'Solo Custom');
  await expect(page.getByTestId('image-B')).toHaveAttribute('alt', 'Second');
  await expect(page.getByRole('slider', { name: 'Comparison divider' })).toBeVisible();
  await expect(split).toBeEnabled();
  await expect(side).toBeEnabled();
  await expect(swap).toBeEnabled();
  await expect(quickAdd).toHaveCount(0);

  // Header and bottom bar geometry remain stable across the 1 -> 2 transition.
  const headerAfter = (await page.locator('.app-header').boundingBox())!;
  const barAfter = (await page.locator('.image-selection-bar').boundingBox())!;
  expect(headerAfter.height).toBeCloseTo(headerBefore.height, 0);
  expect(barAfter.height).toBeCloseTo(barBefore.height, 0);
});

test('removing 2 -> 1 in Side-by-Side hides the empty second pane and removing 1 -> 0 returns to landing', async ({
  page,
}) => {
  await page.goto('/');
  await page.getByTestId('file-input').setInputFiles(tenImages.slice(0, 2));
  await page.getByRole('button', { name: 'Side-by-Side', exact: true }).click();
  await expect(page.locator('.side-panels')).toHaveCount(1);

  await page.getByRole('button', { name: 'Select image B', exact: true }).click();
  const shortMenu = page.getByRole('menu', { name: 'Image B screenshots', exact: true });
  await expect(shortMenu).toBeVisible();
  await expect(shortMenu.getByTestId('choice-menu-scrollbar')).toHaveCount(0);
  await page.keyboard.press('Escape');

  await page.getByRole('button', { name: 'Manage Images', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Your images' });
  await expect(dialog.getByTestId('upload-list-scrollbar')).toHaveCount(0);
  await dialog.getByRole('button', { name: 'Remove image Variant 01.png' }).click();
  await dialog.getByRole('button', { name: 'Close dialog' }).click();

  await expect(page.locator('.side-panels')).toHaveCount(0);
  await expect(page.getByTestId('image-A')).toHaveAttribute('alt', 'Variant 02');
  await expect(page.getByTestId('image-B')).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Side-by-Side', exact: true })).toBeDisabled();

  // Adding a second image via drag-and-drop transitions back to Side-by-Side cleanly.
  await dropFiles(page, '.stage', [tenImages[2]]);
  await expect(page.locator('.side-panels')).toHaveCount(1);
  await expect(page.getByTestId('image-A')).toHaveAttribute('alt', 'Variant 02');
  await expect(page.getByTestId('image-B')).toHaveAttribute('alt', 'Variant 03');

  // Remove 2 -> 1 then 1 -> 0 returns directly to landing and clears storage.
  await page.getByRole('button', { name: 'Manage Images', exact: true }).click();
  await dialog.getByRole('button', { name: 'Remove image Variant 03.png' }).click();
  await dialog.getByRole('button', { name: 'Remove image Variant 02.png' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(page.getByTestId('stage')).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Upload Images', exact: true })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Upload Images', exact: true })).toBeFocused();
  expect(await storedComparison(page)).toEqual({ session: undefined, originals: 0 });
});

test('scales smoothly to 10 images with scrollable pickers/list, persistence, and graceful over-cap feedback', async ({
  page,
}) => {
  await page.goto('/');
  await page.getByTestId('file-input').setInputFiles(tenImages.slice(0, 8));
  await expect(page.getByTestId('stage')).toBeVisible();

  // Attempting to add 3 images when 8 are loaded shows clear feedback without breaking session.
  await page.getByRole('button', { name: 'Manage Images', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Your images' });
  await choose(page, dialog.getByRole('button', { name: 'Add images' }), [
    tenImages[8],
    tenImages[9],
    imageFile('Extra 11.png'),
  ]);
  await expect(dialog.getByRole('alert')).toContainText('up to 2 more images');
  await expect(dialog.getByRole('button', { name: /^Remove image / })).toHaveCount(8);

  // Add the remaining 2 images to hit the 10-image cap.
  await choose(page, dialog.getByRole('button', { name: 'Add images' }), tenImages.slice(8, 10));
  await expect(dialog.getByRole('button', { name: /^Remove image / })).toHaveCount(10);
  await expect(dialog.getByRole('button', { name: 'Add images' })).toBeDisabled();

  // Manage Images list scrolls within bounded height using the custom scrollbar with mouse drag support.
  const uploadTrack = dialog.getByTestId('upload-list-scrollbar');
  const uploadThumb = dialog.getByTestId('upload-list-scrollbar-thumb');
  await expect(uploadTrack).toBeVisible();
  await expect(uploadThumb).toBeVisible();
  const listMetrics = await dialog.locator('.upload-list').evaluate((el) => ({
    scrollHeight: el.scrollHeight,
    clientHeight: el.clientHeight,
    scrollbarWidth: getComputedStyle(el).scrollbarWidth,
  }));
  expect(listMetrics.scrollHeight).toBeGreaterThan(listMetrics.clientHeight);
  expect(listMetrics.scrollbarWidth).toBe('none');
  const [firstCardBox, uploadTrackBox, uploadThumbBox] = await Promise.all([
    dialog.locator('.upload-list-item').first().boundingBox(),
    uploadTrack.boundingBox(),
    uploadThumb.boundingBox(),
  ]);
  expect(uploadTrackBox!.x - (firstCardBox!.x + firstCardBox!.width)).toBeGreaterThanOrEqual(6);
  // Drag the custom scrollbar thumb with the mouse and confirm smooth scrolling without text selection.
  await page.mouse.move(
    uploadThumbBox!.x + uploadThumbBox!.width / 2,
    uploadThumbBox!.y + uploadThumbBox!.height / 2,
  );
  await page.mouse.down();
  await page.mouse.move(
    uploadThumbBox!.x + uploadThumbBox!.width / 2,
    uploadTrackBox!.y + uploadTrackBox!.height - 6,
    { steps: 5 },
  );
  await page.mouse.up();
  await expect
    .poll(() => dialog.locator('.upload-list').evaluate((el) => el.scrollTop))
    .toBeGreaterThan(80);
  expect(await page.evaluate(() => window.getSelection()?.toString() ?? '')).toBe('');
  // Click near the top of the track to jump back up.
  await page.mouse.click(uploadTrackBox!.x + uploadTrackBox!.width / 2, uploadTrackBox!.y + 8);
  await expect
    .poll(() => dialog.locator('.upload-list').evaluate((el) => el.scrollTop))
    .toBeLessThan(20);
  const dialogBox = (await dialog.boundingBox())!;
  expect(dialogBox.y).toBeGreaterThanOrEqual(0);
  expect(dialogBox.y + dialogBox.height).toBeLessThanOrEqual(900);
  await expect(dialog.getByRole('button', { name: 'Close dialog' })).toBeInViewport();
  await expect(dialog.getByRole('button', { name: 'Add images' })).toBeInViewport();
  await dialog.getByRole('button', { name: 'Close dialog' }).click();

  // Dropping another file when already at 10 shows a clear alert without breaking the session.
  await dropFiles(page, '.stage', [imageFile('Overflow.png')]);
  await expect(page.getByRole('alert')).toContainText('up to 10 images');
  await page.getByRole('button', { name: 'Dismiss error' }).click();

  // Desktop picker dropdown scrolls smoothly with 10 items, stays in viewport, and supports mouse drag + keyboard selection.
  const triggerB = page.getByRole('button', { name: 'Select image B', exact: true });
  await triggerB.focus();
  await page.keyboard.press('Enter');
  const menuB = page.getByRole('menu', { name: 'Image B screenshots', exact: true });
  await expect(menuB).toBeVisible();
  await expect(menuB.getByRole('menuitemradio')).toHaveCount(10);
  const menuMetrics = await menuB.evaluate((el) => {
    const rect = el.getBoundingClientRect();
    const list = el.querySelector<HTMLElement>('.choice-menu-list')!;
    return {
      scrollHeight: list.scrollHeight,
      clientHeight: list.clientHeight,
      scrollWidth: el.scrollWidth,
      clientWidth: el.clientWidth,
      top: rect.top,
      bottom: rect.bottom,
      left: rect.left,
      right: rect.right,
    };
  });
  // On a tall desktop viewport (1440x900), all 10 images fit in the dropdown with no scrollbar.
  expect(menuMetrics.scrollHeight).toBeLessThanOrEqual(menuMetrics.clientHeight);
  expect(menuMetrics.scrollWidth).toBe(menuMetrics.clientWidth);
  expect(menuMetrics.top).toBeGreaterThanOrEqual(74);
  expect(menuMetrics.bottom).toBeLessThanOrEqual(894);
  await expect(menuB.getByTestId('choice-menu-scrollbar')).toHaveCount(0);

  // On a constrained short desktop viewport, the dropdown clamps below the header and activates the custom scrollbar.
  await page.setViewportSize({ width: 1440, height: 380 });
  await expect
    .poll(() =>
      menuB.locator('.choice-menu-list').evaluate((list) => list.scrollHeight - list.clientHeight),
    )
    .toBeGreaterThan(0);
  const shortMetrics = await menuB.evaluate((el) => {
    const list = el.querySelector<HTMLElement>('.choice-menu-list')!;
    const rect = el.getBoundingClientRect();
    const headerBottom = document.querySelector('.app-header')!.getBoundingClientRect().bottom;
    return {
      scrollHeight: list.scrollHeight,
      clientHeight: list.clientHeight,
      scrollWidth: el.scrollWidth,
      clientWidth: el.clientWidth,
      top: rect.top,
      bottom: rect.bottom,
      headerBottom,
    };
  });
  expect(shortMetrics.scrollHeight).toBeGreaterThan(shortMetrics.clientHeight);
  expect(shortMetrics.scrollWidth).toBe(shortMetrics.clientWidth);
  expect(shortMetrics.top).toBeGreaterThanOrEqual(shortMetrics.headerBottom + 5);
  expect(shortMetrics.bottom).toBeLessThanOrEqual(374);
  const menuScrollbar = menuB.getByTestId('choice-menu-scrollbar');
  const menuThumb = menuB.getByTestId('choice-menu-scrollbar-thumb');
  await expect(menuScrollbar).toBeVisible();
  const [activeItemBox, menuScrollbarBox, menuThumbBox] = await Promise.all([
    menuB.locator('[aria-checked="true"]').boundingBox(),
    menuScrollbar.boundingBox(),
    menuThumb.boundingBox(),
  ]);
  expect(menuScrollbarBox!.x - (activeItemBox!.x + activeItemBox!.width)).toBeGreaterThanOrEqual(4);
  // Dragging the dropdown scrollbar thumb scrolls the menu without closing it.
  await page.mouse.move(
    menuThumbBox!.x + menuThumbBox!.width / 2,
    menuThumbBox!.y + menuThumbBox!.height / 2,
  );
  await page.mouse.down();
  await page.mouse.move(
    menuThumbBox!.x + menuThumbBox!.width / 2,
    menuScrollbarBox!.y + menuScrollbarBox!.height - 6,
    { steps: 4 },
  );
  await page.mouse.up();
  await expect(menuB).toBeVisible();
  await expect
    .poll(() => menuB.locator('.choice-menu-list').evaluate((el) => el.scrollTop))
    .toBeGreaterThan(40);
  await page.keyboard.press('End');
  await expect(menuB.getByRole('menuitemradio').nth(9)).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('image-B')).toHaveAttribute('alt', 'Variant 10');
  await page.setViewportSize({ width: 1440, height: 900 });

  // Desktop Help & About keeps keyboard shortcuts and hides custom scrollbar when content fits.
  await page.getByRole('button', { name: 'Keyboard shortcuts', exact: true }).click();
  const help = page.getByRole('dialog', { name: 'A closer look at every pixel' });
  await expect(help.locator('.shortcuts')).toBeVisible();
  await expect(help).toContainText(/Commit [a-f0-9]{8}/);
  await expect(help).not.toContainText('0.1.0');
  await expect(help.getByTestId('modal-scrollbar')).toHaveCount(0);
  await help.getByRole('button', { name: 'Got it' }).click();

  // Desktop Edit comparison details overflows with 10 images, pins its footer, and scrolls via custom scrollbar drag.
  await page.getByRole('button', { name: 'Comparison details', exact: true }).click();
  const details = page.getByRole('dialog', { name: 'Edit comparison details' });
  const detailsTrack = details.getByTestId('modal-scrollbar');
  const detailsThumb = details.getByTestId('modal-scrollbar-thumb');
  await expect(detailsTrack).toBeVisible();
  await expect(detailsThumb).toBeVisible();
  await expect(details.getByRole('button', { name: 'Save details', exact: true })).toBeInViewport();
  const [detailsTrackBox, detailsThumbBox] = await Promise.all([
    detailsTrack.boundingBox(),
    detailsThumb.boundingBox(),
  ]);
  await page.mouse.move(
    detailsThumbBox!.x + detailsThumbBox!.width / 2,
    detailsThumbBox!.y + detailsThumbBox!.height / 2,
  );
  await page.mouse.down();
  await page.mouse.move(
    detailsThumbBox!.x + detailsThumbBox!.width / 2,
    detailsTrackBox!.y + detailsTrackBox!.height - 10,
    { steps: 5 },
  );
  await page.mouse.up();
  await expect
    .poll(() => details.locator('.modal-scroll-content').evaluate((el) => el.scrollTop))
    .toBeGreaterThan(100);
  await details.getByLabel('Game title').fill('Desktop Ten');
  await details.getByRole('button', { name: 'Save details', exact: true }).click();
  await expect(details).toHaveCount(0);

  // Persist and restore the 10-image session including slot index 9.
  await expect.poll(async () => (await storedComparison(page)).session?.images.length).toBe(10);
  await page.reload();
  await expect(page.getByTestId('stage')).toBeVisible();
  await expect(page.getByTestId('image-A')).toHaveAttribute('alt', 'Variant 01');
  await expect(page.getByTestId('image-B')).toHaveAttribute('alt', 'Variant 10');
});
