// Stands in for Copilot in tests: asks for approval, then reports the decision.
const send = (m) => console.log(JSON.stringify({ jsonrpc: '2.0', ...m }));
const say = (text) =>
	send({
		method: 'session/update',
		params: { update: { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text } } }
	});
let prompt;
let model = 'auto';
const configOptions = () => [
	{
		id: 'model',
		currentValue: model,
		options: [
			{ value: 'auto', name: 'Auto', description: 'Picks for you' },
			{ value: 'auto', name: 'Auto', description: 'Listed twice, as Copilot does' },
			{ value: 'small', name: 'Small', description: 'Low cost' }
		]
	}
];
const finish = (stopReason) => send({ id: prompt, result: { stopReason } });

require('node:readline')
	.createInterface({ input: process.stdin })
	.on('line', (line) => {
		const m = JSON.parse(line);
		if (m.method === 'initialize') send({ id: m.id, result: {} });
		if (m.method === 'session/new') send({ id: m.id, result: { sessionId: 's', configOptions: configOptions() } });
		if (m.method === 'session/set_config_option' && m.params.configId === 'model') {
			model = m.params.value;
			send({ id: m.id, result: { configOptions: configOptions() } });
		}
		if (m.method === 'session/prompt') {
			prompt = m.id;
			if (m.params.prompt[0].text === 'which model?') {
				say(`using ${model}`);
				return finish('end_turn');
			}
			const slowly = m.params.prompt[0].text === 'go slowly';
			const ask = {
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
			};
			setTimeout(() => send(ask), slowly ? 300 : 0);
		}
		if (m.id === 'ask' && m.result.outcome.optionId) {
			say('chose ');
			say(m.result.outcome.optionId);
			finish('end_turn');
		}
		if (m.method === 'session/cancel') finish('cancelled');
	});
