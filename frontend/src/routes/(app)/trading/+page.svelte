<script lang="ts">
	import { invalidate } from '$app/navigation';
	import { Badge } from '#lib/components/ui/badge/index.js';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Table from '#lib/components/ui/table/index.js';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();

	const trading = $derived(data.trading);
	const balanceCards = $derived(
		trading.balances
			? ([
					['Total equity', trading.balances.total_equity],
					['Cash', trading.balances.total_cash],
					['Market value', trading.balances.market_value],
					['Buying power', trading.balances.buying_power]
				] as const)
			: []
	);
	let busy = $state(false);

	const money = new Intl.NumberFormat(undefined, { style: 'currency', currency: 'USD' });
	const count = new Intl.NumberFormat(undefined, { maximumFractionDigits: 4 });

	const show = (value: number | null, format: Intl.NumberFormat) =>
		value === null ? '—' : format.format(value);
	const day = (value: string) => (value ? new Date(value).toLocaleDateString() : '—');

	async function refresh() {
		busy = true;
		try {
			await invalidate('app:trading');
		} finally {
			busy = false;
		}
	}
</script>

<svelte:head>
	<title>Trading | Mono Trader</title>
</svelte:head>

<div class="grid max-w-4xl gap-8">
	<div class="flex flex-wrap items-center gap-3">
		<h1 class="text-lg font-medium">Trading</h1>
		{#if trading.environment === 'live'}
			<Badge variant="destructive">Live trading</Badge>
		{:else if trading.environment === 'sandbox'}
			<Badge variant="secondary">Paper trading</Badge>
		{/if}
		<Button variant="outline" size="sm" class="ml-auto" disabled={busy} onclick={refresh}>
			Refresh
		</Button>
	</div>

	{#if trading.problem}
		<div class="grid gap-1">
			<p role="alert" class="text-sm text-destructive">{trading.problem}</p>
			<p class="text-sm text-muted-foreground">
				Tradier settings are read from <code>.env</code>: <code>TRADIER_API_KEY</code>,
				<code>TRADIER_ENVIRONMENT</code> (<code>sandbox</code> or <code>live</code>) and optionally
				<code>TRADIER_ACCOUNT_ID</code>. Deploy after changing them.
			</p>
		</div>
	{/if}

	{#if trading.account}
		<section class="grid gap-3" aria-labelledby="account-heading">
			<h2 id="account-heading" class="font-medium">Account</h2>
			<p class="text-sm">
				{trading.account.number}
				<span class="text-muted-foreground">
					· {trading.account.kind} · {trading.account.status}
				</span>
			</p>
			{#if trading.balances}
				<dl class="grid grid-cols-2 gap-3 sm:grid-cols-4">
					{#each balanceCards as [label, value] (label)}
						<div class="rounded-lg border p-3">
							<dt class="text-xs text-muted-foreground">{label}</dt>
							<dd class="font-medium">{show(value, money)}</dd>
						</div>
					{/each}
				</dl>
			{/if}
		</section>

		<section class="grid gap-3" aria-labelledby="positions-heading">
			<h2 id="positions-heading" class="font-medium">Positions</h2>
			{#if trading.positions.length}
				<Table.Root>
					<Table.Header>
						<Table.Row>
							<Table.Head>Symbol</Table.Head>
							<Table.Head>Quantity</Table.Head>
							<Table.Head>Cost basis</Table.Head>
							<Table.Head>Acquired</Table.Head>
						</Table.Row>
					</Table.Header>
					<Table.Body>
						{#each trading.positions as position (position.symbol)}
							<Table.Row>
								<Table.Cell class="font-medium">{position.symbol}</Table.Cell>
								<Table.Cell>{show(position.quantity, count)}</Table.Cell>
								<Table.Cell>{show(position.cost_basis, money)}</Table.Cell>
								<Table.Cell>{day(position.acquired)}</Table.Cell>
							</Table.Row>
						{/each}
					</Table.Body>
				</Table.Root>
			{:else}
				<p class="text-sm text-muted-foreground">No open positions.</p>
			{/if}
		</section>

		<section class="grid gap-3" aria-labelledby="orders-heading">
			<h2 id="orders-heading" class="font-medium">Recent orders</h2>
			{#if trading.orders.length}
				<Table.Root>
					<Table.Header>
						<Table.Row>
							<Table.Head>Date</Table.Head>
							<Table.Head>Symbol</Table.Head>
							<Table.Head>Side</Table.Head>
							<Table.Head>Quantity</Table.Head>
							<Table.Head>Type</Table.Head>
							<Table.Head>Price</Table.Head>
							<Table.Head>Status</Table.Head>
						</Table.Row>
					</Table.Header>
					<Table.Body>
						{#each trading.orders as order (order.id)}
							<Table.Row>
								<Table.Cell>{day(order.created)}</Table.Cell>
								<Table.Cell class="font-medium">{order.symbol || '—'}</Table.Cell>
								<Table.Cell>{order.side}</Table.Cell>
								<Table.Cell>{show(order.quantity, count)}</Table.Cell>
								<Table.Cell>{order.kind}</Table.Cell>
								<Table.Cell>{show(order.price, money)}</Table.Cell>
								<Table.Cell>{order.status}</Table.Cell>
							</Table.Row>
						{/each}
					</Table.Body>
				</Table.Root>
			{:else}
				<p class="text-sm text-muted-foreground">No orders yet.</p>
			{/if}
		</section>
	{/if}
</div>
