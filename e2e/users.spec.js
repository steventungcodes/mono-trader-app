import { expect, logIn, signUp, signUpAdmin, test } from './fixtures.js';

test('regular users cannot see or open admin pages', async ({ page }) => {
	await signUp(page, 'luigi');
	await expect(page.getByRole('heading', { name: 'Welcome, luigi' })).toBeVisible();
	await expect(page.getByRole('navigation').getByRole('link')).toHaveText(['Home', 'Account']);
	for (const path of ['/users', '/discord-bot']) {
		await page.goto(path);
		await expect(page.getByText('Only administrators can view this page.')).toBeVisible();
	}
	await page.goto('/remote-code');
	await expect(page.getByRole('alert')).toHaveText('Administrator access required.');
});

test.describe('as an admin', () => {
	let user;
	let row;

	test.beforeEach(async ({ page, app, newVisitor }) => {
		user = await newVisitor();
		await signUp(user, 'luigi');
		await expect(user.getByRole('heading', { name: 'Welcome, luigi' })).toBeVisible();
		await signUpAdmin(page, app);
		await page.getByRole('link', { name: 'User management' }).click();
		row = page.getByRole('row').filter({ hasText: 'luigi' });
		await expect(row).toBeVisible();
	});

	const manage = async (page, item) => {
		page.once('dialog', (dialog) => dialog.accept());
		await page.getByRole('button', { name: 'Manage luigi' }).click();
		await page.getByRole('menuitem', { name: item }).click();
	};

	test('roles can be created, assigned and deleted', async ({ page }) => {
		// Markup in a name must show as plain text.
		const name = '<b>Trader</b>';
		await page.getByLabel('New role').fill(name);
		await page.getByRole('button', { name: 'Create' }).click();
		await expect(page.getByRole('list', { name: 'All roles' })).toContainText(name);

		await page.getByRole('button', { name: 'Manage luigi' }).click();
		await page.getByRole('menuitemcheckbox', { name }).click();
		await expect(row).toContainText(name);
		await page.keyboard.press('Escape');
		await page.reload();
		await expect(row).toContainText(name);

		page.once('dialog', (dialog) => dialog.accept());
		await page.getByRole('button', { name: `Delete role ${name}` }).click();
		await expect(row).toContainText('None');
	});

	test('admin rights can be given and removed, but not your own', async ({ page }) => {
		await manage(page, 'Make admin');
		await expect(row.getByText('Admin', { exact: true })).toBeVisible();
		await manage(page, 'Remove admin');
		await expect(row.getByText('Admin', { exact: true })).toBeHidden();

		await page.getByRole('button', { name: 'Manage mario' }).click();
		await expect(page.getByRole('menuitem')).toHaveText(['Sign out everywhere']);
	});

	test('a reset password must be changed at the next login', async ({ page }) => {
		await manage(page, 'Reset password');
		const temporary = await page.locator('code').textContent();
		await user.reload();
		await expect(user).toHaveURL(/\/login$/);
		await logIn(user, 'luigi', temporary);
		await expect(user).toHaveURL(/\/account$/);
		await user.goto('/');
		await expect(user).toHaveURL(/\/account$/);
	});

	test('a deleted account is signed out and cannot log in', async ({ page }) => {
		await manage(page, 'Delete account');
		await expect(row).toBeHidden();
		await user.reload();
		await expect(user).toHaveURL(/\/login$/);
		await logIn(user, 'luigi');
		await expect(user.getByRole('alert')).toHaveText('Incorrect username or password.');
	});

	test('sign up can be closed and reopened', async ({ page, newVisitor }) => {
		const visitor = await newVisitor();
		const signUps = page.getByRole('switch', { name: 'Allow new sign ups' });
		await signUps.click();
		await expect(page.getByText('Nobody can create an account.')).toBeVisible();
		await visitor.goto('/signup');
		await expect(visitor.getByText('Sign up is currently closed.')).toBeVisible();
		await signUps.click();
		await expect(page.getByText('Anyone can create an account.')).toBeVisible();
		await visitor.reload();
		await expect(visitor.getByLabel('Username')).toBeVisible();
	});
});
