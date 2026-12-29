import { expect, test } from '@playwright/test';
import { disableTestMotion, mockAdminApi } from './admin.fixtures';

test.beforeEach(async ({ page }) => {
  await disableTestMotion(page);
  await mockAdminApi(page);
});

for (const [panel, opener, detail] of [
  ['workflows', '.workflow-card-actions button', '.workflow-detail-graph'],
  ['tasks', '.task-title-row', '.task-detail'],
  ['sessions', '.sessions-detail-btn', '.session-expand-detail'],
] as const) {
  test(`${panel} details and actions fit after resizing with the sidebar`, async ({ page }) => {
    await page.goto(`/admin/?panel=${panel}&lang=zh-CN`);
    await page.locator(opener).first().click();
    await expect(page.locator(detail).first()).toBeVisible();
    for (const width of [1152, 768, 390, 320]) {
      await page.setViewportSize({ width, height: 900 });
      const clipped = await page.locator('#main-content').evaluate((main) => {
        const bounds = main.getBoundingClientRect();
        return main.scrollWidth > main.clientWidth + 1
          || document.documentElement.scrollWidth > window.innerWidth + 1
          || Array.from(main.querySelectorAll('button, input')).some((control) => {
            const rect = control.getBoundingClientRect();
            return rect.width > 0 && (rect.left < bounds.left - 1 || rect.right > bounds.right + 1);
          });
      });
      expect(clipped, `${panel} at ${width}px`).toBe(false);
    }
  });
}

for (const panel of ['activity', 'calls', 'memory']) {
  test(`${panel} keeps translated fields and actions visible on narrow screens`, async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto(`/admin/?panel=${panel}&lang=zh-CN`);
    const table = page.locator('.record-table').first();
    await expect(table.locator('tbody button').first()).toBeVisible();
    const row = table.locator('tbody tr').first();
    await expect(row).toHaveCSS('display', 'grid');
    const labels = await table.locator('th').allTextContents();
    const fields = await row.locator('td[data-label]').evaluateAll((cells) => cells.map((cell) => cell.getAttribute('data-label')));
    expect(fields.length).toBeGreaterThan(0);
    expect(labels).toEqual(expect.arrayContaining(fields));
    expect(await table.evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
    await page.setViewportSize({ width: 1920, height: 1080 });
    await expect(row).toHaveCSS('display', 'table-row');
  });
}

test('search and panel edges stay aligned on a wide display', async ({ page }) => {
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto('/admin/?panel=workflows');
  await expect(page.locator('.workflow-card').first()).toBeVisible();
  const search = await page.locator('.main-stage > .list-search-wrap').boundingBox();
  const panel = await page.locator('.workflows-panel').boundingBox();
  expect(search?.x).toBe(panel?.x);
  expect(search?.width).toBe(panel?.width);
});
