import { expect, test } from '@playwright/test';
import { applyAlignment, geometry, solidImage } from '../shared/image-alignment';
import { chooseZoomPreset, phoneZoomTrigger, selectImage } from '../shared/phone-controls';

test('mobile preserves visual size, zoom percentage, and normalized framing across Image A switches and A↔B swaps', async ({
  page,
}) => {
  await page.goto('/');
  await page
    .getByTestId('file-input')
    .setInputFiles([
      solidImage('A_1440p.png', 2560, 1440, [40, 160, 110]),
      solidImage('C_5K.png', 5120, 2880, [50, 90, 220]),
      solidImage('B_1440p.png', 2560, 1440, [200, 120, 40]),
    ]);
  await applyAlignment(page, 'Match Width');
  await selectImage(page, 'B', 2);

  const stage = page.getByTestId('stage');
  await chooseZoomPreset(page, 2);
  await expect(stage).toHaveAttribute('data-zoom', '2');
  await expect(phoneZoomTrigger(page)).toHaveText('200%');

  // Pan off-center by dragging across the stage.
  const box = (await stage.boundingBox())!;
  const startX = box.x + box.width * 0.7;
  const startY = box.y + box.height * 0.5;
  await page.mouse.move(startX, startY);
  await page.mouse.down();
  await page.mouse.move(startX - 80, startY - 45, { steps: 5 });
  await page.mouse.up();

  const before = await geometry(page);
  const centerX = before.stage.x + before.stage.width / 2;
  const centerY = before.stage.y + before.stage.height / 2;
  const normU = (centerX - before.a.x) / before.a.width;
  const normV = (centerY - before.a.y) / before.a.height;

  // Switch Image A from 1440p (0) -> 5K (1).
  await selectImage(page, 'A', 1);
  await expect(stage).toHaveAttribute('data-zoom', '1');
  await expect(phoneZoomTrigger(page)).toContainText('100%');
  await expect(phoneZoomTrigger(page)).toHaveAccessibleDescription(
    '100% Image A: 100%. Image B: 200%.',
  );
  const afterSwitch = await geometry(page);
  expect(Math.abs(afterSwitch.a.width - before.a.width)).toBeLessThan(1.5);
  expect(Math.abs(afterSwitch.a.height - before.a.height)).toBeLessThan(1.5);
  expect(Math.abs((centerX - afterSwitch.a.x) / afterSwitch.a.width - normU)).toBeLessThan(1e-3);
  expect(Math.abs((centerY - afterSwitch.a.y) / afterSwitch.a.height - normV)).toBeLessThan(1e-3);

  // Swap A (5K) <-> B (1440p) in Split Screen: zoom recalculates 100% -> 200%.
  await page.getByRole('button', { name: 'Swap images' }).tap();
  await expect(stage).toHaveAttribute('data-zoom', '2');
  await expect(phoneZoomTrigger(page)).toContainText('200%');
  await expect(phoneZoomTrigger(page)).toHaveAccessibleDescription(
    '200% Image A: 200%. Image B: 100%.',
  );
  const afterSwapSplit = await geometry(page);
  expect(Math.abs(afterSwapSplit.a.width - afterSwitch.b.width)).toBeLessThan(1.5);
  expect(Math.abs((centerX - afterSwapSplit.a.x) / afterSwapSplit.a.width - normU)).toBeLessThan(
    1e-3,
  );
  expect(Math.abs((centerY - afterSwapSplit.a.y) / afterSwapSplit.a.height - normV)).toBeLessThan(
    1e-3,
  );

  // Switch to Side-by-Side and swap A (1440p) <-> B (5K): zoom recalculates 200% -> 100%.
  await page.getByRole('button', { name: 'Side-by-Side', exact: true }).click();
  const beforeSideSwap = await geometry(page);
  const sidePanelWidth = (beforeSideSwap.stage.width - 1) / 2;
  const sideCenterX = beforeSideSwap.stage.x + sidePanelWidth / 2;
  const sideCenterY = beforeSideSwap.stage.y + beforeSideSwap.stage.height / 2;
  const sideNormU = (sideCenterX - beforeSideSwap.a.x) / beforeSideSwap.a.width;
  const sideNormV = (sideCenterY - beforeSideSwap.a.y) / beforeSideSwap.a.height;

  await page.getByRole('button', { name: 'Swap images' }).tap();
  await expect(stage).toHaveAttribute('data-zoom', '1');
  await expect(phoneZoomTrigger(page)).toContainText('100%');
  await expect(phoneZoomTrigger(page)).toHaveAccessibleDescription(
    '100% Image A: 100%. Image B: 200%.',
  );
  const afterSideSwap = await geometry(page);
  expect(Math.abs(afterSideSwap.a.width - beforeSideSwap.b.width)).toBeLessThan(1.5);
  expect(
    Math.abs((sideCenterX - afterSideSwap.a.x) / afterSideSwap.a.width - sideNormU),
  ).toBeLessThan(1e-3);
  expect(
    Math.abs((sideCenterY - afterSideSwap.a.y) / afterSideSwap.a.height - sideNormV),
  ).toBeLessThan(1e-3);
});
