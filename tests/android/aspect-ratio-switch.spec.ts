import { expect, test } from '@playwright/test';
import { PNG } from 'pngjs';
import { installAndroidBridge } from './bridge';
import { applyAlignment, changeAlignment } from '../shared/image-alignment';
import { selectImage } from '../shared/phone-controls';

function pngBuffer(width: number, height: number, rgb: [number, number, number]) {
  const png = new PNG({ width, height });
  for (let i = 0; i < png.data.length; i += 4) png.data.set([...rgb, 255], i);
  return PNG.sync.write(png);
}

test('Android WebView with Cache-Control: no-cache never stretches previous image when switching aspect ratios', async ({
  page,
}) => {
  const specs = [
    {
      name: 'Wide_16x9.png',
      width: 1600,
      height: 900,
      rgb: [40, 180, 90] as [number, number, number],
    },
    {
      name: 'Standard_4x3.png',
      width: 1200,
      height: 900,
      rgb: [60, 100, 230] as [number, number, number],
    },
    {
      name: 'Portrait_3x4.png',
      width: 900,
      height: 1200,
      rgb: [220, 130, 40] as [number, number, number],
    },
    {
      name: 'Ultrawide_21x9.png',
      width: 2100,
      height: 900,
      rgb: [180, 60, 190] as [number, number, number],
    },
    {
      name: 'Tall_9x16.png',
      width: 720,
      height: 1280,
      rgb: [50, 190, 200] as [number, number, number],
    },
    {
      name: 'Photo_3x2.png',
      width: 1500,
      height: 1000,
      rgb: [210, 80, 95] as [number, number, number],
    },
  ];
  const buffers = specs.map((s) => pngBuffer(s.width, s.height, s.rgb));

  // Gate map lets the test pause specific /original-N.png fetches just like slow 4K/5K disk decode
  // through Capacitor's WebViewLocalServer (which responds with Cache-Control: no-cache).
  const gates = new Map<number, { promise: Promise<void>; release: () => void }>();
  const requestCounts = new Map<number, number>();
  const holdFetch = (index: number) => {
    let release!: () => void;
    const promise = new Promise<void>((resolve) => {
      release = resolve;
    });
    gates.set(index, { promise, release });
  };
  const releaseFetch = (index: number) => {
    const gate = gates.get(index);
    gates.delete(index);
    gate?.release();
  };

  await page.route('**/original-*.png', async (route) => {
    const match = route
      .request()
      .url()
      .match(/original-(\d+)\.png$/);
    const index = match ? Number(match[1]) : 0;
    requestCounts.set(index, (requestCounts.get(index) ?? 0) + 1);
    const gate = gates.get(index);
    if (gate) await gate.promise;
    await route.fulfill({
      status: 200,
      contentType: 'image/png',
      headers: { 'Cache-Control': 'no-cache' },
      body: buffers[index],
    });
  });

  await installAndroidBridge(
    page,
    specs.map((s, i) => ({
      name: s.name,
      type: 'image/png',
      width: s.width,
      height: s.height,
      size: buffers[i].length,
    })),
  );

  await page.setViewportSize({ width: 412, height: 900 });
  await page.goto('/');
  await page.getByRole('button', { name: 'Upload Images', exact: true }).click();
  await applyAlignment(page, 'Match Width');
  await expect(page.getByTestId('image-A')).toHaveAttribute('alt', 'Wide_16x9');
  await expect(page.getByTestId('image-B')).toHaveAttribute('alt', 'Standard_4x3');

  // Wait for initial pair to be fully decoded before starting frame monitor.
  await expect
    .poll(() =>
      page
        .locator('.comparison-image')
        .evaluateAll((nodes) =>
          nodes.every(
            (n) => (n as HTMLImageElement).complete && (n as HTMLImageElement).naturalWidth > 0,
          ),
        ),
    )
    .toBe(true);

  await page.evaluate(() => {
    const win = window as any;
    win.distortions = [];
    win.blankFrames = 0;
    const sample = () => {
      for (const img of document.querySelectorAll<HTMLImageElement>('.comparison-image')) {
        if (img.tagName !== 'IMG') continue;
        if (!img.complete || img.naturalWidth === 0 || img.naturalHeight === 0) {
          win.blankFrames++;
          continue;
        }
        const rect = img.getBoundingClientRect();
        if (rect.width <= 0 || rect.height <= 0) continue;
        const rendered = rect.width / rect.height;
        const natural = img.naturalWidth / img.naturalHeight;
        const diff = Math.abs(rendered - natural) / natural;
        if (diff > 0.01) {
          win.distortions.push({
            side: img.dataset.testid,
            alt: img.alt,
            rendered,
            natural,
            diff,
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
      requestAnimationFrame(tick);
    };
    tick();
  });

  const switchWithHeldFetch = async (
    slot: 'A' | 'B',
    targetIndex: number,
    expectedOldAlt: string,
    expectedNewAlt: string,
  ) => {
    const countBefore = requestCounts.get(targetIndex) ?? 0;
    holdFetch(targetIndex);
    await selectImage(page, slot, targetIndex);
    await expect.poll(() => requestCounts.get(targetIndex) ?? 0).toBe(countBefore + 1);
    // Let several animation frames pass while the new image is still loading.
    await page.waitForTimeout(120);

    // Previous image must remain visible undistorted, and staging node must be hidden.
    const mid = await page.evaluate((which) => {
      const visible = document.querySelector<HTMLImageElement>(`[data-testid="image-${which}"]`)!;
      const staging = document.querySelector<HTMLImageElement>('.comparison-image-staging')!;
      (window as any).stagedNode = staging;
      const rect = visible.getBoundingClientRect();
      return {
        alt: visible.alt,
        rendered: rect.width / rect.height,
        natural: visible.naturalWidth / visible.naturalHeight,
        stagingHidden: getComputedStyle(staging).visibility === 'hidden',
      };
    }, slot);
    expect(mid.alt).toBe(expectedOldAlt);
    expect(mid.stagingHidden).toBe(true);
    expect(Math.abs(mid.rendered - mid.natural) / mid.natural).toBeLessThan(0.01);

    releaseFetch(targetIndex);
    await expect(page.getByTestId(`image-${slot}`)).toHaveAttribute('alt', expectedNewAlt);
    // Promoted DOM node must be the exact staging node -> no second fetch despite no-cache.
    expect(
      await page.evaluate(
        (which) =>
          document.querySelector(`[data-testid="image-${which}"]`) === (window as any).stagedNode,
        slot,
      ),
    ).toBe(true);
    expect(requestCounts.get(targetIndex)).toBe(countBefore + 1);
  };

  // Split Screen + Match Width: delayed Slot B (4:3 -> 3:4) and Slot A (16:9 -> 21:9).
  await switchWithHeldFetch('B', 2, 'Standard_4x3', 'Portrait_3x4');
  await switchWithHeldFetch('A', 3, 'Wide_16x9', 'Ultrawide_21x9');
  await page.getByRole('button', { name: 'Swap images' }).tap();
  await expect(page.getByTestId('image-A')).toHaveAttribute('alt', 'Portrait_3x4');
  await expect(page.getByTestId('image-B')).toHaveAttribute('alt', 'Ultrawide_21x9');

  // Side-by-Side + Match Height: delayed Slot B (21:9 -> 9:16) and Slot A (3:4 -> 3:2).
  await page.getByRole('button', { name: 'Side-by-Side', exact: true }).click();
  await changeAlignment(page, 'Match Height');
  await switchWithHeldFetch('B', 4, 'Ultrawide_21x9', 'Tall_9x16');
  await switchWithHeldFetch('A', 5, 'Portrait_3x4', 'Photo_3x2');
  await page.getByRole('button', { name: 'Swap images' }).tap();
  await expect(page.getByTestId('image-A')).toHaveAttribute('alt', 'Tall_9x16');
  await expect(page.getByTestId('image-B')).toHaveAttribute('alt', 'Photo_3x2');

  const results = await page.evaluate(() => ({
    distortions: (window as any).distortions,
    blankFrames: (window as any).blankFrames,
  }));
  expect(results.distortions).toEqual([]);
  expect(results.blankFrames).toBe(0);
});
