import { expect, test } from '@playwright/test';
import { imageFile, openComparison } from './fixtures';
import { expectCenteredBrand } from '../shared/layout-alignment';

const WINDOWS_RELEASES_URL = 'https://github.com/Kuba25x/upscale-compare/releases?q=Windows';

test('desktop comparison top bar shows Download for Windows left of Manage Images without header overlap', async ({
  page,
}) => {
  await page.goto('/');
  await expect(page.getByRole('button', { name: 'Download for Windows' })).toHaveCount(0);

  await openComparison(page, 3);
  await page.getByRole('button', { name: 'Side-by-Side' }).click();
  await expect(page.getByTestId('panes-control')).toBeVisible();

  const downloadButton = page.getByRole('button', { name: 'Download for Windows' });
  const manageButton = page.getByRole('button', { name: 'Manage Images' });
  await expect(downloadButton).toBeVisible();
  await expect(downloadButton).not.toHaveClass(/\bprimary\b/);
  await expect(manageButton).toHaveClass(/\bprimary\b/);

  for (const width of [1121, 1280, 1440, 1600]) {
    await page.setViewportSize({ width, height: 900 });
    await expectCenteredBrand(page);
    const header = page.locator('.app-header');
    const brand = (await header.getByRole('heading').boundingBox())!;
    const modes = (await header.locator('.mode-controls').boundingBox())!;
    const downloadBox = (await downloadButton.boundingBox())!;
    const manageBox = (await manageButton.boundingBox())!;
    expect(modes.x + modes.width).toBeLessThan(brand.x);
    expect(downloadBox.x).toBeGreaterThan(brand.x + brand.width);
    expect(downloadBox.x + downloadBox.width).toBeLessThan(manageBox.x);
  }
});

test('Download for Windows modal presents highlights, SmartScreen notice, Releases CTA, and conditional PWA note', async ({
  page,
}) => {
  await openComparison(page, 2);

  await page.getByRole('button', { name: 'Download for Windows' }).click();
  const dialog = page.getByRole('dialog', { name: 'Download for Windows' });
  await expect(dialog).toBeVisible();

  await expect(dialog).toContainText('Single portable .exe');
  await expect(dialog).toContainText('64 MP');
  await expect(dialog).toContainText('.jxr');
  await expect(dialog).toContainText('HEIC, TIFF, and JXL');
  await expect(dialog).toContainText('.json Export / Import');
  await expect(dialog).toContainText('Watch Folder');
  await expect(dialog).toContainText('OptiScaler');
  await expect(dialog).toContainText('Direct3D 12');
  await expect(dialog).toContainText('Windows SmartScreen');
  await expect(dialog).toContainText('More info → Run anyway');
  await expect(dialog).toContainText('SHA256SUMS');
  await expect(dialog.locator('.windows-pwa-note')).toBeVisible();

  const cta = dialog.getByRole('link', { name: 'Open Windows Releases' });
  await expect(cta).toHaveAttribute('href', WINDOWS_RELEASES_URL);
  await expect(cta).toHaveAttribute('target', '_blank');
  await expect(cta).toHaveAttribute('rel', 'noopener noreferrer');
  await expect(cta).toHaveClass(/\bprimary\b/);

  await dialog.getByRole('button', { name: 'Close', exact: true }).click();
  await expect(dialog).toHaveCount(0);
});

test('Download for Windows modal hides the PWA install note when already running as a standalone PWA', async ({
  page,
}) => {
  await page.addInitScript(() => {
    const original = window.matchMedia.bind(window);
    window.matchMedia = (query: string) => {
      if (query === '(display-mode: standalone)') {
        return {
          matches: true,
          media: query,
          onchange: null,
          addListener: () => {},
          removeListener: () => {},
          addEventListener: () => {},
          removeEventListener: () => {},
          dispatchEvent: () => false,
        } as MediaQueryList;
      }
      return original(query);
    };
  });

  await page.goto('/');
  await page
    .getByTestId('file-input')
    .setInputFiles([imageFile('A.png', 0), imageFile('B.png', 1)]);
  await expect(page.getByTestId('stage')).toBeVisible();

  await page.getByRole('button', { name: 'Download for Windows' }).click();
  const dialog = page.getByRole('dialog', { name: 'Download for Windows' });
  await expect(dialog).toBeVisible();
  await expect(dialog.locator('.windows-pwa-note')).toHaveCount(0);
  await expect(dialog.getByRole('link', { name: 'Open Windows Releases' })).toHaveAttribute(
    'href',
    WINDOWS_RELEASES_URL,
  );
});
