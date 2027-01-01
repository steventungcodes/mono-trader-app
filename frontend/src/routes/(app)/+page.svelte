<script lang="ts">
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();

	const pages = $derived([
		...(data.user.is_admin
			? [
					{
						href: '/users',
						label: 'User management',
						about: 'See everyone who has an account and manage their access.'
					},
					{
						href: '/discord-bot',
						label: 'Discord Bot',
						about: 'Connect and configure the Discord bot.'
					},
					{
						href: '/trading',
						label: 'Trading',
						about: 'See the Tradier account, positions and orders used by the trading bot.'
					}
				]
			: []),
		...(data.user.remote_code
			? [
					{
						href: '/remote-code',
						label: 'Remote Code',
						about: 'Send prompts to Copilot on your computer and approve the commands it runs.'
					}
				]
			: []),
		{
			href: '/account',
			label: 'Account',
			about: 'Change your password and sign out of other devices.'
		}
	]);
</script>

<svelte:head>
	<title>Mono Trader</title>
</svelte:head>

<h1 class="text-lg font-medium">Welcome, {data.user.username}</h1>
<p class="mt-2 text-sm text-muted-foreground">
	Mono Trader is your trading site. Use the menu to move between pages. Here is what each one is
	for:
</p>
<section aria-label="Pages" class="mt-4">
	<ul class="grid gap-3 sm:grid-cols-2">
		{#each pages as item (item.href)}
			<li class="rounded-lg border p-4">
				<h2 class="font-medium">{item.label}</h2>
				<p class="mt-1 text-sm text-muted-foreground">{item.about}</p>
			</li>
		{/each}
	</ul>
</section>
