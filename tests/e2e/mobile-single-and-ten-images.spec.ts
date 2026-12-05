import { expect, test, type Locator, type Page } from '@playwright/test';
import { imageFile } from './fixtures';
import { installWebDisplay } from '../shared/web-display';
import { installFullscreen } from '../shared/web-fullscreen';
import {
  expectLandscapeImagePopover,
  expectPhonePortraitHeader,
  imageChoices,
  manageImages,
  phoneImageTrigger,
} from '../shared/phone-controls';

const tenImages = Array.from({ length: 10 }, (_, i) =>
  imageFile(`Shot ${String(i + 1).padStart(2, '0')}.png`, i % 2),
);

async function choose(page: Page, button: Locator, files: (typeof tenImages)[number][]) {
  const chooser = page.waitForEvent('filechooser');
  await button.tap();
  await (await chooser).setFiles(files);
}

test('mobile portrait single-image state respects bottom bar styling and transitions 1 -> 2 via Slot B quick-add', async ({
  page,
}) => {
  await installWebDisplay(page);
  await page.goto('/');
  await page.getByTestId('file-input').setInputFiles([tenImages[0]]);

  await expect(page.getByTestId('stage')).toBeVisible();
  await expect(page.getByTestId('image-B')).toHaveCount(0);
  await expect(page.getByRole('slider')).toHaveCount(0);
  await expectPhonePortraitHeader(page, { icons: true });
  await expect(page.getByRole('button', { name: 'Split Screen', exact: true })).toBeDisabled();
  await expect(page.getByRole('button', { name: 'Side-by-Side', exact: true })).toBeDisabled();

  const panel = page.locator('.phone-image-controls');
  const slotA = phoneImageTrigger(panel, 'A');
  const swap = panel.getByRole('button', { name: 'Swap images', exact: true });
  const quickAdd = panel.getByRole('button', { name: 'Add image', exact: true });
  await expect(swap).toBeDisabled();
  await expect(quickAdd).toBeVisible();
  await expect(quickAdd).toHaveCSS('border-radius', '6px');

  const [aBox, swapBox, bBox] = await Promise.all([
    slotA.boundingBox(),
    swap.boundingBox(),
    quickAdd.boundingBox(),
  ]);
  expect(aBox!.height).toBeGreaterThanOrEqual(44);
  expect(bBox!.height).toBeCloseTo(aBox!.height, 0);
  expect(bBox!.width).toBeGreaterThanOrEqual(44);
  expect(swapBox!.x - (aBox!.x + aBox!.width)).toBeCloseTo(4, 0);
  expect(bBox!.x - (swapBox!.x + swapBox!.width)).toBeCloseTo(4, 0);
  expect(await panel.evaluate((node) => node.scrollWidth)).toBe(
    await panel.evaluate((node) => node.clientWidth),
  );

  // Also verify minimalist mode works cleanly with 1 image.
  await installFullscreen(page, 'missing');
  await page.getByRole('button', { name: 'Enter fullscreen', exact: true }).tap();
  await expect(page.locator('.app')).toHaveClass(/comparison-minimalist/);
  await expect(page.getByRole('slider')).toHaveCount(0);
  await expect(page.getByTestId('image-A')).toBeVisible();
  await page.getByRole('button', { name: 'Exit fullscreen', exact: true }).tap();
  await expect(page.locator('.app')).not.toHaveClass(/comparison-minimalist/);

  // Click Slot B quick-add -> transitions smoothly to A/B comparison.
  await choose(page, quickAdd, [tenImages[1]]);
  await expect(page.getByTestId('image-B')).toHaveAttribute('alt', 'Shot 02');
  await expect(page.getByRole('slider')).toBeVisible();
  await expect(page.getByRole('button', { name: 'Split Screen', exact: true })).toBeEnabled();
  await expect(swap).toBeEnabled();
});

test('mobile landscape handles 1-image quick-add and 10-image scrollable menus without viewport overflow', async ({
  page,
}) => {
  await installWebDisplay(page);
  await page.setViewportSize({ width: 844, height: 390 });
  await page.goto('/');
  await page.getByTestId('file-input').setInputFiles([tenImages[0]]);

  await expect(page.locator('.app')).toHaveClass(/comparison-phone-landscape/);
  await expect(page.getByRole('button', { name: 'Split Screen', exact: true })).toBeDisabled();
  await page.getByRole('button', { name: 'Image controls', exact: true }).tap();
  await expectLandscapeImagePopover(page);
  const popover = page.getByRole('group', { name: 'Image controls', exact: true });
  await expect(popover.getByRole('button', { name: 'Swap images', exact: true })).toBeDisabled();
  const quickAdd = popover.getByRole('button', { name: 'Add image', exact: true });
  await expect(quickAdd).toBeVisible();

  // Add the remaining 9 images (1 -> 10) directly from Slot B quick-add in landscape.
  await choose(page, quickAdd, tenImages.slice(1));
  await expect(page.getByTestId('image-A')).toHaveAttribute('alt', 'Shot 01');
  await expect(page.getByTestId('image-B')).toHaveAttribute('alt', 'Shot 02');
  await expect(page.getByRole('button', { name: 'Split Screen', exact: true })).toBeEnabled();

  // Open Images popover -> open Slot B 10-item menu -> verify bounded scrollable fit in 390px height.
  await page.getByRole('button', { name: 'Image controls', exact: true }).tap();
  await phoneImageTrigger(popover, 'B').tap();
  const menuB = page.getByRole('menu', { name: 'Image B screenshots', exact: true });
  await expect(menuB).toBeVisible();
  await expect(imageChoices(page, 'B')).toHaveCount(10);
  const menuBounds = await menuB.evaluate((el) => {
    const rect = el.getBoundingClientRect();
    const list = el.querySelector<HTMLElement>('.choice-menu-list')!;
    return {
      top: rect.top,
      bottom: rect.bottom,
      left: rect.left,
      right: rect.right,
      scrollHeight: list.scrollHeight,
      clientHeight: list.clientHeight,
    };
  });
  expect(menuBounds.top).toBeGreaterThanOrEqual(6);
  expect(menuBounds.bottom).toBeLessThanOrEqual(384);
  expect(menuBounds.scrollHeight).toBeGreaterThan(menuBounds.clientHeight);
  const menuScrollbar = menuB.getByTestId('choice-menu-scrollbar');
  await expect(menuScrollbar).toBeVisible();
  const [activeItemBox, menuScrollbarBox] = await Promise.all([
    menuB.locator('[aria-checked="true"]').boundingBox(),
    menuScrollbar.boundingBox(),
  ]);
  expect(menuScrollbarBox!.x - (activeItemBox!.x + activeItemBox!.width)).toBeGreaterThanOrEqual(4);
  await imageChoices(page, 'B').nth(9).scrollIntoViewIfNeeded();
  await imageChoices(page, 'B').nth(9).tap();
  await expect(page.getByTestId('image-B')).toHaveAttribute('alt', 'Shot 10');

  // Open Manage Images in 390px landscape -> verify full-height layout, header intro,
  // stacked non-scrolling left column, and full-height scrollable right list.
  await page.getByRole('button', { name: 'Manage Images', exact: true }).tap();
  const dialog = manageImages(page);
  await expect(dialog).toBeVisible();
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
  expect(dialogMetrics.top).toBeGreaterThanOrEqual(0);
  expect(dialogMetrics.top).toBeLessThanOrEqual(14);
  expect(dialogMetrics.bottom).toBeLessThanOrEqual(390);
  expect(390 - dialogMetrics.bottom).toBeLessThanOrEqual(14);
  expect(dialogMetrics.scrollHeight).toBeLessThanOrEqual(dialogMetrics.clientHeight + 1);
  expect(dialogMetrics.scrollWidth).toBeLessThanOrEqual(dialogMetrics.clientWidth);
  for (const name of ['Close dialog', 'Clear comparison', 'Replace all images', 'Add images']) {
    await expect(dialog.getByRole('button', { name })).toBeInViewport();
  }
  await expect(dialog.locator('.modal-heading .manage-intro')).toBeVisible();
  await expect(
    dialog.locator('.modal-heading').getByRole('button', { name: 'Help & About' }),
  ).toBeVisible();

  const controls = dialog.locator('.manage-images-controls');
  const controlsScroll = await controls.evaluate((el) => ({
    scrollHeight: el.scrollHeight,
    clientHeight: el.clientHeight,
  }));
  expect(controlsScroll.scrollHeight).toBeLessThanOrEqual(controlsScroll.clientHeight + 1);

  const listMetrics = await dialog.locator('.upload-list').evaluate((el) => ({
    scrollHeight: el.scrollHeight,
    clientHeight: el.clientHeight,
  }));
  expect(listMetrics.clientHeight).toBeGreaterThanOrEqual(270);
  expect(listMetrics.scrollHeight).toBeGreaterThan(listMetrics.clientHeight);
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
  await expect(dialog.getByTestId('upload-list-scrollbar')).toBeVisible();
  await expect(dialog.getByTestId('upload-list-scrollbar-thumb')).toBeVisible();
  await expect(dialog.getByRole('button', { name: 'Add images' })).toBeDisabled();

  // Open Help & About from Manage Images in mobile landscape -> keeps shortcuts, pins header/footer, and uses full height with custom scrollbar.
  await dialog.locator('.modal-heading').getByRole('button', { name: 'Help & About' }).tap();
  const help = page.getByRole('dialog', { name: 'A closer look at every pixel' });
  await expect(help).toBeVisible();
  await expect(help.locator('.shortcuts')).toBeVisible();
  expect(await help.evaluate((el) => el.scrollHeight <= el.clientHeight + 1)).toBe(true);
  const helpBox = (await help.boundingBox())!;
  expect(390 - (helpBox.y + helpBox.height)).toBeLessThanOrEqual(14);
  await expect(help.getByRole('button', { name: 'Close dialog' })).toBeInViewport();
  await expect(help.getByRole('button', { name: 'Got it' })).toBeInViewport();
  await expect(help.getByTestId('modal-scrollbar')).toBeVisible();
  await help.getByRole('button', { name: 'Got it' }).tap();
  await dialog.getByRole('button', { name: 'Close dialog' }).tap();

  // Open Edit comparison details with 10 images in mobile landscape -> pins header/footer, uses full height, custom scrollbar tracks scroll, and Save details works.
  await page.getByRole('button', { name: 'Comparison details', exact: true }).tap();
  const details = page.getByRole('dialog', { name: 'Edit comparison details' });
  await expect(details).toBeVisible();
  const detailsMetrics = await details.evaluate((el) => {
    const rect = el.getBoundingClientRect();
    return {
      top: rect.top,
      bottom: rect.bottom,
      scrollHeight: el.scrollHeight,
      clientHeight: el.clientHeight,
    };
  });
  expect(390 - detailsMetrics.bottom).toBeLessThanOrEqual(14);
  expect(detailsMetrics.scrollHeight).toBeLessThanOrEqual(detailsMetrics.clientHeight + 1);
  for (const name of ['Close dialog', 'Cancel', 'Save details']) {
    await expect(details.getByRole('button', { name })).toBeInViewport();
  }
  const track = details.getByTestId('modal-scrollbar');
  const thumb = details.getByTestId('modal-scrollbar-thumb');
  await expect(track).toBeVisible();
  const [cardBox, trackBox, thumbBefore] = await Promise.all([
    details.locator('.metadata-image').first().boundingBox(),
    track.boundingBox(),
    thumb.boundingBox(),
  ]);
  expect(trackBox!.x - (cardBox!.x + cardBox!.width)).toBeGreaterThanOrEqual(6);
  await details.locator('.modal-scroll-content').evaluate((el) => {
    el.scrollTop = el.scrollHeight;
  });
  await expect
    .poll(async () => (await thumb.boundingBox())!.y)
    .toBeGreaterThan(thumbBefore!.y + 10);
  await details.getByLabel('Game title').fill('Mobile Landscape Title');
  await details.getByRole('button', { name: 'Save details', exact: true }).tap();
  await expect(details).toHaveCount(0);
});

test('mobile portrait Your images modal keeps footer visible and displays a spaced persistent custom scrollbar', async ({
  page,
}) => {
  await installWebDisplay(page);
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto('/');
  await page.getByTestId('file-input').setInputFiles(tenImages);

  await page.getByRole('button', { name: 'Manage Images', exact: true }).tap();
  const dialog = manageImages(page);
  await expect(dialog).toBeVisible();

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
    .toBeGreaterThan(thumbBefore!.y + 20);

  // Removing images works cleanly without the scrollbar intercepting taps, and hides the scrollbar once no longer overflowing.
  await list.evaluate((el) => {
    el.scrollTop = 0;
  });
  for (let i = 0; i < 8; i++) {
    await dialog
      .getByRole('button', { name: /^Remove image / })
      .first()
      .tap();
  }
  await expect(dialog.locator('.upload-list-item')).toHaveCount(2);
  await expect(track).toHaveCount(0);
});
