import { readFile } from 'node:fs/promises';
import { expect, test } from '@playwright/test';
import { installAndroidBridge } from './bridge';

test.describe('Android extended image formats and Supported formats modal', () => {
  test('opens Supported formats modal from landing screen with Android limits', async ({
    page,
  }) => {
    await installAndroidBridge(page, []);
    await page.goto('/');

    const hint = page.locator('.landing-hint');
    await expect(hint).toHaveText('Original quality · Supported formats');
    await page.getByRole('button', { name: 'Supported formats' }).click();

    const dialog = page.getByRole('dialog', { name: 'Supported formats' });
    await expect(dialog).toBeVisible();
    await expect(dialog.locator('.format-chip')).toHaveText([
      'PNG',
      'JPEG',
      'WebP',
      'AVIF',
      'BMP',
      'TIFF',
      'HEIC',
      'HEIF',
      'JXL',
    ]);
    await expect(dialog).not.toContainText('JXR');
    await expect(dialog).toContainText('Up to 256 MiB per image · 1 GiB per session');
    await dialog.getByRole('button', { name: 'Close', exact: true }).click();
    await expect(dialog).toHaveCount(0);
  });

  test('materializes HEIC, TIFF, and JXL originals lazily in WebView with fallback thumbnails', async ({
    page,
  }) => {
    const [heicBytes, jxlBytes, tiffBytes] = await Promise.all([
      readFile('tests/fixtures/rotated.heic'),
      readFile('tests/fixtures/pattern.jxl'),
      readFile('tests/fixtures/pattern.tiff'),
    ]);

    const fixtureRoutes = [
      { path: '/original-0.png', contentType: 'image/heic', body: heicBytes },
      { path: '/original-1.png', contentType: 'image/jxl', body: jxlBytes },
      { path: '/original-2.png', contentType: 'image/tiff', body: tiffBytes },
    ];
    await page.route('**/*', (route) => {
      const url = new URL(route.request().url());
      const match = fixtureRoutes.find((entry) => entry.path === url.pathname);
      if (match) return route.fulfill({ contentType: match.contentType, body: match.body });
      return route.continue();
    });

    await installAndroidBridge(page, [
      { name: 'Phone.heic', type: 'image/heic', width: 48, height: 64, size: heicBytes.length },
      { name: 'Render.jxl', type: 'image/jxl', width: 64, height: 48, size: jxlBytes.length },
      { name: 'Frame.tiff', type: 'image/tiff', width: 64, height: 48, size: tiffBytes.length },
    ]);
    await page.addInitScript(() => {
      // Simulate Android native thumbnail returning null for JXL and TIFF.
      (window as any).missingThumbnails = [
        '00000000-0000-4000-8000-000000000002',
        '00000000-0000-4000-8000-000000000003',
      ];
    });

    await page.goto('/');
    await page.getByRole('button', { name: 'Upload Images', exact: true }).click();
    await expect(page.getByTestId('stage')).toBeVisible();

    const alignmentDialog = page.getByRole('dialog', { name: 'Image size mismatch' });
    if (await alignmentDialog.isVisible()) {
      await alignmentDialog.getByRole('button', { name: 'Apply' }).click();
    }

    // Slot A (rotated.heic) decodes via libheif-js to 48x64 blob URL; Slot B (pattern.jxl) decodes via libjxl to 64x48 blob URL.
    await expect
      .poll(() =>
        page
          .getByTestId('image-A')
          .evaluate((img: HTMLImageElement) => [
            img.complete,
            img.naturalWidth,
            img.naturalHeight,
            img.src.startsWith('blob:'),
          ]),
      )
      .toEqual([true, 48, 64, true]);
    await expect
      .poll(() =>
        page
          .getByTestId('image-B')
          .evaluate((img: HTMLImageElement) => [
            img.complete,
            img.naturalWidth,
            img.naturalHeight,
            img.src.startsWith('blob:'),
          ]),
      )
      .toEqual([true, 64, 48, true]);

    // Manage Images links to Supported formats, shows card format labels, and renders fallback blob thumbnails.
    await page.getByRole('button', { name: 'Manage Images' }).click();
    const manageDialog = page.getByRole('dialog', { name: 'Your images' });
    await expect(manageDialog).not.toContainText('PNG, JPEG, WebP');
    const formatsLink = manageDialog.getByRole('button', { name: 'Supported formats' });
    await expect(formatsLink).toBeVisible();
    await formatsLink.click();
    const formatsDialog = page.getByRole('dialog', { name: 'Supported formats' });
    await expect(formatsDialog).toBeVisible();
    await expect(formatsDialog).toContainText('Up to 256 MiB per image · 1 GiB per session');
    await formatsDialog.getByRole('button', { name: 'Close', exact: true }).click();
    await expect(formatsDialog).toHaveCount(0);
    await expect(manageDialog).toBeVisible();

    const items = manageDialog.locator('.upload-list-item');
    await expect(items.nth(0).locator('.muted')).toContainText('48 × 64 · 0.0 MB · HEIC');
    await expect(items.nth(1).locator('.muted')).toContainText('64 × 48 · 0.0 MB · JXL');
    await expect(items.nth(2).locator('.muted')).toContainText('64 × 48 · 0.0 MB · TIFF');
    await expect
      .poll(() =>
        manageDialog
          .locator('.upload-list-item img')
          .evaluateAll((imgs) => imgs.map((img) => Boolean(img.getAttribute('src')))),
      )
      .toEqual([true, true, true]);
    await manageDialog.getByRole('button', { name: 'Close dialog' }).click();

    // Reloading restores the Android session and re-materializes the blob URLs cleanly.
    await page.reload();
    await expect(page.getByTestId('stage')).toBeVisible();
    await expect
      .poll(() =>
        page
          .getByTestId('image-A')
          .evaluate((img: HTMLImageElement) => [img.complete, img.naturalWidth, img.naturalHeight]),
      )
      .toEqual([true, 48, 64]);
    await expect
      .poll(() =>
        page
          .getByTestId('image-B')
          .evaluate((img: HTMLImageElement) => [img.complete, img.naturalWidth, img.naturalHeight]),
      )
      .toEqual([true, 64, 48]);
  });
});
