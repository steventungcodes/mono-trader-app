import assert from 'node:assert/strict';
import { mkdtempSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { test } from 'node:test';
import { backUp } from './backup.mjs';

test('backs up unsaved WAL changes and keeps only the newest 30', (t) => {
	const dir = mkdtempSync(join(tmpdir(), 'mono-backup-'));
	const live = new DatabaseSync(join(dir, 'app.db'));
	t.after(() => {
		live.close();
		rmSync(dir, { recursive: true, force: true });
	});
	// The connection stays open, as the running site's does.
	live.exec('PRAGMA journal_mode = WAL; CREATE TABLE t (n); INSERT INTO t VALUES (42)');
	const folder = join(dir, 'backups');

	const first = backUp(join(dir, 'app.db'), folder, new Date(0));
	const copy = new DatabaseSync(first, { readOnly: true });
	assert.equal(copy.prepare('SELECT n FROM t').get().n, 42);
	copy.close();

	writeFileSync(join(folder, 'notes.txt'), 'not a backup');
	let last;
	for (let day = 1; day <= 30; day++) {
		last = backUp(join(dir, 'app.db'), folder, new Date(day * 86_400_000));
	}
	const files = readdirSync(folder).map((name) => join(folder, name));
	assert.equal(files.length, 31);
	assert.ok(!files.includes(first) && files.includes(last));
	assert.ok(files.includes(join(folder, 'notes.txt')));
});
