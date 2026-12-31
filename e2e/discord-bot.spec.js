import { expect, signUpAdmin, test } from './fixtures.js';

// Nothing here connects to Discord: the test copy has no bot token.
test('bot settings are saved, and a missing token is explained', async ({ page, app }) => {
	await signUpAdmin(page, app);
	await page.getByRole('link', { name: 'Discord Bot' }).click();
	const status = page.getByRole('status').first();
	await expect(status).toHaveText('Off');

	await page.getByRole('switch', { name: 'Bot' }).click();
	await expect(status).toHaveText('Error');
	await expect(page.getByText('DISCORD_BOT_TOKEN is not set').first()).toBeVisible();

	const ping = page.getByRole('switch', { name: '/ping' });
	const alerts = page.getByRole('switch', { name: 'New sign ups' });
	await ping.click();
	await expect(ping).not.toBeChecked();
	await alerts.click();
	await expect(alerts).toBeChecked();
	await page.reload();
	await expect(ping).not.toBeChecked();
	await expect(alerts).toBeChecked();

	await page.getByRole('switch', { name: 'Bot' }).click();
	await expect(status).toHaveText('Off');
	await expect(page.getByText('Turned off by mario.')).toBeVisible();
});
