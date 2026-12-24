import { expect, test, type Page } from '@playwright/test';
import { imageFile } from './fixtures';
import { selectImage } from '../shared/phone-controls';

async function selectSlot(page: Page, slot: string, index: number) {
  await page.getByRole('button', { name: `Select image ${slot}`, exact: true }).click();
  const menu = page.getByRole('menu', { name: `Image ${slot} screenshots`, exact: true });
  await expect(menu).toBeVisible();
  await menu.getByRole('menuitemradio').nth(index).click();
}

const utf8 = new TextEncoder();

// Minimal valid 1x1 JPEG & WebP fixtures that Chromium decodes natively
const BASE_JPEG = Buffer.from(
  '/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAgGBgcGBQgHBwcJCQgKDBQNDAsLDBkSEw8UHRofHh0aHBwgJC4nICIsIxwcKDcpLDAxNDQ0Hyc5PTgyPC4zNDL/2wBDAQkJCQwLDBgNDRgyIRwhMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjL/wAARCAABAAEDASIAAhEBAxEB/8QAFQABAQAAAAAAAAAAAAAAAAAAAAv/xAAUEAEAAAAAAAAAAAAAAAAAAAAA/8QAFQEBAQAAAAAAAAAAAAAAAAAAAAX/xAAUEQEAAAAAAAAAAAAAAAAAAAAA/9oADAMBAAIRAxEAPwCdABmX/9k=',
  'base64',
);
const BASE_WEBP = Buffer.from('UklGRh4AAABXRUJQVlA4TBEAAAAvAAAAAAfQ//73v/+BiOh/AAA=', 'base64');

function crc32(parts: Uint8Array[]): number {
  let crc = 0xffffffff;
  for (const part of parts) {
    for (const byte of part) {
      crc ^= byte;
      for (let i = 0; i < 8; i++) {
        crc = (crc >>> 1) ^ (crc & 1 ? 0xedb88320 : 0);
      }
    }
  }
  return ~crc >>> 0;
}

function pngWithEmbeddedMetadata(
  original: Buffer,
  payload: Record<string, unknown> | string,
): Buffer {
  const payloadBytes = utf8.encode(typeof payload === 'string' ? payload : JSON.stringify(payload));
  const keyword = utf8.encode('UpscaleCompare');
  const chunkData = new Uint8Array(keyword.length + 5 + payloadBytes.length);
  chunkData.set(keyword, 0);
  chunkData.set(payloadBytes, keyword.length + 5);
  const chunkType = utf8.encode('iTXt');
  const chunk = new Uint8Array(12 + chunkData.length);
  const view = new DataView(chunk.buffer);
  view.setUint32(0, chunkData.length, false);
  chunk.set(chunkType, 4);
  chunk.set(chunkData, 8);
  view.setUint32(8 + chunkData.length, crc32([chunkType, chunkData]), false);

  const iendStart = original.length - 12;
  return Buffer.concat([
    original.subarray(0, iendStart),
    Buffer.from(chunk),
    original.subarray(iendStart),
  ]);
}

function jpegWithEmbeddedMetadata(original: Buffer, payload: Record<string, unknown>): Buffer {
  const prefix = utf8.encode('UpscaleCompare\0');
  const payloadBytes = utf8.encode(JSON.stringify(payload));
  const segLen = 2 + prefix.length + payloadBytes.length;
  const seg = new Uint8Array(2 + segLen);
  seg[0] = 0xff;
  seg[1] = 0xe1;
  seg[2] = (segLen >> 8) & 0xff;
  seg[3] = segLen & 0xff;
  seg.set(prefix, 4);
  seg.set(payloadBytes, 4 + prefix.length);
  return Buffer.concat([original.subarray(0, 2), Buffer.from(seg), original.subarray(2)]);
}

function webpWithEmbeddedMetadata(original: Buffer, payload: Record<string, unknown>): Buffer {
  const payloadBytes = utf8.encode(JSON.stringify(payload));
  const paddedLen = payloadBytes.length + (payloadBytes.length & 1);
  const chunk = new Uint8Array(8 + paddedLen);
  chunk.set(utf8.encode('USCM'), 0);
  new DataView(chunk.buffer).setUint32(4, payloadBytes.length, true);
  chunk.set(payloadBytes, 8);

  const out = Buffer.concat([original, Buffer.from(chunk)]);
  out.writeUInt32LE(out.length - 8, 4);
  return out;
}

test('desktop Comparison details orders active multi-pane slots first with badges and persists Input field', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/');
  await page
    .getByTestId('file-input')
    .setInputFiles([
      imageFile('Alpha.png', 0),
      imageFile('Beta.png', 1),
      imageFile('Gamma.png', 2),
      imageFile('Delta.png', 3),
    ]);
  await expect(page.getByTestId('stage')).toBeVisible();

  await page.getByRole('button', { name: 'Side-by-Side', exact: true }).click();
  await page.getByRole('button', { name: 'Side-by-side panes' }).click();
  await page
    .getByRole('menu', { name: 'Side-by-side pane count' })
    .getByRole('menuitemradio', { name: '3 panes', exact: true })
    .click();

  // Put Delta (index 3) in Slot A, Gamma (index 2) in Slot B, Alpha (index 0) in Slot C; Beta (index 1) is inactive.
  await selectSlot(page, 'A', 3);
  await selectSlot(page, 'B', 2);
  await selectSlot(page, 'C', 0);

  await page.getByRole('button', { name: 'Comparison details', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Comparison details' });
  await expect(dialog).toBeVisible();
  await expect(page.getByRole('dialog', { name: 'Edit comparison details' })).toHaveCount(0);

  const cards = dialog.locator('.metadata-image');
  await expect(cards).toHaveCount(4);

  // Active slots first in exact A, B, C order with colored badges; inactive Beta below with no badge.
  await expect(cards.nth(0)).toHaveAttribute('data-slot', 'A');
  await expect(cards.nth(0).locator('.metadata-slot-badge')).toHaveText('A');
  await expect(cards.nth(0).locator('.metadata-slot-badge')).toHaveClass(/\bslot-0\b/);
  await expect(cards.nth(0)).toContainText('Delta');

  await expect(cards.nth(1)).toHaveAttribute('data-slot', 'B');
  await expect(cards.nth(1).locator('.metadata-slot-badge')).toHaveText('B');
  await expect(cards.nth(1).locator('.metadata-slot-badge')).toHaveClass(/\bslot-1\b/);
  await expect(cards.nth(1)).toContainText('Gamma');

  await expect(cards.nth(2)).toHaveAttribute('data-slot', 'C');
  await expect(cards.nth(2).locator('.metadata-slot-badge')).toHaveText('C');
  await expect(cards.nth(2).locator('.metadata-slot-badge')).toHaveClass(/\bslot-2\b/);
  await expect(cards.nth(2)).toContainText('Alpha');

  await expect(cards.nth(3).locator('.metadata-slot-badge')).toHaveCount(0);
  await expect(cards.nth(3)).toContainText('Beta');

  // Edit active Slot A (Delta) and inactive Beta including the dedicated Input field.
  await cards.nth(0).getByLabel('Upscaling technology').fill('DLSS 4');
  await cards.nth(0).getByLabel('Input').fill('DLSS');
  await cards.nth(0).getByLabel('Quality preset').fill('Quality');
  await cards.nth(0).getByLabel('Rendering resolution').fill('2560x1440');

  await cards.nth(3).getByLabel('Upscaling technology').fill('FSR 3.1');
  await cards.nth(3).getByLabel('Input').fill('XeSS');

  await dialog.getByRole('button', { name: 'Save details' }).click();
  await expect(dialog).toHaveCount(0);

  // Reload to verify session persistence preserves the Input field and exact image mapping.
  await page.reload();
  await expect(page.getByTestId('stage')).toBeVisible();
  await page.getByRole('button', { name: 'Comparison details', exact: true }).click();
  const reopened = page.getByRole('dialog', { name: 'Comparison details' });
  await expect(reopened.locator('.metadata-image').nth(0)).toContainText('Delta');
  await expect(reopened.locator('.metadata-image').nth(0).getByLabel('Input')).toHaveValue('DLSS');
  await expect(reopened.locator('.metadata-image').nth(3)).toContainText('Beta');
  await expect(reopened.locator('.metadata-image').nth(3).getByLabel('Input')).toHaveValue('XeSS');
});

test('mobile Comparison details orders active A/B first with badges and shows Input field', async ({
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto('/');
  await page
    .getByTestId('file-input')
    .setInputFiles([imageFile('One.png', 0), imageFile('Two.png', 1), imageFile('Three.png', 2)]);
  await expect(page.getByTestId('stage')).toBeVisible();

  // Select Three in Slot A (active: A=Three, B=Two; inactive: One).
  await selectImage(page, 'A', 2);

  await page.getByRole('button', { name: 'Comparison details', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Comparison details' });
  await expect(dialog).toBeVisible();

  const cards = dialog.locator('.metadata-image');
  await expect(cards).toHaveCount(3);
  await expect(cards.nth(0).locator('.metadata-slot-badge')).toHaveText('A');
  await expect(cards.nth(0)).toContainText('Three');
  await expect(cards.nth(1).locator('.metadata-slot-badge')).toHaveText('B');
  await expect(cards.nth(1)).toContainText('Two');
  await expect(cards.nth(2).locator('.metadata-slot-badge')).toHaveCount(0);
  await expect(cards.nth(2)).toContainText('One');

  await cards.nth(0).getByLabel('Input').fill('FSR 2');
  await dialog.getByRole('button', { name: 'Save details' }).click();
  await expect(dialog).toHaveCount(0);

  await page.getByRole('button', { name: 'Comparison details', exact: true }).click();
  await expect(
    page
      .getByRole('dialog', { name: 'Comparison details' })
      .locator('.metadata-image')
      .nth(0)
      .getByLabel('Input'),
  ).toHaveValue('FSR 2');
});

test('loading PNG, JPEG, and WebP with embedded Upscale Compare metadata restores labels and details without altering bytes', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  const basePng = imageFile('raw-a.png', 0, 1, 1).buffer;

  const pngBytes = pngWithEmbeddedMetadata(basePng, {
    format: 'upscale-compare-image-metadata',
    version: 1,
    label: 'DLSS 4 Quality · 1440p → 4K',
    technology: 'DLSS (Preset K)',
    input: 'DLSS',
    preset: 'Quality',
    rendering_resolution: '2560x1440',
    game: 'Cyberpunk 2077',
    gpu: 'NVIDIA GeForce RTX 5080',
  });
  const jpegBytes = jpegWithEmbeddedMetadata(BASE_JPEG, {
    format: 'upscale-compare-image-metadata',
    version: 1,
    label: 'FSR 3.1.4 Quality · 1440p → 4K',
    technology: 'FSR 3.1.4',
    input: 'DLSS',
    preset: 'Quality',
    rendering_resolution: '2560x1440',
    game: 'Cyberpunk 2077',
    gpu: 'NVIDIA GeForce RTX 5080',
  });
  const webpBytes = webpWithEmbeddedMetadata(BASE_WEBP, {
    format: 'upscale-compare-image-metadata',
    version: 1,
    label: 'XeSS 2.0 Ultra Quality',
    technology: 'XeSS 2.0',
    input: 'XeSS',
    preset: 'Ultra Quality',
    rendering_resolution: '2954x1662',
    game: 'Cyberpunk 2077',
    gpu: 'NVIDIA GeForce RTX 5080',
  });
  const malformedPngBytes = pngWithEmbeddedMetadata(basePng, '{not-valid-json');

  await page.goto('/');
  await page.getByTestId('file-input').setInputFiles([
    { name: 'shot1.png', mimeType: 'image/png', buffer: pngBytes },
    { name: 'shot2.jpg', mimeType: 'image/jpeg', buffer: jpegBytes },
    { name: 'shot3.webp', mimeType: 'image/webp', buffer: webpBytes },
    { name: 'shot4.png', mimeType: 'image/png', buffer: malformedPngBytes },
  ]);
  await expect(page.getByTestId('stage')).toBeVisible();

  // Original bytes of PNG remain byte-for-byte untouched in the rendered Blob URL.
  const renderedPngBytes = await page
    .getByTestId('image-A')
    .evaluate(async (img: HTMLImageElement) =>
      Array.from(new Uint8Array(await (await fetch(img.src)).arrayBuffer())),
    );
  expect(renderedPngBytes).toEqual(Array.from(pngBytes));

  await page.getByRole('button', { name: 'Comparison details', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Comparison details' });
  await expect(dialog.getByLabel('Game title')).toHaveValue('Cyberpunk 2077');
  await expect(dialog.getByLabel('GPU / hardware')).toHaveValue('NVIDIA GeForce RTX 5080');

  const cards = dialog.locator('.metadata-image');
  await expect(cards).toHaveCount(4);

  // Slot A (PNG)
  await expect(cards.nth(0)).toContainText('DLSS 4 Quality · 1440p → 4K');
  await expect(cards.nth(0).getByLabel('Upscaling technology')).toHaveValue('DLSS (Preset K)');
  await expect(cards.nth(0).getByLabel('Input')).toHaveValue('DLSS');
  await expect(cards.nth(0).getByLabel('Quality preset')).toHaveValue('Quality');
  await expect(cards.nth(0).getByLabel('Rendering resolution')).toHaveValue('2560x1440');

  // Slot B (JPEG)
  await expect(cards.nth(1)).toContainText('FSR 3.1.4 Quality · 1440p → 4K');
  await expect(cards.nth(1).getByLabel('Upscaling technology')).toHaveValue('FSR 3.1.4');
  await expect(cards.nth(1).getByLabel('Input')).toHaveValue('DLSS');

  // Inactive 3rd image (WebP)
  await expect(cards.nth(2)).toContainText('XeSS 2.0 Ultra Quality');
  await expect(cards.nth(2).getByLabel('Upscaling technology')).toHaveValue('XeSS 2.0');
  await expect(cards.nth(2).getByLabel('Input')).toHaveValue('XeSS');
  await expect(cards.nth(2).getByLabel('Quality preset')).toHaveValue('Ultra Quality');
  await expect(cards.nth(2).getByLabel('Rendering resolution')).toHaveValue('2954x1662');

  // Inactive 4th image (malformed PNG metadata ignored gracefully)
  await expect(cards.nth(3)).toContainText('shot4');
  await expect(cards.nth(3).getByLabel('Upscaling technology')).toHaveValue('');
  await expect(cards.nth(3).getByLabel('Input')).toHaveValue('');

  // Manually edit Game title and verify adding another embedded-metadata image does not overwrite it.
  await dialog.getByLabel('Game title').fill('Manual Title');
  await dialog.getByRole('button', { name: 'Save details' }).click();

  await page.getByRole('button', { name: 'Manage Images', exact: true }).click();
  const manageDialog = page.getByRole('dialog', { name: 'Your images' });
  const [chooser] = await Promise.all([
    page.waitForEvent('filechooser'),
    manageDialog.getByRole('button', { name: 'Add images' }).click(),
  ]);
  await chooser.setFiles([
    {
      name: 'shot5.png',
      mimeType: 'image/png',
      buffer: pngWithEmbeddedMetadata(basePng, {
        format: 'upscale-compare-image-metadata',
        version: 1,
        label: 'Added Shot',
        game: 'Different Game',
        gpu: 'Different GPU',
      }),
    },
  ]);
  await manageDialog.getByRole('button', { name: 'Close dialog' }).click();

  await page.getByRole('button', { name: 'Comparison details', exact: true }).click();
  await expect(
    page.getByRole('dialog', { name: 'Comparison details' }).getByLabel('Game title'),
  ).toHaveValue('Manual Title');
  await expect(
    page.getByRole('dialog', { name: 'Comparison details' }).getByLabel('GPU / hardware'),
  ).toHaveValue('NVIDIA GeForce RTX 5080');
});
