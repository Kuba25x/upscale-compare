import { test, expect } from '@playwright/test';
import { installAndroidBridge } from './bridge';
import { PNG } from 'pngjs';
import { imageFile } from '../e2e/fixtures';
import { expectLocalComparisonUI } from '../shared/local-comparison';
import { chooseZoomPreset, phoneZoomTrigger } from '../shared/phone-controls';

for (const [width, height] of [
  [3840, 2160],
  [7680, 4320],
]) {
  test(`offline Android bridge flow and exact scaling at ${width}x${height}`, async ({ page }) => {
    const image = imageFile('Original.png', 0, width, height);
    const requests: string[] = [];
    await page.route('**/*', (route) => {
      const url = new URL(route.request().url());
      if (url.origin !== 'http://127.0.0.1:4176' || /\/(api|s)\//.test(url.pathname)) {
        requests.push(url.href);
        return route.abort();
      }
      if (url.pathname.startsWith('/original-'))
        return route.fulfill({ contentType: 'image/png', body: image.buffer });
      return route.continue();
    });
    await installAndroidBridge(page, [
      { name: 'Original.png', type: 'image/png', width, height, size: image.buffer.length },
      { name: 'Original B.png', type: 'image/png', width, height, size: image.buffer.length },
    ]);
    await page.goto('/');
    await expect(
      page.getByRole('button', { name: 'Your images stay on this device.' }),
    ).toHaveCount(0);
    await expect(page.locator('.landing-hint')).toHaveText('Original quality · Supported formats');
    await expect(page.getByRole('link', { name: /Open source/ })).toBeVisible();
    await expectLocalComparisonUI(page);
    await page.getByRole('button', { name: 'Upload Images', exact: true }).click();
    await expect(page.getByTestId('stage')).toBeVisible();
    await expect(page.getByRole('button', { name: 'Download for Windows' })).toHaveCount(0);
    await expectLocalComparisonUI(page);
    await expect
      .poll(() =>
        page
          .getByTestId('image-A')
          .evaluate((node: HTMLImageElement) => [
            node.complete,
            node.naturalWidth,
            node.naturalHeight,
          ]),
      )
      .toEqual([true, width, height]);
    const zoom = phoneZoomTrigger(page);
    await chooseZoomPreset(page, 1);
    const bounds = await page.getByTestId('image-A').boundingBox();
    expect(bounds!.width * 3).toBeCloseTo(width, 2);
    expect(bounds!.height * 3).toBeCloseTo(height, 2);
    const stageBox = (await page.getByTestId('stage').boundingBox())!;
    const shot = PNG.sync.read(await page.screenshot());
    const pixelX = Math.round((stageBox.x + stageBox.width * 0.25) * 3);
    const pixelY = Math.round((stageBox.y + stageBox.height * 0.55) * 3);
    const sourceX = pixelX - Math.round(bounds!.x * 3);
    const sourceY = pixelY - Math.round(bounds!.y * 3);
    const offset = (pixelY * shot.width + pixelX) * 4;
    expect([...shot.data.subarray(offset, offset + 4)]).toEqual([
      sourceX % 256,
      sourceY % 256,
      80,
      255,
    ]);
    const client = await page.context().newCDPSession(page);
    for (const mode of ['Split Screen', 'Side-by-Side']) {
      await page.getByRole('button', { name: mode, exact: true }).click();
      const x = Math.round(stageBox.x + 60),
        y = Math.round(stageBox.y + stageBox.height / 2);
      await client.send('Input.dispatchTouchEvent', {
        type: 'touchStart',
        touchPoints: [
          { x, y: y - 40, id: 1 },
          { x, y: y + 40, id: 2 },
        ],
      });
      await client.send('Input.dispatchTouchEvent', {
        type: 'touchMove',
        touchPoints: [
          { x, y: y - 60, id: 1 },
          { x, y: y + 60, id: 2 },
        ],
      });
      await expect
        .poll(async () => Number(await page.getByTestId('stage').getAttribute('data-zoom')))
        .toBeCloseTo(1.5, 5);
      await client.send('Input.dispatchTouchEvent', { type: 'touchCancel', touchPoints: [] });
      await expect(page.getByTestId('stage')).not.toHaveClass(/panning/);
      await expect(zoom).toHaveText('150%');
      await chooseZoomPreset(page, 1);
    }
    await client.detach();
    await page.getByRole('button', { name: 'Side-by-Side', exact: true }).click();
    await expect
      .poll(() =>
        page.evaluate(() => {
          const config = JSON.parse(localStorage.getItem('test-session')!).config;
          return [config.mode, config.view.zoom];
        }),
      )
      .toEqual(['side', 1]);
    await page.reload();
    await expect(page.getByTestId('stage')).toHaveAttribute('data-zoom', '1');
    await expect(page.getByRole('button', { name: 'Side-by-Side', exact: true })).toHaveAttribute(
      'aria-pressed',
      'true',
    );
    await page.getByRole('button', { name: 'Enter fullscreen' }).click();
    await expect(page.getByRole('button', { name: 'Exit fullscreen' })).toBeVisible();
    expect(await page.evaluate(() => (window as any).barsHidden)).toBe(false);
    expect(await page.evaluate(() => (window as any).systemBarCalls)).not.toContain('hide');
    await page.evaluate(() => (window as any)['listener-backButton']({ canGoBack: false }));
    await expect(page.getByRole('button', { name: 'Enter fullscreen' })).toBeVisible();
    expect(await page.evaluate(() => (window as any).barsHidden)).toBe(false);
    await page.getByRole('button', { name: 'Manage Images', exact: true }).click();
    await expect
      .poll(() =>
        page
          .locator('.upload-list img')
          .evaluateAll((images: HTMLImageElement[]) =>
            images.map(({ naturalWidth, naturalHeight }) => [naturalWidth, naturalHeight]),
          ),
      )
      .toEqual([
        [2, 2],
        [2, 2],
      ]);
    await page.evaluate(() => {
      (window as any).cancelPick = true;
    });
    await page.getByRole('button', { name: 'Replace all images' }).click();
    await expect(page.getByRole('button', { name: 'Clear comparison' })).toBeEnabled();
    await expect(page.getByTestId('stage')).toBeVisible();
    await page.getByRole('button', { name: 'Clear comparison' }).click();
    await expect(page.getByTestId('stage')).toHaveCount(0);
    await expect(page.getByRole('dialog', { name: 'Your images' })).toContainText(
      'No images in this comparison.',
    );
    await expect
      .poll(() =>
        page.evaluate(() => JSON.parse(localStorage.getItem('test-session')!).images.length),
      )
      .toBe(0);
    await page.getByRole('button', { name: 'Close dialog' }).click();
    await expect(page.getByRole('button', { name: 'Upload Images', exact: true })).toBeVisible();
    expect(requests).toEqual([]);
  });
}
