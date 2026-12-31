import { expect, test } from '@playwright/test';

test('experiment controls align with the fields and keep metrics in view', async ({ page }) => {
  await page.setViewportSize({ width: 1152, height: 960 });
  await page.goto('/admin/?panel=experiments');
  const panel = page.locator('.experiments-panel');
  await expect(panel.locator('.experiment-trace-row')).toHaveCount(3);
  const firstRow = panel.locator('.experiment-scenario select, .experiment-status-options label, .experiment-range input');
  const bounds = await firstRow.evaluateAll((elements) => elements.map((element) => {
    const { top, height } = element.getBoundingClientRect();
    return [Math.round(top), Math.round(height)];
  }));
  expect(bounds).toHaveLength(5);
  expect(bounds.every(([top, height]) => top === bounds[0][0] && height === bounds[0][1])).toBe(true);
  for (const width of [1152, 1440, 1920, 820, 390, 320]) {
    await page.setViewportSize({ width, height: 960 });
    const overflow = await panel.locator('.experiment-monitor, .experiment-trace-workspace, .experiment-trace-kpis, .experiment-trace-table-wrap')
      .evaluateAll((elements) => elements.filter((element) => element.scrollWidth > element.clientWidth).map((element) => element.className));
    expect(overflow, `Overflow at ${width}px`).toEqual([]);
  }
});

test('narrow screens show results immediately and retain filters when collapsed', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto('/admin/?panel=experiments');
  const panel = page.locator('.experiments-panel');
  const rows = panel.locator('.experiment-trace-row');
  const filters = panel.getByRole('button', { name: 'Trace filters' });
  await expect(rows.first()).toBeInViewport();
  await filters.click();
  await panel.getByRole('checkbox', { name: 'OK' }).uncheck();
  await filters.click();
  await expect(rows).toHaveCount(1);
  await panel.getByRole('button', { name: 'Reset' }).click();
  await expect(rows).toHaveCount(3);
  await panel.getByRole('button', { name: 'Runs & evidence' }).click();
  await expect(panel.locator('.experiment-run-judge')).toBeVisible();
});
