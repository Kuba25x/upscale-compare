import { expect, test, type Page } from '@playwright/test';
import { imageFile } from './fixtures';
import { installWebDisplay } from '../shared/web-display';

async function selectPanes(page: Page, count: number) {
  const trigger = page.getByRole('button', { name: 'Side-by-side panes', exact: true });
  await trigger.click();
  const menu = page.getByRole('menu', { name: 'Side-by-side pane count', exact: true });
  await expect(menu).toBeVisible();
  await menu.getByRole('menuitemradio', { name: `${count} panes`, exact: true }).click();
}

test('mobile portrait stays strictly 2-pane while mobile landscape supports 2–10 pane Side-by-Side and clean rotation fallback', async ({
  page,
}) => {
  await installWebDisplay(page);
  await page.goto('/');
  const tenImages = Array.from({ length: 10 }, (_, i) => imageFile(`Shot ${i + 1}.png`, i % 2));
  await page.getByTestId('file-input').setInputFiles(tenImages);
  await expect(page.getByTestId('stage')).toBeVisible();

  // Mobile portrait: strictly 2-pane, no PANES control, no Download for Windows, Swap stays visible.
  await page.getByRole('button', { name: 'Side-by-Side', exact: true }).click();
  await expect(page.getByTestId('panes-control')).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Download for Windows' })).toHaveCount(0);
  await expect(page.locator('.side-layer')).toHaveCount(2);
  await expect(page.locator('.multi-pane-bar')).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Swap images' })).toBeVisible();

  // Rotate to mobile landscape: compact PANES control appears between brand and mode toggle.
  await page.setViewportSize({ width: 844, height: 390 });
  await expect(page.locator('.app')).toHaveClass(/comparison-phone-landscape/);
  await expect(page.getByRole('button', { name: 'Download for Windows' })).toHaveCount(0);
  await expect(page.locator('.multi-pane-bar')).toHaveCount(0);

  const panesControl = page.getByTestId('panes-control');
  await expect(panesControl).toBeVisible();
  const panesTrigger = page.getByRole('button', { name: 'Side-by-side panes', exact: true });
  await expect(panesTrigger).toContainText('2');

  // Verify header fit without collision or horizontal overflow across landscape widths.
  for (const viewport of [
    { width: 900, height: 412 },
    { width: 844, height: 390 },
    { width: 667, height: 375 },
    { width: 500, height: 240 },
  ]) {
    await page.setViewportSize(viewport);
    await expect(panesControl).toBeVisible();
    const brand = (await page.locator('.app-header h1').boundingBox())!;
    const panesBox = (await panesControl.boundingBox())!;
    const modeGroup = (await page.getByRole('group', { name: 'Comparison mode' }).boundingBox())!;
    const actions = (await page.locator('.header-actions').boundingBox())!;
    expect(brand.x + brand.width).toBeLessThanOrEqual(panesBox.x + 1);
    expect(panesBox.x + panesBox.width).toBeLessThanOrEqual(modeGroup.x + 1);
    expect(modeGroup.x + modeGroup.width).toBeLessThanOrEqual(actions.x + 1);
    expect(actions.x + actions.width).toBeLessThanOrEqual(viewport.width + 1);
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(viewport.width);
  }

  // Select 10 panes in landscape: single horizontal row of 10 clipped A–J badges.
  await page.setViewportSize({ width: 844, height: 390 });
  await selectPanes(page, 10);
  await expect(panesTrigger).toHaveClass(/\bactive\b/);
  await expect(page.locator('.side-layer')).toHaveCount(10);
  const badges = page.locator('.multi-pane-badge');
  await expect(badges).toHaveCount(10);
  const firstBadge = (await badges.nth(0).boundingBox())!;
  const lastBadge = (await badges.nth(9).boundingBox())!;
  expect(Math.abs(firstBadge.y - lastBadge.y)).toBeLessThanOrEqual(2);
  expect(lastBadge.x).toBeGreaterThan(firstBadge.x);

  // Images popover lists all 10 active slots (A–J), omits Swap, uses custom scrollbar, and swaps duplicates.
  await page.getByRole('button', { name: 'Image controls', exact: true }).click();
  const imagesPopover = page.getByRole('group', { name: 'Image controls', exact: true });
  await expect(imagesPopover).toBeVisible();
  await expect(imagesPopover.locator('.phone-image-slot')).toHaveCount(10);
  await expect(imagesPopover.getByRole('button', { name: 'Swap images' })).toHaveCount(0);
  await expect(imagesPopover.getByTestId('images-panel-scrollbar')).toBeVisible();

  // Select Shot 1 (currently in Slot A) for Slot C -> automatically swaps Slot C and Slot A.
  const slotCTrigger = imagesPopover.getByRole('button', { name: 'Select image C', exact: true });
  await slotCTrigger.click();
  await page
    .getByRole('menu', { name: 'Image C screenshots', exact: true })
    .getByRole('menuitemradio')
    .nth(0)
    .click();
  await expect(
    imagesPopover.getByRole('button', { name: 'Select image C', exact: true }),
  ).toContainText('Shot 1');
  await expect(
    imagesPopover.getByRole('button', { name: 'Select image A', exact: true }),
  ).toContainText('Shot 3');
  await page.keyboard.press('Escape');

  // Switch to 4 panes, check Comparison details active-slot ordering, then test minimalist mode.
  await selectPanes(page, 4);
  await expect(page.locator('.side-layer')).toHaveCount(4);
  await page.getByRole('button', { name: 'Comparison details', exact: true }).click();
  const details = page.getByRole('dialog', { name: 'Comparison details' });
  await expect(details.locator('.metadata-slot-badge')).toHaveCount(4);
  await expect(details.locator('.metadata-image').nth(0)).toContainText('Shot 3');
  await expect(details.locator('.metadata-image').nth(2)).toContainText('Shot 1');
  await details.getByRole('button', { name: 'Cancel' }).click();

  // Minimalist mode preserves all 4 panes cleanly without header.
  await page.getByRole('button', { name: 'Enter fullscreen', exact: true }).click();
  await expect(page.locator('.app')).toHaveClass(/comparison-minimalist/);
  await expect(page.locator('.side-layer')).toHaveCount(4);
  await page.getByRole('button', { name: 'Exit fullscreen', exact: true }).click();
  await expect(page.locator('.app')).not.toHaveClass(/comparison-minimalist/);
  await expect(page.locator('.side-layer')).toHaveCount(4);

  // Switching to Split Screen hides PANES; returning restores 4 panes.
  await page.getByRole('button', { name: 'Split Screen', exact: true }).click();
  await expect(panesControl).toHaveCount(0);
  await page.getByRole('button', { name: 'Side-by-Side', exact: true }).click();
  await expect(panesControl).toBeVisible();
  await expect(page.locator('.side-layer')).toHaveCount(4);

  // Rotating back to portrait cleanly falls back to 2-pane A/B without losing chosen pane count.
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(page.locator('.app')).toHaveClass(/comparison-phone-portrait/);
  await expect(panesControl).toHaveCount(0);
  await expect(page.locator('.side-layer')).toHaveCount(2);
  await expect(page.getByRole('button', { name: 'Swap images' })).toBeVisible();

  // Rotating back to landscape restores 4 panes cleanly.
  await page.setViewportSize({ width: 844, height: 390 });
  await expect(panesControl).toBeVisible();
  await expect(page.locator('.side-layer')).toHaveCount(4);
});

test('mobile landscape hides PANES control when fewer than 3 images are loaded', async ({
  page,
}) => {
  await installWebDisplay(page);
  await page.setViewportSize({ width: 844, height: 390 });
  await page.goto('/');
  await page
    .getByTestId('file-input')
    .setInputFiles([imageFile('OnlyA.png', 0), imageFile('OnlyB.png', 1)]);
  await expect(page.getByTestId('stage')).toBeVisible();
  await page.getByRole('button', { name: 'Side-by-Side', exact: true }).click();
  await expect(page.getByTestId('panes-control')).toHaveCount(0);
  await expect(page.locator('.side-layer')).toHaveCount(2);
});

test('mobile landscape Images popover keeps consistent height, tight spacing, and full-width controls across repeated reopens and slot dropdown cycles', async ({
  page,
}) => {
  await installWebDisplay(page);
  await page.setViewportSize({ width: 844, height: 390 });
  await page.goto('/');
  const tenImages = Array.from({ length: 10 }, (_, i) => imageFile(`236${i}.png`, i % 2));
  await page.getByTestId('file-input').setInputFiles(tenImages);
  await expect(page.getByTestId('stage')).toBeVisible();

  const imagesToggle = page.getByRole('button', { name: 'Image controls', exact: true });
  const imagesPopover = page.getByRole('group', { name: 'Image controls', exact: true });

  const assertTwoPanePopoverGeometry = async (expectedHeight?: number) => {
    await expect(imagesPopover).toBeVisible();
    const panelBox = (await imagesPopover.boundingBox())!;
    const aBox = (await imagesPopover
      .getByRole('button', { name: 'Select image A', exact: true })
      .boundingBox())!;
    const bBox = (await imagesPopover
      .getByRole('button', { name: 'Select image B', exact: true })
      .boundingBox())!;
    const swapBox = (await imagesPopover
      .getByRole('button', { name: 'Swap images', exact: true })
      .boundingBox())!;

    // Panel must never collapse to a thin sliver or inflate with huge vertical gaps.
    expect(panelBox.width).toBeCloseTo(320, 0);
    expect(panelBox.height).toBeGreaterThanOrEqual(140);
    expect(panelBox.height).toBeLessThanOrEqual(180);
    if (expectedHeight !== undefined) {
      expect(Math.abs(panelBox.height - expectedHeight)).toBeLessThanOrEqual(2);
    }

    // Tight ~4px vertical spacing between A, B, and Swap images (no stretched gaps).
    expect(bBox.y - (aBox.y + aBox.height)).toBeGreaterThanOrEqual(2);
    expect(bBox.y - (aBox.y + aBox.height)).toBeLessThanOrEqual(8);
    expect(swapBox.y - (bBox.y + bBox.height)).toBeGreaterThanOrEqual(2);
    expect(swapBox.y - (bBox.y + bBox.height)).toBeLessThanOrEqual(8);

    // Inner controls must span the full inner width of the 320px popover (320 - 14px padding/border = 306px).
    for (const box of [aBox, bBox, swapBox]) {
      expect(box.width).toBeGreaterThanOrEqual(panelBox.width - 20);
      expect(Math.abs(box.x - (panelBox.x + 7))).toBeLessThanOrEqual(2);
    }
    return panelBox.height;
  };

  // 1. Repeated Images open -> close -> reopen must preserve identical height and full-width buttons.
  await imagesToggle.click();
  const initialHeight = await assertTwoPanePopoverGeometry();

  for (let cycle = 0; cycle < 3; cycle++) {
    await page.keyboard.press('Escape');
    await expect(imagesPopover).toBeHidden();
    await imagesToggle.click();
    await assertTwoPanePopoverGeometry(initialHeight);
  }

  // 2. Repeatedly opening and closing Slot A's dropdown inside Images must never stretch or distort the panel.
  const slotATrigger = imagesPopover.getByRole('button', { name: 'Select image A', exact: true });
  const slotAMenu = page.getByRole('menu', { name: 'Image A screenshots', exact: true });
  for (let cycle = 0; cycle < 3; cycle++) {
    await slotATrigger.click();
    await expect(slotAMenu).toBeVisible();
    // Wait two animation frames so useAnchoredPopover's rAF loop runs while nested menu is open.
    await page.evaluate(
      () => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))),
    );
    await assertTwoPanePopoverGeometry(initialHeight);
    await page.keyboard.press('Escape');
    await expect(slotAMenu).toBeHidden();
    await assertTwoPanePopoverGeometry(initialHeight);
  }
  await page.keyboard.press('Escape');
  await expect(imagesPopover).toBeHidden();

  // 3. Multi-pane (10 panes) Images popover keeps full-width slot cards alongside the custom scrollbar,
  //    and shrinks back cleanly when switching back to 2 panes.
  await page.getByRole('button', { name: 'Side-by-Side', exact: true }).click();
  await selectPanes(page, 10);
  await imagesToggle.click();
  await expect(imagesPopover).toBeVisible();
  await expect(imagesPopover.getByTestId('images-panel-scrollbar')).toBeVisible();
  const multiPanelBox = (await imagesPopover.boundingBox())!;
  const multiSlotABox = (await imagesPopover
    .getByRole('button', { name: 'Select image A', exact: true })
    .boundingBox())!;
  // Full inner width minus custom scrollbar track (~6px) + gap (~6px) + right padding (~3px).
  expect(multiSlotABox.width).toBeGreaterThanOrEqual(multiPanelBox.width - 36);
  await page.keyboard.press('Escape');
  await expect(imagesPopover).toBeHidden();

  await selectPanes(page, 2);
  await imagesToggle.click();
  await expect(imagesPopover.getByTestId('images-panel-scrollbar')).toHaveCount(0);
  await assertTwoPanePopoverGeometry(initialHeight);
});
