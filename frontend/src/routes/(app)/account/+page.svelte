<script lang="ts">
	import { invalidateAll } from '$app/navigation';
	import { Button } from '#lib/components/ui/button/index.js';
	import { Input } from '#lib/components/ui/input/index.js';
	import { Label } from '#lib/components/ui/label/index.js';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();

	let current = $state('');
	let password = $state('');
	let confirmation = $state('');
	let error = $state('');
	let saved = $state(false);
	let busy = $state(false);

	async function submit(event: SubmitEvent) {
		event.preventDefault();
		error = '';
		saved = false;
		if (password !== confirmation) {
			error = 'Passwords do not match.';
			return;
		}
		busy = true;
		try {
			const res = await fetch('/api/password', {
				method: 'POST',
				headers: { 'Content-Type': 'application/json' },
				body: JSON.stringify({ current_password: current, new_password: password })
			});
			if (res.ok) {
				current = password = confirmation = '';
				saved = true;
			} else {
				const body = await res.json().catch(() => null);
				error = body?.error ?? 'Something went wrong. Please try again.';
			}
			await invalidateAll();
		} catch {
			error = 'Could not reach the server. Please try again.';
		} finally {
			busy = false;
		}
	}
</script>

<svelte:head>
	<title>Account | Mono Trader</title>
</svelte:head>

<div class="grid max-w-sm gap-6">
	<h1 class="text-lg font-medium">Account</h1>
	{#if data.user.must_change_password}
		<p class="text-sm">You logged in with a temporary password. Choose a new one to continue.</p>
	{/if}
	<form method="post" class="grid gap-4" onsubmit={submit}>
		<h2 class="font-medium">Change password</h2>
		<input type="hidden" name="username" autocomplete="username" value={data.user.username} />
		<div class="grid gap-2">
			<Label for="current">
				{data.user.must_change_password ? 'Temporary password' : 'Current password'}
			</Label>
			<Input
				id="current"
				type="password"
				autocomplete="current-password"
				required
				maxlength={128}
				bind:value={current}
			/>
		</div>
		<div class="grid gap-2">
			<Label for="password">New password</Label>
			<Input
				id="password"
				type="password"
				autocomplete="new-password"
				required
				minlength={12}
				maxlength={128}
				aria-describedby="password-hint"
				bind:value={password}
			/>
			<p id="password-hint" class="text-xs text-muted-foreground">
				At least 12 characters. Several unrelated words work well.
			</p>
		</div>
		<div class="grid gap-2">
			<Label for="confirmation">Confirm new password</Label>
			<Input
				id="confirmation"
				type="password"
				autocomplete="new-password"
				required
				maxlength={128}
				bind:value={confirmation}
			/>
		</div>
		{#if error}
			<p role="alert" class="text-sm text-destructive">{error}</p>
		{/if}
		{#if saved}
			<p role="status" class="text-sm">
				Password changed. Your other devices have been signed out.
			</p>
		{/if}
		<Button type="submit" disabled={busy}>Change password</Button>
	</form>
</div>
