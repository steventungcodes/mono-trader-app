import { error, redirect } from '@sveltejs/kit';
import type { PageLoad } from './$types';

type Bot = {
	enabled: boolean;
	status: 'off' | 'connecting' | 'online' | 'error';
	detail: string | null;
	name: string | null;
	invite_url: string | null;
	channels: { id: string; name: string; server: string }[];
	commands: { name: string; description: string; enabled: boolean }[];
	alerts: { channel_id: string | null; signups: boolean; account_changes: boolean };
	log: { id: number; at: number; is_error: boolean; message: string }[];
};

export const load: PageLoad = async ({ fetch }) => {
	const res = await fetch('/api/admin/bot');
	if (res.status === 401) redirect(307, '/login');
	if (res.status === 403) error(403, 'Only administrators can view this page.');
	if (!res.ok) error(503, 'The server is unavailable. Please try again.');
	const bot: Bot = await res.json();
	return { bot };
};
