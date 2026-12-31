import { defineConfig } from '@playwright/test';

export default defineConfig({
	testDir: '.',
	workers: 1,
	timeout: 60_000,
	expect: { timeout: 15_000 },
	forbidOnly: true,
	reporter: 'list',
	use: { channel: 'msedge', screenshot: 'only-on-failure' }
});
