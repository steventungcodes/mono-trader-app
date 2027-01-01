import { error, redirect } from '@sveltejs/kit';
import type { PageLoad } from './$types';

export type Trading = {
	environment: 'sandbox' | 'live' | null;
	problem: string | null;
	account: { number: string; kind: string; status: string } | null;
	balances: {
		total_equity: number | null;
		total_cash: number | null;
		market_value: number | null;
		buying_power: number | null;
	} | null;
	positions: {
		symbol: string;
		quantity: number | null;
		cost_basis: number | null;
		acquired: string;
	}[];
	orders: {
		id: string;
		created: string;
		symbol: string;
		side: string;
		kind: string;
		quantity: number | null;
		price: number | null;
		status: string;
	}[];
};

export const load: PageLoad = async ({ fetch, depends }) => {
	depends('app:trading');
	const res = await fetch('/api/admin/trading');
	if (res.status === 401) redirect(307, '/login');
	if (res.status === 403) error(403, 'Only administrators can view this page.');
	if (!res.ok) error(503, 'The server is unavailable. Please try again.');
	const trading: Trading = await res.json();
	return { trading };
};
