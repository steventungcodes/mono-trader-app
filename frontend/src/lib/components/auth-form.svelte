<script lang="ts">
	import { onMount } from 'svelte';
	import { goto } from '$app/navigation';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Card from '#lib/components/ui/card/index.js';
	import { Input } from '#lib/components/ui/input/index.js';
	import { Label } from '#lib/components/ui/label/index.js';

	let { mode }: { mode: 'login' | 'signup' } = $props();

	const signup = $derived(mode === 'signup');
	const title = $derived(signup ? 'Create account' : 'Log in');

	let username = $state('');
	let password = $state('');
	let confirmation = $state('');
	let error = $state('');
	let busy = $state(false);
	let closed = $state(false);

	onMount(async () => {
		if (!signup) return;
		const res = await fetch('/api/signup').catch(() => null);
		if (res?.ok) closed = !(await res.json()).open;
	});

	async function submit(event: SubmitEvent) {
		event.preventDefault();
		error = '';
		if (signup && password !== confirmation) {
			error = 'Passwords do not match.';
			return;
		}
		busy = true;
		try {
			const res = await fetch(`/api/${mode}`, {
				method: 'POST',
				headers: { 'Content-Type': 'application/json' },
				body: JSON.stringify({ username, password })
			});
			if (res.ok) {
				await goto('/');
				return;
			}
			const body = await res.json().catch(() => null);
			error = body?.error ?? 'Something went wrong. Please try again.';
		} catch {
			error = 'Could not reach the server. Please try again.';
		} finally {
			busy = false;
		}
	}
</script>

<svelte:head>
	<title>{title}</title>
</svelte:head>

<main class="flex min-h-svh items-center justify-center p-4">
	<Card.Root class="w-full max-w-sm">
		<Card.Header>
			<Card.Title><h1>{title}</h1></Card.Title>
		</Card.Header>
		<Card.Content>
			{#if closed}
				<p class="text-sm">Sign up is currently closed.</p>
			{:else}
				<!-- method="post" keeps the password out of the URL if submitted before JavaScript loads. -->
				<form method="post" class="grid gap-4" onsubmit={submit}>
					<div class="grid gap-2">
						<Label for="username">Username</Label>
						<Input
							id="username"
							name="username"
							autocomplete="username"
							autocapitalize="none"
							spellcheck={false}
							required
							minlength={3}
							maxlength={32}
							bind:value={username}
						/>
					</div>
					<div class="grid gap-2">
						<Label for="password">Password</Label>
						<Input
							id="password"
							name="password"
							type="password"
							autocomplete={signup ? 'new-password' : 'current-password'}
							required
							minlength={signup ? 12 : undefined}
							maxlength={128}
							aria-describedby={signup ? 'password-hint' : undefined}
							bind:value={password}
						/>
						{#if signup}
							<p id="password-hint" class="text-xs text-muted-foreground">
								At least 12 characters. Several unrelated words work well.
							</p>
						{/if}
					</div>
					{#if signup}
						<div class="grid gap-2">
							<Label for="confirmation">Confirm password</Label>
							<Input
								id="confirmation"
								name="confirmation"
								type="password"
								autocomplete="new-password"
								required
								maxlength={128}
								bind:value={confirmation}
							/>
						</div>
					{/if}
					{#if error}
						<p role="alert" class="text-sm text-destructive">{error}</p>
					{/if}
					<Button type="submit" disabled={busy}>{title}</Button>
				</form>
			{/if}
		</Card.Content>
		<Card.Footer class="justify-center text-sm">
			{#if signup}
				<a class="underline underline-offset-4" href="/login">Already have an account? Log in</a>
			{:else}
				<a class="underline underline-offset-4" href="/signup">Need an account? Sign up</a>
			{/if}
		</Card.Footer>
	</Card.Root>
</main>
