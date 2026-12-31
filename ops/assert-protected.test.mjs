import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { test } from 'node:test';

const script = resolve(import.meta.dirname, 'assert-protected.ps1');
const USERS = '*S-1-5-32-545';

function setup(t) {
	const root = mkdtempSync(join(tmpdir(), 'mono-protected-'));
	t.after(() => rmSync(root, { recursive: true, force: true }));
	const folder = join(root, 'bin');
	const program = join(folder, 'program.exe');
	mkdirSync(folder);
	writeFileSync(program, '');
	return { root, folder, program };
}

const grant = (path, rights) => execFileSync('icacls', [path, '/grant', `${USERS}:${rights}`]);
const check = (program) =>
	spawnSync('pwsh', ['-NoProfile', '-Command', `. '${script}'; Assert-Protected '${program}'`], {
		encoding: 'utf8'
	});

test('accepts a program others can only read and run', (t) => {
	const { root, program } = setup(t);
	grant(root, '(OI)(CI)RX');
	const run = check(program);
	assert.equal(run.status, 0, run.stderr);
});

for (const [name, target, rights] of [
	['the program can be changed', 'program', 'M'],
	['files can be added beside it', 'folder', '(WD)'],
	['a parent folder can be swapped', 'root', '(DE)']
]) {
	test(`refuses when ${name} by other users`, (t) => {
		const paths = setup(t);
		grant(paths[target], rights);
		const run = check(paths.program);
		assert.notEqual(run.status, 0);
		assert.match(run.stderr, /Not safe to run as administrator/);
	});
}
