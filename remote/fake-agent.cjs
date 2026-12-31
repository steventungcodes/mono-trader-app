// Stands in for Copilot in tests: asks for approval, then reports the decision.
const send = (m) => console.log(JSON.stringify({ jsonrpc: '2.0', ...m }));
const say = (text) =>
	send({
		method: 'session/update',
		params: { update: { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text } } }
	});
let prompt;
const finish = (stopReason) => send({ id: prompt, result: { stopReason } });

require('node:readline')
	.createInterface({ input: process.stdin })
	.on('line', (line) => {
		const m = JSON.parse(line);
		if (m.method === 'initialize') send({ id: m.id, result: {} });
		if (m.method === 'session/new') send({ id: m.id, result: { sessionId: 's' } });
		if (m.method === 'session/prompt') {
			prompt = m.id;
			send({
				id: 'ask',
				method: 'session/request_permission',
				params: {
					toolCall: { title: 'run', kind: 'execute', rawInput: { command: 'whoami' } },
					options: [
						{ optionId: 'forever', kind: 'allow_always' },
						{ optionId: 'yes', kind: 'allow_once' },
						{ optionId: 'no', kind: 'reject_once' }
					]
				}
			});
		}
		if (m.id === 'ask' && m.result.outcome.optionId) {
			say('chose ');
			say(m.result.outcome.optionId);
			finish('end_turn');
		}
		if (m.method === 'session/cancel') finish('cancelled');
	});
