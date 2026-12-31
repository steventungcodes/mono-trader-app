// Creates the authenticator key. Run by setup-remote.ps1 in the user's terminal.
import { randomBytes } from 'node:crypto';
import { writeFileSync } from 'node:fs';
import { createInterface } from 'node:readline/promises';
import { totp } from './runner.mjs';

const [configFile, keyFile, projectDir, copilot] = process.argv.slice(2);

const secret = randomBytes(20);
const bits = [...secret].map((b) => b.toString(2).padStart(8, '0')).join('');
const base32 = bits.match(/.{5}/g).map((b) => 'ABCDEFGHIJKLMNOPQRSTUVWXYZ234567'[parseInt(b, 2)]);

console.log('\nIn your authenticator app, add an account by entering a setup key:');
console.log('  Name:  Mono Trader Remote');
console.log(`  Key:   ${base32.join('').match(/.{4}/g).join(' ')}`);
console.log('  Type:  Time based\n');
console.log('Anyone with this key can control the VM. Do not share or screenshot it.\n');

const input = createInterface({ input: process.stdin, output: process.stdout });
for (;;) {
	const code = (await input.question('Enter the 6-digit code it shows: ')).replace(/\s/g, '');
	const step = Math.floor(Date.now() / 30_000);
	if ([step - 1, step, step + 1].some((s) => totp(secret, s) === code)) break;
	console.log('That does not match. Check the key and try the next code.');
}
input.close();

const key = randomBytes(32).toString('hex');
const config = { totpSecretHex: secret.toString('hex'), key, projectDir, copilot };
writeFileSync(configFile, JSON.stringify(config));
writeFileSync(keyFile, key);
console.clear();
console.log('Authenticator confirmed.');
