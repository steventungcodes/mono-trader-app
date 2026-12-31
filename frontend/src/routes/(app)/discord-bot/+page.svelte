<script lang="ts">
	import { onMount } from 'svelte';
	import { goto } from '$app/navigation';
	import { Badge } from '#lib/components/ui/badge/index.js';
	import { Button } from '#lib/components/ui/button/index.js';
	import { Label } from '#lib/components/ui/label/index.js';
	import * as NativeSelect from '#lib/components/ui/native-select/index.js';
	import { Switch } from '#lib/components/ui/switch/index.js';
	import { Textarea } from '#lib/components/ui/textarea/index.js';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();

	// Reassigned by refresh() so a failed poll leaves the page as it was.
	let bot = $derived(data.bot);
	let error = $state('');
	let sent = $state('');
	let busy = $state(false);
	let channelId = $state('');
	let content = $state('');

	const labels = { off: 'Off', connecting: 'Connecting', online: 'Online', error: 'Error' };
	const variants = {
		off: 'secondary',
		connecting: 'secondary',
		online: 'default',
		error: 'destructive'
	} as const;

	const servers = $derived([...new Set(bot.channels.map((channel) => channel.server))]);
	const alertChannelHidden = $derived(
		bot.alerts.channel_id !== null &&
			!bot.channels.some((channel) => channel.id === bot.alerts.channel_id)
	);

	async function refresh() {
		const res = await fetch('/api/admin/bot').catch(() => null);
		if (res?.status === 401) await goto('/login');
		else if (res?.ok) bot = await res.json();
	}

	onMount(() => {
		const timer = setInterval(() => {
			if (!busy && !document.hidden) refresh();
		}, 3000);
		return () => clearInterval(timer);
	});

	async function send(method: string, path: string, body: unknown) {
		error = '';
		sent = '';
		busy = true;
		try {
			const res = await fetch(`/api/admin/bot${path}`, {
				method,
				headers: { 'Content-Type': 'application/json' },
				body: JSON.stringify(body)
			});
			if (!res.ok) {
				const failure = await res.json().catch(() => null);
				error = failure?.error ?? 'Something went wrong. Please try again.';
			}
			await refresh();
			return res.ok;
		} catch {
			error = 'Could not reach the server. Please try again.';
			return false;
		} finally {
			busy = false;
		}
	}

	async function sendMessage(event: SubmitEvent) {
		event.preventDefault();
		const channel = bot.channels.find((c) => c.id === channelId);
		if (await send('POST', '/messages', { channel_id: channelId, content })) {
			content = '';
			sent = `Sent to #${channel?.name}.`;
		}
	}

	function setAlerts(change: Partial<typeof bot.alerts>) {
		send('PUT', '/alerts', { ...bot.alerts, ...change });
	}
</script>

{#snippet channelOptions()}
	{#each servers as server (server)}
		<NativeSelect.OptGroup label={server}>
			{#each bot.channels.filter((channel) => channel.server === server) as channel (channel.id)}
				<NativeSelect.Option value={channel.id}>#{channel.name}</NativeSelect.Option>
			{/each}
		</NativeSelect.OptGroup>
	{/each}
{/snippet}

<svelte:head>
	<title>Discord Bot | Mono Trader</title>
</svelte:head>

<div class="grid max-w-2xl gap-8">
	<h1 class="text-lg font-medium">Discord Bot</h1>

	{#if error}
		<p role="alert" class="text-sm text-destructive">{error}</p>
	{/if}

	<section class="grid gap-3">
		<div class="flex items-center gap-3">
			<Switch
				id="bot-enabled"
				disabled={busy}
				bind:checked={() => bot.enabled, (enabled) => send('PUT', '', { enabled })}
			/>
			<Label for="bot-enabled">{bot.name ?? 'Bot'}</Label>
			<span role="status"><Badge variant={variants[bot.status]}>{labels[bot.status]}</Badge></span>
		</div>
		{#if bot.detail}
			<p class="text-sm text-muted-foreground">{bot.detail}</p>
		{/if}
		{#if bot.invite_url}
			<p class="text-sm">
				<a
					class="underline underline-offset-4"
					href={bot.invite_url}
					target="_blank"
					rel="noreferrer">Add the bot to a server</a
				>
			</p>
		{/if}
	</section>

	<section class="grid gap-3">
		<h2 class="font-medium">Send a message</h2>
		{#if bot.channels.length}
			<form class="grid gap-3" onsubmit={sendMessage}>
				<div class="grid gap-2">
					<Label for="channel">Channel</Label>
					<NativeSelect.Root id="channel" required bind:value={channelId}>
						<NativeSelect.Option value="">Choose a channel</NativeSelect.Option>
						{@render channelOptions()}
					</NativeSelect.Root>
				</div>
				<div class="grid gap-2">
					<Label for="content">Message</Label>
					<Textarea
						id="content"
						required
						maxlength={2000}
						aria-describedby="content-hint"
						bind:value={content}
					/>
					<p id="content-hint" class="text-xs text-muted-foreground">
						Mentions such as @everyone won't notify anyone.
					</p>
				</div>
				{#if sent}
					<p role="status" class="text-sm">{sent}</p>
				{/if}
				<Button type="submit" class="justify-self-start" disabled={busy}>Send</Button>
			</form>
		{:else}
			<p class="text-sm text-muted-foreground">
				{bot.status === 'online'
					? 'The bot is not in any server with a text channel it can see.'
					: 'Turn the bot on to choose a channel.'}
			</p>
		{/if}
	</section>

	<section class="grid gap-3">
		<h2 class="font-medium">Slash commands</h2>
		{#each bot.commands as command (command.name)}
			<div class="flex items-center gap-3">
				<Switch
					id={`command-${command.name}`}
					disabled={busy}
					bind:checked={
						() => command.enabled, (enabled) => send('PUT', `/commands/${command.name}`, { enabled })
					}
				/>
				<Label for={`command-${command.name}`}>/{command.name}</Label>
				<span class="text-sm text-muted-foreground">{command.description}</span>
			</div>
		{/each}
	</section>

	<section class="grid gap-3">
		<h2 class="font-medium">Site alerts</h2>
		<div class="grid gap-2">
			<Label for="alert-channel">Post alerts to</Label>
			<NativeSelect.Root
				id="alert-channel"
				disabled={busy}
				bind:value={
					() => bot.alerts.channel_id ?? '', (id) => setAlerts({ channel_id: id || null })
				}
			>
				<NativeSelect.Option value="">No channel</NativeSelect.Option>
				{#if alertChannelHidden}
					<NativeSelect.Option value={bot.alerts.channel_id ?? ''}>
						Saved channel (not visible right now)
					</NativeSelect.Option>
				{/if}
				{@render channelOptions()}
			</NativeSelect.Root>
		</div>
		<div class="flex items-center gap-3">
			<Switch
				id="alert-signups"
				disabled={busy}
				bind:checked={() => bot.alerts.signups, (signups) => setAlerts({ signups })}
			/>
			<Label for="alert-signups">New sign ups</Label>
		</div>
		<div class="flex items-center gap-3">
			<Switch
				id="alert-accounts"
				disabled={busy}
				bind:checked={
					() => bot.alerts.account_changes, (account_changes) => setAlerts({ account_changes })
				}
			/>
			<Label for="alert-accounts">Account deletions, password resets and admin changes</Label>
		</div>
	</section>

	<section class="grid gap-3">
		<h2 class="font-medium">Activity</h2>
		{#if bot.log.length}
			<ul class="grid gap-2 text-sm">
				{#each bot.log as entry (entry.id)}
					<li class="flex flex-wrap gap-x-3">
						<time
							class="text-muted-foreground"
							datetime={new Date(entry.at * 1000).toISOString()}
						>
							{new Date(entry.at * 1000).toLocaleString()}
						</time>
						<span class={entry.is_error ? 'text-destructive' : ''}>{entry.message}</span>
					</li>
				{/each}
			</ul>
		{:else}
			<p class="text-sm text-muted-foreground">Nothing has happened yet.</p>
		{/if}
	</section>
</div>
