<script lang="ts">
	import { onMount } from 'svelte';
	import { goto } from '$app/navigation';
	import { Button } from '#lib/components/ui/button/index.js';
	import { Input } from '#lib/components/ui/input/index.js';
	import { Label } from '#lib/components/ui/label/index.js';
	import * as NativeSelect from '#lib/components/ui/native-select/index.js';
	import { Textarea } from '#lib/components/ui/textarea/index.js';

	type Entry = {
		id: number;
		kind: 'user' | 'agent' | 'tool' | 'notice';
		text: string;
		status?: string;
		output?: string;
	};
	type Approval = { id: string; title: string; kind: string; detail: string };
	type Chat = {
		id: string;
		version: number;
		running: boolean;
		models: { id: string; name: string; description?: string }[];
		model: string | null;
		entries: Entry[];
		approvals: Approval[];
	};
	type Tab = {
		id: string;
		title: string;
		running: boolean;
		waiting: boolean;
		autoUntil: number | null;
	};

	const MAX_CHATS = 4;
	const NO_CHAT: Chat = {
		id: '',
		version: 0,
		running: false,
		models: [],
		model: null,
		entries: [],
		approvals: []
	};

	let view = $state<'loading' | 'unavailable' | 'locked' | 'open'>('loading');
	let tabs = $state<Tab[]>([]);
	let chat = $state<Chat>(NO_CHAT);
	// The chat being viewed, which `chat` catches up to on the next refresh.
	let selected = $state('');
	let error = $state('');
	let code = $state('');
	let drafts = $state<Record<string, string>>({});
	let busy = $state(false);
	let askingAuto = $state(false);
	let autoCode = $state('');
	let now = $state(Date.now());

	const autoUntil = $derived(tabs.find((tab) => tab.id === chat.id)?.autoUntil ?? null);
	const autoLeft = $derived(autoUntil ? countdown(autoUntil - now) : '');
	const model = $derived(chat.models.find((m) => m.id === chat.model));

	function countdown(ms: number) {
		const seconds = Math.max(0, Math.ceil(ms / 1000));
		return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`;
	}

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
		const wanted = selected;
		const version = chat.id === wanted ? chat.version : 0;
		const res = await request('GET', `/state?chat=${wanted}&version=${version}`);
		if (!res) return;
		const next = await res.json();
		// Another chat was picked while this was loading.
		if (selected !== wanted) return;
		now = Date.now();
		tabs = next.chats;
		selected = next.chat.id;
		if (next.chat.entries) chat = next.chat;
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
		const clock = setInterval(() => (now = Date.now()), 1000);
		return () => {
			clearTimeout(timer);
			clearInterval(clock);
		};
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
		await act('/unlock', { code: code.replace(/\s/g, '') });
		code = '';
	}

	async function send(event: SubmitEvent) {
		event.preventDefault();
		const id = chat.id;
		if (await act('/prompt', { chat: id, text: drafts[id] })) drafts[id] = '';
	}

	async function startAuto(event: SubmitEvent) {
		event.preventDefault();
		if (await act('/auto', { chat: chat.id, on: true, code: autoCode.replace(/\s/g, '') })) askingAuto = false;
		autoCode = '';
	}

	async function select(id: string) {
		selected = id;
		askingAuto = false;
		error = '';
		await refresh();
	}

	async function openChat() {
		error = '';
		busy = true;
		const res = await request('POST', '/open', {});
		if (res) await select((await res.json()).chat);
		busy = false;
	}

	async function closeChat() {
		if (chat.entries.length && !confirm('Close this chat? Copilot will forget it.')) return;
		if (await act('/close', { chat: chat.id })) askingAuto = false;
	}

	function tabStatus(tab: Tab) {
		return tab.waiting ? 'Needs approval' : tab.running ? 'Working' : 'Ready';
	}

	async function lock() {
		await act('/lock');
		tabs = [];
		chat = NO_CHAT;
		selected = '';
		askingAuto = false;
		error = '';
	}
</script>

<svelte:head>
	<title>Remote Code | Mono Trader</title>
</svelte:head>

<div class="flex max-w-3xl min-w-0 flex-col gap-6">
	<div class="sticky top-0 z-10 -mx-4 grid min-w-0 gap-3 border-b bg-background px-4 pb-3">
		<div class="flex items-center gap-2">
			<h1 class="mr-auto text-lg font-medium">Remote Code</h1>
			{#if view === 'open'}
				<Button
					variant="outline"
					size="sm"
					disabled={busy || tabs.length >= MAX_CHATS}
					onclick={openChat}>New chat</Button
				>
				<Button variant="outline" size="sm" disabled={busy} onclick={lock}>Lock</Button>
			{/if}
		</div>
		{#if view === 'open'}
			<div class="flex gap-2 overflow-x-auto" role="group" aria-label="Chats">
				{#each tabs as tab (tab.id)}
					<button
						type="button"
						class={[
							'grid w-36 shrink-0 rounded-lg border px-3 py-1.5 text-left text-sm',
							tab.id === selected && 'border-primary bg-muted'
						]}
						aria-pressed={tab.id === selected}
						onclick={() => select(tab.id)}
					>
						<span class="truncate">{tab.title}</span>
						<span class={['text-xs', tab.waiting ? 'font-medium' : 'text-muted-foreground']}>
							{tabStatus(tab)}{tab.autoUntil ? ', auto' : ''}
						</span>
					</button>
				{/each}
			</div>
			<div class="flex flex-wrap items-center gap-2">
				<NativeSelect.Root
					size="sm"
					aria-label="Model"
					title={model?.description}
					disabled={busy || chat.running || !chat.models.length}
					bind:value={() => chat.model ?? '', (id) => act('/model', { chat: chat.id, model: id })}
				>
					{#each chat.models as option (option.id)}
						<NativeSelect.Option value={option.id}>
							{option.name}{option.description ? ` (${option.description})` : ''}
						</NativeSelect.Option>
					{:else}
						<NativeSelect.Option value="">Loading models</NativeSelect.Option>
					{/each}
				</NativeSelect.Root>
				{#if !autoUntil}
					<Button
						variant="outline"
						size="sm"
						aria-expanded={askingAuto}
						onclick={() => (askingAuto = !askingAuto)}>Auto-approve</Button
					>
				{/if}
				<Button variant="outline" size="sm" disabled={busy || chat.running} onclick={closeChat}>
					Close chat
				</Button>
			</div>
			{#if autoUntil}
				<div
					class="flex items-center gap-3 rounded-lg border-2 border-destructive px-3 py-2 text-sm"
				>
					<p class="mr-auto">
						<strong>Auto-approve is on</strong> in this chat. Time left:
						<span role="timer" aria-label="Auto-approve time left" class="font-medium tabular-nums"
							>{autoLeft}</span
						>
					</p>
					<Button
						size="sm"
						disabled={busy}
						onclick={() => act('/auto', { chat: chat.id, on: false })}>Turn off</Button
					>
				</div>
			{:else if askingAuto}
				<form class="grid gap-3 rounded-lg border p-3 text-sm" onsubmit={startAuto}>
					<p>
						For 1 hour, this chat will run any command and change any file on the VM without
						asking.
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
							Each code works once, so wait for the next one if you just used it.
						</p>
					</div>
					<div class="flex gap-2">
						<Button type="submit" variant="destructive" disabled={busy}>Turn on</Button>
						<Button variant="outline" onclick={() => (askingAuto = false)}>Cancel</Button>
					</div>
				</form>
			{/if}
		{/if}
		{#if error}
			<p role="alert" class="text-sm text-destructive">{error}</p>
		{/if}
	</div>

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
		{#if chat.entries.length}
			<ol class="grid min-w-0 gap-4 text-sm" aria-label="Conversation">
				{#each chat.entries as entry (entry.id)}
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

		{#each chat.approvals as approval (approval.id)}
			<section class="grid min-w-0 gap-3 rounded-lg border-2 border-primary p-4 text-sm">
				<h2 class="font-medium">
					{approval.kind === 'execute' ? 'Run this command?' : `Allow this? ${approval.title}`}
				</h2>
				<pre class="min-w-0 rounded bg-muted p-3 text-xs break-words whitespace-pre-wrap">{approval.detail}</pre>
				<div class="flex gap-2">
					<Button
						disabled={busy}
						onclick={() => act('/decide', { chat: chat.id, id: approval.id, allow: true })}>Allow once</Button
					>
					<Button
						variant="outline"
						disabled={busy}
						onclick={() => act('/decide', { chat: chat.id, id: approval.id, allow: false })}>Deny</Button
					>
				</div>
			</section>
		{/each}

		<form class="grid gap-3" onsubmit={send}>
			<Label for="prompt">Prompt</Label>
			<Textarea id="prompt" required maxlength={20000} bind:value={drafts[chat.id]} />
			<div class="flex gap-2">
				<Button type="submit" disabled={busy || chat.running}>Send</Button>
				{#if chat.running}
					<Button variant="destructive" disabled={busy} onclick={() => act('/stop', { chat: chat.id })}>Stop</Button>
				{/if}
			</div>
		</form>
	{/if}
</div>
