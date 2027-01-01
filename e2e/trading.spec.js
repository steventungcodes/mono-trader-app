import { TRADIER_TEST_KEY, expect, signUp, signUpAdmin, test } from './fixtures.js';

// Tradier here is the stand-in from fixtures.js, never the real API.
test('explains a missing key, then shows the account once one is added', async ({ page, app }) => {
	await signUpAdmin(page, app);
	await page.getByRole('link', { name: 'Trading' }).click();
	await expect(page.getByRole('heading', { name: 'Trading' })).toBeVisible();
	await expect(page.getByText('Paper trading')).toBeVisible();
	await expect(page.getByRole('alert')).toHaveText('TRADIER_API_KEY is not set in the env file.');

	app.setEnv('TRADIER_API_KEY=wrong-key\n');
	await page.getByRole('button', { name: 'Refresh' }).click();
	await expect(page.getByRole('alert')).toContainText('Tradier rejected TRADIER_API_KEY');

	app.setEnv(`TRADIER_API_KEY=${TRADIER_TEST_KEY}\n`);
	await page.getByRole('button', { name: 'Refresh' }).click();
	await expect(page.getByRole('alert')).toBeHidden();
	await expect(page.getByText('VA0001')).toBeVisible();
	await expect(page.getByText('$12,500.00')).toBeVisible();
	const positions = page.getByRole('region', { name: 'Positions' });
	const orders = page.getByRole('region', { name: 'Recent orders' });
	await expect(positions.getByRole('row').nth(1)).toContainText('AAPL');
	await expect(orders.getByRole('row').nth(1)).toContainText('filled');

	app.setEnv(`TRADIER_API_KEY=${TRADIER_TEST_KEY}\nTRADIER_ENVIRONMENT=live\n`);
	await page.reload();
	await expect(page.getByText('Live trading')).toBeVisible();
});

test('is hidden from members', async ({ page }) => {
	await signUp(page, 'luigi');
	await expect(page.getByRole('heading', { name: 'Welcome, luigi' })).toBeVisible();
	await expect(page.getByRole('link', { name: 'Trading' })).toBeHidden();
	await page.goto('/trading');
	await expect(page.getByText('Only administrators can view this page.')).toBeVisible();
});
