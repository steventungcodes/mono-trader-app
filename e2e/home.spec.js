import { expect, signUp, signUpAdmin, test } from './fixtures.js';

const introduced = (page) => page.getByRole('region', { name: 'Pages' }).getByRole('heading');

test('introduces only the pages a member can open', async ({ page }) => {
	await signUp(page, 'luigi');
	await expect(introduced(page)).toHaveText(['Account']);
});

test('introduces admin and owner pages to the owner', async ({ page, app }) => {
	await signUpAdmin(page, app);
	await expect(introduced(page)).toHaveText([
		'User management',
		'Discord Bot',
		'Trading',
		'Remote Code',
		'Account'
	]);
});
