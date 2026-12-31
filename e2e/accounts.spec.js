import { PASSWORD, expect, logIn, signUp, test } from './fixtures.js';

test('sign up, stay signed in, log out and log back in', async ({ page, context }) => {
	await page.goto('/');
	await expect(page).toHaveURL(/\/login$/);

	await signUp(page, 'luigi');
	const welcome = page.getByRole('heading', { name: 'Welcome, luigi' });
	await expect(welcome).toBeVisible();
	const [cookie] = await context.cookies();
	expect(cookie).toMatchObject({ httpOnly: true, secure: true, sameSite: 'Strict' });
	await page.reload();
	await expect(welcome).toBeVisible();

	await page.getByRole('button', { name: 'Log out' }).click();
	await expect(page).toHaveURL(/\/login$/);
	await logIn(page, 'luigi', 'not-the-password');
	await expect(page.getByRole('alert')).toHaveText('Incorrect username or password.');
	await logIn(page, 'luigi');
	await expect(welcome).toBeVisible();
});

test('sign up explains what is wrong', async ({ page }) => {
	await page.goto('/signup');
	await page.getByLabel('Username').fill('luigi');
	await page.getByLabel('Password', { exact: true }).fill(PASSWORD);
	await page.getByLabel('Confirm password').fill('something-else-entirely');
	await page.getByRole('button', { name: 'Create account' }).click();
	await expect(page.getByRole('alert')).toHaveText('Passwords do not match.');

	await signUp(page, 'luigi', 'password12345');
	await expect(page.getByRole('alert')).toContainText('too easy to guess');
});

test('changing a password signs out other devices', async ({ page, newVisitor }) => {
	await signUp(page, 'luigi');
	await expect(page.getByRole('heading', { name: 'Welcome, luigi' })).toBeVisible();
	const phone = await newVisitor();
	await logIn(phone, 'luigi');
	await expect(phone.getByRole('heading', { name: 'Welcome, luigi' })).toBeVisible();

	await page.getByRole('link', { name: 'Account' }).click();
	await page.getByLabel('Current password').fill(PASSWORD);
	await page.getByLabel('New password', { exact: true }).fill('copper-lantern-wobbles-4');
	await page.getByLabel('Confirm new password').fill('copper-lantern-wobbles-4');
	await page.getByRole('button', { name: 'Change password' }).click();
	await expect(page.getByRole('status')).toContainText('Password changed');

	await phone.reload();
	await expect(phone).toHaveURL(/\/login$/);
	await logIn(phone, 'luigi', 'copper-lantern-wobbles-4');
	await expect(phone.getByRole('heading', { name: 'Welcome, luigi' })).toBeVisible();
});
