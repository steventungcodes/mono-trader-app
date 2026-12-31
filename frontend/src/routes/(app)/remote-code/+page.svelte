<script lang="ts">
	import { onMount } from 'svelte';
	import { goto } from '$app/navigation';
	import { Badge } from '#lib/components/ui/badge/index.js';
	import { Button } from '#lib/components/ui/button/index.js';
	import { Input } from '#lib/components/ui/input/index.js';
	import { Label } from '#lib/components/ui/label/index.js';
	import { Textarea } from '#lib/components/ui/textarea/index.js';

	type Entry = {
		id: number;
		kind: 'user' | 'agent' | 'tool' | 'notice';
		text: string;
		status?: string;
		output?: string;
	};
	type Approval = { id: string; title: string; kind: string; detail: string };
	type Remote = { version: number; running: boolean; entries: Entry[]; approvals: Approval[] };

	let view = $state<'loading' | 'unavailable' | 'locked' | 'open'>('loading');
	let remote = $state<Remote>({ version: 0, running: false, entries: [], approvals: [] });
	let error = $state('');
	let code = $state('');
	let prompt = $state('');
	let busy = $state(false);
	let autoUntil = $state<number | null>(null);
	let askingAuto = $state(false);
	let autoCode = $state('');

	/** Returns the reply, or null after updating the page to explain the failure. */
	async function request(method: string, path: string, body?: unknown) {
		const res = await fetch(`/api/admin/remote${path}`, {
			method,
			body: body === undefined ? undefined : JSON.stringify(body)
		}).catch(() => null);
		if (res?.ok) return res;
		if (res?.status === 401) {
			await goto('/login');
			return null;
		}
		const failure = await res?.json().catch(() => null);
		error = failure?.error ?? 'Could not reach the server. Please try again.';
		if (res?.status === 423) {
			if (view !== 'open') error = '';
			view = 'locked';
		} else if (view === 'loading' || res?.status === 503) view = 'unavailable';
		return null;
	}

	async function refresh() {
		const res = await request('GET', `/state?version=${remote.version}`);
		if (!res) return;
		const next = await res.json();
		if (next.entries) remote = next;
		autoUntil = next.autoUntil;
		if (view !== 'open') error = '';
		view = 'open';
	}

	onMount(() => {
		let timer: ReturnType<typeof setTimeout>;
		async function poll() {
			if (!busy && !document.hidden && view !== 'locked') await refresh();
			timer = setTimeout(poll, 1500);
		}
		poll();
		return () => clearTimeout(timer);
	});

	async function act(path: string, body: unknown = {}) {
		error = '';
		busy = true;
		const res = await request('POST', path, body);
		if (res) await refresh();
		busy = false;
		return res !== null;
	}

	async function unlock(event: SubmitEvent) {
		event.preventDefault();
		remote.version = 0;
		await act('/unlock', { code: code.replace(/\s/g, '') });
		code = '';
	}

	async function send(event: SubmitEvent) {
		event.preventDefault();
		if (await act('/prompt', { text: prompt })) prompt = '';
	}

	async function startAuto(event: SubmitEvent) {
		event.preventDefault();
		if (await act('/auto', { on: true, code: autoCode.replace(/\s/g, '') })) askingAuto = false;
		autoCode = '';
	}

	function reset() {
		if (confirm('Start a new conversation? Copilot will forget this one.')) act('/reset');
	}

	async function lock() {
		await act('/lock');
		remote = { version: 0, running: false, entries: [], approvals: [] };
		askingAuto = false;
		error = '';
	}
</script>

<svelte:head>
	<title>Remote Code | Mono Trader</title>
</svelte:head>

<div class="grid max-w-3xl min-w-0 gap-6">
	<div class="flex flex-wrap items-center gap-3">
		<h1 class="text-lg font-medium">Remote Code</h1>
		{#if view === 'open'}
			<span role="status">
				<Badge variant="secondary">
					{remote.approvals.length ? 'Needs approval' : remote.running ? 'Working' : 'Ready'}
				</Badge>
			</span>
			<div class="ml-auto flex gap-2">
				<Button variant="outline" size="sm" disabled={busy || remote.running} onclick={reset}>
					New conversation
				</Button>
				<Button variant="outline" size="sm" disabled={busy} onclick={lock}>Lock</Button>
			</div>
		{/if}
	</div>

	{#if error}
		<p role="alert" class="text-sm text-destructive">{error}</p>
	{/if}

	{#if view === 'locked'}
		<form class="grid max-w-xs gap-4" onsubmit={unlock}>
			<div class="grid gap-2">
				<Label for="code">Authenticator code</Label>
				<Input
					id="code"
					inputmode="numeric"
					autocomplete="one-time-code"
					required
					maxlength={7}
					bind:value={code}
				/>
			</div>
			<Button type="submit" disabled={busy}>Unlock</Button>
		</form>
	{:else if view === 'open'}
		{#if autoUntil}
			<div
				class="flex flex-wrap items-center gap-3 rounded-lg border-2 border-destructive p-3 text-sm"
			>
				<p class="mr-auto">
					<strong>Auto-approve is on</strong> until {new Date(autoUntil).toLocaleTimeString([], {
						timeStyle: 'short'
					})}. Everything runs without asking.
				</p>
				<Button size="sm" disabled={busy} onclick={() => act('/auto', { on: false })}>
					Turn off
				</Button>
			</div>
		{:else if askingAuto}
			<form class="grid gap-3 rounded-lg border p-4 text-sm" onsubmit={startAuto}>
				<p>
					For 30 minutes, Copilot will run any command and change any file on the VM without asking.
				</p>
				<div class="grid max-w-xs gap-2">
					<Label for="auto-code">New authenticator code</Label>
					<Input
						id="auto-code"
						inputmode="numeric"
						autocomplete="one-time-code"
						required
						maxlength={7}
						aria-describedby="auto-hint"
						bind:value={autoCode}
					/>
					<p id="auto-hint" class="text-xs text-muted-foreground">
						Each code works once, so wait for the next one if you just unlocked.
					</p>
				</div>
				<div class="flex gap-2">
					<Button type="submit" variant="destructive" disabled={busy}>Turn on</Button>
					<Button variant="outline" onclick={() => (askingAuto = false)}>Cancel</Button>
				</div>
			</form>
		{:else}
			<Button
				variant="outline"
				size="sm"
				class="justify-self-start"
				onclick={() => (askingAuto = true)}>Auto-approve everything</Button
			>
		{/if}
		{#if remote.entries.length}
			<ol class="grid min-w-0 gap-4 text-sm" aria-label="Conversation">
				{#each remote.entries as entry (entry.id)}
					<li class="min-w-0">
						{#if entry.kind === 'tool'}
							<details class="rounded-lg border px-3 py-2">
								<summary class="cursor-pointer break-words">
									{entry.text}
									<span class="text-muted-foreground">({entry.status})</span>
								</summary>
								<pre class="mt-2 text-xs break-words whitespace-pre-wrap">{entry.output ||
										'No output.'}</pre>
							</details>
						{:else}
							<p
								class={[
									'break-words whitespace-pre-wrap',
									entry.kind === 'user' && 'rounded-lg bg-muted px-3 py-2',
									entry.kind === 'notice' && 'text-muted-foreground'
								]}
							>
								{entry.text}
							</p>
						{/if}
					</li>
				{/each}
			</ol>
		{:else}
			<p class="text-sm text-muted-foreground">
				Copilot has full access to the VM. It asks here before running commands or changing files.
			</p>
		{/if}

		{#each remote.approvals as approval (approval.id)}
			<section class="grid min-w-0 gap-3 rounded-lg border-2 border-primary p-4 text-sm">
				<h2 class="font-medium">
					{approval.kind === 'execute' ? 'Run this command?' : `Allow this? ${approval.title}`}
				</h2>
				<pre class="min-w-0 rounded bg-muted p-3 text-xs break-words whitespace-pre-wrap">{approval.detail}</pre>
				<div class="flex gap-2">
					<Button
						disabled={busy}
						onclick={() => act('/decide', { id: approval.id, allow: true })}>Allow once</Button
					>
					<Button
						variant="outline"
						disabled={busy}
						onclick={() => act('/decide', { id: approval.id, allow: false })}>Deny</Button
					>
				</div>
			</section>
		{/each}

		<form class="grid gap-3" onsubmit={send}>
			<Label for="prompt">Prompt</Label>
			<Textarea id="prompt" required maxlength={20000} bind:value={prompt} />
			<div class="flex gap-2">
				<Button type="submit" disabled={busy || remote.running}>Send</Button>
				{#if remote.running}
					<Button variant="destructive" disabled={busy} onclick={() => act('/stop')}>Stop</Button>
				{/if}
			</div>
		</form>
	{/if}
</div>
