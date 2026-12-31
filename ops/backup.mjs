// Saves a dated copy of the database and removes the oldest copies.
// Usage: node backup.mjs <database> <folder>
import { mkdirSync, readdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';

const KEEP = 30;
const NAME = /^app-\d{8}T\d{9}Z\.db$/;

export function backUp(database, folder, now = new Date()) {
	mkdirSync(folder, { recursive: true });
	const file = join(folder, `app-${now.toISOString().replace(/[-:.]/g, '')}.db`);

	// Copying the file would miss recent changes still in app.db-wal.
	const source = new DatabaseSync(database, { timeout: 10_000 });
	try {
		source.prepare('VACUUM INTO ?').run(file);
	} finally {
		source.close();
	}

	const copy = new DatabaseSync(file, { readOnly: true });
	const { integrity_check: result } = copy.prepare('PRAGMA integrity_check').get();
	copy.close();
	if (result !== 'ok') throw new Error(`The backup is damaged: ${result}`);

	const saved = readdirSync(folder).filter((name) => NAME.test(name)).sort();
	for (const name of saved.slice(0, -KEEP)) rmSync(join(folder, name));
	return file;
}

if (import.meta.main) console.log(`Backed up to ${backUp(process.argv[2], process.argv[3])}`);
