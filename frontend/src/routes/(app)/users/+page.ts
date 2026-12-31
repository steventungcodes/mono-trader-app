import { error, redirect } from '@sveltejs/kit';
import type { PageLoad } from './$types';

type Role = { id: number; name: string };
type User = {
	id: number;
	username: string;
	is_admin: boolean;
	created_at: number;
	role_ids: number[];
};

export const load: PageLoad = async ({ fetch }) => {
	const res = await fetch('/api/admin/users');
	if (res.status === 401) redirect(307, '/login');
	if (res.status === 403) error(403, 'Only administrators can view this page.');
	if (!res.ok) error(503, 'The server is unavailable. Please try again.');
	const directory: { signup_open: boolean; roles: Role[]; users: User[] } = await res.json();
	return directory;
};
