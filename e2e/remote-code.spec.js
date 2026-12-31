import { totp } from '../remote/runner.mjs';
import { REMOTE_SECRET, expect, signUpAdmin, test } from './fixtures.js';

const code = () => totp(REMOTE_SECRET, Math.floor(Date.now() / 30_000));

test('only the owner can open it, even among admins', async ({ page, app }) => {
	await signUpAdmin(page, app, 'luigi');
	await expect(page.getByRole('link', { name: 'User management' })).toBeVisible();
	await expect(page.getByRole('link', { name: 'Remote Code' })).toBeHidden();
	await page.goto('/remote-code');
	await expect(page.getByRole('alert')).toHaveText('Only the site owner can use this page.');
});

test('unlock, approve one command, deny another, and lock', async ({ page, app }) => {
	await signUpAdmin(page, app);
	await page.getByRole('link', { name: 'Remote Code' }).click();
	await page.getByLabel('Authenticator code').fill('wrong');
	await page.getByRole('button', { name: 'Unlock' }).click();
	await expect(page.getByRole('alert')).toContainText('not valid');
	await page.getByLabel('Authenticator code').fill(code());
	await page.getByRole('button', { name: 'Unlock' }).click();

	for (const [button, reply] of [
		['Allow once', 'chose yes'],
		['Deny', 'chose no']
	]) {
		await page.getByLabel('Prompt').fill('go');
		await page.getByRole('button', { name: 'Send' }).click();
		await expect(page.getByRole('heading', { name: 'Run this command?' })).toBeVisible();
		await expect(page.getByText('whoami')).toBeVisible();
		await page.getByRole('button', { name: button }).click();
		await expect(page.getByText(reply)).toBeVisible();
	}

	await page.getByRole('button', { name: 'Lock' }).click();
	await expect(page.getByLabel('Authenticator code')).toBeVisible();
	await page.reload();
	await expect(page.getByLabel('Authenticator code')).toBeVisible();
	expect(app.audit.map((entry) => entry.event)).toEqual([
		'unlock_failed',
		'unlocked',
		'prompt',
		'allowed',
		'prompt',
		'denied',
		'locked'
	]);
});

test('auto-approve runs commands without asking until turned off', async ({ page, app }) => {
	await signUpAdmin(page, app);
	await page.goto('/remote-code');
	const step = Math.floor(Date.now() / 30_000);
	await page.getByLabel('Authenticator code').fill(totp(REMOTE_SECRET, step));
	await page.getByRole('button', { name: 'Unlock' }).click();

	await page.getByRole('button', { name: 'Auto-approve everything' }).click();
	await page.getByLabel('New authenticator code').fill(totp(REMOTE_SECRET, step));
	await page.getByRole('button', { name: 'Turn on' }).click();
	await expect(page.getByRole('alert')).toContainText('not valid');
	await page.getByLabel('New authenticator code').fill(totp(REMOTE_SECRET, step + 1));
	await page.getByRole('button', { name: 'Turn on' }).click();
	await expect(page.getByText('Auto-approve is on')).toBeVisible();

	await page.getByLabel('Prompt').fill('go');
	await page.getByRole('button', { name: 'Send' }).click();
	await expect(page.getByText('chose yes')).toBeVisible();
	expect(app.audit.at(-1)).toMatchObject({ event: 'auto_allowed', detail: 'whoami' });

	await page.getByRole('button', { name: 'Turn off' }).click();
	await expect(page.getByText('Auto-approve is on')).toBeHidden();
	await page.getByLabel('Prompt').fill('go again');
	await page.getByRole('button', { name: 'Send' }).click();
	await expect(page.getByRole('heading', { name: 'Run this command?' })).toBeVisible();
});
