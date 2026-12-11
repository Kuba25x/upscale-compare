import { expect, test } from '@playwright/test';
import { PNG } from 'pngjs';
import { imageFile } from './fixtures';
import {
  applyAlignment,
  changeAlignment,
  expectAligned,
  geometry,
  mismatch,
  pixelAt,
  solidImage,
  storedComparison,
} from '../shared/image-alignment';
import { expectSplitPosition } from '../shared/layout-alignment';
import { selectImage } from '../shared/phone-controls';

test('applies proportional geometry, physical pixel zoom and actual clipping in both modes', async ({
  page,
}) => {
  const green = [30, 220, 110];
  const blue = [45, 80, 250];
  await page.goto('/');
  await page
    .getByTestId('file-input')
    .setInputFiles([solidImage('A.png', 320, 240, green), solidImage('B.png', 160, 240, blue)]);
  const dialog = mismatch(page);
  await expect(dialog).toContainText('Image A 320 × 240');
  await expect(dialog).toContainText('Image B 160 × 240');
  await expect(dialog).toContainText('You can change this anytime in Manage Images.');
  await expect(dialog.getByRole('radio', { name: 'Original Size' })).toBeChecked();
  await applyAlignment(page, 'Match Width');
  await expectAligned(page, 2);
  const slider = page.getByRole('slider');
  const stage = page.getByTestId('stage');
  const { a, stage: area } = await geometry(page);
  const y = a.y - area.y + a.height / 2;
  const x = area.width / 2;
  const screenshot = async () => PNG.sync.read(await stage.screenshot({ scale: 'css' }));
  let frame = await screenshot();
  expect(pixelAt(frame, x - 40, y)).toEqual(green);
  expect(pixelAt(frame, x + 40, y)).toEqual(blue);
  await slider.press('Home');
  await expectSplitPosition(page, 0);
  expect(pixelAt(await screenshot(), x - 40, y)).toEqual(blue);
  await slider.press('End');
  await expectSplitPosition(page, 100);
  expect(pixelAt(await screenshot(), x + 40, y)).toEqual(green);
  await slider.press('Home');
  for (let step = 0; step < 5; step++) await slider.press('Shift+ArrowRight');
  await changeAlignment(page, 'Match Height');
  await expectSplitPosition(page, 50);
  await expectAligned(page, 1);
  const newBounds = await geometry(page);
  frame = await screenshot();
  expect(pixelAt(frame, x + 40, newBounds.a.y - area.y + newBounds.a.height / 2)).toEqual([
    23, 25, 30,
  ]);

  await changeAlignment(page, 'Match Width');
  await page.getByRole('button', { name: 'Side-by-Side', exact: true }).click();
  await expectAligned(page, 2, true);
  for (const zoom of [1, 2, 4]) {
    await page.getByRole('button', { name: `${zoom * 100}%`, exact: true }).click();
    await expectAligned(page, 2, true, zoom);
  }
  await page.getByRole('button', { name: '100%', exact: true }).click();
  await expect(page.getByLabel('Current zoom')).toHaveText('100% · A');
  await expect(page.getByLabel('Current zoom')).toHaveAccessibleDescription(
    'Image A: 100%. Image B: 200%.',
  );
  const before = await geometry(page);
  await stage.focus();
  await page.keyboard.press('ArrowRight');
  const panned = await geometry(page);
  expect(panned.a.x - before.a.x).toBeCloseTo(-50, 0);
  expect(panned.b.x - before.b.x).toBeCloseTo(-50, 0);
  await changeAlignment(page, 'Original Size');
  await expectAligned(page, 1, true, 1);
  await expect(page.getByLabel('Current zoom')).toHaveText('100% · 1:1');
  expect((await geometry(page)).a).toEqual(panned.a);
});

test('prompts at most once per session, applies alignment across pairs, and resets on a new session', async ({
  page,
}) => {
  const files = [
    imageFile('A.png'),
    imageFile('B.png', 1, 320, 240),
    imageFile('C.png'),
    imageFile('D.png', 1, 200, 300),
  ];
  await page.goto('/');
  await page.getByTestId('file-input').setInputFiles(files);
  await mismatch(page).getByRole('radio', { name: 'Match Height' }).check();
  await page.keyboard.press('Escape');
  await expectAligned(page, 1);
  await page.getByRole('button', { name: 'Swap images' }).click();
  await expect(mismatch(page)).toHaveCount(0);
  await expectAligned(page, 1);
  await changeAlignment(page, 'Match Width');
  await expectAligned(page, 0.5);
  await changeAlignment(page, 'Match Height');
  await expectAligned(page, 0.5);
  await page.getByRole('button', { name: 'Swap images' }).click();
  await expectAligned(page, 2);
  await selectImage(page, 'B', 2);
  await expect(mismatch(page)).toHaveCount(0);
  await expectAligned(page, 1);
  // Switching to another mismatched pair applies the session's alignment without re-prompting.
  await selectImage(page, 'B', 3);
  await expect(mismatch(page)).toHaveCount(0);
  await expectAligned(page, 1.6);
  await selectImage(page, 'B', 1);
  await expect(mismatch(page)).toHaveCount(0);
  await expectAligned(page, 2);
  await expect
    .poll(async () => (await storedComparison(page)).session?.config.selected)
    .toEqual([0, 1]);
  await page.reload();
  await expectAligned(page, 2);
  await expect(mismatch(page)).toHaveCount(0);
  await selectImage(page, 'B', 3);
  await expectAligned(page, 1.6);
  await expect(mismatch(page)).toHaveCount(0);

  // Removing images (while keeping the session active) and switching pairs does not re-prompt.
  await page.getByRole('button', { name: 'Manage Images', exact: true }).click();
  const manage = page.getByRole('dialog', { name: 'Your images' });
  await manage.getByRole('button', { name: 'Remove image B.png' }).click();
  const addChooser = page.waitForEvent('filechooser');
  await manage.getByRole('button', { name: 'Add images' }).click();
  await (await addChooser).setFiles([imageFile('E.png', 1, 160, 120)]);
  await manage.getByRole('button', { name: 'Close dialog' }).click();
  await expectAligned(page, 1.6);
  await expect(mismatch(page)).toHaveCount(0);
  await selectImage(page, 'B', 3);
  await expect(mismatch(page)).toHaveCount(0);
  await expectAligned(page, 4);

  // Replacing all images starts a brand-new session and prompts once again on mismatch.
  await page.getByRole('button', { name: 'Manage Images', exact: true }).click();
  const replaceChooser = page.waitForEvent('filechooser');
  await manage.getByRole('button', { name: 'Replace all images' }).click();
  await (
    await replaceChooser
  ).setFiles([imageFile('NewA.png'), imageFile('NewB.png', 1, 320, 240)]);
  await manage.getByRole('button', { name: 'Close dialog' }).click();
  await applyAlignment(page, 'Match Width');
  await expectAligned(page, 2);
});

test('renders visible pixels of very large layers and restores their positions', async ({
  page,
}) => {
  const colors = [
    [224, 40, 50],
    [25, 65, 220],
  ];
  const source = new PNG({ width: 1, height: 16_384 });
  for (let y = 0; y < source.height; y++)
    source.data.set([...colors[Number(y >= 8192)], 255], y * 4);
  await page.goto('/');
  await page
    .getByTestId('file-input')
    .setInputFiles([
      solidImage('Wide.png', 16_384, 1, [20, 180, 40]),
      { name: 'Tall.png', mimeType: 'image/png', buffer: PNG.sync.write(source) },
    ]);
  await applyAlignment(page, 'Match Width');
  await page.getByRole('button', { name: '100%', exact: true }).click();
  const stage = page.getByTestId('stage');
  await expect(page.getByTestId('viewport-image-B')).toBeVisible();
  const assertPixels = async () => {
    const screen = PNG.sync.read(await stage.screenshot({ scale: 'css' }));
    expect(pixelAt(screen, screen.width * 0.75, screen.height / 2 - 20)).toEqual(colors[0]);
    expect(pixelAt(screen, screen.width * 0.75, screen.height / 2 + 20)).toEqual(colors[1]);
  };
  await assertPixels();
  await expect.poll(async () => (await storedComparison(page)).session?.config.view.zoom).toBe(1);
  await page.reload();
  await expect(page.getByTestId('viewport-image-B')).toBeVisible();
  await assertPixels();
});

test('handles denied persistent storage and quota errors, and clears originals atomically', async ({
  page,
  context,
}) => {
  const network: string[] = [];
  page.on('request', (request) => {
    if (request.method() !== 'GET') network.push(request.url());
  });
  await page.addInitScript(() => {
    const calls: string[] = [];
    Object.defineProperty(window, 'storageCalls', { value: calls });
    navigator.storage.persisted = async () => {
      calls.push('persisted');
      return false;
    };
    navigator.storage.persist = async () => {
      calls.push('persist');
      return false;
    };
    const put = IDBObjectStore.prototype.put;
    IDBObjectStore.prototype.put = function (value, key) {
      if (this.name === 'originals' && sessionStorage.getItem('mock-quota'))
        throw new DOMException('Test quota exceeded', 'QuotaExceededError');
      return put.call(this, value, key);
    };
  });
  await page.goto('/');
  await page.getByTestId('file-input').setInputFiles([imageFile('A.png'), imageFile('B.png', 1)]);
  await expect(page.getByTestId('stage')).toBeVisible();
  expect(await page.evaluate(() => Reflect.get(window, 'storageCalls'))).toEqual([
    'persisted',
    'persist',
  ]);
  const previous = await storedComparison(page);
  expect(previous.originals).toBe(2);
  const stale = await context.newPage();
  await stale.goto(page.url());
  await expect(stale.getByTestId('stage')).toBeVisible();

  await page.evaluate(() => sessionStorage.setItem('mock-quota', 'true'));
  await page.getByRole('button', { name: 'Manage Images', exact: true }).click();
  const manage = page.getByRole('dialog', { name: 'Your images' });
  const chooser = page.waitForEvent('filechooser');
  await manage.getByRole('button', { name: 'Replace all images' }).click();
  await (await chooser).setFiles([imageFile('C.png'), imageFile('D.png', 1)]);
  await expect(manage.getByRole('alert')).toContainText('Browser storage is full');
  await expect(page.getByTestId('image-A')).toHaveAttribute('alt', 'C');
  expect(await storedComparison(page)).toEqual(previous);

  await manage.getByRole('button', { name: 'Clear comparison' }).click();
  await expect(manage).toContainText('No images in this comparison.');
  expect(await storedComparison(page)).toEqual({ session: undefined, originals: 0 });
  await changeAlignment(stale, 'Match Width');
  await expect(stale.getByRole('alert')).toContainText('another tab');
  await stale.getByRole('button', { name: '100%', exact: true }).click();
  await expect(stale.getByTestId('stage')).toHaveAttribute('data-zoom', '1');
  expect(await storedComparison(stale)).toEqual({ session: undefined, originals: 0 });
  await page.reload();
  await expect(page.getByRole('button', { name: 'Upload Images', exact: true })).toBeEnabled();
  await expect(page.getByTestId('stage')).toHaveCount(0);
  expect(network).toEqual([]);
});

test('preserves visual size, recalculated zoom, and normalized framing when switching Image A (1440p -> 5K) in Split and Side-by-Side', async ({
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

  for (const mode of ['Split Screen', 'Side-by-Side'] as const) {
    const side = mode === 'Side-by-Side';
    await page.getByRole('button', { name: mode, exact: true }).click();
    await page.getByRole('button', { name: '200%', exact: true }).click();
    await expect(page.getByTestId('stage')).toHaveAttribute('data-zoom', '2');
    await expect(page.getByLabel('Current zoom')).toHaveText('200%');

    const stage = page.getByTestId('stage');
    await stage.focus();
    for (let i = 0; i < 3; i++) await page.keyboard.press('ArrowRight');
    for (let i = 0; i < 2; i++) await page.keyboard.press('ArrowDown');

    const before = await geometry(page);
    const panelWidth = side ? (before.stage.width - 1) / 2 : before.stage.width;
    const panelCenterX = before.stage.x + panelWidth / 2;
    const panelCenterY = before.stage.y + before.stage.height / 2;
    const normU = (panelCenterX - before.a.x) / before.a.width;
    const normV = (panelCenterY - before.a.y) / before.a.height;

    // Switch Image A from 1440p (0) to 5K (1).
    await selectImage(page, 'A', 1);
    await expect(page.getByTestId('stage')).toHaveAttribute('data-zoom', '1');
    await expect(page.getByLabel('Current zoom')).toHaveText('100% · A');

    const after = await geometry(page);
    expect(Math.abs(after.a.width - before.a.width)).toBeLessThan(1.5);
    expect(Math.abs(after.a.height - before.a.height)).toBeLessThan(1.5);
    expect(Math.abs(after.b.width - before.b.width)).toBeLessThan(1.5);
    expect(Math.abs(after.b.x - before.b.x)).toBeLessThan(1.5);
    expect(Math.abs((panelCenterX - after.a.x) / after.a.width - normU)).toBeLessThan(1e-3);
    expect(Math.abs((panelCenterY - after.a.y) / after.a.height - normV)).toBeLessThan(1e-3);

    // Switch Image A back from 5K (1) to 1440p (0).
    await selectImage(page, 'A', 0);
    await expect(page.getByTestId('stage')).toHaveAttribute('data-zoom', '2');
    await expect(page.getByLabel('Current zoom')).toHaveText('200%');
    const restored = await geometry(page);
    expect(Math.abs(restored.a.width - before.a.width)).toBeLessThan(1.5);
    expect(Math.abs((panelCenterX - restored.a.x) / restored.a.width - normU)).toBeLessThan(1e-3);
    expect(Math.abs((panelCenterY - restored.a.y) / restored.a.height - normV)).toBeLessThan(1e-3);
  }
});

test('preserves visual size, recalculated zoom, and framing on Swap A↔B (1080p <-> 4K) across Match Width, Match Height, and Original Size', async ({
  page,
}) => {
  await page.goto('/');
  await page
    .getByTestId('file-input')
    .setInputFiles([
      solidImage('FHD_1080p.png', 1920, 1080, [40, 180, 90]),
      solidImage('UHD_4K.png', 3840, 2160, [60, 100, 230]),
    ]);
  await applyAlignment(page, 'Match Width');

  const swapButton = page.getByRole('button', { name: 'Swap images' });
  const stage = page.getByTestId('stage');

  for (const mode of ['Split Screen', 'Side-by-Side'] as const) {
    const side = mode === 'Side-by-Side';
    await page.getByRole('button', { name: mode, exact: true }).click();

    for (const alignment of ['Match Width', 'Match Height'] as const) {
      await changeAlignment(page, alignment);
      await page.getByRole('button', { name: '100%', exact: true }).click();
      await expect(stage).toHaveAttribute('data-zoom', '1');
      await expect(page.getByLabel('Current zoom')).toHaveText('100% · A');

      await stage.focus();
      await page.keyboard.press('ArrowRight');
      await page.keyboard.press('ArrowDown');

      const before = await geometry(page);
      const panelWidth = side ? (before.stage.width - 1) / 2 : before.stage.width;
      const panelCenterX = before.stage.x + panelWidth / 2;
      const panelCenterY = before.stage.y + before.stage.height / 2;
      const normU = (panelCenterX - before.a.x) / before.a.width;
      const normV = (panelCenterY - before.a.y) / before.a.height;

      await swapButton.click();
      await expect(stage).toHaveAttribute('data-zoom', '0.5');
      await expect(page.getByLabel('Current zoom')).toHaveText('50% · A');

      const after = await geometry(page);
      // Both images keep the exact same visual size on screen.
      expect(Math.abs(after.a.width - before.b.width)).toBeLessThan(1.5);
      expect(Math.abs(after.a.height - before.b.height)).toBeLessThan(1.5);
      expect(Math.abs(after.b.width - before.a.width)).toBeLessThan(1.5);
      expect(Math.abs(after.b.height - before.a.height)).toBeLessThan(1.5);
      expect(Math.abs((panelCenterX - after.a.x) / after.a.width - normU)).toBeLessThan(1e-3);
      expect(Math.abs((panelCenterY - after.a.y) / after.a.height - normV)).toBeLessThan(1e-3);

      // Swap back restores 100% · A and initial [1080p, 4K] slots.
      await swapButton.click();
      await expect(stage).toHaveAttribute('data-zoom', '1');
      await expect(page.getByLabel('Current zoom')).toHaveText('100% · A');
    }

    // Original Size: Swap keeps zoom (100% · 1:1) and visual sizes/origins unchanged.
    await changeAlignment(page, 'Original Size');
    await page.getByRole('button', { name: '100%', exact: true }).click();
    await expect(stage).toHaveAttribute('data-zoom', '1');
    await expect(page.getByLabel('Current zoom')).toHaveText('100% · 1:1');
    await stage.focus();
    await page.keyboard.press('ArrowRight');

    const origBefore = await geometry(page);
    await swapButton.click();
    await expect(page.getByTestId('image-A')).toHaveAttribute('alt', 'UHD_4K');
    await expect(stage).toHaveAttribute('data-zoom', '1');
    await expect(page.getByLabel('Current zoom')).toHaveText('100% · 1:1');

    const origAfter = await geometry(page);
    expect(Math.abs(origAfter.a.width - origBefore.b.width)).toBeLessThan(1.5);
    expect(Math.abs(origAfter.a.height - origBefore.b.height)).toBeLessThan(1.5);
    expect(Math.abs(origAfter.b.width - origBefore.a.width)).toBeLessThan(1.5);
    expect(Math.abs(origAfter.b.height - origBefore.a.height)).toBeLessThan(1.5);
    expect(Math.abs(origAfter.a.x - origBefore.a.x)).toBeLessThan(1.5);
    expect(Math.abs(origAfter.a.y - origBefore.a.y)).toBeLessThan(1.5);

    // Swap back to [1080p, 4K] for the next mode iteration.
    await swapButton.click();
    await expect(page.getByTestId('image-A')).toHaveAttribute('alt', 'FHD_1080p');
  }
});

test('never stretches the previous image into the new image aspect ratio while switching across different aspect ratios', async ({
  page,
}) => {
  await page.addInitScript(() => {
    const win = window as any;
    const originalDecode = HTMLImageElement.prototype.decode;
    win.pendingDecodes = [];
    win.holdNextDecode = false;
    HTMLImageElement.prototype.decode = function () {
      const nativePromise = originalDecode.call(this);
      if (!win.holdNextDecode || !this.classList.contains('comparison-image-staging')) {
        return nativePromise;
      }
      return new Promise<void>((resolve, reject) => {
        win.pendingDecodes.push(() => {
          nativePromise.then(resolve, reject);
        });
      });
    };
  });

  await page.goto('/');
  await page
    .getByTestId('file-input')
    .setInputFiles([
      solidImage('Wide_16x9.png', 1600, 900, [40, 180, 90]),
      solidImage('Square_4x3.png', 1200, 900, [60, 100, 230]),
      solidImage('Tall_3x4.png', 900, 1200, [220, 130, 40]),
      solidImage('Ultra_21x9.png', 2100, 900, [180, 60, 190]),
    ]);
  await applyAlignment(page, 'Match Width');

  // Install continuous per-frame + mutation monitor checking rendered vs natural aspect ratio.
  await page.evaluate(() => {
    const win = window as any;
    win.distortions = [];
    win.blankFrames = 0;
    const sample = () => {
      const imgs = [...document.querySelectorAll<HTMLImageElement>('.comparison-image')];
      for (const img of imgs) {
        if (img.tagName !== 'IMG') continue;
        if (!img.complete || img.naturalWidth === 0 || img.naturalHeight === 0) {
          win.blankFrames++;
          continue;
        }
        const rect = img.getBoundingClientRect();
        if (rect.width <= 0 || rect.height <= 0) continue;
        const renderedAspect = rect.width / rect.height;
        const naturalAspect = img.naturalWidth / img.naturalHeight;
        const relDiff = Math.abs(renderedAspect - naturalAspect) / naturalAspect;
        if (relDiff > 0.01) {
          win.distortions.push({
            testId: img.dataset.testid,
            alt: img.alt,
            renderedAspect,
            naturalAspect,
            relDiff,
          });
        }
      }
    };
    const observer = new MutationObserver(sample);
    observer.observe(document.querySelector('[data-testid="stage"]')!, {
      subtree: true,
      childList: true,
      attributes: true,
    });
    const tick = () => {
      sample();
      win.monitorRaf = requestAnimationFrame(tick);
    };
    tick();
  });

  for (const mode of ['Split Screen', 'Side-by-Side'] as const) {
    await page.getByRole('button', { name: mode, exact: true }).click();
    for (const alignment of ['Match Width', 'Match Height'] as const) {
      await changeAlignment(page, alignment);
      await page.getByRole('button', { name: '100%', exact: true }).click();
      await expect(page.getByTestId('stage')).toHaveAttribute('data-zoom', '1');

      // Hold staging decode while switching Slot B to Tall_3x4 (index 2).
      await page.evaluate(() => {
        (window as any).holdNextDecode = true;
      });
      await selectImage(page, 'B', 2);
      await expect
        .poll(() => page.evaluate(() => (window as any).pendingDecodes.length))
        .toBeGreaterThan(0);

      // While decode is held, previous image B must remain visible in its true aspect ratio
      // and staging element must stay hidden.
      const midSwitchB = await page.evaluate(() => {
        const visibleB = document.querySelector<HTMLImageElement>('[data-testid="image-B"]')!;
        const staging = document.querySelector<HTMLImageElement>('.comparison-image-staging')!;
        const rect = visibleB.getBoundingClientRect();
        return {
          alt: visibleB.alt,
          renderedAspect: rect.width / rect.height,
          naturalAspect: visibleB.naturalWidth / visibleB.naturalHeight,
          stagingHidden: getComputedStyle(staging).visibility === 'hidden',
        };
      });
      expect(midSwitchB.stagingHidden).toBe(true);
      expect(
        Math.abs(midSwitchB.renderedAspect - midSwitchB.naturalAspect) / midSwitchB.naturalAspect,
      ).toBeLessThan(0.01);

      // Release decode and confirm atomic promotion to Tall_3x4 in its true 3:4 aspect ratio.
      await page.evaluate(() => {
        const win = window as any;
        win.holdNextDecode = false;
        win.stagedNode = document.querySelector('.comparison-image-staging');
        win.pendingDecodes.splice(0).forEach((fn: () => void) => fn());
      });
      await expect(page.getByTestId('image-B')).toHaveAttribute('alt', 'Tall_3x4');
      expect(
        await page.evaluate(
          () => document.querySelector('[data-testid="image-B"]') === (window as any).stagedNode,
        ),
      ).toBe(true);

      // Hold staging decode while switching Slot A to Ultra_21x9 (index 3).
      await page.evaluate(() => {
        (window as any).holdNextDecode = true;
      });
      await selectImage(page, 'A', 3);
      await expect
        .poll(() => page.evaluate(() => (window as any).pendingDecodes.length))
        .toBeGreaterThan(0);

      const midSwitchA = await page.evaluate(() => {
        const visibleA = document.querySelector<HTMLImageElement>('[data-testid="image-A"]')!;
        const rect = visibleA.getBoundingClientRect();
        return {
          renderedAspect: rect.width / rect.height,
          naturalAspect: visibleA.naturalWidth / visibleA.naturalHeight,
        };
      });
      expect(
        Math.abs(midSwitchA.renderedAspect - midSwitchA.naturalAspect) / midSwitchA.naturalAspect,
      ).toBeLessThan(0.01);

      await page.evaluate(() => {
        const win = window as any;
        win.holdNextDecode = false;
        win.stagedNode = document.querySelector('.comparison-image-staging');
        win.pendingDecodes.splice(0).forEach((fn: () => void) => fn());
      });
      await expect(page.getByTestId('image-A')).toHaveAttribute('alt', 'Ultra_21x9');
      expect(
        await page.evaluate(
          () => document.querySelector('[data-testid="image-A"]') === (window as any).stagedNode,
        ),
      ).toBe(true);

      // Reset slots back to [0, 1] for next iteration.
      await selectImage(page, 'A', 0);
      await expect(page.getByTestId('image-A')).toHaveAttribute('alt', 'Wide_16x9');
      await selectImage(page, 'B', 1);
      await expect(page.getByTestId('image-B')).toHaveAttribute('alt', 'Square_4x3');
    }
  }

  const results = await page.evaluate(() => ({
    distortions: (window as any).distortions,
    blankFrames: (window as any).blankFrames,
  }));
  expect(results.distortions).toEqual([]);
  expect(results.blankFrames).toBe(0);
});
