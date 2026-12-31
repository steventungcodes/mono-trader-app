import assert from 'node:assert/strict';
import { once } from 'node:events';
import { test } from 'node:test';
import { createRunner, totp } from './runner.mjs';

const secret = Buffer.from('12345678901234567890');
const step = () => Math.floor(Date.now() / 30_000);

// Stands in for Copilot: asks for approval, then reports what was decided.
const fakeAgent = `
	const send = (m) => console.log(JSON.stringify({ jsonrpc: '2.0', ...m }));
	const say = (text) => send({ method: 'session/update', params: { update: {
		sessionUpdate: 'agent_message_chunk', content: { type: 'text', text } } } });
	let prompt;
	const finish = (stopReason) => { send({ id: prompt, result: { stopReason } }); };
	require('readline').createInterface({ input: process.stdin }).on('line', (line) => {
		const m = JSON.parse(line);
		if (m.method === 'initialize') send({ id: m.id, result: {} });
		if (m.method === 'session/new') send({ id: m.id, result: { sessionId: 's' } });
		if (m.method === 'session/prompt') {
			prompt = m.id;
			send({ id: 'ask', method: 'session/request_permission', params: {
				toolCall: { title: 'run', kind: 'execute', rawInput: { command: 'whoami' } },
				options: [{ optionId: 'forever', kind: 'allow_always' },
					{ optionId: 'yes', kind: 'allow_once' }, { optionId: 'no', kind: 'reject_once' }] } });
		}
		if (m.id === 'ask' && m.result.outcome.optionId) {
			say('chose '); say(m.result.outcome.optionId); finish('end_turn');
		}
		if (m.method === 'session/cancel') finish('cancelled');
	});`;

async function start(t) {
	const log = [];
	const server = createRunner({
		secret,
		key: 'k',
		audit: (event, data) => log.push({ event, ...data }),
		agent: { command: process.execPath, args: ['-e', fakeAgent], cwd: process.cwd() }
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
	const until = async (token, ready) => {
		for (let i = 0; i < 100; i++) {
			const { body } = await call('GET', '/state', { token });
			if (ready(body)) return body;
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
		['POST', '/reset']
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

test('unlock expires when idle, and polling does not extend it', async (t) => {
	t.mock.timers.enable({ apis: ['Date'], now: Date.now() });
	const { call, unlock } = await start(t);
	const { token } = (await unlock()).body;
	t.mock.timers.tick(29 * 60_000);
	assert.equal((await call('GET', '/state', { token })).status, 200);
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
		await call('POST', '/prompt', { token, body: { text: 'go' } });
		const waiting = await until(token, (s) => s.approvals.length);
		assert.equal(waiting.approvals[0].detail, 'whoami');
		assert.equal((await call('POST', '/prompt', { token, body: { text: 'x' } })).status, 409);
		const { id } = waiting.approvals[0];
		assert.equal((await call('POST', '/decide', { token, body: { id, allow } })).status, 200);
		assert.equal((await call('POST', '/decide', { token, body: { id, allow } })).status, 409);
		const done = await until(token, (s) => !s.running);
		assert.equal(done.entries.at(-1).text, expected);
	}
	assert.deepEqual(
		log.map((l) => l.event),
		['unlocked', 'prompt', 'allowed', 'prompt', 'denied']
	);
});

test('stop cancels a waiting command, and slash commands are refused', async (t) => {
	const { call, unlock, until } = await start(t);
	const { token } = (await unlock()).body;
	const slash = await call('POST', '/prompt', { token, body: { text: ' /allow-all on' } });
	assert.equal(slash.status, 400);
	await call('POST', '/prompt', { token, body: { text: 'go' } });
	await until(token, (s) => s.approvals.length);
	await call('POST', '/stop', { token });
	const done = await until(token, (s) => !s.running);
	assert.equal(done.approvals.length, 0);
	assert.equal(done.entries.at(-1).text, 'Stopped: cancelled.');
});
