import { error, redirect } from '@sveltejs/kit';
import type { LayoutLoad } from './$types';

export const ssr = false;

// This only decides what to show. Private data must be protected in the API.
export const load: LayoutLoad = async ({ fetch, url }) => {
	const res = await fetch('/api/me');
	if (res.status === 401) redirect(307, '/login');
	if (!res.ok) error(503, 'The server is unavailable. Please try again.');
	const user: {
		id: number;
		username: string;
		is_admin: boolean;
		must_change_password: boolean;
		remote_code: boolean;
	} = await res.json();
	if (user.must_change_password && url.pathname !== '/account') redirect(307, '/account');
	return { user };
};
