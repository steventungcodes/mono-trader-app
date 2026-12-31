// Lets the Remote Code page drive Copilot on this machine.
//
// This runs with full access to the VM, so it does not trust the website: it
// checks the authenticator code itself, and the website's service account
// cannot read this folder. It listens on loopback only.
import { spawn } from 'node:child_process';
import { createHash, createHmac, randomBytes, timingSafeEqual } from 'node:crypto';
import { appendFileSync, readFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { join } from 'node:path';

const STEP_SECONDS = 30;
const IDLE_MS = 30 * 60_000;
const MAX_UNLOCK_MS = 8 * 60 * 60_000;
const AUTO_MS = 30 * 60_000;
const FAILURE_WINDOW_MS = 15 * 60_000;
const MAX_FAILURES = 5;
const MAX_PROMPT_CHARS = 20_000;
const MAX_BODY_BYTES = 128 * 1024;
// Each chat is a separate Copilot process using several hundred MB.
const MAX_CHATS = 4;
const MAX_ENTRIES = 300;
const MAX_OUTPUT_CHARS = 8_000;

export function totp(secret, step) {
	const counter = Buffer.alloc(8);
	counter.writeBigUInt64BE(BigInt(step));
	const mac = createHmac('sha1', secret).update(counter).digest();
	const number = mac.readUInt32BE(mac[19] & 15) & 0x7fffffff;
	return String(number % 1_000_000).padStart(6, '0');
}

const digest = (value) => createHash('sha256').update(String(value)).digest();
const same = (a, b) => timingSafeEqual(digest(a), digest(b));

class Refusal extends Error {
	constructor(status, message) {
		super(message);
		this.status = status;
	}
}

/** Decides who may use the agent. One unlock is valid at a time. */
class Gate {
	#secret;
	#audit;
	#failures = [];
	#lastStep = 0;
	#unlock = null;

	constructor(secret, audit) {
		this.#secret = secret;
		this.#audit = audit;
	}

	/** Throws unless `code` is current and has not been used before. */
	#verify(code, failureEvent) {
		const now = Date.now();
		this.#failures = this.#failures.filter((at) => at > now - FAILURE_WINDOW_MS);
		if (this.#failures.length >= MAX_FAILURES) {
			throw new Refusal(429, 'Too many wrong codes. Try again in 15 minutes.');
		}
		const current = Math.floor(now / 1000 / STEP_SECONDS);
		// One step either side allows for clock drift. A code works only once.
		const step = [current - 1, current, current + 1].find(
			(s) => s > this.#lastStep && same(totp(this.#secret, s), code)
		);
		if (step === undefined) {
			this.#failures.push(now);
			this.#audit(failureEvent);
			throw new Refusal(403, 'That code is not valid. Wait for a new one and try again.');
		}
		this.#lastStep = step;
		this.#failures = [];
	}

	unlock(code) {
		this.#verify(code, 'unlock_failed');
		const now = Date.now();
		const token = randomBytes(32).toString('hex');
		this.#unlock = { token, idleAt: now + IDLE_MS, endsAt: now + MAX_UNLOCK_MS, auto: new Map() };
		this.#audit('unlocked');
		return token;
	}

	/** Only actions extend the unlock; an open page that just polls does not. */
	check(token, isAction) {
		const now = Date.now();
		if (this.#unlock && now >= Math.min(this.#unlock.idleAt, this.#unlock.endsAt)) this.lock();
		if (!this.#unlock || !token || !same(token, this.#unlock.token)) {
			throw new Refusal(423, 'Locked. Enter a code from your authenticator app.');
		}
		if (isAction) this.#unlock.idleAt = now + IDLE_MS;
	}

	/** Approves everything in one chat for a while. Needs its own code, not just an unlock. */
	startAuto(chat, code) {
		this.#verify(code, 'auto_failed');
		this.#unlock.auto.set(chat, Date.now() + AUTO_MS);
		this.#audit('auto_on', { chat });
	}

	stopAuto(chat) {
		if (!this.autoUntil(chat)) return;
		this.#unlock.auto.delete(chat);
		this.#audit('auto_off', { chat });
	}

	/** When auto-approve ends for a chat, or null if it is off. It never outlives the unlock. */
	autoUntil(chat) {
		if (!this.#unlock) return null;
		const { idleAt, endsAt, auto } = this.#unlock;
		const until = Math.min(idleAt, endsAt, auto.get(chat) ?? 0);
		return Date.now() < until ? until : null;
	}

	lock() {
		this.#unlock = null;
		this.#audit('locked');
	}
}

/** One chat with its own Copilot process, over the Agent Client Protocol. */
class Agent {
	#options;
	#audit;
	#isAuto;
	#child = null;
	#session = null;
	#starting = null;
	#wantedModel = null;
	#calls = new Map();
	#nextId = 0;
	#entryId = 0;
	#approvals = new Map();
	entries = [];
	title = 'New chat';
	models = [];
	model = null;
	running = false;
	version = 1;

	constructor(options, audit, isAuto) {
		this.#options = options;
		this.#isAuto = isAuto;
		this.#audit = audit;
		// Started early so the models can be offered before the first prompt.
		this.#ready().catch(() => {});
	}

	get waiting() {
		return this.#approvals.size > 0;
	}

	state() {
		return {
			version: this.version,
			running: this.running,
			models: this.models,
			model: this.model,
			entries: this.entries,
			approvals: [...this.#approvals.values()].map(({ view }) => view)
		};
	}

	#add(kind, text, extra = {}) {
		this.entries.push({ id: ++this.#entryId, kind, text, ...extra });
		if (this.entries.length > MAX_ENTRIES) this.entries.shift();
		this.version++;
	}

	#write(message) {
		this.#child?.stdin.write(JSON.stringify({ jsonrpc: '2.0', ...message }) + '\n');
	}

	#call(method, params) {
		return new Promise((resolve, reject) => {
			const id = ++this.#nextId;
			this.#calls.set(id, { resolve, reject });
			this.#write({ id, method, params });
		});
	}

	async #ready() {
		if (this.#session) return;
		this.#starting ??= this.#start().finally(() => (this.#starting = null));
		try {
			await this.#starting;
		} catch (error) {
			this.#kill();
			throw error;
		}
	}

	async #start() {
		const { command, args, cwd } = this.#options;
		const child = spawn(command, args, {
			cwd,
			stdio: ['pipe', 'pipe', 'ignore'],
			windowsHide: true
		});
		this.#child = child;
		const ended = () => {
			if (this.#child !== child) return;
			this.#child = null;
			this.#session = null;
			this.#approvals.clear();
			for (const { reject } of this.#calls.values()) reject(new Error('Copilot stopped.'));
			this.#calls.clear();
			this.version++;
		};
		child.on('error', ended);
		child.on('exit', ended);
		child.stdin.on('error', () => {});
		let buffer = '';
		child.stdout.setEncoding('utf8').on('data', (chunk) => {
			if (this.#child !== child) return;
			buffer += chunk;
			const lines = buffer.split('\n');
			buffer = lines.pop();
			for (const line of lines) if (line.trim()) this.#receive(JSON.parse(line));
		});
		await this.#call('initialize', {
			protocolVersion: 1,
			clientInfo: { name: 'mono-trader-remote', version: '1' },
			clientCapabilities: {
				fs: { readTextFile: false, writeTextFile: false },
				terminal: false,
				_meta: { 'github.com/copilot': { interactive: true } }
			}
		});
		const session = await this.#call('session/new', { cwd, mcpServers: [] });
		this.#readModels(session.configOptions);
		if (this.#wantedModel) await this.#applyModel(session.sessionId, this.#wantedModel);
		this.#session = session.sessionId;
	}

	#readModels(options) {
		const option = options?.find((o) => o.id === 'model');
		if (!option) return;
		const seen = new Set();
		this.models = option.options
			.filter(({ value }) => !seen.has(value) && seen.add(value))
			.map(({ value, name, description }) => ({ id: value, name, description }));
		this.model = option.currentValue;
		this.version++;
	}

	async #applyModel(sessionId, value) {
		const params = { sessionId, configId: 'model', value };
		this.#readModels((await this.#call('session/set_config_option', params)).configOptions);
	}

	async setModel(value) {
		if (this.running) throw new Refusal(409, 'Copilot is still working. Stop it first.');
		if (!this.models.some((m) => m.id === value)) {
			throw new Refusal(400, 'That model is not available.');
		}
		try {
			await this.#ready();
			await this.#applyModel(this.#session, value);
		} catch {
			throw new Refusal(502, 'Copilot could not switch to that model.');
		}
		this.#wantedModel = value;
		this.#audit('model', { model: value });
	}

	#receive(message) {
		if (message.method === 'session/update') this.#update(message.params.update);
		else if (message.method === 'session/request_permission') this.#ask(message);
		else if (message.method) {
			if (message.id !== undefined) {
				this.#write({ id: message.id, error: { code: -32601, message: 'Not supported' } });
			}
		} else {
			const call = this.#calls.get(message.id);
			this.#calls.delete(message.id);
			if (message.error) call?.reject(new Error(message.error.message));
			else call?.resolve(message.result);
		}
	}

	#update(update) {
		if (update.sessionUpdate === 'config_option_update') {
			this.#readModels(update.configOptions);
		} else if (update.sessionUpdate === 'agent_message_chunk' && update.content.type === 'text') {
			const last = this.entries.at(-1);
			if (last?.kind === 'agent') {
				last.text += update.content.text;
				this.version++;
			} else this.#add('agent', update.content.text);
		} else if (update.sessionUpdate === 'tool_call') {
			this.#add('tool', update.title, { call: update.toolCallId, status: 'pending', output: '' });
		} else if (update.sessionUpdate === 'tool_call_update') {
			const entry = this.entries.find((e) => e.call === update.toolCallId);
			if (!entry) return;
			if (update.status) entry.status = update.status;
			const text = (update.content ?? [])
				.filter((c) => c.type === 'content' && c.content.type === 'text')
				.map((c) => c.content.text)
				.join('\n');
			if (text) entry.output = text.slice(-MAX_OUTPUT_CHARS);
			this.version++;
		}
	}

	#ask({ id, params }) {
		const { title, kind, rawInput, locations } = params.toolCall;
		// Shown and logged in full, so nothing can hide past a cut-off.
		const detail =
			rawInput?.command ?? rawInput?.diff ?? JSON.stringify(rawInput ?? locations ?? null, null, 2);
		const key = randomBytes(8).toString('hex');
		const option = (wanted) => params.options.find((o) => o.kind === wanted)?.optionId;
		const approval = {
			id,
			allow: option('allow_once'),
			deny: option('reject_once'),
			view: { id: key, title, kind, detail: String(detail) }
		};
		if (this.#isAuto()) {
			this.#audit('auto_allowed', approval.view);
			this.#answer(approval, approval.allow);
			return;
		}
		this.#approvals.set(key, approval);
		this.version++;
	}

	#answer({ id }, optionId) {
		const outcome = optionId ? { outcome: 'selected', optionId } : { outcome: 'cancelled' };
		this.#write({ id, result: { outcome } });
	}

	decide(key, allow) {
		const approval = this.#approvals.get(key);
		if (!approval) throw new Refusal(409, 'That request is no longer waiting.');
		this.#approvals.delete(key);
		this.version++;
		this.#audit(allow ? 'allowed' : 'denied', approval.view);
		this.#answer(approval, allow ? approval.allow : approval.deny);
	}

	prompt(text) {
		if (typeof text !== 'string' || !text.trim() || text.length > MAX_PROMPT_CHARS) {
			throw new Refusal(400, `Prompts must be 1-${MAX_PROMPT_CHARS} characters.`);
		}
		// Slash commands include /allow-all, which would turn approvals off.
		if (text.trim().startsWith('/')) {
			throw new Refusal(400, 'Slash commands are turned off here.');
		}
		if (this.running) throw new Refusal(409, 'Copilot is still working. Stop it first.');
		this.running = true;
		this.#audit('prompt', { text });
		if (!this.entries.some((e) => e.kind === 'user')) this.title = text.trim().slice(0, 60);
		this.#add('user', text);
		this.#run(text);
	}

	async #run(text) {
		try {
			await this.#ready();
			const { stopReason } = await this.#call('session/prompt', {
				sessionId: this.#session,
				prompt: [{ type: 'text', text }]
			});
			if (stopReason !== 'end_turn') this.#add('notice', `Stopped: ${stopReason}.`);
		} catch (error) {
			this.#add('notice', `Copilot could not finish: ${error.message}`);
		}
		this.running = false;
		this.version++;
	}

	stop() {
		this.#audit('stop');
		if (this.#session) this.#write({ method: 'session/cancel', params: { sessionId: this.#session } });
		for (const approval of this.#approvals.values()) this.#answer(approval, null);
		this.#approvals.clear();
		this.version++;
	}

	#kill() {
		const child = this.#child;
		this.#child = null;
		this.#session = null;
		this.#approvals.clear();
		child?.kill();
	}

	close() {
		this.#kill();
	}
}

async function readJson(req) {
	let size = 0;
	const chunks = [];
	for await (const chunk of req) {
		size += chunk.length;
		if (size > MAX_BODY_BYTES) throw new Refusal(413, 'That is too long.');
		chunks.push(chunk);
	}
	try {
		return JSON.parse(Buffer.concat(chunks).toString() || '{}') ?? {};
	} catch {
		throw new Refusal(400, 'Invalid request.');
	}
}

export function createRunner({ secret, key, audit, agent: agentOptions }) {
	const gate = new Gate(secret, audit);
	const chats = new Map();
	let lastChat = 0;

	function open() {
		if (chats.size >= MAX_CHATS) {
			throw new Refusal(409, `You can have ${MAX_CHATS} chats at once. Close one first.`);
		}
		const id = String(++lastChat);
		const log = (event, data) => audit(event, { chat: id, ...data });
		log('chat_opened');
		chats.set(id, new Agent(agentOptions, log, () => gate.autoUntil(id) !== null));
		return { chat: id };
	}

	function close(id) {
		const agent = find(id);
		if (agent.running) throw new Refusal(409, 'Copilot is still working. Stop it first.');
		gate.stopAuto(id);
		agent.close();
		chats.delete(id);
		audit('chat_closed', { chat: id });
		if (!chats.size) open();
	}

	function find(id) {
		const agent = chats.get(id);
		if (!agent) throw new Refusal(404, 'That chat was closed.');
		return agent;
	}

	/** Every chat in brief, and one in full unless the page already has it. */
	function overview(wanted, seen) {
		const id = chats.has(wanted) ? wanted : [...chats.keys()].at(-1);
		const agent = chats.get(id);
		const isCurrent = id === wanted && seen === agent.version;
		return {
			chats: [...chats].map(([id, { title, running, waiting }]) => ({
				id,
				title,
				running,
				waiting,
				autoUntil: gate.autoUntil(id)
			})),
			chat: { id, ...(isCurrent ? { version: seen } : agent.state()) }
		};
	}

	async function handle(req) {
		if (!same(req.headers['x-runner-key'] ?? '', key)) throw new Refusal(401, 'Not allowed.');
		const url = new URL(req.url, 'http://localhost');
		const token = req.headers['x-unlock-token'];
		const route = `${req.method} ${url.pathname}`;
		if (route === 'POST /unlock') {
			const unlocked = { token: gate.unlock((await readJson(req)).code ?? '') };
			if (!chats.size) open();
			return unlocked;
		}
		if (route === 'GET /state') {
			gate.check(token, false);
			return overview(url.searchParams.get('chat'), Number(url.searchParams.get('version')));
		}
		const actions = {
			'POST /open': () => open(),
			'POST /close': (body) => close(body.chat),
			'POST /model': (body) => find(body.chat).setModel(body.model),
			'POST /prompt': (body) => find(body.chat).prompt(body.text),
			'POST /decide': (body) => find(body.chat).decide(body.id, body.allow === true),
			'POST /stop': (body) => find(body.chat).stop(),
			'POST /auto': (body) => {
				find(body.chat);
				if (body.on === true) gate.startAuto(body.chat, body.code ?? '');
				else gate.stopAuto(body.chat);
			},
			'POST /lock': () => gate.lock()
		};
		if (!Object.hasOwn(actions, route)) throw new Refusal(404, 'Not found.');
		gate.check(token, true);
		return (await actions[route](await readJson(req))) ?? {};
	}

	const server = createServer(async (req, res) => {
		let status = 200;
		let body;
		try {
			body = await handle(req);
		} catch (error) {
			status = error instanceof Refusal ? error.status : 500;
			body = { error: error instanceof Refusal ? error.message : 'The helper had a problem.' };
			if (status === 500) audit('error', { message: String(error) });
		}
		res.writeHead(status, { 'Content-Type': 'application/json' }).end(JSON.stringify(body));
	});
	server.on('close', () => chats.forEach((agent) => agent.close()));
	return server;
}

if (import.meta.main) {
	const dir = import.meta.dirname;
	const config = JSON.parse(readFileSync(join(dir, 'config.json'), 'utf8'));
	const audit = (event, data = {}) => {
		const line = JSON.stringify({ at: new Date().toISOString(), event, ...data });
		appendFileSync(join(dir, 'audit.log'), line + '\n');
	};
	createRunner({
		secret: Buffer.from(config.totpSecretHex, 'hex'),
		key: config.key,
		audit,
		agent: { command: config.copilot, args: ['--acp'], cwd: config.projectDir }
	}).listen(3003, '127.0.0.1', () => audit('started'));
}
