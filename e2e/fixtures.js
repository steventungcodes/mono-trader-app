// Gives every test its own copy of the site with an empty database.
import { test as base, expect } from '@playwright/test';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { existsSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { readFile } from 'node:fs/promises';
import { createServer, request } from 'node:http';
import { tmpdir } from 'node:os';
import { extname, join, resolve, sep } from 'node:path';
import { createInterface } from 'node:readline';
import { DatabaseSync } from 'node:sqlite';
import { createRunner } from '../remote/runner.mjs';

const root = resolve(import.meta.dirname, '..');
const site = join(root, 'frontend', 'build');
const backendExe = join(root, 'backend', 'target', 'debug', 'backend.exe');
const types = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.svg': 'image/svg+xml' };

export const PASSWORD = 'violet-tractor-mumbles-9';
export const REMOTE_SECRET = Buffer.from('12345678901234567890');

async function listen(server) {
	server.listen(0, 'localhost');
	await once(server, 'listening');
	return `http://localhost:${server.address().port}`;
}

/** Serves the built pages and forwards /api, as Caddy does in production. */
function webServer(apiPort) {
	return createServer(async (req, res) => {
		const path = decodeURIComponent(new URL(req.url, 'http://x').pathname);
		if (path.startsWith('/api/')) {
			const options = { host: '127.0.0.1', port: apiPort, path: req.url, method: req.method, headers: req.headers };
			const upstream = request(options, (reply) => {
				res.writeHead(reply.statusCode, reply.headers);
				reply.pipe(res);
			});
			upstream.on('error', () => res.writeHead(502).end());
			req.pipe(upstream);
			return;
		}
		const wanted = join(site, path === '/' ? 'index.html' : path);
		const file = [wanted, `${wanted}.html`].find((f) => f.startsWith(site + sep) && extname(f) && existsSync(f));
		if (!file) return void res.writeHead(404).end();
		res.writeHead(200, { 'Content-Type': types[extname(file)] ?? 'application/octet-stream' });
		res.end(await readFile(file));
	});
}

/** Stands in for Tradier's API. It accepts only TRADIER_TEST_KEY. */
export const TRADIER_TEST_KEY = 'test-tradier-key';

function fakeTradier() {
	const replies = {
		'/user/profile': { profile: { account: { account_number: 'VA0001', type: 'margin', status: 'active' } } },
		'/accounts/VA0001/balances': {
			balances: { total_equity: 12500, total_cash: 2500, market_value: 10000, margin: { stock_buying_power: 5000 } }
		},
		'/accounts/VA0001/positions': {
			positions: { position: { symbol: 'AAPL', quantity: 50, cost_basis: 9000, date_acquired: '2026-12-01T14:30:00.000Z' } }
		},
		'/accounts/VA0001/orders': {
			orders: {
				order: {
					id: 7,
					create_date: '2026-12-01T14:30:00.000Z',
					symbol: 'AAPL',
					side: 'buy',
					type: 'market',
					quantity: 50,
					avg_fill_price: 180,
					status: 'filled'
				}
			}
		}
	};
	return createServer((req, res) => {
		const reply = replies[new URL(req.url, 'http://x').pathname];
		if (req.headers.authorization !== `Bearer ${TRADIER_TEST_KEY}`) return void res.writeHead(401).end();
		if (!reply) return void res.writeHead(404).end();
		res.writeHead(200, { 'Content-Type': 'application/json' }).end(JSON.stringify(reply));
	});
}

export const test = base.extend({
	app: async ({}, use) => {
		const dir = mkdtempSync(join(tmpdir(), 'mono-e2e-'));
		const database = join(dir, 'app.db');
		writeFileSync(join(dir, 'remote.key'), 'test-key');
		const tradier = fakeTradier();
		const tradierUrl = await listen(tradier);
		const setEnv = (text) => writeFileSync(join(dir, '.env'), `TRADIER_API_URL=${tradierUrl}\n${text}`);
		setEnv('');

		const audit = [];
		const runner = createRunner({
			secret: REMOTE_SECRET,
			key: 'test-key',
			audit: (event, data) => audit.push({ event, ...data }),
			agent: {
				command: process.execPath,
				args: [join(root, 'remote', 'fake-agent.cjs')],
				cwd: dir
			}
		});
		const backend = spawn(backendExe, {
			env: {
				...process.env,
				DATABASE_PATH: database,
				BIND_ADDR: '127.0.0.1:0',
				ENV_FILE: join(dir, '.env'),
				REMOTE_KEY_FILE: join(dir, 'remote.key'),
				REMOTE_OWNER: 'mario',
				REMOTE_URL: await listen(runner)
			},
			stdio: ['ignore', 'pipe', 'inherit']
		});
		const [line] = await once(createInterface({ input: backend.stdout }), 'line');
		const web = webServer(Number(line.split(':').at(-1)));
		const url = await listen(web);

		await use({
			url,
			audit,
			/** Replaces the env file. TRADIER_API_URL always points at the stand-in. */
			setEnv,
			sql(statement) {
				const db = new DatabaseSync(database, { timeout: 5000 });
				db.exec(statement);
				db.close();
			}
		});

		for (const server of [web, runner, tradier]) {
			server.closeAllConnections();
			server.close();
		}
		const exited = once(backend, 'exit');
		backend.kill();
		await exited;
		rmSync(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
	},

	baseURL: async ({ app }, use) => use(app.url),

	/** Opens a separate browser, as if on another device. */
	newVisitor: async ({ browser, app }, use) => {
		const contexts = [];
		await use(async () => {
			const context = await browser.newContext({ baseURL: app.url });
			contexts.push(context);
			return context.newPage();
		});
		for (const context of contexts) await context.close();
	},

	// Any page crash or blocked script fails the test.
	page: async ({ page }, use) => {
		const problems = [];
		page.on('pageerror', (error) => problems.push(String(error)));
		page.on('console', (message) => {
			if (/content.security.policy/i.test(message.text())) problems.push(message.text());
		});
		await use(page);
		expect(problems).toEqual([]);
	}
});

export async function signUp(page, username, password = PASSWORD) {
	await page.goto('/signup');
	await page.getByLabel('Username').fill(username);
	await page.getByLabel('Password', { exact: true }).fill(password);
	await page.getByLabel('Confirm password').fill(password);
	await page.getByRole('button', { name: 'Create account' }).click();
}

export async function logIn(page, username, password = PASSWORD) {
	await page.goto('/login');
	await page.getByLabel('Username').fill(username);
	await page.getByLabel('Password').fill(password);
	await page.getByRole('button', { name: 'Log in' }).click();
}

export async function signUpAdmin(page, app, username = 'mario') {
	await signUp(page, username);
	await expect(page.getByRole('heading', { name: `Welcome, ${username}` })).toBeVisible();
	app.sql(`UPDATE users SET is_admin = 1 WHERE username = '${username}'`);
	await page.reload();
}

export { expect };
