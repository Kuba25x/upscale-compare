import { readFile } from 'node:fs/promises';
import { expect, test } from '@playwright/test';

async function fixtureFile(fixture: string, mimeType: string, uploadName = fixture) {
  return {
    name: uploadName,
    mimeType,
    buffer: await readFile(`tests/fixtures/${fixture}`),
  };
}

test('landing screen uses Supported formats link and opens Supported formats modal', async ({
  page,
}) => {
  await page.goto('/');
  const hint = page.locator('.landing-hint');
  await expect(hint).toHaveText(
    'Original quality · Supported formats · Images stay in this browser',
  );
  await expect(hint).not.toContainText('PNG recommended');

  await page.getByRole('button', { name: 'Supported formats' }).click();
  const dialog = page.getByRole('dialog', { name: 'Supported formats' });
  await expect(dialog).toBeVisible();

  const chips = dialog.locator('.format-chip');
  await expect(chips).toHaveText([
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
  await expect(dialog).toContainText('Up to 10 images');
  await expect(dialog).toContainText('Up to 20 MB per image');
  await expect(dialog).toContainText('Up to 36 MP · 16,384 px per side');

  await dialog.getByRole('button', { name: 'Close', exact: true }).click();
  await expect(dialog).toHaveCount(0);
});

test('standard PNG and JPEG loading does not fetch lazy decoder WASM chunks', async ({ page }) => {
  const lazyRequests: string[] = [];
  page.on('request', (request) => {
    const url = request.url();
    if (/\.wasm($|\?)|\/decoders\/(tiff|heif|jxl)/i.test(url)) {
      lazyRequests.push(url);
    }
  });

  await page.goto('/');
  await page
    .getByTestId('file-input')
    .setInputFiles([
      await fixtureFile('pattern.jpg', 'image/jpeg', 'Frame A.jpg'),
      await fixtureFile('pattern.webp', 'image/webp', 'Frame B.webp'),
    ]);

  await expect(page.getByTestId('stage')).toBeVisible();
  await expect
    .poll(() =>
      page
        .getByTestId('image-A')
        .evaluate((img: HTMLImageElement) => [img.complete, img.naturalWidth, img.naturalHeight]),
    )
    .toEqual([true, 64, 48]);
  expect(lazyRequests).toEqual([]);
});

test('loads AVIF, BMP, TIFF, HEIC, HEIF, JXL with EXIF orientation and restores across reload', async ({
  page,
}) => {
  await page.goto('/');

  // Upload 6 extended formats including EXIF-rotated HEIC and TIFF.
  await page
    .getByTestId('file-input')
    .setInputFiles([
      await fixtureFile('pattern.avif', 'image/avif', 'Shot AVIF.avif'),
      await fixtureFile('pattern.bmp', 'image/bmp', 'Shot BMP.bmp'),
      await fixtureFile('pattern.tiff', 'image/tiff', 'Shot TIFF.tiff'),
      await fixtureFile('rotated.heic', 'image/heic', 'Phone Rotated.heic'),
      await fixtureFile('pattern.heif', 'image/heif', 'Shot HEIF.heif'),
      await fixtureFile('pattern.jxl', 'image/jxl', 'Shot JXL.jxl'),
    ]);

  await expect(page.getByTestId('stage')).toBeVisible();

  // Verify Manage Images lists all 9 formats in its hint and shows all 6 loaded images.
  await page.getByRole('button', { name: 'Manage Images' }).click();
  const manageDialog = page.getByRole('dialog', { name: 'Your images' });
  await expect(manageDialog).toContainText('PNG, JPEG, WebP, AVIF, BMP, TIFF, HEIC, HEIF, JXL');
  await expect(manageDialog.locator('.upload-list-item')).toHaveCount(6);
  // Rotated HEIC (stored 64x48 with 90 CW irot + EXIF 6) must display as 48 x 64.
  await expect(manageDialog.locator('.upload-list-item').nth(3)).toContainText('48 × 64');
  // JXL must display as 64 x 48.
  await expect(manageDialog.locator('.upload-list-item').nth(5)).toContainText('64 × 48');
  await manageDialog.getByRole('button', { name: 'Close dialog' }).click();

  // Switch Slot A to Phone Rotated.heic (48x64 vs 64x48 BMP triggers mismatch modal once).
  await page.getByRole('button', { name: 'Select image A' }).click();
  await page.getByRole('menuitemradio', { name: 'Phone Rotated', exact: true }).click();
  const alignmentDialog = page.getByRole('dialog', { name: 'Image size mismatch' });
  await expect(alignmentDialog).toBeVisible();
  await alignmentDialog.getByRole('button', { name: 'Apply' }).click();

  await page.getByRole('button', { name: 'Select image B' }).click();
  await page.getByRole('menuitemradio', { name: 'Shot JXL', exact: true }).click();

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

  // Verify rotated HEIC pixel orientation via canvas sampling: TL=BLUE, TR=RED.
  const heicPixels = await page.getByTestId('image-A').evaluate((img: HTMLImageElement) => {
    const canvas = document.createElement('canvas');
    canvas.width = img.naturalWidth;
    canvas.height = img.naturalHeight;
    const ctx = canvas.getContext('2d')!;
    ctx.drawImage(img, 0, 0);
    const tl = [...ctx.getImageData(8, 8, 1, 1).data];
    const tr = [...ctx.getImageData(36, 8, 1, 1).data];
    return { tl, tr };
  });
  expect(heicPixels.tl[2]).toBeGreaterThan(200);
  expect(heicPixels.tl[0]).toBeLessThan(60);
  expect(heicPixels.tr[0]).toBeGreaterThan(200);
  expect(heicPixels.tr[2]).toBeLessThan(60);

  // Verify JXL lossless pixel accuracy: TL=RED, TR=GREEN, BL=BLUE, BR=YELLOW.
  const jxlPixels = await page.getByTestId('image-B').evaluate((img: HTMLImageElement) => {
    const canvas = document.createElement('canvas');
    canvas.width = img.naturalWidth;
    canvas.height = img.naturalHeight;
    const ctx = canvas.getContext('2d')!;
    ctx.drawImage(img, 0, 0);
    return {
      tl: [...ctx.getImageData(8, 8, 1, 1).data],
      tr: [...ctx.getImageData(48, 8, 1, 1).data],
      bl: [...ctx.getImageData(8, 36, 1, 1).data],
      br: [...ctx.getImageData(48, 36, 1, 1).data],
    };
  });
  expect(jxlPixels.tl).toEqual([240, 20, 20, 255]);
  expect(jxlPixels.tr).toEqual([20, 220, 20, 255]);
  expect(jxlPixels.bl).toEqual([20, 40, 240, 255]);
  expect(jxlPixels.br).toEqual([240, 220, 20, 255]);

  // Reload page and confirm IndexedDB restores unmodified HEIC + JXL with regenerated display URLs.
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
