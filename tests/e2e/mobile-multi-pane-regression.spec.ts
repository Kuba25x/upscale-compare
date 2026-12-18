import { expect, test } from '@playwright/test';
import { imageFile } from './fixtures';

test('mobile WWW/PWA stays strictly 2-pane in Side-by-Side without PANES control', async ({
  page,
}) => {
  await page.goto('/');
  await page
    .getByTestId('file-input')
    .setInputFiles([
      imageFile('Shot 1.png', 0),
      imageFile('Shot 2.png', 1),
      imageFile('Shot 3.png', 0),
      imageFile('Shot 4.png', 1),
    ]);
  await expect(page.getByTestId('stage')).toBeVisible();

  await page.getByRole('button', { name: 'Side-by-Side' }).click();
  await expect(page.getByTestId('panes-control')).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Download for Windows' })).toHaveCount(0);
  await expect(page.locator('.side-layer')).toHaveCount(2);
  await expect(page.locator('.multi-pane-bar')).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Swap images' })).toBeVisible();

  // Also verify mobile landscape stays 2-pane without PANES or desktop-only Download for Windows.
  await page.setViewportSize({ width: 844, height: 390 });
  await expect(page.getByTestId('panes-control')).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Download for Windows' })).toHaveCount(0);
  await expect(page.locator('.side-layer')).toHaveCount(2);
  await expect(page.locator('.multi-pane-bar')).toHaveCount(0);
});
