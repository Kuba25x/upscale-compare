import { expect, test, type Page } from '@playwright/test';
import { imageFile } from './fixtures';

async function loadImages(
  page: Page,
  specs: Array<{ name: string; width?: number; height?: number; variant?: number }>,
) {
  await page.goto('/');
  await page
    .getByTestId('file-input')
    .setInputFiles(
      specs.map((spec, index) =>
        imageFile(spec.name, spec.variant ?? index % 2, spec.width ?? 640, spec.height ?? 480),
      ),
    );
  await expect(page.getByTestId('stage')).toBeVisible();
}

async function selectPanes(page: Page, count: number) {
  const trigger = page.getByRole('button', { name: 'Side-by-side panes' });
  await trigger.click();
  const menu = page.getByRole('menu', { name: 'Side-by-side pane count' });
  await expect(menu).toBeVisible();
  await menu.getByRole('menuitemradio', { name: `${count} panes`, exact: true }).click();
}

test('PANES control visibility, snug dropdown width, and centered header without collisions', async ({
  page,
}) => {
  // With 2 images: PANES control must stay hidden even in Side-by-Side.
  await loadImages(page, [{ name: 'Alpha.png' }, { name: 'Beta.png' }]);
  await page.getByRole('button', { name: 'Side-by-Side' }).click();
  await expect(page.getByTestId('panes-control')).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Swap images' })).toBeVisible();

  // Add 2 more images (total 4): PANES appears in Side-by-Side and hides in Split Screen.
  await loadImages(page, [
    { name: 'Shot 1.png' },
    { name: 'Shot 2.png' },
    { name: 'Shot 3.png' },
    { name: 'Shot 4.png' },
  ]);
  await expect(page.getByTestId('panes-control')).toHaveCount(0);
  await page.getByRole('button', { name: 'Side-by-Side' }).click();
  const panesControl = page.getByTestId('panes-control');
  await expect(panesControl).toBeVisible();

  // Default remains 2 panes with A top-left, B top-right, and Swap button intact.
  await expect(page.getByRole('button', { name: 'Side-by-side panes' })).toContainText('2 panes');
  await expect(page.getByRole('button', { name: 'Fewer panes' })).toBeDisabled();
  await expect(page.getByRole('button', { name: 'More panes' })).toBeEnabled();
  await expect(page.locator('.badge-a')).toBeVisible();
  await expect(page.locator('.badge-b')).toBeVisible();
  await expect(page.getByRole('button', { name: 'Swap images' })).toBeVisible();

  // Snug PANES dropdown matches trigger width closely and fits options without wrapping.
  const trigger = page.getByRole('button', { name: 'Side-by-side panes' });
  const triggerBox = (await trigger.boundingBox())!;
  await trigger.click();
  const menu = page.getByRole('menu', { name: 'Side-by-side pane count' });
  await expect(menu).toBeVisible();
  const menuBox = (await menu.boundingBox())!;
  expect(Math.abs(menuBox.width - triggerBox.width)).toBeLessThanOrEqual(24);
  await menu.getByRole('menuitemradio', { name: '4 panes', exact: true }).click();
  await expect(trigger).toContainText('4 panes');
  await expect(page.getByRole('button', { name: 'More panes' })).toBeDisabled();

  // Brand group stays centered and does not collide with mode/panes or Manage Images across desktop widths.
  for (const width of [1440, 1280, 1140]) {
    await page.setViewportSize({ width, height: 900 });
    const brand = (await page.locator('.app-header h1').boundingBox())!;
    const modeControls = (await page.locator('.mode-controls').boundingBox())!;
    const actions = (await page.locator('.header-actions').boundingBox())!;
    const brandCenter = brand.x + brand.width / 2;
    expect(Math.abs(brandCenter - width / 2)).toBeLessThanOrEqual(4);
    expect(modeControls.x + modeControls.width).toBeLessThan(brand.x);
    expect(brand.x + brand.width).toBeLessThan(actions.x);
  }

  // Switching to Split Screen hides PANES and compares A/B; returning restores 4 panes.
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.getByRole('button', { name: 'Split Screen' }).click();
  await expect(panesControl).toHaveCount(0);
  await expect(page.locator('.divider')).toBeVisible();
  await page.getByRole('button', { name: 'Side-by-Side' }).click();
  await expect(panesControl).toBeVisible();
  await expect(trigger).toContainText('4 panes');
  await expect(page.locator('.side-layer')).toHaveCount(4);
});

test('single-row 10-pane layout, clipped A–J badges, narrow bottom bar controls, wheel isolation, and inline rename', async ({
  page,
}) => {
  const tenImages = Array.from({ length: 10 }, (_, i) => ({
    name: `UltraLongComparisonScreenshotNameNumber${i + 1}_4K_DLSS_Balanced.png`,
  }));
  await loadImages(page, tenImages);
  await page.getByRole('button', { name: 'Side-by-Side' }).click();
  await selectPanes(page, 10);

  // Single horizontal row of 10 equal-width panes (no 2D grid wrapping).
  const layers = page.locator('.side-layer');
  await expect(layers).toHaveCount(10);
  const stageBox = (await page.getByTestId('stage').boundingBox())!;
  const badges = page.locator('.multi-pane-badge');
  await expect(badges).toHaveCount(10);

  const letters = ['A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'I', 'J'];
  const expectedPaneWidth = (stageBox.width - 9) / 10;
  for (let i = 0; i < 10; i++) {
    const badge = page.locator(`[data-pane-badge="${letters[i]}"]`);
    await expect(badge).toBeVisible();
    await expect(badge.locator('b')).toHaveText(letters[i]);
    const box = (await badge.boundingBox())!;
    const paneLeft = stageBox.x + i * (expectedPaneWidth + 1);
    const paneRight = paneLeft + expectedPaneWidth;
    expect(box.x).toBeGreaterThanOrEqual(paneLeft - 1);
    expect(box.x + box.width).toBeLessThanOrEqual(paneRight + 1);
    // All badges sit on the same top row.
    expect(Math.abs(box.y - (stageBox.y + 14))).toBeLessThanOrEqual(2);
  }

  // Bottom bar has 10 equal columns, no Swap button, and every slot keeps badge + dropdown trigger + pencil clickable.
  await expect(page.getByRole('button', { name: 'Swap images' })).toHaveCount(0);
  const slots = page.locator('.multi-pane-bar .multi-pane-slot');
  await expect(slots).toHaveCount(10);
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(1440);

  for (let i = 0; i < 10; i++) {
    const slot = slots.nth(i);
    const slotBox = (await slot.boundingBox())!;
    const badgeBox = (await slot.locator('.slot-letter').boundingBox())!;
    const triggerBox = (await slot
      .getByRole('button', { name: `Select image ${letters[i]}` })
      .boundingBox())!;
    const pencilBox = (await slot
      .getByRole('button', { name: `Edit label for image ${letters[i]}` })
      .boundingBox())!;
    expect(badgeBox.width).toBeGreaterThan(0);
    expect(triggerBox.width).toBeGreaterThan(0);
    expect(pencilBox.width).toBeGreaterThan(0);
    expect(badgeBox.x).toBeGreaterThanOrEqual(slotBox.x - 1);
    expect(pencilBox.x + pencilBox.width).toBeLessThanOrEqual(slotBox.x + slotBox.width + 1);
  }

  // Slot J dropdown shows all 10 images without scrollbar on a tall desktop viewport, stays in bounds, and isolates wheel zoom.
  const zoomBefore = await page.getByTestId('stage').getAttribute('data-zoom');
  await page.getByRole('button', { name: 'Select image J' }).click();
  const menuJ = page.getByRole('menu', { name: 'Image J screenshots' });
  await expect(menuJ).toBeVisible();
  await expect(menuJ.getByTestId('choice-menu-scrollbar')).toHaveCount(0);
  const menuJOverflow = await menuJ
    .locator('.choice-menu-list')
    .evaluate((el) => el.scrollHeight > el.clientHeight);
  expect(menuJOverflow).toBe(false);
  const menuBox = (await menuJ.boundingBox())!;
  expect(menuBox.x).toBeGreaterThanOrEqual(0);
  expect(menuBox.x + menuBox.width).toBeLessThanOrEqual(1440);
  await page.mouse.move(menuBox.x + menuBox.width / 2, menuBox.y + menuBox.height / 2);
  await page.mouse.wheel(0, -180);
  await expect(page.getByTestId('stage')).toHaveAttribute('data-zoom', zoomBefore!);
  await page.keyboard.press('Escape');

  // Inline rename in narrow Slot J stays width-stable and commits cleanly.
  const slotJBox = (await slots.nth(9).boundingBox())!;
  await page.getByRole('button', { name: 'Edit label for image J' }).click();
  const editorJ = page.getByRole('textbox', { name: 'Label for image J' });
  await expect(editorJ).toBeFocused();
  const initialEditorBox = (await editorJ.boundingBox())!;
  expect(initialEditorBox.x + initialEditorBox.width).toBeLessThanOrEqual(
    slotJBox.x + slotJBox.width + 1,
  );
  await editorJ.fill('Renamed J');
  const afterFillBox = (await editorJ.boundingBox())!;
  expect(afterFillBox.width).toBeCloseTo(initialEditorBox.width, 0);
  await editorJ.press('Enter');
  await expect(page.locator('[data-pane-badge="J"]')).toContainText('Renamed J');
});

test('automatic slot-swap duplicate prevention, clamping on deletion, reset on clear, and session persistence', async ({
  page,
}) => {
  await loadImages(page, [
    { name: 'One.png' },
    { name: 'Two.png' },
    { name: 'Three.png' },
    { name: 'Four.png' },
    { name: 'Five.png' },
  ]);
  await page.getByRole('button', { name: 'Side-by-Side' }).click();
  await page.getByRole('button', { name: 'More panes' }).click();
  await page.getByRole('button', { name: 'More panes' }).click();
  await expect(page.getByRole('button', { name: 'Side-by-side panes' })).toContainText('4 panes');
  await expect(page.locator('[data-pane-badge="A"]')).toContainText('One');
  await expect(page.locator('[data-pane-badge="B"]')).toContainText('Two');
  await expect(page.locator('[data-pane-badge="C"]')).toContainText('Three');
  await expect(page.locator('[data-pane-badge="D"]')).toContainText('Four');

  // Selecting "Three" (in Slot C) inside Slot A swaps A <-> C so no duplicate active panes exist.
  await page.getByRole('button', { name: 'Select image A' }).click();
  await page
    .getByRole('menu', { name: 'Image A screenshots' })
    .getByRole('menuitemradio', { name: 'Three', exact: true })
    .click();
  await expect(page.locator('[data-pane-badge="A"]')).toContainText('Three');
  await expect(page.locator('[data-pane-badge="C"]')).toContainText('One');

  // Persist across reload.
  await page.waitForTimeout(350);
  await page.reload();
  await expect(page.getByTestId('stage')).toBeVisible();
  await expect(page.getByRole('button', { name: 'Side-by-side panes' })).toContainText('4 panes');
  await expect(page.locator('[data-pane-badge="A"]')).toContainText('Three');
  await expect(page.locator('[data-pane-badge="C"]')).toContainText('One');

  // Delete 2 images in Manage Images -> clamps cleanly to 3 panes.
  await page.getByRole('button', { name: 'Manage Images' }).click();
  await page.getByRole('button', { name: 'Remove image Five.png' }).click();
  await page.getByRole('button', { name: 'Remove image Four.png' }).click();
  await page.getByRole('button', { name: 'Close dialog' }).click();
  await expect(page.getByRole('button', { name: 'Side-by-side panes' })).toContainText('3 panes');
  await expect(page.locator('.side-layer')).toHaveCount(3);

  // Clear comparison resets cleanly back to landing screen and pane count 2 on next session.
  await page.getByRole('button', { name: 'Manage Images' }).click();
  await page.getByRole('button', { name: 'Clear comparison' }).click();
  await page.getByRole('button', { name: 'Close dialog' }).click();
  await expect(page.getByRole('button', { name: 'Upload Images' })).toBeVisible();
  await loadImages(page, [{ name: 'New1.png' }, { name: 'New2.png' }, { name: 'New3.png' }]);
  await page.getByRole('button', { name: 'Side-by-Side' }).click();
  await expect(page.getByRole('button', { name: 'Side-by-side panes' })).toContainText('2 panes');
});

test('synchronized pan/zoom, Match Width Slot A baseline, and clean mobile breakpoint fallback', async ({
  page,
}) => {
  await loadImages(page, [
    { name: 'Ref_1080p.png', width: 640, height: 360 },
    { name: 'Half_540p.png', width: 320, height: 180 },
    { name: 'Double_2160p.png', width: 1280, height: 720 },
  ]);
  // Accept Match Width in the Image size mismatch dialog.
  await expect(page.getByRole('heading', { name: 'Image size mismatch' })).toBeVisible();
  await page.getByRole('radio', { name: 'Match Width' }).check();
  await page.getByRole('button', { name: 'Apply' }).click();

  await page.getByRole('button', { name: 'Side-by-Side' }).click();
  await selectPanes(page, 3);
  await expect(page.locator('.side-layer')).toHaveCount(3);

  // In Match Width at 100%, all 3 images render at the exact same displayed width (matching Slot A).
  await page.getByRole('button', { name: '100%' }).click();
  const widthA = await page
    .getByTestId('image-A')
    .evaluate((el) => parseFloat(getComputedStyle(el).width));
  const widthB = await page
    .getByTestId('image-B')
    .evaluate((el) => parseFloat(getComputedStyle(el).width));
  const widthC = await page
    .getByTestId('image-C')
    .evaluate((el) => parseFloat(getComputedStyle(el).width));
  expect(widthB).toBeCloseTo(widthA, 1);
  expect(widthC).toBeCloseTo(widthA, 1);

  // Wheel zoom inside pane C updates zoom across all 3 panes synchronously.
  const stageBox = (await page.getByTestId('stage').boundingBox())!;
  const paneCX = stageBox.x + stageBox.width * 0.83;
  const paneCY = stageBox.y + stageBox.height / 2;
  await page.mouse.move(paneCX, paneCY);
  await page.mouse.wheel(0, -200);
  const zoomedWidthA = await page
    .getByTestId('image-A')
    .evaluate((el) => parseFloat(getComputedStyle(el).width));
  const zoomedWidthC = await page
    .getByTestId('image-C')
    .evaluate((el) => parseFloat(getComputedStyle(el).width));
  expect(zoomedWidthA).toBeGreaterThan(widthA);
  expect(zoomedWidthC).toBeCloseTo(zoomedWidthA, 1);

  // Resizing desktop window into mobile breakpoint (<= 620px) falls back cleanly to 2-pane A/B without corrupting state.
  await page.setViewportSize({ width: 500, height: 800 });
  await expect(page.getByTestId('panes-control')).toHaveCount(0);
  await expect(page.locator('.side-layer')).toHaveCount(2);
  await expect(page.getByRole('button', { name: 'Swap images' })).toBeVisible();

  // Resizing back to desktop restores 3-pane Side-by-Side cleanly.
  await page.setViewportSize({ width: 1440, height: 900 });
  await expect(page.getByTestId('panes-control')).toBeVisible();
  await expect(page.locator('.side-layer')).toHaveCount(3);
});
