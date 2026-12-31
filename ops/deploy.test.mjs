import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { copyFileSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { test } from 'node:test';

// The copy has no frontend folder, so it could not deploy anything even if the
// check were missing.
test('refuses to deploy uncommitted work', (t) => {
	const dir = mkdtempSync(join(tmpdir(), 'mono-deploy-'));
	t.after(() => rmSync(dir, { recursive: true, force: true }));
	copyFileSync(resolve(import.meta.dirname, '..', 'deploy.ps1'), join(dir, 'deploy.ps1'));
	const git = (...args) => execFileSync('git', args, { cwd: dir, stdio: 'pipe' });
	git('init', '-q');
	git('add', '-A');
	git('-c', 'user.name=t', '-c', 'user.email=t@example.com', 'commit', '-q', '-m', 'x');
	writeFileSync(join(dir, 'half-done.txt'), '');

	const run = spawnSync('pwsh', ['-NoProfile', '-File', join(dir, 'deploy.ps1')], {
		encoding: 'utf8'
	});
	assert.notEqual(run.status, 0);
	assert.match(run.stdout + run.stderr, /uncommitted changes[\s\S]*half-done\.txt/);
});
