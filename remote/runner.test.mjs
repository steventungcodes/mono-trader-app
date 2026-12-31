import assert from 'node:assert/strict';
import { once } from 'node:events';
import { join } from 'node:path';
import { test } from 'node:test';
import { createRunner, totp } from './runner.mjs';

const secret = Buffer.from('12345678901234567890');
const step = () => Math.floor(Date.now() / 30_000);

async function start(t) {
	const log = [];
	const server = createRunner({
		secret,
		key: 'k',
		audit: (event, data) => log.push({ event, ...data }),
		agent: { command: process.execPath, args: [join(import.meta.dirname, 'fake-agent.cjs')], cwd: process.cwd() }
	}).listen(0, '127.0.0.1');
	await once(server, 'listening');
	t.after(() => {
		server.closeAllConnections();
		server.close();
	});
	const call = async (method, path, { body, token = '', key = 'k' } = {}) => {
		const res = await fetch(`http://127.0.0.1:${server.address().port}${path}`, {
			method,
			headers: { 'x-runner-key': key, 'x-unlock-token': token },
			body: body && JSON.stringify(body)
		});
		return { status: res.status, body: await res.json() };
	};
	const unlock = (at = step()) => call('POST', '/unlock', { body: { code: totp(secret, at) } });
	const until = async (token, ready, chat = '1') => {
		for (let i = 0; i < 100; i++) {
			const { body } = await call('GET', `/state?chat=${chat}`, { token });
			if (ready(body.chat)) return body.chat;
			await new Promise((r) => setTimeout(r, 50));
		}
		assert.fail('timed out');
	};
	return { call, unlock, until, log };
}

test('codes match RFC 6238', () => {
	assert.equal(totp(secret, Math.floor(59 / 30)), '287082');
	assert.equal(totp(secret, Math.floor(1111111109 / 30)), '081804');
});

test('nothing works without the key and a current unlock', async (t) => {
	const { call, unlock } = await start(t);
	assert.equal((await call('POST', '/unlock', { key: 'wrong' })).status, 401);
	for (const [method, path] of [
		['GET', '/state'],
		['POST', '/prompt'],
		['POST', '/decide'],
		['POST', '/stop'],
		['POST', '/auto'],
		['POST', '/open'],
		['POST', '/close'],
		['POST', '/model']
	]) {
		assert.equal((await call(method, path)).status, 423, path);
	}
	const { token } = (await unlock()).body;
	assert.equal((await call('GET', '/state', { token })).status, 200);
	await call('POST', '/lock', { token });
	assert.equal((await call('GET', '/state', { token })).status, 423);
});

test('codes are single use and guessing is cut off', async (t) => {
	const { call, unlock } = await start(t);
	const at = step();
	assert.equal((await unlock(at)).status, 200);
	assert.equal((await unlock(at)).status, 403);
	for (let i = 0; i < 4; i++) {
		assert.equal((await call('POST', '/unlock', { body: { code: 'nope' } })).status, 403);
	}
	assert.equal((await unlock(at + 1)).status, 429);
});

test('one code lasts an hour, however much the page is used', async (t) => {
	t.mock.timers.enable({ apis: ['Date'], now: Date.now() });
	const { call, unlock } = await start(t);
	const { token } = (await unlock()).body;
	t.mock.timers.tick(59 * 60_000);
	assert.equal((await call('POST', '/open', { token })).status, 200);
	t.mock.timers.tick(2 * 60_000);
	assert.equal((await call('GET', '/state', { token })).status, 423);
});

test('commands wait for a decision, which is applied once and logged', async (t) => {
	const { call, unlock, until, log } = await start(t);
	const { token } = (await unlock()).body;
	for (const [allow, expected] of [
		[true, 'chose yes'],
		[false, 'chose no']
	]) {
		await call('POST', '/prompt', { token, body: { chat: '1', text: 'go' } });
		const waiting = await until(token, (s) => s.approvals.length);
		assert.equal(waiting.approvals[0].detail, 'whoami');
		assert.equal((await call('POST', '/prompt', { token, body: { chat: '1', text: 'x' } })).status, 409);
		const { id } = waiting.approvals[0];
		assert.equal((await call('POST', '/decide', { token, body: { chat: '1', id, allow } })).status, 200);
		assert.equal((await call('POST', '/decide', { token, body: { chat: '1', id, allow } })).status, 409);
		const done = await until(token, (s) => !s.running);
		assert.equal(done.entries.at(-1).text, expected);
	}
	assert.deepEqual(
		log.map((l) => l.event),
		['unlocked', 'chat_opened', 'prompt', 'allowed', 'prompt', 'denied']
	);
});

test('stop cancels a waiting command, and slash commands are refused', async (t) => {
	const { call, unlock, until } = await start(t);
	const { token } = (await unlock()).body;
	const slash = await call('POST', '/prompt', { token, body: { chat: '1', text: ' /allow-all on' } });
	assert.equal(slash.status, 400);
	await call('POST', '/prompt', { token, body: { chat: '1', text: 'go' } });
	await until(token, (s) => s.approvals.length);
	await call('POST', '/stop', { token, body: { chat: '1' } });
	const done = await until(token, (s) => !s.running);
	assert.equal(done.approvals.length, 0);
	assert.equal(done.entries.at(-1).text, 'Stopped: cancelled.');
});

test('auto-approve needs no second code, is logged and ends with the unlock', async (t) => {
	t.mock.timers.enable({ apis: ['Date'], now: Date.now() });
	const { call, unlock, until, log } = await start(t);
	let { token } = (await unlock()).body;
	const auto = (on) => call('POST', '/auto', { token, body: { chat: '1', on } });
	const isOn = async () => (await call('GET', '/state', { token })).body.chats[0].auto;
	const runs = async () => {
		await call('POST', '/prompt', { token, body: { chat: '1', text: 'go' } });
		const state = await until(token, (s) => !s.running || s.approvals.length);
		return state.approvals.length ? 'asks' : state.entries.at(-1).text;
	};
	const stop = async () => {
		await call('POST', '/stop', { token, body: { chat: '1' } });
		await until(token, (s) => !s.running);
	};

	assert.equal(await isOn(), false);
	assert.equal((await auto(true)).status, 200);
	assert.equal(await runs(), 'chose yes');
	assert.equal(log.at(-1).event, 'auto_allowed');
	assert.equal(log.at(-1).detail, 'whoami');
	await auto(false);
	assert.equal(await runs(), 'asks');
	await stop();

	// Neither the hour ending nor locking leaves it on for the next unlock.
	for (const end of [
		() => t.mock.timers.tick(61 * 60_000),
		() => call('POST', '/lock', { token })
	]) {
		await auto(true);
		assert.equal(await isOn(), true);
		await end();
		assert.equal((await auto(true)).status, 423);
		t.mock.timers.tick(60_000);
		token = (await unlock()).body.token;
		assert.equal(await isOn(), false);
	}
	assert.equal(await runs(), 'asks');
});

test('work still running when the hour ends waits for approval', async (t) => {
	t.mock.timers.enable({ apis: ['Date'], now: Date.now() });
	const { call, unlock, until } = await start(t);
	let { token } = (await unlock()).body;
	await until(token, (s) => s.models.length);
	await call('POST', '/auto', { token, body: { chat: '1', on: true } });
	await call('POST', '/prompt', { token, body: { chat: '1', text: 'go slowly' } });
	t.mock.timers.tick(61 * 60_000);
	await new Promise((r) => setTimeout(r, 600));
	token = (await unlock()).body.token;
	const state = await until(token, (s) => s.approvals.length || !s.running);
	assert.equal(state.approvals.length, 1);
});

test('chats run side by side with their own models and auto-approve', async (t) => {
	const { call, unlock, until } = await start(t);
	const { token } = (await unlock()).body;
	const post = (path, body) => call('POST', path, { token, body });
	const { chat } = (await post('/open')).body;
	assert.equal(chat, '2');

	const { models } = await until(token, (s) => s.models.length, chat);
	assert.deepEqual(models.map((m) => m.id), ['auto', 'small']);
	await until(token, (s) => s.models.length, '1');
	assert.equal((await post('/model', { chat, model: 'nope' })).status, 400);
	assert.equal((await post('/model', { chat, model: 'small' })).status, 200);
	for (const [id, expected] of [
		['1', 'using auto'],
		['2', 'using small']
	]) {
		await post('/prompt', { chat: id, text: 'which model?' });
		const done = await until(token, (s) => s.entries.length > 1 && !s.running, id);
		assert.equal(done.entries.at(-1).text, expected);
	}

	assert.equal((await post('/auto', { chat, on: true })).status, 200);
	await post('/prompt', { chat: '1', text: 'go' });
	await post('/prompt', { chat, text: 'go' });
	const other = await until(token, (s) => s.entries.length > 3 && !s.running, chat);
	assert.equal(other.entries.at(-1).text, 'chose yes');
	assert.equal((await until(token, (s) => s.approvals.length)).running, true);

	assert.equal((await post('/close', { chat: '1' })).status, 409, 'closed while working');
	assert.equal((await post('/close', { chat })).status, 200);
	assert.equal((await post('/prompt', { chat, text: 'go' })).status, 404);
	for (let i = 0; i < 3; i++) assert.equal((await post('/open')).status, 200);
	assert.equal((await post('/open')).status, 409, 'went over the limit');
});
